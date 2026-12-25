//! The first page: what can be freed, how full the drive is, and what else deserves attention.

use egui::{Align2, CornerRadius, Margin, Rect, Stroke, StrokeKind, Ui, pos2, vec2};

use super::theme::theme;
use super::{App, Meter, show_meters, widgets as w};
use crate::advisor::{self, Finding, Headline, Level, Page};
use crate::format;

impl App {
    pub(super) fn show_overview(&mut self, ui: &mut Ui) {
        let findings = match (&self.vitals, &self.checkup) {
            (Some(v), Some(checkup)) => advisor::review(v, &self.apps, self.startup.count_on(), checkup),
            _ => Vec::new(),
        };
        let headline = match self.cleanup.found() {
            Some((junk, shaders)) if self.vitals.is_some() && self.checkup.is_some() => advisor::summarize(findings.len(), junk, shaders),
            _ => Headline { title: "Checking this PC".into(), detail: "Looking for files that can go...".into(), offers_cleanup: false },
        };
        let mut go = None;
        w::scroll(ui, "overview", |ui| {
            w::panel(ui, Margin { left: 28, top: 24, right: 28, bottom: 26 }, |ui| {
                if show_headline(ui, &headline) {
                    go = Some(Page::Cleanup);
                }
                self.show_drive(ui, headline.offers_cleanup);
            });
            ui.add_space(14.0);
            self.show_load(ui);
            if !findings.is_empty() {
                w::section(ui, "Also worth a look", 26.0, 12.0);
                w::list(ui, |ui| {
                    for (i, finding) in findings.iter().enumerate() {
                        if show_finding(ui, i == 0, finding) {
                            go = finding.action.map(|a| a.1);
                        }
                    }
                });
            }
            ui.add_space(24.0);
        });
        if let Some(page) = go {
            self.go(page);
        }
    }

    /// The drive as one bar: what is used, what can be cleared, and what is free, in proportion.
    fn show_drive(&self, ui: &mut Ui, offers_cleanup: bool) {
        let t = theme(ui);
        ui.add_space(24.0);
        let map = w::block(ui, 30.0);
        ui.add_space(14.0);
        let Some(v) = &self.vitals else {
            ui.painter().rect_filled(map, 5.0, t.raised);
            w::block(ui, 18.0);
            return;
        };
        let clearable = self.cleanup.found().filter(|_| offers_cleanup).map_or(0, |(junk, shaders)| junk + shaders);
        let used = v.disk_total.saturating_sub(v.disk_free).saturating_sub(clearable);
        let parts = [
            (used, t.data, format!("{} in use on {}", format::size(used), v.disk_name)),
            (clearable, t.accent, format!("{} you can clear", format::size(clearable))),
            (v.disk_free, t.raised, format!("{} free", format::size(v.disk_free))),
        ];

        let least = if clearable > 0 { 9.0 } else { 0.0 }; // stays visible on a very large drive
        let scale = |bytes: u64| map.width() * (bytes as f64 / v.disk_total.max(1) as f64) as f32;
        let yellow = scale(clearable).max(least);
        let rest = (map.width() - yellow) / (map.width() - scale(clearable)).max(1.0);
        let widths = [scale(used) * rest, yellow, scale(v.disk_free) * rest];
        let mut left = map.left();
        for (i, (bytes, color, name)) in parts.iter().enumerate() {
            let gap = if i < 2 { 3.0 } else { 0.0 };
            let part = Rect::from_min_size(pos2(left, map.top()), vec2((widths[i] - gap).max(0.0), map.height()));
            left += widths[i];
            if *bytes == 0 || part.width() <= 0.0 {
                continue;
            }
            let round = |on| if on { 5 } else { 0 };
            let corners = CornerRadius { nw: round(i == 0), sw: round(i == 0), ne: round(i == 2), se: round(i == 2) };
            ui.painter().rect_filled(part, corners, *color);
            ui.interact(part, ui.scope_id().with(("drive", i)), egui::Sense::hover()).on_hover_text(name);
        }

        let key = w::block(ui, 18.0);
        let mut left = key.left();
        for (i, (bytes, color, name)) in parts.iter().enumerate() {
            if *bytes == 0 && i == 1 {
                continue;
            }
            let square = Rect::from_center_size(pos2(left + 6.0, key.center().y + 0.5), vec2(12.0, 12.0));
            ui.painter().rect_filled(square, 3.0, *color);
            if i == 2 {
                ui.painter().rect_stroke(square, 3.0, Stroke::new(1.0, t.edge), StrokeKind::Inside);
            }
            let text = w::one_line(ui, name, w::BODY, t.ink, key.right() - left - 20.0);
            left = w::put(ui, Align2::LEFT_CENTER, pos2(left + 20.0, key.center().y), text).rect.right() + 32.0;
        }
    }

    fn show_load(&self, ui: &mut Ui) {
        let (mut memory, mut free, mut processor, mut busiest) = ("–".into(), String::new(), "–".into(), String::new());
        if let Some(v) = &self.vitals {
            memory = format::percent(v.memory_used_share());
            free = format!("{} free of {}", format::size(v.memory_free), format::size(v.memory_total));
            processor = format::percent(self.cpu);
            busiest = match self.apps.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)) {
                Some(app) if app.cpu >= 0.03 => format!("Busiest: {}, {}", app.name, format::percent(app.cpu)),
                _ => "Nothing is working it hard".into(),
            };
        }
        show_meters(ui, &[
            Meter { name: "Memory in use", value: &memory, size: 34.0, history: &self.memory, format: format::percent, detail: &free },
            Meter { name: "Processor in use", value: &processor, size: 34.0, history: &self.processor, format: format::percent, detail: &busiest },
        ]);
    }
}

fn show_headline(ui: &mut Ui, headline: &Headline) -> bool {
    let t = theme(ui);
    let button = headline.offers_cleanup.then(|| w::Button::primary("Choose what to clear"));
    let aside = button.as_ref().map_or(0.0, |b| b.size(ui).x);
    let width = ui.available_width() - aside - 24.0;
    let title = w::wrapped(ui, &headline.title, w::VERDICT, t.ink, width);
    let detail = w::wrapped(ui, &headline.detail, w::LEAD_LARGE, t.muted, width.min(w::READING_WIDTH));
    let area = w::block(ui, title.size().y + 4.0 + detail.size().y);
    w::announce(&w::put(ui, Align2::LEFT_TOP, area.min, title));
    w::put(ui, Align2::LEFT_BOTTOM, area.left_bottom(), detail);
    button.is_some_and(|b| b.show(ui, Align2::RIGHT_TOP, pos2(area.right(), area.top() + 12.0)).clicked())
}

fn show_finding(ui: &mut Ui, first: bool, finding: &Finding) -> bool {
    const FIGURE_WIDTH: f32 = 118.0;
    let t = theme(ui);
    let button = finding.action.map(|(text, _)| w::Button::new(text));
    let aside = button.as_ref().map_or(0.0, |b| b.size(ui).x);
    let stack = w::Stack::new(ui, &finding.title, &finding.detail, ui.available_width() - FIGURE_WIDTH - 24.0 - aside);
    let area = w::row(ui, first, 16.0, stack.height());
    let color = if finding.level == Level::Bad { t.bad } else { t.ink };
    let figure = w::one_line(ui, &finding.figure, w::FIGURE.sized(26.0), color, FIGURE_WIDTH);
    w::put(ui, Align2::LEFT_CENTER, area.left_center(), figure);
    stack.show(ui, area.left() + FIGURE_WIDTH, area.center().y);
    button.is_some_and(|b| b.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked())
}
