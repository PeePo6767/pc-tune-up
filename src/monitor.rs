//! What the graphics card does during a game, and what held the game back.
//! All of it comes from Windows, the way Task Manager gets it. The game itself is never looked into.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::LUID;

/// What one graphics card is doing.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct CardLoad {
    /// From 0 to 1.
    pub busy: f32,
    /// In degrees Celsius. None when the driver doesn't say.
    pub heat: Option<f32>,
    /// The memory on the card itself, in bytes.
    pub memory: u64,
    pub memory_total: u64,
}

impl CardLoad {
    /// None for a card that mostly borrows the PC's memory, because its own little bit is always full.
    pub fn memory_share(&self) -> Option<f32> {
        const OWN_MEMORY: u64 = 3 << 30;
        (self.memory_total >= OWN_MEMORY).then(|| self.memory as f32 / self.memory_total as f32)
    }
}

/// Remembers how long each card has worked, so the next look can tell how busy it was in between.
#[derive(Default)]
pub struct CardMeter {
    /// For each card, what each of its engines had worked by then, in 100-nanosecond steps.
    last: HashMap<(i32, u32), Vec<i64>>,
    at: Option<Instant>,
}

impl CardMeter {
    /// The busiest card since the previous call. The first call has nothing to compare with, and says nothing.
    pub fn read(&mut self) -> Option<CardLoad> {
        let now = Instant::now();
        let elapsed = self.at.replace(now).map(|t| (now - t).as_secs_f64() * 1e7).filter(|e| *e > 0.0);
        let mut adapters = [D3DKMT_ADAPTERINFO::default(); 16];
        let mut list = D3DKMT_ENUMADAPTERS2 { NumAdapters: adapters.len() as u32, pAdapters: adapters.as_mut_ptr() };
        // SAFETY: the list is as long as it says, and every adapter is closed below.
        if unsafe { D3DKMTEnumAdapters2(&mut list) }.is_err() {
            return None;
        }
        let mut best: Option<CardLoad> = None;
        for adapter in &adapters[..(list.NumAdapters as usize).min(adapters.len())] {
            if is_real(adapter.hAdapter)
                && let Some((mut load, work)) = look_at(adapter)
            {
                let before = self.last.insert((adapter.AdapterLuid.HighPart, adapter.AdapterLuid.LowPart), work.clone());
                if let (Some(elapsed), Some(before)) = (elapsed, before) {
                    let busiest = work.iter().zip(&before).map(|(now, then)| now - then).max().unwrap_or(0);
                    load.busy = (busiest as f64 / elapsed).clamp(0.0, 1.0) as f32;
                    if best.is_none_or(|b| (load.busy, load.memory_total) > (b.busy, b.memory_total)) {
                        best = Some(load);
                    }
                }
            }
            // SAFETY: opened by the call above, and not used after this.
            unsafe { let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter.hAdapter }); }
        }
        best
    }
}

/// Asks one thing about a card. The answer has to be the plain struct that belongs to the question.
fn ask<T: Copy>(card: u32, question: KMTQUERYADAPTERINFOTYPE, mut answer: T) -> Option<T> {
    let mut query = D3DKMT_QUERYADAPTERINFO {
        hAdapter: card, Type: question, pPrivateDriverData: (&raw mut answer).cast(), PrivateDriverDataSize: size_of::<T>() as u32,
    };
    // SAFETY: the buffer is as long as it says.
    unsafe { D3DKMTQueryAdapterInfo(&mut query) }.is_ok().then_some(answer)
}

/// Windows also has a card that only exists in software, and drivers for screens without a card.
fn is_real(card: u32) -> bool {
    const DRAWS: u32 = 1;
    const SOFTWARE: u32 = 4;
    ask(card, KMTQAITYPE_ADAPTERTYPE, 0u32).is_some_and(|kind| kind & DRAWS != 0 && kind & SOFTWARE == 0)
}

/// Everything but how busy it is, for which it also returns the work of its engines so far.
fn look_at(adapter: &D3DKMT_ADAPTERINFO) -> Option<(CardLoad, Vec<i64>)> {
    let luid = adapter.AdapterLuid;
    let all = statistics(luid, D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?;
    // SAFETY: the type of the question says which part of the answer is filled in. This goes for all three.
    let (engines, parts) = unsafe { (all.AdapterInformation.NodeCount, all.AdapterInformation.NbSegments) };
    let mut work = Vec::new();
    for engine in 0..engines.min(64) {
        let about = D3DKMT_NODEMETADATA { NodeOrdinalAndAdapterIndex: engine, ..Default::default() };
        // The other engines play films and copy things. They say nothing about a game.
        let kind = ask(adapter.hAdapter, KMTQAITYPE_NODEMETADATA, about).map(|a| { let data = a.NodeData; data.EngineType });
        if kind.is_none_or(|k| k == DXGK_ENGINE_TYPE_3D) {
            work.push(statistics(luid, D3DKMT_QUERYSTATISTICS_NODE, engine).map_or(0, |s| unsafe { s.NodeInformation.GlobalInformation.RunningTime }));
        }
    }
    let mut load = CardLoad::default();
    for part in (0..parts.min(64)).filter_map(|part| statistics(luid, D3DKMT_QUERYSTATISTICS_SEGMENT, part)) {
        let part = unsafe { part.SegmentInformation };
        if part.Aperture == 0 { // the others are borrowed from the PC
            load.memory += part.BytesResident;
            load.memory_total += part.CommitLimit;
        }
    }
    let state = ask(adapter.hAdapter, KMTQAITYPE_ADAPTERPERFDATA, D3DKMT_ADAPTER_PERFDATA::default());
    load.heat = state.map(|s| s.Temperature as f32 / 10.0).filter(|heat| (1.0..150.0).contains(heat));
    Some((load, work))
}

/// `part` is the number of the engine or the piece of memory that the question is about.
fn statistics(card: LUID, question: D3DKMT_QUERYSTATISTICS_TYPE, part: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
    let query = D3DKMT_QUERYSTATISTICS {
        Type: question, AdapterLuid: card,
        Anonymous: D3DKMT_QUERYSTATISTICS_0 { QueryNode: D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: part } },
        ..Default::default()
    };
    let mut query = query;
    // SAFETY: Windows writes its answer into this local.
    unsafe { D3DKMTQueryStatistics(&raw mut query) }.is_ok().then_some(query.QueryResult)
}

/// One look at the PC during a game. Everything is a share from 0 to 1.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Look {
    pub card: Option<CardLoad>,
    pub processor: f32,
    /// How much of one core the busiest part of the game uses. At 1, more cores would not help it.
    pub thread: f32,
    pub memory: f32,
}

/// How one measurement went over a whole game, in at most `MOST` equal parts.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Course {
    parts: Vec<f32>,
    /// How many looks make one part, and those of the part that isn't full yet.
    size: usize,
    open: Vec<f32>,
}

const MOST: usize = 60;

impl Course {
    fn add(&mut self, value: f32) {
        self.size = self.size.max(1);
        self.open.push(value);
        if self.open.len() < self.size {
            return;
        }
        self.parts.push(mean(&self.open));
        self.open.clear();
        if self.parts.len() > MOST {
            // Half as many, twice as long. An odd one waits for its other half.
            let last = self.parts.pop().unwrap_or_default();
            self.parts = self.parts.chunks(2).map(mean).collect();
            self.open = vec![last; self.size];
            self.size *= 2;
        }
    }

    pub fn parts(&self) -> &[f32] {
        &self.parts
    }

    pub fn average(&self) -> f32 {
        mean(&self.parts)
    }
}

fn mean(values: &[f32]) -> f32 {
    if values.is_empty() { 0.0 } else { values.iter().sum::<f32>() / values.len() as f32 }
}

/// How a game went.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Report {
    pub game: String,
    /// In seconds since 1970.
    pub started: u64,
    pub seconds: f64,
    pub card: Course,
    pub processor: Course,
    pub memory: Course,
    /// The highest temperature of the graphics card, or 0.
    pub heat: f32,
    /// The most memory the game needed on the graphics card, and how much there is.
    pub video: (u64, u64),
    looks: u32,
    /// In how many looks each of these was at its limit.
    card_full: u32,
    processor_full: u32,
    video_full: u32,
    memory_full: u32,
}

impl Report {
    pub fn new(game: &str, started: u64) -> Self {
        Self { game: game.into(), started, ..Default::default() }
    }

    /// Adds one look, and the seconds since the one before.
    pub fn add(&mut self, look: &Look, seconds: f64) {
        self.seconds += seconds;
        self.looks += 1;
        self.processor.add(look.processor);
        self.memory.add(look.memory);
        // A game that waits for its slowest part never quite fills it, because loading and menus come in between.
        let card_is_full = look.card.is_some_and(|c| c.busy >= 0.92);
        self.card_full += card_is_full as u32;
        self.processor_full += (!card_is_full && (look.thread >= 0.85 || look.processor >= 0.92)) as u32;
        self.memory_full += (look.memory >= 0.93) as u32;
        if let Some(card) = look.card {
            self.card.add(card.busy);
            self.heat = self.heat.max(card.heat.unwrap_or(0.0));
            if let Some(share) = card.memory_share() {
                self.video = (self.video.0.max(card.memory), card.memory_total);
                self.video_full += (share >= 0.95) as u32;
            }
        }
    }

    fn is_long(&self) -> bool {
        self.seconds >= 60.0 && self.looks >= 10
    }

    /// What held the game back, and what to do about it.
    pub fn verdict(&self) -> (&'static str, String) {
        const HOT: f32 = 85.0;
        let share = |looks: u32| looks as f32 / self.looks.max(1) as f32;
        let of_the_time = |looks: u32| format!("{:.0}% of the time", share(looks) * 100.0);
        let (title, detail) = match () {
            _ if !self.is_long() => {
                return ("Too short to judge", "Play for a few minutes, and this says what holds the game back.".into());
            }
            _ if share(self.video_full) >= 0.3 => (
                "The graphics card ran out of memory",
                format!("Its memory was full {}, which makes games stutter. Lower the texture quality first. That helps most, and changes the picture least.", of_the_time(self.video_full)),
            ),
            _ if share(self.memory_full) >= 0.3 => (
                "The PC ran out of memory",
                format!("It was full {}, which makes games stutter. Close the browser and other big apps before you play.", of_the_time(self.memory_full)),
            ),
            _ if share(self.card_full) >= 0.5 => (
                "The graphics card set the pace",
                format!("It was fully busy {}, which is how it should be. For more pictures per second, lower the resolution, shadows or ray tracing, or switch on DLSS, FSR or XeSS.", of_the_time(self.card_full)),
            ),
            _ if share(self.processor_full) >= 0.4 => (
                "The processor set the pace",
                format!("The graphics card had to wait for it {}. Lower the view distance, crowds and physics, and hold back more apps. A lower resolution won't help.", of_the_time(self.processor_full)),
            ),
            _ if self.card.parts.is_empty() => ("The processor kept up", "This graphics card doesn't say how busy it is, so it may have been the limit.".into()),
            _ => (
                "Nothing was at its limit",
                "The game probably has a frame limit, or waits for the screen. There is room for better graphics.".into(),
            ),
        };
        let heat = if self.heat >= HOT { format!(" The graphics card got {:.0} °C hot. Clean the dust out of its fans if that is new.", self.heat) } else { String::new() };
        (title, detail + &heat)
    }

    /// One line for the numbers, and one for each course.
    fn to_text(&self) -> String {
        let numbers = [self.looks, self.card_full, self.processor_full, self.video_full, self.memory_full].map(|n| n.to_string()).join(" ");
        let course = |name: &str, c: &Course| format!("{name} {}\r\n", c.parts.iter().map(|p| format!("{:.0}", p * 1000.0)).collect::<Vec<_>>().join(" "));
        format!("last {} {:.0} {:.0} {} {} {numbers} {}\r\n", self.started, self.seconds, self.heat, self.video.0, self.video.1, self.game)
            + &course("card", &self.card) + &course("processor", &self.processor) + &course("memory", &self.memory)
    }

    fn from_text(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.splitn(11, ' ').collect();
        let [ref numbers @ .., game] = parts[..] else { return None };
        let n: Vec<u64> = numbers.iter().map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let [started, seconds, heat, used, total, looks, card_full, processor_full, video_full, memory_full] = n[..] else { return None };
        Some(Self {
            game: game.into(), started, seconds: seconds as f64, heat: heat as f32, video: (used, total), looks: looks as u32, card_full: card_full as u32,
            processor_full: processor_full as u32, video_full: video_full as u32, memory_full: memory_full as u32, ..Default::default()
        })
    }
}

/// How long each game was played, and how the last one went. Kept in a small text file.
pub struct Diary {
    file: PathBuf,
    seconds: BTreeMap<String, f64>,
    pub last: Option<Report>,
    /// When the last look was, while a game runs.
    looked: Option<Instant>,
    saved: Option<Instant>,
    /// The one before, to go back to when a game ends right after its start.
    before: Option<Report>,
}

impl Diary {
    pub fn open(file: PathBuf) -> Self {
        let bytes = fs::read(&file).unwrap_or_default();
        let mut diary = Self { file, seconds: BTreeMap::new(), last: None, looked: None, saved: None, before: None };
        for line in String::from_utf8_lossy(&bytes).lines() {
            let Some((word, rest)) = line.split_once(' ') else { continue };
            let course = || Course { size: 1, open: Vec::new(), parts: rest.split(' ').filter_map(|p| p.parse::<f32>().ok()).map(|p| p / 1000.0).take(MOST).collect() };
            match (word, &mut diary.last) {
                ("played", _) => {
                    if let Some((seconds, game)) = rest.split_once(' ').and_then(|(s, game)| Some((s.parse().ok()?, game))) {
                        diary.seconds.insert(game.into(), seconds);
                    }
                }
                ("last", last) => *last = Report::from_text(rest),
                ("card", Some(last)) => last.card = course(),
                ("processor", Some(last)) => last.processor = course(),
                ("memory", Some(last)) => last.memory = course(),
                _ => {}
            }
        }
        diary
    }

    /// Called with every look at the PC while a game runs.
    pub fn hear(&mut self, game: &str, look: &Look) {
        const SAVE_EVERY: u64 = 60;
        /// Longer than that, and the PC was asleep.
        const LONGEST_GAP: f64 = 15.0;
        let now = Instant::now();
        let gap = self.looked.replace(now).map(|then| (now - then).as_secs_f64());
        if gap.is_none() || self.last.as_ref().is_none_or(|l| l.game != game) {
            let today = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
            self.before = self.last.replace(Report::new(game, today)).filter(Report::is_long).or(self.before.take());
            self.saved = Some(now);
            return; // what was measured before this belongs to the time before the game
        }
        let seconds = gap.unwrap_or(0.0).min(LONGEST_GAP);
        *self.seconds.entry(game.into()).or_default() += seconds;
        if let Some(last) = &mut self.last {
            last.add(look, seconds);
        }
        if self.saved.is_none_or(|at| at.elapsed().as_secs() >= SAVE_EVERY) {
            self.save();
        }
    }

    /// The game is over. Returns whether there is something new to read.
    pub fn end(&mut self) -> bool {
        let was_playing = self.looked.take().is_some();
        if was_playing {
            if self.last.as_ref().is_none_or(|l| !l.is_long()) && self.before.is_some() {
                self.last = self.before.take();
            }
            self.save();
        }
        was_playing
    }

    pub fn is_playing(&self) -> bool {
        self.looked.is_some()
    }

    /// How long a game was played while this app watched, in seconds.
    pub fn played(&self, game: &str) -> f64 {
        self.seconds.get(game).copied().unwrap_or(0.0)
    }

    /// Without a place to write, the times only last until the app closes. That is no reason to disturb a game.
    fn save(&mut self) {
        self.saved = Some(Instant::now());
        let played: String = self.seconds.iter().map(|(game, seconds)| format!("played {seconds:.0} {game}\r\n")).collect();
        let last = self.last.as_ref().map(Report::to_text).unwrap_or_default();
        let _ = self.file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&self.file, played + &last));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(minutes: u32, look: Look) -> Report {
        let mut report = Report::new("A game", 1);
        (0..minutes * 12).for_each(|_| report.add(&look, 5.0));
        report
    }

    #[test]
    fn a_long_game_fits_in_a_short_course() {
        let mut course = Course::default();
        for i in 0..10_000 {
            course.add(if i < 5_000 { 0.2 } else { 0.8 });
            assert!(course.parts.len() <= MOST);
        }
        let parts = course.parts();
        assert!(parts.len() > MOST / 2 && (course.average() - 0.5).abs() < 0.03, "{parts:?}");
        assert!((parts[0] - 0.2).abs() < 1e-4 && (parts[parts.len() - 1] - 0.8).abs() < 1e-4);
    }

    #[test]
    fn the_right_part_gets_the_blame() {
        const GB: u64 = 1 << 30;
        let card = |busy, memory: u64, heat| Some(CardLoad { busy, heat: Some(heat), memory: memory * GB, memory_total: 8 * GB });
        let usual = Look { card: card(0.5, 4, 60.0), processor: 0.3, thread: 0.4, memory: 0.5 };
        for (look, title) in [
            (usual, "Nothing was at its limit"),
            (Look { card: card(0.98, 6, 70.0), ..usual }, "The graphics card set the pace"),
            (Look { card: card(0.98, 6, 70.0), thread: 0.95, ..usual }, "The graphics card set the pace"),
            (Look { thread: 0.93, ..usual }, "The processor set the pace"),
            (Look { processor: 0.97, ..usual }, "The processor set the pace"),
            (Look { card: card(0.98, 8, 70.0), ..usual }, "The graphics card ran out of memory"),
            (Look { memory: 0.96, ..usual }, "The PC ran out of memory"),
            (Look { card: None, ..usual }, "The processor kept up"),
            // The little memory of a card inside the processor is always full.
            (Look { card: Some(CardLoad { busy: 0.6, heat: None, memory: GB, memory_total: GB }), ..usual }, "Nothing was at its limit"),
        ] {
            let (is, detail) = report(5, look).verdict();
            assert_eq!(is, title);
            assert!(!detail.contains("°C"), "{detail}");
        }
        assert_eq!(report(0, usual).verdict().0, "Too short to judge");
        let (_, hot) = report(5, Look { card: card(0.98, 6, 91.4), ..usual }).verdict();
        assert!(hot.contains("100% of the time") && hot.contains("91 °C"), "{hot}");
    }

    #[test]
    fn a_diary_is_read_back_as_it_was_written() {
        let folder = std::env::temp_dir().join(format!("pc-tune-up-diary-{}", std::process::id()));
        let file = folder.join("played.txt");
        let mut diary = Diary::open(file.clone());
        assert!(diary.last.is_none() && !diary.end() && !file.exists());
        let look = Look { card: Some(CardLoad { busy: 0.97, heat: Some(71.0), memory: 7 << 30, memory_total: 8 << 30 }), processor: 0.41, thread: 0.7, memory: 0.6 };
        diary.hear("Hill Racer 2: Gold", &look);
        assert!(diary.is_playing() && diary.played("Hill Racer 2: Gold") == 0.0);
        std::thread::sleep(std::time::Duration::from_millis(30));
        diary.hear("Hill Racer 2: Gold", &look);
        assert!(diary.played("Hill Racer 2: Gold") >= 0.03);
        // As if it went on for an hour.
        diary.seconds.insert("Hill Racer 2: Gold".into(), 3600.0);
        diary.last = Some(Report { game: "Hill Racer 2: Gold".into(), started: 1_798_000_000, ..report(60, look) });
        assert!(diary.end() && !diary.is_playing());

        let again = Diary::open(file.clone());
        let (was, is) = (diary.last.unwrap(), again.last.unwrap());
        assert_eq!((again.seconds, is.game, is.started, is.seconds, is.heat, is.video), (diary.seconds, was.game.clone(), was.started, 3600.0, 71.0, was.video));
        assert!(is.card.parts.len() == was.card.parts.len() && (is.card.average() - 0.97).abs() < 0.001);
        let last = Report { game: was.game.clone(), ..Diary::open(file.clone()).last.unwrap() };
        assert_eq!(last.verdict(), was.verdict());
        for damaged in ["last 1 2 3", "last a b c d e f g h i j k", "card 5", "played x y", "played", "last"] {
            fs::write(&file, damaged).unwrap();
            let diary = Diary::open(file.clone());
            assert!(diary.last.is_none() && diary.seconds.is_empty(), "{damaged}");
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
