//! How the last game went, and what held it back.

use egui::Ui;

use super::chart::History;
use super::{Meter, show_meters, widgets as w};
use crate::monitor::{Diary, Report};
use crate::{format, win};

const REPORT_SYMBOL: &str = "\u{E9D9}";

/// Without a game so far, says where the report will come from.
pub(super) fn show_report(ui: &mut Ui, diary: &Diary, is_watching: bool) {
    let title = if diary.is_playing() { "This game so far" } else { "Your last game" };
    w::section(ui, title, 32.0, 12.0);
    let Some(report) = &diary.last else {
        let detail = if is_watching {
            "Play something. Afterwards, this shows how hard the PC worked, and what held the game back."
        } else {
            "Turn on the game boost and play something. Afterwards, this shows how hard the PC worked, and what held the game back."
        };
        w::list(ui, |ui| w::text_row(ui, true, REPORT_SYMBOL, "No game yet", detail));
        return;
    };
    let (verdict, detail) = report.verdict();
    w::list(ui, |ui| w::text_row(ui, true, REPORT_SYMBOL, verdict, &format!("{}. {detail}", headline(report, diary.is_playing()))));
    ui.add_space(8.0);

    let average = |parts: &[f32], average: f32| if parts.is_empty() { "–".into() } else { format::percent(average as f64) };
    let (used, total) = report.video;
    let mut card = Vec::new();
    if report.heat > 0.0 {
        card.push(format!("{:.0} °C at most", report.heat));
    }
    if total > 0 {
        card.push(format!("{} used", format::size(used)));
    }
    let card = if card.is_empty() { "On average".into() } else { card.join(", ") };
    show_meters(ui, &[
        Meter {
            name: "Graphics card", value: &average(report.card.parts(), report.card.average()), history: &History::whole(report.card.parts()),
            format: format::percent, detail: &card, is_active: diary.is_playing(),
        },
        Meter {
            name: "Processor", value: &average(report.processor.parts(), report.processor.average()), history: &History::whole(report.processor.parts()),
            format: format::percent, detail: "On average", is_active: false,
        },
        Meter {
            name: "Memory in use", value: &average(report.memory.parts(), report.memory.average()), history: &History::whole(report.memory.parts()),
            format: format::percent, detail: "On average", is_active: false,
        },
    ]);
}

fn headline(report: &Report, is_playing: bool) -> String {
    let time = format::time(report.seconds);
    if is_playing { format!("{}, {time}", report.game) } else { format!("{}, {time} on {}", report.game, win::short_date(win::from_unix(report.started))) }
}
