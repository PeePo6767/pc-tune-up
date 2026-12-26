//! The first page: what can be freed, how full the drive is, and what else deserves attention.

use egui::{Align2, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::chart::History;
use super::pictures::{Picture, Subject};
use super::scene;
use super::theme::theme;
use super::{App, widgets as w};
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
            // One column in the middle, however wide the window is.
            let width = (ui.available_width() * 0.84).clamp(620.0, 780.0).min(ui.available_width());
            let left = (ui.available_width() - width) / 2.0;
            let radius = (width * 0.25).clamp(150.0, 180.0).round();
            let sky = w::block(ui, radius + 78.0);
            self.show_drive(ui, pos2(sky.center().x, sky.bottom()), radius, headline.offers_cleanup);
            let column = Rect::from_min_size(pos2(sky.left() + left, ui.cursor().top()), vec2(width, f32::INFINITY));
            ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                if self.show_headline(ui, &headline) {
                    go = Some(Page::Cleanup);
                }
                ui.add_space(10.0);
                self.show_meters(ui);
                if !findings.is_empty() {
                    w::section(ui, "Also worth a look", 26.0, 10.0);
                    w::list(ui, |ui| {
                        for (i, finding) in findings.iter().enumerate() {
                            if show_finding(ui, i == 0, finding) {
                                go = finding.action.map(|a| a.1);
                            }
                        }
                    });
                }
            });
            ui.add_space(24.0);
        });
        if let Some(page) = go {
            self.go(page);
        }
    }

    /// Bytes that can be cleared, or 0 while that is not on offer.
    fn clearable(&self, offers_cleanup: bool) -> u64 {
        self.cleanup.found().filter(|_| offers_cleanup).map_or(0, |(junk, shaders)| junk + shaders)
    }

    /// The drive as half a ring, from empty at the left to full at the right. The stretch in the accent color can be cleared.
    fn show_drive(&mut self, ui: &mut Ui, center: Pos2, radius: f32, offers_cleanup: bool) {
        let t = theme(ui);
        let clearable = self.clearable(offers_cleanup);
        let Some(v) = self.vitals.as_ref().filter(|v| v.disk_total > 0) else {
            self.scene.show(ui, center, Vec2::splat(radius), &Picture::new(Subject::Ring).busy(true));
            return;
        };
        let used = v.disk_total.saturating_sub(v.disk_free);
        let share = |bytes: u64| (bytes as f64 / v.disk_total as f64) as f32;
        // On a very large drive, that stretch still has to be seen.
        let stretch = if clearable > 0 { share(clearable).max(0.015) } else { 0.0 };
        let used_share = share(used).max(stretch);
        let ready = self.cleanup.found().is_some();
        let picture = Picture::new(Subject::Ring).shares(used_share, stretch).busy(!ready);
        self.scene.show(ui, center, Vec2::splat(radius), &picture);

        let what = w::one_line(ui, &format!("free on {}", v.disk_name), w::SMALL, t.muted, radius);
        let what = w::put(ui, Align2::CENTER_BOTTOM, center - vec2(0.0, 14.0), what);
        let figure = w::one_line(ui, &format::size(v.disk_free), w::BIG_FIGURE, t.ink, radius);
        w::put(ui, Align2::CENTER_BOTTOM, what.rect.center_top(), figure);

        let ring = Rect::from_min_max(center - Vec2::splat(radius), pos2(center.x + radius, center.y));
        let ring = ui.interact(ring, ui.scope_id().with("drive"), Sense::hover());
        if let Some(at) = ring.hover_pos().and_then(|p| scene::share_at(center, radius, p)).filter(|_| ready) {
            ring.on_hover_text(match at {
                _ if at >= used_share => format!("{} free", format::size(v.disk_free)),
                _ if at >= used_share - stretch => format!("{} you can clear", format::size(clearable)),
                _ => format!("{} in use", format::size(used.saturating_sub(clearable))),
            });
        }
    }

    /// The panel the ring stands on: what was found, what the colors mean, and the button.
    fn show_headline(&self, ui: &mut Ui, headline: &Headline) -> bool {
        const SIDE: f32 = 18.0;
        const FOOT: f32 = 52.0;
        let t = theme(ui);
        let width = ui.available_width() - SIDE * 2.0;
        let title = w::wrapped(ui, &headline.title, w::VERDICT, t.ink, width);
        let detail = w::wrapped(ui, &headline.detail, w::LEAD, t.muted, width);
        let top = 14.0 + title.size().y + 2.0 + detail.size().y + 14.0;
        let area = w::block(ui, top + FOOT);
        let foot = area.with_min_y(area.top() + top);
        let edge = Stroke::new(1.0, t.edge);
        ui.painter().rect(area, 10.0, t.field, edge, StrokeKind::Inside);
        ui.painter().rect(foot, egui::CornerRadius { sw: 10, se: 10, nw: 0, ne: 0 }, t.surface, edge, StrokeKind::Inside);

        let title = w::put(ui, Align2::LEFT_TOP, area.min + vec2(SIDE, 14.0), title);
        w::announce(&title);
        w::put(ui, Align2::LEFT_TOP, title.rect.left_bottom() + vec2(0.0, 2.0), detail);

        let button = headline.offers_cleanup.then(|| w::Button::primary("Choose what to clear"));
        let aside = button.as_ref().map_or(0.0, |b| b.size(ui).x + 20.0);
        if let Some(v) = self.vitals.as_ref().filter(|v| v.disk_total > 0) {
            let clearable = self.clearable(headline.offers_cleanup);
            let used = v.disk_total.saturating_sub(v.disk_free).saturating_sub(clearable);
            let mut key = vec![(t.data, format!("{} in use", format::size(used)))];
            if clearable > 0 {
                key.push((t.accent, format!("{} you can clear", format::size(clearable))));
            }
            w::key(ui, pos2(foot.left() + SIDE, foot.center().y), foot.width() - SIDE * 2.0 - aside, &key);
        }
        button.is_some_and(|b| b.show(ui, Align2::RIGHT_CENTER, pos2(foot.right() - 9.0, foot.center().y)).clicked())
    }

    /// Memory and the processor, side by side.
    fn show_meters(&self, ui: &mut Ui) {
        const GAP: f32 = 10.0;
        let known = self.vitals.is_some();
        let v = self.vitals.clone().unwrap_or_default();
        let free = if known { format!("{} free of {}", format::size(v.memory_free), format::size(v.memory_total)) } else { String::new() };
        let busiest = match self.apps.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu)) {
            Some(app) if app.cpu >= 0.03 => format!("{}, {}", app.name, format::percent(app.cpu)),
            _ if known => "No app stands out".into(),
            _ => String::new(),
        };
        let area = w::block(ui, 60.0);
        let width = (area.width() - GAP) / 2.0;
        let figure = |share: f64| if known { format::percent(share) } else { "–".into() };
        for (i, (name, share, history, detail)) in [
            ("Memory in use", v.memory_used_share(), &self.memory, &free),
            ("Processor in use", self.cpu, &self.processor, &busiest),
        ].into_iter().enumerate() {
            let card = Rect::from_min_size(pos2(area.left() + i as f32 * (width + GAP), area.top()), vec2(width, area.height()));
            w::board(ui, card, name, |ui| show_meter(ui, card.shrink2(vec2(16.0, 12.0)), name, &figure(share), history, detail));
        }
    }
}

fn show_meter(ui: &mut Ui, area: Rect, name: &str, figure: &str, history: &History, detail: &str) {
    const FIGURE: f32 = 52.0;
    let t = theme(ui);
    let columns = ((area.width() - 200.0) / 4.0).clamp(14.0, 32.0).floor();
    let figure = w::one_line(ui, figure, w::TOTAL, t.ink, FIGURE);
    w::put(ui, Align2::RIGHT_CENTER, area.right_center(), figure);
    let trace = Rect::from_min_max(pos2(area.right() - FIGURE - columns * 4.0, area.top()), pos2(area.right() - FIGURE, area.bottom()));
    // Pointing at the trace replaces the detail with an earlier value.
    let pointed = history.show(ui, trace, format::percent);
    let stack = w::Stack::compact(ui, name, pointed.as_deref().unwrap_or(detail), trace.left() - area.left() - 12.0);
    stack.show(ui, area.left(), area.center().y);
}

fn show_finding(ui: &mut Ui, first: bool, finding: &Finding) -> bool {
    const FIGURE_WIDTH: f32 = 88.0;
    let t = theme(ui);
    let button = finding.action.map(|(text, _)| w::Button::new(text));
    let aside = button.as_ref().map_or(0.0, |b| b.size(ui).x);
    let stack = w::Stack::new(ui, &finding.title, &finding.detail, ui.available_width() - FIGURE_WIDTH - 24.0 - aside);
    let area = w::row(ui, first, 13.0, stack.height());
    let color = if finding.level == Level::Bad { t.bad } else { t.ink };
    let figure = w::one_line(ui, &finding.figure, w::TOTAL, color, FIGURE_WIDTH - 8.0);
    w::put(ui, Align2::LEFT_CENTER, area.left_center(), figure);
    stack.show(ui, area.left() + FIGURE_WIDTH, area.center().y);
    button.is_some_and(|b| b.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked())
}
