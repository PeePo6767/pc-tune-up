//! Apps that are open now, and closing them.

use std::time::Duration;

use egui::{Align2, Rect, Ui, pos2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, WINDOWS_SYMBOL, widgets as w};
use crate::format;
use crate::system::{self, Pace, RunningApp};

const SHOWN: usize = 30;

struct AppRow {
    app: RunningApp,
    closed: bool,
}

#[derive(Default)]
pub struct Running {
    rows: Vec<AppRow>,
    status: String,
    /// The pointer or the keyboard is on the list.
    in_use: bool,
    /// How each process ran before this app slowed it down.
    before: Vec<Pace>,
}

/// How many apps get a line in the picture.
const WAVES: usize = 13;

impl App {
    /// Rows never move under the pointer: that could put a different app's Close button there.
    pub(super) fn update_running(&mut self, sort: bool) {
        if sort || !self.running.in_use {
            self.running.rows = self.apps.iter().take(SHOWN).map(|a| AppRow { app: a.clone(), closed: false }).collect();
            return;
        }
        for row in &mut self.running.rows {
            match self.apps.iter().find(|a| a.process.eq_ignore_ascii_case(&row.app.process)) {
                Some(now) => *row = AppRow { app: now.clone(), closed: false },
                None => row.closed = true,
            }
        }
    }

    fn close_app(&mut self, app: RunningApp) {
        self.running.status = format!("Closing {}...", app.name);
        let target = app.clone();
        self.spawn(move || system::close(&target, false, Duration::from_secs(5)), move |window, left| {
            if left == 0 {
                window.report_closed(&app, 0);
                return;
            }
            let title = format!("{} is still running", app.name);
            let text = "It may be waiting for you to save something, or it may run in the background.\n\nEnd it now? Any unsaved work in it will be lost.";
            window.ask(title, text, "End it now", "Leave it open", move |window, yes| {
                if !yes {
                    window.running.status = format!("{} was left open.", app.name);
                    return;
                }
                // It may have started or stopped processes since, so go by what runs now.
                match window.apps.iter().find(|a| a.process.eq_ignore_ascii_case(&app.process)).cloned() {
                    None => window.report_closed(&app, 0),
                    Some(now) => window.spawn(move || system::close(&now, true, Duration::from_secs(3)), move |window, left| window.report_closed(&app, left)),
                }
            });
        });
    }

    fn change_pace(&mut self, app: RunningApp) {
        let (done, news) = if app.slowed {
            let news = format!("{} runs at full speed again.", app.name);
            let done = system::full_speed(&app, &self.running.before);
            self.running.before.retain(|pace| !app.ids.contains(&pace.id));
            (done, news)
        } else {
            let before = system::slow_down(&app);
            let done = before.is_some();
            self.running.before.extend(before.unwrap_or_default());
            (done, format!("{} is slowed down until you close it or choose Full speed. Everything else goes first.", app.name))
        };
        self.running.status = if done { news } else { format!("Windows would not let {} be changed. Try again as administrator.", app.name) };
        for row in &mut self.running.rows {
            if done && row.app.process == app.process {
                row.app.slowed = !app.slowed;
            }
        }
        self.sample();
    }

    fn report_closed(&mut self, app: &RunningApp, left: usize) {
        self.running.status = if left == 0 {
            format!("{} closed. That frees about {}.", app.name, format::size(app.memory))
        } else {
            format!("Windows would not let {} be closed. Try again as administrator.", app.name)
        };
        self.sample();
    }

    pub(super) fn show_running(&mut self, ui: &mut Ui) {
        const MEMORY: f32 = 82.0;
        const CPU: f32 = 66.0;
        const ACTION: f32 = 88.0;
        const PACE: f32 = 96.0;
        let t = theme(ui);
        let rows: Vec<&AppRow> = self.running.rows.iter().filter(|r| !r.closed).take(WAVES).collect();
        let most = rows.iter().map(|r| r.app.memory).max().unwrap_or(1).max(1);
        // The higher a line, the more memory. The busier, the more color.
        let heights = rows.iter().map(|r| (r.app.memory as f64 / most as f64).powf(0.6) as f32);
        let heat = rows.iter().map(|r| (r.app.cpu * 12.0).min(1.0) as f32);
        self.scene.show_stage(ui, &Stage {
            title: "Running apps",
            lead: "Biggest memory users first. Slow down lets everything else go first. Close asks the app to quit, so it can still offer to save your work.",
            news: &self.running.status,
            picture: Picture::new(Subject::Waves).parts(heights.chain(heat)),
            margin: w::SCROLL_MARGIN,
        }, |i| rows.get(i).map(|r| format!("{}, {}", r.app.name, format::size(r.app.memory))));

        // The name gets three parts of the free width, and the bar two. In a small window, the name needs all of it.
        let flexible = ui.available_width() - w::SCROLL_MARGIN - 40.0 - 44.0 - MEMORY - CPU - PACE - ACTION;
        let (name_width, bar_width) = if flexible < 280.0 { (flexible, 0.0) } else { (flexible * 0.6, flexible * 0.4) };

        let head = w::shelf(ui, 34.0);
        let right = head.right();
        let memory_head = match bar_width {
            0.0 => (Align2::RIGHT_CENTER, right - ACTION - PACE - CPU, "Memory"),
            _ => (Align2::LEFT_CENTER, head.left() + 44.0 + name_width, "Memory"),
        };
        for (anchor, x, text) in [
            (Align2::LEFT_CENTER, head.left(), "App"),
            memory_head,
            (Align2::RIGHT_CENTER, right - ACTION - PACE, "CPU"),
        ] {
            let text = w::one_line(ui, text, w::SMALL, t.muted, 200.0);
            w::put(ui, anchor, pos2(x, head.center().y), text);
        }

        let installed = self.vitals.as_ref().map_or(1, |v| v.memory_total.max(1));
        let largest = self.apps.first().map_or(1, |a| a.memory.max(1));
        let (mut close, mut pace, mut focused) = (None, None, false);
        let visible = ui.available_rect_before_wrap();
        w::scroll(ui, "running", |ui| {
            let top = ui.cursor().top();
            w::list(ui, |ui| {
                for (i, AppRow { app, closed }) in self.running.rows.iter().enumerate() {
                    let detail = if *closed {
                        "Closed".into()
                    } else {
                        let kind = if app.slowed { "Slowed down. " } else if app.can_close { "" } else { "Part of Windows or protected. " };
                        let count = if app.ids.len() > 1 { format!(", {} processes", app.ids.len()) } else { String::new() };
                        format!("{kind}{}{count}", app.process)
                    };
                    let stack = w::Stack::compact(ui, &app.name, &detail, name_width - 20.0);
                    let area = w::row(ui, i == 0, 9.0, stack.height().max(38.0));
                    let middle = area.center().y;
                    w::tile(ui, &mut self.icons, area.left(), middle, app.path.as_deref(), WINDOWS_SYMBOL);
                    stack.show(ui, area.left() + 44.0, middle);
                    if *closed {
                        continue;
                    }
                    let share = app.memory as f64 / largest as f64;
                    if bar_width > 0.0 {
                        w::bar(ui, area.left() + 44.0 + name_width, middle, bar_width, share)
                            .on_hover_text(format!("{:.1}% of all memory in this PC", app.memory as f64 / installed as f64 * 100.0));
                    }
                    let memory = w::one_line(ui, &format::size(app.memory), w::FIGURE, t.ink, MEMORY);
                    w::put(ui, Align2::RIGHT_CENTER, pos2(area.right() - ACTION - PACE - CPU, middle), memory);
                    let cpu = if app.cpu < 0.0005 { "0%".into() } else { format!("{:.1}%", app.cpu * 100.0) };
                    let cpu = w::one_line(ui, &cpu, w::FIGURE, t.ink, CPU);
                    w::put(ui, Align2::RIGHT_CENTER, pos2(area.right() - ACTION - PACE, middle), cpu);
                    if app.can_close {
                        let button = w::Button::new("Close").name(format!("Close {}", app.name));
                        // Different programs can have the same name.
                        let button = ui.push_id(&app.process, |ui| button.show(ui, Align2::RIGHT_CENTER, area.right_center())).inner;
                        focused |= button.has_focus();
                        if button.clicked() {
                            close = Some(app.clone());
                        }
                        let text = if app.slowed { "Full speed" } else { "Slow down" };
                        let beside = pos2(button.rect.left() - 8.0, middle);
                        let button = w::Button::new(text).name(format!("{text}: {}", app.name));
                        let button = ui.push_id(&app.process, |ui| button.show(ui, Align2::RIGHT_CENTER, beside)).inner;
                        focused |= button.has_focus();
                        if button.clicked() {
                            pace = Some(app.clone());
                        }
                    }
                }
            });
            let list = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top()).intersect(visible);
            self.running.in_use = focused || ui.rect_contains_pointer(list);
            ui.add_space(24.0);
        });
        if let Some(app) = close {
            self.close_app(app);
        }
        if let Some(app) = pace {
            self.change_pace(app);
        }
    }
}
