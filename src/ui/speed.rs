//! The internet speed test on the Network page. While it runs, the globe turns into a speed dial.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::chart::History;
use super::pictures::{self, Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, Meter, show_meters, widgets as w};
use crate::advisor::Page;
use crate::format;
use crate::speedtest::{Progress, Speed, Step, Trouble};

const SPEED_SYMBOL: &str = "\u{EC4A}";
/// The figures around the dial, in millions of bits per second.
const MARKS: [f64; 8] = [0.0, 5.0, 10.0, 50.0, 100.0, 250.0, 500.0, 1000.0];

pub struct SpeedPage {
    /// Set to true to stop the test that is running.
    stop: Option<Arc<AtomicBool>>,
    /// Goes up with every test, so late news from a stopped one is not mixed in.
    run: u32,
    step: Step,
    share: f32,
    values: [Option<f64>; 3],
    traces: [History; 3],
    result: Option<Speed>,
    /// Why the last test did not work.
    trouble: &'static str,
    /// The dial is there instead of the globe.
    pub is_open: bool,
    /// The result has been on the screen.
    seen: bool,
}

impl Default for SpeedPage {
    fn default() -> Self {
        Self {
            stop: None,
            run: 0,
            step: Step::Ping,
            share: 0.0,
            values: [None; 3],
            traces: [History::trace(50.0), History::trace(1e6), History::trace(1e6)],
            result: None,
            trouble: "",
            is_open: false,
            seen: false,
        }
    }
}

impl SpeedPage {
    fn is_running(&self) -> bool {
        self.stop.is_some()
    }

    fn hear(&mut self, news: Progress) {
        (self.step, self.share) = (news.step, news.share);
        let i = news.step as usize;
        self.values[i] = news.value.or(self.values[i]);
        if news.share < 1.0 {
            self.traces[i].add(news.value);
        }
    }

    /// Back to the globe, once the result has been seen.
    pub fn put_away(&mut self) {
        if self.seen && !self.is_running() {
            self.is_open = false;
        }
    }

    /// Bits per second for the dial.
    fn now(&self) -> f64 {
        match (&self.result, self.step) {
            (Some(result), _) => result.down,
            (None, Step::Ping) => 0.0,
            (None, step) => self.values[step as usize].unwrap_or_default(),
        }
    }
}

/// Where a speed is on the dial, from 0 to 1. The marks are evenly spaced, although the figures are not.
fn on_dial(bits_per_second: f64) -> f32 {
    let mbps = bits_per_second / 1e6;
    let last = MARKS.len() - 1;
    let i = MARKS.iter().rposition(|m| *m <= mbps).unwrap_or(0);
    if i == last {
        return 1.0;
    }
    let part = (mbps - MARKS[i]) / (MARKS[i + 1] - MARKS[i]);
    ((i as f64 + part.max(0.0)) / last as f64) as f32
}

impl App {
    fn test_speed(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        let speed = &mut self.network.speed;
        *speed = SpeedPage { stop: Some(stop.clone()), run: speed.run + 1, is_open: true, ..Default::default() };
        let (run, measure) = (speed.run, self.pc.speed.clone());
        let (finish, ctx) = (std::sync::Mutex::new(self.finish.clone()), self.ctx.clone());
        let work = move || {
            measure(&stop, &|news| {
                if let Ok(finish) = finish.lock() {
                    let _ = finish.send(Box::new(move |app: &mut App| {
                        let speed = &mut app.network.speed;
                        if speed.run == run && speed.is_running() {
                            speed.hear(news);
                        }
                    }));
                }
                ctx.request_repaint();
            })
        };
        self.spawn(work, move |app, result| {
            let speed = &mut app.network.speed;
            if speed.run != run || !speed.is_running() {
                return;
            }
            speed.stop = None;
            match result {
                Ok(result) => {
                    speed.result = Some(result);
                    if app.page == Page::Network {
                        app.scene.cheer();
                    }
                }
                Err(why) => {
                    speed.is_open = false;
                    speed.trouble = match why {
                        Trouble::Stopped => "",
                        Trouble::NoAnswer => "The test didn't work, because Cloudflare's servers could not be reached. Something on this network may block them.",
                        Trouble::Refused => "Cloudflare's servers don't want another test right now. Try again in a few minutes.",
                    };
                }
            }
        });
    }

    fn stop_speed_test(&mut self) {
        let speed = &mut self.network.speed;
        if let Some(stop) = speed.stop.take() {
            stop.store(true, Relaxed);
        }
        speed.is_open = false;
    }

    /// The top of the page while the dial is there.
    pub(super) fn show_dial(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        let speed = &mut self.network.speed;
        speed.seen |= speed.result.is_some();
        let (title, lead) = match (&speed.result, speed.step) {
            (Some(result), _) => result.verdict(),
            (None, Step::Ping) => ("Testing your speed", "First, how quickly the internet answers.".into()),
            (None, Step::Down) => ("Testing your speed", "Downloading as fast as the line allows.".into()),
            (None, Step::Up) => ("Testing your speed", "Uploading as fast as the line allows.".into()),
        };
        let is_uploading = speed.is_running() && speed.step == Step::Up;
        let is_flowing = speed.is_running() && speed.step != Step::Ping;
        let (now, share) = (speed.now(), on_dial(speed.now()));
        let picture = Picture::new(Subject::Dial)
            .shares(share, if is_uploading { 1.0 } else { 0.0 })
            .parts([if is_flowing { 1.0 } else { 0.0 }])
            .busy(speed.is_running());
        let (center, room) = self.scene.show_stage(ui, &Stage { title, lead: &lead, news: "", picture, margin: 0.0 }, |_| None);

        let radius = pictures::dial(room);
        for (i, mark) in MARKS.iter().enumerate() {
            let along = i as f32 / (MARKS.len() - 1) as f32;
            let color = if share > 0.0 && share >= along { t.ink } else { t.muted };
            let text = w::one_line(ui, &format::number(*mark as u64), w::SMALL.sized(11.5), color, 60.0);
            let (sin, cos) = (PI * along).sin_cos();
            let at = center - vec2(cos * (radius + 7.0 + text.size().x / 2.0), sin * (radius + 12.0) + 8.0 * (1.0 - sin));
            w::put(ui, Align2::CENTER_CENTER, at, text);
        }

        let seconds = if self.animate { 0.25 } else { 0.0 };
        let ping = self.network.speed.values[Step::Ping as usize];
        let (figure, unit) = if is_flowing || self.network.speed.result.is_some() {
            let shown = ui.ctx().animate_value_with_time(ui.scope_id().with("speed"), (now / 1e6) as f32, seconds);
            let text = format::speed(shown as f64 * 1e6);
            let (figure, unit) = text.split_once(' ').unwrap_or((&text, ""));
            (figure.to_owned(), format!("{unit} {}", if is_uploading { "up" } else { "down" }))
        } else {
            (ping.map_or("–".into(), |ms| format!("{ms:.0}")), "ms ping".into())
        };
        let unit = w::one_line(ui, &unit, w::SMALL, t.muted, radius);
        let unit = w::put(ui, Align2::CENTER_BOTTOM, center - vec2(0.0, radius * 0.08), unit);
        let figure = w::one_line(ui, &figure, w::BIG_FIGURE.sized((radius * 0.25).clamp(24.0, 38.0)), t.ink, radius * 1.1);
        w::put(ui, Align2::CENTER_BOTTOM, unit.rect.center_top(), figure);
    }

    /// Starts and stops the test, and says how far it is.
    pub(super) fn show_speed_row(&mut self, ui: &mut Ui) {
        const BAR: f32 = 160.0;
        let is_online = self.network.is_online();
        let has_proxy = self.network.uses_proxy();
        let speed = &self.network.speed;
        let step = speed.step as usize;
        let (name, detail) = match (&speed.result, speed.is_running()) {
            (_, true) => (["Checking the ping", "Downloading", "Uploading"][step], format!("Step {} of 3", step + 1)),
            (Some(result), _) if speed.is_open => ("Internet speed", format!("The test used {} of data.{}", format::size(result.bytes), if has_proxy { " It went through your proxy." } else { "" })),
            (Some(result), _) => {
                let ping = result.ping.map_or(String::new(), |ms| format!(" Ping {ms} ms."));
                ("Internet speed", format!("Last time: {} down, {} up.{ping}", format::speed(result.down), format::speed(result.up)))
            }
            _ if !speed.trouble.is_empty() => ("Internet speed", speed.trouble.into()),
            _ => ("Internet speed", "Measures with Cloudflare's public servers, in about 16 seconds. Uses a few MB of data on a slow line, and up to 2 GB on a very fast one.".into()),
        };
        let (mut start, mut stop, mut close) = (false, false, false);
        w::list(ui, |ui| {
            let t = theme(ui);
            let button = match (speed.is_running(), speed.is_open) {
                (true, _) => w::Button::new("Stop").tall(),
                (_, true) => w::Button::primary("Test again"),
                _ => w::Button::primary("Test my speed"),
            }.enabled(is_online || speed.is_running());
            let done = w::Button::new("Done").tall();
            let mut aside = button.size(ui).x + 24.0;
            if speed.is_running() {
                aside += BAR + 24.0;
            } else if speed.is_open {
                aside += done.size(ui).x + 10.0;
            }
            let stack = w::Stack::new(ui, name, &detail, ui.available_width() - 42.0 - aside);
            let area = w::row(ui, true, 14.0, stack.height().max(38.0));
            let middle = area.center().y;
            w::sign(ui, area.left(), middle, SPEED_SYMBOL);
            stack.show(ui, area.left() + 42.0, middle);
            let button = button.show(ui, Align2::RIGHT_CENTER, area.right_center());
            if button.clicked() {
                if speed.is_running() { stop = true } else { start = true }
            }
            if speed.is_running() {
                let bar = Rect::from_min_size(pos2(button.rect.left() - 24.0 - BAR, middle - 5.0), vec2(BAR, 10.0));
                w::dots(ui, bar, &[(0.0, (step as f32 + speed.share) / 3.0, t.accent)]);
            } else if speed.is_open {
                close = done.show(ui, Align2::RIGHT_CENTER, pos2(button.rect.left() - 10.0, middle)).clicked();
            }
        });
        if start {
            self.test_speed();
        } else if stop {
            self.stop_speed_test();
        } else if close {
            self.network.speed.is_open = false;
        }
    }

    /// What was measured, one step after the other.
    pub(super) fn show_speeds(&self, ui: &mut Ui) {
        let speed = &self.network.speed;
        let active = |step: Step| speed.is_running() && speed.step == step;
        let value = |step: Step, text: fn(f64) -> String| match speed.values[step as usize] {
            Some(value) => text(value),
            None if active(step) || speed.is_running() || speed.result.is_none() => "–".into(),
            None => "No answer".into(),
        };
        let ms = |ms: f64| format!("{ms:.0} ms");
        // Stores and browsers count in bytes.
        let bytes = |step: Step| speed.values[step as usize].filter(|v| *v > 0.0).map_or(" ".into(), |v| format!("{} per second", format::size((v / 8.0) as u64)));
        let busy = speed.result.as_ref().and_then(|r| r.ping_down.max(r.ping_up)).map_or(" ".into(), |ms| format!("{ms} ms while the line is busy"));
        let [ping, down, up] = &speed.traces;
        show_meters(ui, &[
            Meter { name: "Ping", value: &value(Step::Ping, ms), history: ping, format: ms, detail: &busy, is_active: active(Step::Ping) },
            Meter { name: "Download", value: &value(Step::Down, format::speed), history: down, format: format::speed, detail: &bytes(Step::Down), is_active: active(Step::Down) },
            Meter { name: "Upload", value: &value(Step::Up, format::speed), history: up, format: format::speed, detail: &bytes(Step::Up), is_active: active(Step::Up) },
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_is_between_its_marks() {
        let marks = MARKS.map(|m| on_dial(m * 1e6));
        assert!(marks.is_sorted() && marks[0] == 0.0 && marks[7] == 1.0);
        assert_eq!(marks[3], 3.0 / 7.0);
        assert!((on_dial(75e6) - 3.5 / 7.0).abs() < 1e-6);
        assert_eq!(on_dial(9e9), 1.0, "faster than the dial");
    }
}
