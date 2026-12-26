//! Decides what is worth telling the user. Pure logic, so it can be tested without a real PC state.

use crate::format;
use crate::services::Checkup;
use crate::system::{RunningApp, Vitals};

const GB: u64 = 1 << 30;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Warn,
    Bad,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Overview,
    Cleanup,
    Large,
    Care,
    Uninstall,
    Startup,
    Running,
    Gaming,
    Network,
    Settings,
    Themes,
}

/// One line under "Also worth a look".
#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    /// The number that makes the point, shown large.
    pub figure: String,
    pub title: String,
    pub detail: String,
    pub action: Option<(&'static str, Page)>,
}

/// The first thing the user reads.
#[derive(Clone, Default, Debug)]
pub struct Headline {
    pub title: String,
    pub detail: String,
    pub offers_cleanup: bool,
}

pub fn summarize(findings: usize, junk: u64, shaders: u64) -> Headline {
    if junk + shaders >= GB {
        let whole = |bytes| format::size(bytes).replace(' ', "\u{a0}"); // never "96.6" on one line and "GB" on the next
        let mut parts = Vec::new();
        if shaders >= GB / 10 {
            parts.push(format!("{} is graphics shader cache, which games rebuild.", whole(shaders)));
        }
        if junk >= GB / 10 {
            parts.push(format!("{} is temporary files and caches.", whole(junk)));
        }
        return Headline { title: format!("You can free up {}", whole(junk + shaders)), detail: parts.join(" "), offers_cleanup: true };
    }
    let (title, detail) = match findings {
        0 => ("This PC is in good shape".into(), "There is enough free memory and disk space, and few apps start with Windows."),
        1 => ("One thing is worth a look".into(), "There is little to clean up right now."),
        n => (format!("{n} things are worth a look"), "There is little to clean up right now."),
    };
    Headline { title, detail: detail.into(), offers_cleanup: false }
}

pub fn review(v: &Vitals, apps: &[RunningApp], startup_on: usize, checkup: &Checkup) -> Vec<Finding> {
    let mut list = Vec::new();

    let free = if v.memory_total == 0 { 1.0 } else { v.memory_free as f64 / v.memory_total as f64 };
    if free < 0.15 {
        let top: Vec<String> = apps.iter().filter(|a| a.can_close).take(3).map(|a| format!("{} ({})", a.name, format::size(a.memory))).collect();
        let used = v.memory_total - v.memory_free;
        let visible: u64 = apps.iter().map(|a| a.memory).sum();
        // Drivers, virtual machines and leaks do not show up under any app. Don't blame the wrong thing.
        let hidden = !apps.is_empty() && used.saturating_sub(visible) as f64 > v.memory_total as f64 * 0.4;
        let why = if hidden {
            format!(
                " Running apps explain just {} of the {} in use. Windows, drivers or a virtual machine hold the rest, and a restart usually frees it.",
                format::size(visible), format::size(used)
            )
        } else if top.is_empty() {
            String::new()
        } else {
            format!(" Biggest apps: {}.", top.join(", "))
        };
        list.push(Finding {
            level: if free < 0.08 { Level::Bad } else { Level::Warn },
            figure: format::percent(v.memory_used_share()),
            title: "Memory is almost full".into(),
            detail: format!("Only {} is free.{why}", format::size(v.memory_free)),
            action: Some(("See running apps", Page::Running)),
        });
    }

    let disk_free = if v.disk_total == 0 { 1.0 } else { v.disk_free as f64 / v.disk_total as f64 };
    if disk_free < 0.15 {
        list.push(Finding {
            level: if disk_free < 0.07 { Level::Bad } else { Level::Warn },
            figure: format::percent(v.disk_used_share()),
            title: format!("Drive {} is filling up", v.disk_name),
            detail: "Windows slows down on a nearly full drive. A few large files usually make the difference.".into(),
            action: Some(("Find large files", Page::Large)),
        });
        if checkup.drive.hibernation >= 2 * GB {
            list.push(Finding {
                level: Level::Warn,
                figure: format::size(checkup.drive.hibernation),
                title: format!("Hibernation takes space on {}", v.disk_name),
                detail: "You can turn it off to get that space back. Windows then starts a little slower after Shut down.".into(),
                action: Some(("See drive care", Page::Care)),
            });
        }
    }

    if checkup.saving_power {
        list.push(Finding {
            level: Level::Warn,
            figure: "Slow".into(),
            title: "The power saver plan is on".into(),
            detail: "It holds the processor back all the time. Balanced is faster, and still saves power when the PC has little to do.".into(),
            action: Some(("Change power plan", Page::Settings)),
        });
    }

    if let Some(screen) = checkup.hardware.screens.iter().find(|s| s.is_held_back()) {
        list.push(Finding {
            level: Level::Warn,
            figure: format!("{} Hz", screen.now),
            title: "Your screen can run faster".into(),
            detail: format!("It can show {} pictures per second, so games and scrolling would look smoother.", screen.best),
            action: Some(("See speed settings", Page::Settings)),
        });
    }

    if startup_on > 8 {
        list.push(Finding {
            level: Level::Warn,
            figure: format!("{startup_on} apps"),
            title: "Many apps start with Windows".into(),
            detail: "Each one slows sign-in, and most keep using memory afterwards.".into(),
            action: Some(("Review startup apps", Page::Startup)),
        });
    }

    let days = v.uptime.as_secs() / 86_400;
    if days >= 7 {
        list.push(Finding {
            level: Level::Warn,
            figure: format::count(days, "day"),
            title: "Restart this PC when it suits you".into(),
            detail: "That clears memory apps failed to give back and finishes pending updates. Choose Restart, not Shut down.".into(),
            action: None,
        });
    }

    list.sort_by_key(|f| std::cmp::Reverse(f.level));
    list
}
