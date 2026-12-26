//! Measures how fast the internet connection is: the ping, then downloading, then uploading.
//! It uses the servers of Cloudflare's public speed test, and only when the user asks for it.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::network;
use crate::web::{Site, Way};

/// How much one request moves. The next one follows on the same connection.
const PIECE: u32 = 25_000_000;
/// More than one connection at a time, because a single one often can't fill a fast line.
const DOWNLOADS: usize = 6;
const UPLOADS: usize = 4;
/// So a very fast connection doesn't use up more than this in each direction.
pub const MOST: u64 = 1_000_000_000;
const TIMEOUT_MS: i32 = 5000;

/// Where to measure. Tests use a server on this PC.
#[derive(Clone, Debug)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    /// The address that answers pings.
    pub ping: String,
    /// How long each direction takes.
    pub seconds: f64,
}

impl Default for Server {
    fn default() -> Self {
        Self { host: "speed.cloudflare.com".into(), port: 443, secure: true, ping: "1.1.1.1".into(), seconds: 7.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Ping,
    Down,
    Up,
}

/// News from a running test.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub step: Step,
    /// Milliseconds, or bits per second. None when a ping got no answer.
    pub value: Option<f64>,
    /// How much of this step is done, from 0 to 1.
    pub share: f32,
}

#[derive(Clone, Default, Debug)]
pub struct Speed {
    /// In bits per second.
    pub down: f64,
    pub up: f64,
    /// In milliseconds. None when nothing answered.
    pub ping: Option<u32>,
    /// The ping while data is on its way.
    pub ping_down: Option<u32>,
    pub ping_up: Option<u32>,
    /// How much data the test used.
    pub bytes: u64,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trouble {
    Stopped,
    /// Not reached at all.
    NoAnswer,
    /// The server said no, for example after too many tests.
    Refused,
}

/// Takes about 16 seconds.
pub fn measure(server: &Server, stop: &AtomicBool, progress: &(dyn Fn(Progress) + Sync)) -> Result<Speed, Trouble> {
    const PINGS: usize = 12;
    let mut answers = Vec::new();
    for i in 1..=PINGS {
        if stop.load(Relaxed) {
            return Err(Trouble::Stopped);
        }
        let answer = network::ping(&server.ping);
        answers.extend(answer);
        progress(Progress { step: Step::Ping, value: answer.map(f64::from), share: i as f32 / PINGS as f32 });
        std::thread::sleep(Duration::from_millis(100));
    }
    let ping = typical(answers);
    progress(Progress { step: Step::Ping, value: ping.map(f64::from), share: 1.0 });
    let down = transfer(server, Step::Down, stop, progress)?;
    let up = transfer(server, Step::Up, stop, progress)?;
    Ok(Speed { down: down.rate, up: up.rate, ping, ping_down: down.ping, ping_up: up.ping, bytes: down.bytes + up.bytes })
}

fn typical(mut answers: Vec<u32>) -> Option<u32> {
    answers.sort_unstable();
    answers.get(answers.len() / 2).copied()
}

struct Transfer {
    rate: f64,
    ping: Option<u32>,
    bytes: u64,
}

fn transfer(server: &Server, step: Step, stop: &AtomicBool, progress: &(dyn Fn(Progress) + Sync)) -> Result<Transfer, Trouble> {
    let connections = if step == Step::Up { UPLOADS } else { DOWNLOADS };
    let (moved, over, ended, refused) = (AtomicU64::new(0), AtomicBool::new(false), AtomicUsize::new(0), AtomicBool::new(false));
    let clock = Instant::now();
    // When, and how much had been moved by then.
    let mut marks = vec![(0.0, 0)];
    let ping = std::thread::scope(|scope| {
        for _ in 0..connections {
            scope.spawn(|| {
                if move_data(server, step, &moved, &over) == Err(Trouble::Refused) {
                    refused.store(true, Relaxed);
                }
                ended.fetch_add(1, Relaxed);
            });
        }
        let pings = scope.spawn(|| {
            let mut answers = Vec::new();
            while !over.load(Relaxed) {
                // Only once the line is busy.
                if clock.elapsed().as_secs_f64() > server.seconds * 0.2 {
                    answers.extend(network::ping(&server.ping));
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            typical(answers)
        });
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let (at, bytes) = (clock.elapsed().as_secs_f64(), moved.load(Relaxed));
            marks.push((at, bytes));
            progress(Progress { step, value: Some(rate(&marks, at - 0.8)), share: (at / server.seconds).min(1.0) as f32 });
            if at >= server.seconds || bytes >= MOST || stop.load(Relaxed) || ended.load(Relaxed) == connections {
                break;
            }
        }
        over.store(true, Relaxed);
        pings.join().ok().flatten()
    });
    let (at, bytes) = *marks.last().unwrap_or(&(0.0, 0));
    match () {
        _ if stop.load(Relaxed) => Err(Trouble::Stopped),
        // Too short to say anything.
        _ if refused.load(Relaxed) && at < server.seconds * 0.5 => Err(Trouble::Refused),
        _ if bytes == 0 || ended.load(Relaxed) == connections && at < server.seconds * 0.5 && bytes < MOST => Err(Trouble::NoAnswer),
        _ => {
            // A connection needs a moment to pick up speed. That doesn't count.
            let rate = rate(&marks, (at * 0.4).min(2.0));
            progress(Progress { step, value: Some(rate), share: 1.0 });
            Ok(Transfer { rate, ping, bytes })
        }
    }
}

/// One connection, busy until `over`.
fn move_data(server: &Server, step: Step, moved: &AtomicU64, over: &AtomicBool) -> Result<(), Trouble> {
    let lost = |_: u32| Trouble::NoAnswer;
    // Without encryption it is a server on this PC, for tests.
    let way = if server.secure { Way::Windows } else { Way::Direct };
    let site = Site::open(way, &server.host, server.port, server.secure, TIMEOUT_MS).map_err(lost)?;
    let mut buffer = noise(if step == Step::Up { 16 << 10 } else { 128 << 10 });
    while !over.load(Relaxed) {
        let request = if step == Step::Up {
            let request = site.send("POST", "/__up", PIECE).map_err(lost)?;
            let mut left = PIECE as usize;
            while left > 0 {
                let written = request.write(&buffer[..left.min(buffer.len())]).map_err(lost)?;
                moved.fetch_add(written as u64, Relaxed);
                left -= written;
                if over.load(Relaxed) {
                    return Ok(());
                }
            }
            request
        } else {
            site.send("GET", &format!("/__down?bytes={PIECE}"), 0).map_err(lost)?
        };
        if request.answer().map_err(lost)? != 200 {
            return Err(Trouble::Refused);
        }
        loop {
            let read = request.read(&mut buffer).map_err(lost)?;
            if read == 0 {
                break;
            }
            if step == Step::Down {
                moved.fetch_add(read as u64, Relaxed);
            }
            if over.load(Relaxed) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Bits per second from `from` until now.
fn rate(marks: &[(f64, u64)], from: f64) -> f64 {
    let first = marks.iter().rev().find(|m| m.0 <= from).or(marks.first());
    let Some((first, last)) = first.zip(marks.last()).filter(|(first, last)| last.0 > first.0) else { return 0.0 };
    last.1.saturating_sub(first.1) as f64 * 8.0 / (last.0 - first.0)
}

/// Data that can't be made smaller on its way, or the test would look too fast.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as u8
    }).take(length).collect()
}

impl Speed {
    /// What it means: in short, and then in full.
    pub fn verdict(&self) -> (&'static str, String) {
        let mbps = self.down / 1e6;
        let title = match mbps {
            500.0.. => "Very fast internet",
            100.0.. => "Fast internet",
            25.0.. => "Good internet",
            8.0.. => "Enough for the basics",
            _ => "Slow internet",
        };
        let mut text = format!("A 100 GB game downloads in about {}.", time(100e9 * 8.0 / self.down.max(1.0)));
        // A line that is full can hold everything else up.
        let busy = [(self.ping_down, "downloads"), (self.ping_up, "uploads")];
        let worst = busy.into_iter().filter_map(|(ping, what)| Some((ping?, what))).max_by_key(|b| b.0);
        if let (Some(calm), Some((busy, what))) = (self.ping, worst) {
            if busy >= calm + 50 {
                text += &format!(" While something {what}, the ping rises from {calm} to {busy} ms, so games and calls stutter.");
            } else if busy < 100 {
                text += " The ping stays low even while the line is busy, which is what games and calls need.";
            }
        }
        if self.up < 3e6 {
            text += " The slow upload can make you look blurry in video calls.";
        }
        (title, text)
    }
}

fn time(seconds: f64) -> String {
    let minutes = seconds / 60.0;
    let (value, unit) = match minutes {
        ..90.0 => (minutes, "minute"),
        ..2880.0 => (minutes / 60.0, "hour"),
        _ => (minutes / 1440.0, "day"),
    };
    crate::format::count(value.round().max(1.0) as u64, unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_does_not_count() {
        // Slow for two seconds, and then 1 MB in every tenth of a second.
        let marks: Vec<_> = (0..=70).map(|i| (i as f64 / 10.0, if i <= 20 { i * 1000 } else { 20_000 + (i - 20) * 1_000_000 })).collect();
        assert_eq!((rate(&marks, 2.0) / 1e6).round(), 80.0);
        assert!(rate(&marks, 0.0) < 60e6);
        assert_eq!(rate(&marks[..1], 0.0), 0.0, "nothing to go by yet");
    }

    #[test]
    fn a_verdict_says_what_the_figures_mean() {
        let fast = Speed { down: 320e6, up: 40e6, ping: Some(12), ping_down: Some(30), ping_up: Some(25), bytes: 0 };
        let (title, text) = fast.verdict();
        assert_eq!(title, "Fast internet");
        assert!(text.contains("about 42 minutes.") && text.contains("stays low"), "{text}");

        let shaky = Speed { down: 5e6, up: 1e6, ping_down: Some(90), ping_up: Some(400), ..fast };
        let (title, text) = shaky.verdict();
        assert_eq!(title, "Slow internet");
        assert!(text.contains("2 days") || text.contains("44 hours"), "{text}");
        assert!(text.contains("uploads, the ping rises from 12 to 400 ms") && text.contains("blurry"), "{text}");

        let silent = Speed { ping: None, ..shaky };
        assert!(!silent.verdict().1.contains("ping"), "nothing is said about what was not measured");
    }
}
