//! The part of the Gaming page that finds out what is wrong, and puts it right.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use egui::{Align2, Rect, Ui, pos2, vec2};
use windows::Win32::Foundation::SYSTEMTIME;

use super::gaming::Wish;
use super::settings::show_hardware_rows;
use super::theme::theme;
use super::{App, widgets as w};
use crate::care::Job;
use crate::format;
use crate::graphics::Card;
use crate::mouse::{self, Trouble};
use crate::regions::{self, Distance};
use crate::win;

/// In months. By then, a driver has usually missed a few that were made for new games.
const OLD_DRIVER: u32 = 6;
/// How many places to show before the user asks for all.
const FEW_PLACES: usize = 5;

#[derive(Default)]
enum Lag {
    #[default]
    Unknown,
    Checking,
    Known(&'static str, String),
}

#[derive(Default)]
enum Regions {
    #[default]
    Unknown,
    Checking,
    Known(Vec<Distance>),
}

#[derive(Default)]
enum Mouse {
    #[default]
    Unknown,
    /// Something to stop it with, the reports per second right now, and how far it is.
    Checking(Arc<AtomicBool>, u32, f32),
    Known(Result<u32, Trouble>),
}

/// What can be put right with one click.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fix {
    Sound,
    Bluetooth,
    Addresses,
}

impl Fix {
    const ALL: [Self; 3] = [Self::Sound, Self::Bluetooth, Self::Addresses];

    /// Its symbol, the problem, what helps against it, and the button.
    fn about(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Sound => ("\u{E767}", "No sound, or it crackles", "Restarting the sound service often helps. Everything is silent for a moment.", "Restart sound"),
            Self::Bluetooth => (
                "\u{E702}", "A Bluetooth controller or headset won't connect",
                "Restarting Bluetooth often helps. Everything that uses it is cut off for a few seconds, also a mouse or keyboard.", "Restart Bluetooth",
            ),
            Self::Addresses => (
                "\u{E774}", "A game can't reach its servers",
                "Windows remembers addresses, and some of them may be old. This makes it look them up again.", "Forget old addresses",
            ),
        }
    }

    fn job(self) -> Option<Job> {
        match self {
            Self::Sound => Some(Job::RestartSound),
            Self::Bluetooth => Some(Job::RestartBluetooth),
            Self::Addresses => None,
        }
    }

    fn done(self) -> &'static str {
        match self {
            Self::Sound => "The sound service was restarted. A game that is open may need a restart too.",
            Self::Bluetooth => "Bluetooth was restarted. Give your devices a few seconds to come back.",
            Self::Addresses => "Done. Try to connect again.",
        }
    }
}

#[derive(Default)]
pub(super) struct Checks {
    lag: Lag,
    regions: Regions,
    all_places: bool,
    mouse: Mouse,
    fixing: Option<Fix>,
    /// The last thing that was put right, and how that went.
    fixed: Option<(Fix, String)>,
}

impl Checks {
    pub fn show_all_places(&mut self) {
        self.all_places = true;
    }

    pub fn stop(&self) {
        if let Mouse::Checking(stop, ..) = &self.mouse {
            stop.store(true, Relaxed);
        }
    }
}

impl App {
    pub(super) fn check_lag(&mut self) {
        self.gaming.checks.lag = Lag::Checking;
        let measure = self.pc.lag;
        self.spawn(move || measure().map(|lag| lag.verdict()), |app, verdict| {
            let (title, detail) = verdict.unwrap_or(("Offline", "This PC is not connected to a network.".into()));
            app.gaming.checks.lag = Lag::Known(title, detail);
        });
    }

    pub(super) fn find_regions(&mut self) {
        self.gaming.checks.regions = Regions::Checking;
        let measure = self.pc.regions;
        self.spawn(measure, |app, found| app.gaming.checks.regions = Regions::Known(found));
    }

    /// Starts the check, or stops the one that runs.
    pub(super) fn check_mouse(&mut self) {
        if matches!(self.gaming.checks.mouse, Mouse::Checking(..)) {
            return self.gaming.checks.stop();
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.gaming.checks.mouse = Mouse::Checking(stop.clone(), 0, 0.0);
        let (measure, finish, ctx) = (self.pc.mouse, self.finish.clone(), self.ctx.clone());
        self.spawn(move || {
            measure(&stop, &|(rate, share)| {
                let _ = finish.send(Box::new(move |app: &mut App| {
                    if let Mouse::Checking(_, now, far) = &mut app.gaming.checks.mouse {
                        (*now, *far) = (rate, share);
                    }
                }));
                ctx.request_repaint();
            })
        }, |app, result| app.gaming.checks.mouse = if result == Err(Trouble::Stopped) { Mouse::Unknown } else { Mouse::Known(result) });
    }

    pub(super) fn fix(&mut self, fix: Fix) {
        if self.gaming.checks.fixing.is_some() {
            return;
        }
        self.gaming.checks.fixing = Some(fix);
        self.gaming.checks.fixed = None;
        let (care, flush) = (self.pc.care, self.pc.flush_dns);
        self.spawn(move || match fix.job() {
            Some(job) => care(job),
            None if flush() => Ok(true),
            None => Err("Windows would not do it.".into()),
        }, move |app, done| {
            app.gaming.checks.fixing = None;
            app.gaming.checks.fixed = Some((fix, match done {
                Ok(true) => fix.done().into(),
                Ok(false) => "Nothing was changed, because Windows did not get permission.".into(),
                Err(why) => format!("That did not work. {why}"),
            }));
        });
    }

    pub(super) fn show_checks(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        w::section(ui, "Connection", 24.0, 12.0);
        w::list(ui, |ui| {
            let (name, detail, action, enabled) = match &self.gaming.checks.lag {
                Lag::Unknown => ("Lag", "Asks your router and the internet 30 times each, and tells you where lag comes from. Takes a few seconds.", "Check for lag", true),
                Lag::Checking => ("Lag", "Checking. Pause downloads for a fair result...", "Checking...", false),
                Lag::Known(title, detail) => (*title, detail.as_str(), "Check again", true),
            };
            if w::action_row(ui, true, "\u{E704}", name, detail, w::Button::new(action).enabled(enabled)) {
                *wish = Some(Wish::Lag);
            }
            self.show_regions(ui, wish);
        });

        w::section(ui, "Mouse", 32.0, 12.0);
        w::list(ui, |ui| self.show_mouse(ui, wish));

        self.show_hardware_checks(ui, wish);

        w::section(ui, "Quick fixes", 32.0, 12.0);
        w::list(ui, |ui| {
            let detail = "Restarting the graphics driver often helps, without restarting the PC.";
            if w::action_row(ui, true, "\u{E7F4}", "Frozen or flickering picture", detail, w::Button::new("Restart driver")) {
                *wish = Some(Wish::RestartDriver);
            }
            let checks = &self.gaming.checks;
            for fix in Fix::ALL {
                let (symbol, problem, help, action) = fix.about();
                let permission = if self.elevated || fix.job().is_none() { "" } else { " Windows asks for permission first." };
                let detail = match &checks.fixed {
                    _ if checks.fixing == Some(fix) => "One moment...".into(),
                    Some((fixed, how)) if *fixed == fix => how.clone(),
                    _ => format!("{help}{permission}"),
                };
                if w::action_row(ui, false, symbol, problem, &detail, w::Button::new(action).enabled(checks.fixing.is_none())) {
                    *wish = Some(Wish::Fix(fix));
                }
            }
        });
    }

    /// Where games keep their servers, as bars that are as long as the way there.
    fn show_regions(&self, ui: &mut Ui, wish: &mut Option<Wish>) {
        const NAMES: f32 = 230.0;
        const FIGURE: f32 = 70.0;
        const LONGEST: u32 = 300;
        let checks = &self.gaming.checks;
        let mut found: &[Distance] = &[];
        let (name, detail, action, enabled) = match &checks.regions {
            Regions::Unknown => (
                "Best server region".into(),
                format!("Finds out which of {} big server cities is nearest to you. Only opens and closes a connection to Amazon's computers there.", regions::PLACES.len()),
                "Find it", true,
            ),
            Regions::Checking => ("Best server region".into(), "Asking around the world...".into(), "Checking...", false),
            Regions::Known(all) => {
                found = all;
                let (title, detail) = regions::verdict(all);
                (title, detail, "Look again", true)
            }
        };
        if w::action_row(ui, false, "\u{E909}", &name, &detail, w::Button::new(action).enabled(enabled)) {
            *wish = Some(Wish::Regions);
        }
        let t = theme(ui);
        let shown = if checks.all_places || found.len() <= FEW_PLACES + 1 { found.len() } else { FEW_PLACES };
        for (i, (place, ms)) in found.iter().take(shown).enumerate() {
            let area = w::row(ui, false, 5.0, 24.0);
            let middle = area.center().y;
            let left = area.left() + 46.0;
            let city = w::one_line(ui, place.name, w::STRONG, t.ink, NAMES);
            let city = w::put(ui, Align2::LEFT_CENTER, pos2(left, middle), city);
            let region = w::one_line(ui, place.region, w::SMALL, t.muted, NAMES - city.rect.width() - 10.0);
            w::put(ui, Align2::LEFT_CENTER, pos2(city.rect.right() + 10.0, middle + 0.5), region);
            let figure = w::one_line(ui, &format!("{ms} ms"), w::FIGURE, t.ink, FIGURE);
            w::put(ui, Align2::RIGHT_CENTER, pos2(area.right(), middle), figure);
            let bar = Rect::from_min_max(pos2(left + NAMES, middle - 5.0), pos2(area.right() - FIGURE, middle + 5.0));
            let share = (*ms as f32 / LONGEST as f32).min(1.0);
            w::dots(ui, bar, &[(0.0, share, if i == 0 { t.accent } else { t.data })]);
        }
        if shown < found.len() {
            let area = w::row(ui, false, 9.0, 30.0);
            let text = format!("Show all {} places", found.len());
            if w::Button::new(&text).show(ui, Align2::LEFT_CENTER, area.left_center() + vec2(46.0, 0.0)).clicked() {
                *wish = Some(Wish::AllPlaces);
            }
        }
    }

    fn show_mouse(&self, ui: &mut Ui, wish: &mut Option<Wish>) {
        const SYMBOL: &str = "\u{E962}";
        let clicked = match &self.gaming.checks.mouse {
            Mouse::Checking(_, rate, share) => {
                let detail = if *rate == 0 { "Waiting for it to move...".into() } else { format!("{} reports per second", format::number(*rate as u64)) };
                w::progress_row(ui, true, SYMBOL, "Move the mouse in quick circles", &detail, *share, w::Button::new("Stop"))
            }
            Mouse::Known(Ok(rate)) => {
                let (title, detail) = mouse::verdict(*rate);
                let detail = format!("{title}. {detail}");
                w::action_row(ui, true, SYMBOL, &format!("{} reports per second", format::number(*rate as u64)), &detail, w::Button::new("Check again").name("Check the mouse again".into()))
            }
            other => {
                let detail = match other {
                    Mouse::Known(Err(Trouble::NotMoved)) => "The mouse did not move, so there was nothing to count.",
                    Mouse::Known(Err(_)) => "Windows would not say what the mouse does.",
                    _ => "Counts how often it tells the PC where it is. More often means that your aim follows your hand sooner.",
                };
                w::action_row(ui, true, SYMBOL, "Mouse speed", detail, w::Button::new("Check my mouse"))
            }
        };
        if clicked {
            *wish = Some(Wish::Mouse);
        }
    }

    fn show_hardware_checks(&self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let hardware = self.checkup.as_ref().map(|c| &c.hardware);
        let Some(graphics) = &self.gaming.graphics else { return };
        let is_slow = hardware.is_some_and(|h| h.screens.iter().any(|s| s.is_held_back()) || h.memory.is_some_and(|m| m.is_held_back()));
        if graphics.cards.is_empty() && !graphics.on_battery && !graphics.memory_integrity && !is_slow {
            return;
        }
        w::section(ui, "Hardware and drivers", 32.0, 12.0);
        w::list(ui, |ui| {
            let mut first = true;
            let mut is_first = || std::mem::take(&mut first);
            for (i, card) in graphics.cards.iter().enumerate() {
                let (detail, is_old) = driver_text(card, win::date_number(win::now()).unwrap_or(0));
                match card.maker.page().filter(|_| is_old) {
                    Some(page) => {
                        let button = w::Button::new("Get a newer one").name(format!("Get a newer driver for {}", card.name));
                        if ui.push_id(("card", i), |ui| w::action_row(ui, is_first(), "\u{E950}", &card.name, &detail, button)).inner {
                            *wish = Some(Wish::Open(page));
                        }
                    }
                    None => w::text_row(ui, is_first(), "\u{E950}", &card.name, &detail),
                }
            }
            if graphics.cards.len() > 1 {
                let detail = "Windows picks one for each game. If a game is slow, choose High performance for it in the graphics settings.";
                if w::action_row(ui, is_first(), "\u{E9E9}", "This PC has more than one graphics card", detail, w::Button::new("Open graphics settings")) {
                    *wish = Some(Wish::Open("ms-settings:display-advancedgraphics"));
                }
            }
            if graphics.on_battery {
                let detail = "Games run much slower then. Plug in the charger, and the boost can speed up the processor too.";
                w::text_row(ui, is_first(), "\u{E83F}", "This PC runs on its battery", detail);
            }
            if graphics.memory_integrity {
                let detail = "It protects Windows from harmful drivers, and can cost some speed in games. Best left on: some anti-cheat programs ask for it.";
                if w::action_row(ui, is_first(), "\u{EA18}", "Memory integrity is on", detail, w::Button::new("Open Windows Security")) {
                    *wish = Some(Wish::Open("windowsdefender://coreisolation"));
                }
            }
            if let Some(hardware) = hardware
                && show_hardware_rows(ui, hardware, is_first(), true)
            {
                *wish = Some(Wish::Open("ms-settings:display-advanced"));
            }
        });
    }
}

/// What to say about a driver, and whether there is probably a newer one.
fn driver_text(card: &Card, today: u32) -> (String, bool) {
    let Some(date) = card.date else { return (format!("Driver {}.", card.driver), false) };
    let parts = SYSTEMTIME { wYear: (date / 10_000) as u16, wMonth: (date / 100 % 100) as u16, wDay: (date % 100) as u16, ..Default::default() };
    let from = format!("Driver {} from {}.", card.driver, win::date_text(&parts));
    match card.driver_age(today) {
        Some(months) if months >= OLD_DRIVER => (format!("{from} That is {months} months old, and newer ones often make new games run better."), true),
        Some(_) => (format!("{from} That is recent enough."), false),
        None => (from, false),
    }
}
