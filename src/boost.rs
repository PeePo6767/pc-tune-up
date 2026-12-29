//! While a game runs: holds back the apps the user chose, and lets the processor run at full speed.
//! Puts everything back when the game ends. The game itself is never touched.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::core::GUID;

use crate::games::Game;
use crate::power::{self, Power, PowerState};
use crate::settings;
use crate::system::{self, Pace, ProcessId, RunningApp};

/// Ticked unless the user says otherwise: they do a lot in the background, and nobody misses speed in them during a game.
const USUAL: [&str; 24] = [
    "arc", "brave", "chrome", "firefox", "msedge", "opera", "vivaldi", "zen", // browsers
    "creative cloud", "dropbox", "googledrivefs", "icloudservices", "onedrive", // these copy files
    "acrobat", "code", "cursor", "devenv", "excel", "notion", "outlook", "powerpnt", "winword", // work
    "wallpaper32", "wallpaper64",
];

/// Not on offer: a game may be waiting for these, or they are what draws, records or protects it.
const NEVER: [&str; 26] = [
    "battle.net", "beservice", "eabackgroundservice", "eadesktop", "easyanticheat", "easyanticheat_eos", "epicgameslauncher", "epicwebhelper",
    "faceitclient", "galaxyclient", "gamebar", "minecraftlauncher", "msiafterburner", "nvcontainer", "nvidia app", "nvidia overlay",
    "nvsphelper64", "riotclientservices", "rtss", "steam", "steamwebhelper", "ubisoftconnect", "upc", "vgtray", "xboxpcapp", "gamingservices",
];

/// Whether an app can be held back at all.
pub fn is_offered(app: &RunningApp) -> bool {
    app.can_close && !NEVER.iter().any(|n| app.process.eq_ignore_ascii_case(n))
}

/// What the user chose, as kept in a small text file.
#[derive(Clone, PartialEq, Debug)]
pub struct Choices {
    /// Watch for games by itself.
    pub on: bool,
    /// No mouse acceleration while a game runs.
    pub aim: bool,
    /// The screen stays on while a game runs. A controller alone doesn't keep it on.
    pub screen: bool,
    /// Only the apps where the user differs from the usual, by the name of their process.
    apps: BTreeMap<String, bool>,
}

impl Default for Choices {
    fn default() -> Self {
        Self { on: false, aim: false, screen: true, apps: BTreeMap::new() }
    }
}

impl Choices {
    pub fn holds(&self, process: &str) -> bool {
        let process = process.to_lowercase();
        self.apps.get(&process).copied().unwrap_or_else(|| USUAL.contains(&process.as_str()))
    }

    fn read(file: &Path) -> Self {
        let text = String::from_utf8_lossy(&fs::read(file).unwrap_or_default()).into_owned();
        let mut choices = Self::default();
        for (name, value) in text.lines().filter_map(|l| l.trim().rsplit_once('=')) {
            match name.strip_prefix("app ") {
                Some(app) => { choices.apps.insert(app.into(), value == "on"); }
                None => match name {
                    "boost" => choices.on = value == "on",
                    "aim" => choices.aim = value == "on",
                    "screen" => choices.screen = value == "on",
                    _ => {}
                },
            }
        }
        choices
    }

    fn write(&self, file: &Path) -> Result<(), String> {
        let word = |on| if on { "on" } else { "off" };
        let apps: String = self.apps.iter().map(|(app, on)| format!("app {app}={}\r\n", word(*on))).collect();
        save(file, &format!("boost={}\r\naim={}\r\nscreen={}\r\n{apps}", word(self.on), word(self.aim), word(self.screen)))
    }
}

fn save(file: &Path, text: &str) -> Result<(), String> {
    let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
    folder.and_then(|()| fs::write(file, text)).map_err(|e| e.to_string())
}

/// What the boost is doing, for the window to show.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Status {
    /// The game that is being played with the boost on.
    pub game: Option<String>,
    /// The names of the apps that are held back.
    pub held: Vec<String>,
    /// The processor was switched to full speed for the game.
    pub full_power: bool,
    /// The game was not there at the last look, so it has probably ended.
    pub ending: bool,
    /// How much of one processor core the busiest part of the game uses.
    pub thread: f64,
}

/// What the boost changes in Windows, besides holding back apps. Tests put harmless ones in their place.
#[derive(Clone)]
pub struct Controls {
    pub power: Power,
    pub read_mouse: fn() -> [i32; 3],
    pub write_mouse: fn([i32; 3]) -> bool,
    pub keep_screen_on: fn(bool),
}

impl Default for Controls {
    fn default() -> Self {
        Self { power: Power::default(), read_mouse: settings::mouse, write_mouse: settings::set_mouse_for_now, keep_screen_on: power::keep_screen_on }
    }
}

/// The same movement always goes equally far.
const STEADY: [i32; 3] = [0; 3];

struct Held {
    process: String,
    name: String,
    before: Vec<Pace>,
}

struct Session {
    game: String,
    /// The power settings from before, and what they were changed to.
    power: Option<(PowerState, PowerState)>,
    /// How the mouse was set before.
    mouse: Option<[i32; 3]>,
    screen: bool,
    held: Vec<Held>,
    /// How many looks in a row the game was not there.
    missed: u32,
}

#[derive(Default)]
struct State {
    choices: Choices,
    games: Vec<Game>,
    session: Option<Session>,
    /// The user pressed Play, so the next game counts even with the switch off.
    expected: Option<Instant>,
    closed: bool,
}

/// Shared between the window and the thread that looks at the PC.
#[derive(Clone)]
pub struct Boost {
    state: Arc<Mutex<State>>,
    controls: Controls,
    choices: PathBuf,
    /// What has to be put back, in case the app is ended in the middle of a game.
    record: PathBuf,
}

/// Some games close and open again while they start.
const MISSES_BEFORE_THE_END: u32 = 3;
const PATIENCE_AFTER_PLAY: Duration = Duration::from_secs(10 * 60);

impl Boost {
    /// Reads the user's choices from `folder`.
    pub fn open(folder: &Path, controls: Controls) -> Self {
        let choices = folder.join("gaming.txt");
        Self {
            state: Arc::new(Mutex::new(State { choices: Choices::read(&choices), ..Default::default() })),
            record: folder.join("playing.txt"),
            controls,
            choices,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn choices(&self) -> Choices {
        self.state().choices.clone()
    }

    pub fn set_games(&self, games: Vec<Game>) {
        self.state().games = games;
    }

    pub fn turn(&self, on: bool) -> Result<(), String> {
        let mut state = self.state();
        state.choices.on = on;
        if !on {
            state.expected = None;
        }
        state.choices.write(&self.choices)
    }

    pub fn is_playing(&self) -> bool {
        self.state().session.is_some()
    }

    /// Changes one of the other choices.
    pub fn change(&self, change: impl FnOnce(&mut Choices)) -> Result<(), String> {
        let mut state = self.state();
        change(&mut state.choices);
        state.choices.write(&self.choices)
    }

    /// Holds an app back during games from now on, or no longer.
    pub fn choose(&self, process: &str, hold: bool) -> Result<(), String> {
        let mut state = self.state();
        let process = process.to_lowercase();
        if USUAL.contains(&process.as_str()) == hold {
            state.choices.apps.remove(&process);
        } else {
            state.choices.apps.insert(process, hold);
        }
        state.choices.write(&self.choices)
    }

    /// The user is about to start a game from this app.
    pub fn expect_game(&self) {
        self.state().expected = Some(Instant::now());
    }

    /// Called with every look at the PC. Starts, continues or ends the boost.
    pub fn update(&self, apps: &[RunningApp]) -> Status {
        let mut guard = self.state();
        let state = &mut *guard;
        if state.closed || apps.is_empty() {
            return state.session.as_ref().map(Session::status).unwrap_or_default(); // Windows did not say what runs
        }
        let is_expected = state.expected.is_some_and(|since| since.elapsed() < PATIENCE_AFTER_PLAY);
        let playing = |game: &&Game| apps.iter().any(|app| game.runs_as(app));
        let same = state.session.as_ref().and_then(|s| state.games.iter().find(|g| g.name == s.game && playing(g)));
        let game = same.or_else(|| state.games.iter().find(playing));

        let may_boost = state.choices.on || is_expected;

        let mut changed = false;
        let is_over = match (game, &mut state.session) {
            (Some(game), Some(session)) => {
                session.missed = 0;
                session.game.clone_from(&game.name);
                state.expected = state.expected.map(|_| Instant::now()); // lasts for as long as the game does
                !may_boost // the user switched it off
            }
            (Some(game), None) if may_boost => {
                state.session = Some(Session { game: game.name.clone(), power: self.more_power(), mouse: None, screen: false, held: Vec::new(), missed: 0 });
                changed = true;
                false
            }
            (None, Some(session)) => {
                session.missed += 1;
                session.missed >= MISSES_BEFORE_THE_END
            }
            _ => false,
        };
        if is_over {
            state.expected = None;
            if let Some(session) = state.session.take() {
                self.end(session);
            }
        }
        let Some(session) = &mut state.session else { return Status::default() };
        let is_the_game = |app: &RunningApp| state.games.iter().any(|g| g.runs_as(app));
        changed |= self.steady(session, state.choices.aim);
        if session.screen != state.choices.screen {
            session.screen = state.choices.screen;
            (self.controls.keep_screen_on)(session.screen);
        }
        changed |= session.hold(apps, |app| is_offered(app) && state.choices.holds(&app.process) && !is_the_game(app));
        if changed {
            let _ = save(&self.record, &session.to_text());
        }
        let thread = apps.iter().filter(|a| is_the_game(a)).map(|a| a.busiest).fold(0.0, f64::max);
        Status { thread, ..session.status() }
    }

    /// Puts everything back. For when the window closes.
    pub fn close(&self) {
        let mut state = self.state();
        state.closed = true;
        if let Some(session) = state.session.take() {
            self.end(session);
        }
    }

    /// Full speed for the processor, unless it already is or a battery would pay for it.
    fn more_power(&self) -> Option<(PowerState, PowerState)> {
        let power = &self.controls.power;
        let before = (power.read)()?;
        let faster = (power.faster)(before)?;
        (power.write)(faster).is_ok().then_some((before, faster))
    }

    /// Switches the mouse acceleration off, or back to what it was. Returns whether anything changed.
    fn steady(&self, session: &mut Session, wanted: bool) -> bool {
        let now = (self.controls.read_mouse)();
        match session.mouse {
            None if wanted && now != STEADY => {
                session.mouse = (self.controls.write_mouse)(STEADY).then_some(now);
                session.mouse.is_some()
            }
            Some(before) if !wanted => {
                if now == STEADY { // otherwise the user changed it during the game
                    (self.controls.write_mouse)(before);
                }
                session.mouse = None;
                true
            }
            _ => false,
        }
    }

    fn end(&self, mut session: Session) {
        self.steady(&mut session, false);
        if session.screen {
            (self.controls.keep_screen_on)(false);
        }
        for held in &session.held {
            held.release();
        }
        if let Some((before, ours)) = session.power
            && (self.controls.power.read)() == Some(ours) // otherwise the user chose another plan during the game
        {
            let _ = (self.controls.power.write)(before);
        }
        let _ = fs::remove_file(&self.record);
    }

    /// Puts back what an earlier run could not, because it was ended in the middle of a game.
    pub fn recover(&self) {
        if let Ok(text) = fs::read_to_string(&self.record) {
            self.end(Session::from_text(&text));
        }
    }
}

impl Held {
    fn release(&self) {
        let app = RunningApp { ids: self.before.iter().map(|p| p.id).collect(), ..Default::default() };
        system::full_speed(&app, &self.before);
    }
}

impl Session {
    fn status(&self) -> Status {
        Status {
            game: Some(self.game.clone()),
            held: self.held.iter().map(|h| h.name.clone()).collect(),
            full_power: self.power.is_some(),
            ending: self.missed > 0,
            thread: 0.0,
        }
    }

    /// Holds back what is wanted and new, and lets go of what isn't wanted any more. Returns whether anything changed.
    fn hold(&mut self, apps: &[RunningApp], wanted: impl Fn(&RunningApp) -> bool) -> bool {
        let mut changed = false;
        self.held.retain_mut(|held| {
            let now = apps.iter().find(|a| a.process == held.process);
            match now {
                Some(app) if wanted(app) => {
                    held.before.retain(|p| app.ids.contains(&p.id)); // Windows gives the numbers of ended ones to others
                    true
                }
                Some(_) => {
                    held.release();
                    changed = true;
                    false
                }
                None => {
                    changed = true;
                    false
                }
            }
        });
        for app in apps.iter().filter(|a| wanted(a)) {
            let known = self.held.iter_mut().find(|h| h.process == app.process);
            let fresh: Vec<ProcessId> = app.ids.iter().filter(|id| known.as_ref().is_none_or(|h| !h.before.iter().any(|p| p.id == **id))).copied().collect();
            // One that is slowed down already is so because the user did that, and stays that way afterwards.
            if fresh.is_empty() || known.is_none() && app.slowed {
                continue;
            }
            if let Some(before) = system::slow_down(&RunningApp { ids: fresh, ..app.clone() }) {
                changed = true;
                match known {
                    Some(held) => held.before.extend(before),
                    None => self.held.push(Held { process: app.process.clone(), name: app.name.clone(), before }),
                }
            }
        }
        changed
    }

    fn to_text(&self) -> String {
        let id = |g: GUID| format!("{:032x}", g.to_u128());
        let power = self.power.map(|(was, is)| format!("power {} {} {} {}\r\n", id(was.plan), id(was.mode), id(is.plan), id(is.mode))).unwrap_or_default();
        let held = self.held.iter().flat_map(|h| &h.before);
        let mouse = self.mouse.map(|[a, b, c]| format!("mouse {a} {b} {c}\r\n")).unwrap_or_default();
        power + &mouse + &held.map(|p| {
            format!("held {} {} {} {} {} {}\r\n", p.id.pid, p.id.created, p.priority, p.throttling[0], p.throttling[1], p.memory)
        }).collect::<String>()
    }

    fn from_text(text: &str) -> Self {
        let mut session = Self { game: String::new(), power: None, mouse: None, screen: false, held: Vec::new(), missed: 0 };
        for line in text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            match parts[..] {
                ["power", a, b, c, d] => {
                    let ids: Vec<GUID> = [a, b, c, d].iter().filter_map(|p| u128::from_str_radix(p, 16).ok()).map(GUID::from_u128).collect();
                    if let [plan, mode, new_plan, new_mode] = ids[..] {
                        session.power = Some((PowerState { plan, mode }, PowerState { plan: new_plan, mode: new_mode }));
                    }
                }
                ["mouse", a, b, c] => {
                    let numbers: Vec<i32> = [a, b, c].iter().filter_map(|n| n.parse().ok()).collect();
                    session.mouse = numbers.try_into().ok();
                }
                ["held", pid, created, ref rest @ ..] => {
                    let numbers: Vec<u32> = rest.iter().filter_map(|n| n.parse().ok()).collect();
                    if let (Ok(pid), Ok(created), [priority, control, state, memory]) = (pid.parse(), created.parse(), &numbers[..]) {
                        let pace = Pace { id: ProcessId { pid, created }, priority: *priority, throttling: [*control, *state], memory: *memory };
                        session.held.push(Held { process: String::new(), name: String::new(), before: vec![pace] });
                    }
                }
                _ => {}
            }
        }
        session
    }
}
