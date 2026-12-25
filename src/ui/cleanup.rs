//! Choosing and removing files that can go.

use egui::{Align2, Rect, Ui, pos2};

use super::theme::theme;
use super::{App, WINDOWS_SYMBOL, widgets as w};
use crate::advisor::Page;
use crate::cleaner::{self, CleanResult, CleanTarget};
use crate::format;

struct CleanRow {
    target: CleanTarget,
    on: bool,
    /// None until the first scan has reached it.
    scan: Option<CleanResult>,
}

impl CleanRow {
    fn allowed(&self) -> bool {
        self.scan.as_ref().is_none_or(|s| s.blocked.is_none())
    }

    fn bytes(&self) -> u64 {
        self.scan.as_ref().map_or(0, |s| s.bytes)
    }

    fn value(&self) -> String {
        match &self.scan {
            None => "Scanning...".into(),
            Some(s) if s.files == 0 => "Nothing".into(),
            Some(s) => format::size(s.bytes),
        }
    }

    fn is_chosen(&self) -> bool {
        self.on && self.allowed() && self.bytes() > 0
    }

    fn symbol(&self) -> &'static str {
        match self.target.id.as_str() {
            "temp" => "\u{E8A5}",
            "reports" => "\u{EBE8}",
            "dev" => "\u{E943}",
            "shaders" => "\u{E7FC}",
            "drivers" => "\u{E950}",
            "ms-teams" => "\u{E716}",
            "bin" => "\u{E74D}",
            _ => WINDOWS_SYMBOL,
        }
    }
}

#[derive(PartialEq)]
enum Work {
    Idle,
    Scanning,
    /// With the name of the category being cleaned.
    Cleaning(String),
}

pub struct Cleanup {
    rows: Vec<CleanRow>,
    work: Work,
    scanned: bool,
    status: String,
    under_pointer: bool,
}

#[derive(Default)]
struct Cleaned {
    bytes: u64,
    left_alone: u64,
    blocked: Vec<String>,
}

impl Cleanup {
    pub fn new(targets: &[CleanTarget]) -> Self {
        let rows = targets.iter().map(|t| CleanRow { target: t.clone(), on: t.on_by_default, scan: None }).collect();
        Self { rows, work: Work::Idle, scanned: false, status: String::new(), under_pointer: false }
    }

    pub fn is_cleaning(&self) -> bool {
        matches!(self.work, Work::Cleaning(_))
    }

    /// Bytes of ordinary junk and of shader cache, once everything has been scanned.
    pub fn found(&self) -> Option<(u64, u64)> {
        let sum = |wanted: &dyn Fn(&CleanRow) -> bool| self.rows.iter().filter(|r| wanted(r)).map(CleanRow::bytes).sum();
        self.scanned.then(|| (sum(&|r| r.target.on_by_default && r.allowed()), sum(&|r| r.target.id == "shaders")))
    }

    fn total(&self) -> String {
        match &self.work {
            Work::Scanning => "Scanning...".into(),
            Work::Cleaning(name) => format!("Cleaning {}...", name.to_lowercase()),
            Work::Idle => match self.rows.iter().filter(|r| r.is_chosen()).map(CleanRow::bytes).sum() {
                0 => "Nothing selected".into(),
                bytes => format!("{} selected", format::size(bytes)),
            },
        }
    }
}

impl App {
    pub(super) fn scan(&mut self) {
        if self.cleanup.work == Work::Idle {
            self.cleanup.work = Work::Scanning;
            self.scan_from(0);
        }
    }

    fn scan_from(&mut self, index: usize) {
        if let Some(row) = self.cleanup.rows.get(index) {
            let (target, scan) = (row.target.clone(), self.pc.scan);
            self.spawn(move || scan(&target), move |app, result| {
                app.cleanup.rows[index].scan = Some(result);
                app.scan_from(index + 1);
            });
            return;
        }
        // Only once, after the first scan. Later the order stays put, so rows don't move while someone is choosing.
        if !self.cleanup.scanned && !self.cleanup.under_pointer {
            self.cleanup.rows.sort_by_key(|r| std::cmp::Reverse(r.bytes()));
        }
        self.cleanup.scanned = true;
        self.cleanup.work = Work::Idle;
    }

    fn ask_to_clean(&mut self) {
        let chosen: Vec<&CleanRow> = self.cleanup.rows.iter().filter(|r| r.is_chosen()).collect();
        if chosen.is_empty() || self.cleanup.work != Work::Idle {
            return;
        }
        let names: Vec<String> = chosen.iter().map(|r| format!("•  {} ({})", r.target.name, r.value())).collect();
        let targets: Vec<CleanTarget> = chosen.iter().rev().map(|r| r.target.clone()).collect();
        let text = format!("{}\n\nThis can't be undone.", names.join("\n"));
        self.ask("Permanently delete these files?", text, "Delete files", "Cancel", |app, yes| {
            if yes && app.cleanup.work == Work::Idle {
                app.clean_next(targets, Cleaned::default());
            }
        });
    }

    /// Cleans the last one in the list, then goes on with the rest.
    fn clean_next(&mut self, mut targets: Vec<CleanTarget>, mut so_far: Cleaned) {
        if let Some(target) = targets.pop() {
            self.cleanup.work = Work::Cleaning(target.name.clone());
            self.spawn(move || cleaner::clean(&target), move |app, result| {
                so_far.bytes += result.bytes;
                so_far.left_alone += result.left_alone;
                so_far.blocked.extend(result.blocked);
                app.clean_next(targets, so_far);
            });
            return;
        }
        let mut status = format!("Freed {}.", format::size(so_far.bytes));
        if so_far.left_alone > 0 {
            status += &format!(" {} in use or protected, so left alone.", format::count(so_far.left_alone, "item"));
        }
        for reason in so_far.blocked {
            status = format!("{status} {reason}");
        }
        self.cleanup.status = status;
        self.cleanup.work = Work::Idle;
        self.scan();
        self.sample();
    }

    pub(super) fn show_cleanup(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        ui.add_space(4.0);
        w::page_head(ui, "Cleanup", "Choose what to remove. Your documents, photos and downloads are never included.");
        ui.add_space(20.0);

        const FOOT: f32 = 84.0;
        let rest = ui.available_rect_before_wrap();
        let (list, foot) = rest.split_top_bottom_at_y(rest.bottom() - FOOT);
        let mut open_care = false;
        w::inside(ui, list, "list", |ui| {
            w::scroll(ui, "cleanup", |ui| {
                let rows = &mut self.cleanup.rows;
                let icons = &mut self.icons;
                let before = ui.cursor().top();
                w::list(ui, |ui| {
                    for (i, clean) in rows.iter_mut().enumerate() {
                        let blocked = clean.scan.as_ref().and_then(|s| s.blocked.as_deref());
                        let detail = blocked.unwrap_or(&clean.target.detail);
                        let stack = w::Stack::new(ui, &clean.target.name, detail, ui.available_width() - 82.0 - 24.0 - 140.0);
                        let area = w::row(ui, i == 0, 12.0, stack.height());
                        let middle = area.center().y;
                        if w::tick_box(ui, area.left(), middle, clean.on, clean.allowed(), &clean.target.name) {
                            clean.on = !clean.on;
                        }
                        w::tile(ui, icons, area.left() + 38.0, middle, clean.target.icon.as_deref(), clean.symbol());
                        stack.show(ui, area.left() + 82.0, middle);
                        let value = w::one_line(ui, &clean.value(), w::FIGURE.sized(18.0), t.ink, 140.0);
                        w::put(ui, Align2::RIGHT_CENTER, area.right_center(), value);
                    }
                });
                let whole = Rect::from_x_y_ranges(ui.max_rect().x_range(), before..=ui.cursor().top());
                self.cleanup.under_pointer = ui.rect_contains_pointer(whole);
                ui.add_space(16.0);
                open_care = w::footnote(ui, "Old files from Windows updates are on the Drive care page, because Windows has to remove those itself.", "Open Drive care");
                ui.add_space(8.0);
            });
        });
        if open_care {
            self.go(Page::Care);
        }

        let idle = self.cleanup.work == Work::Idle;
        let middle = foot.top() + 40.0;
        let right = foot.right() - w::SCROLL_MARGIN;
        let ready = idle && self.cleanup.rows.iter().any(CleanRow::is_chosen);
        let clean = w::Button::primary("Clean up").enabled(ready).show(ui, Align2::RIGHT_CENTER, pos2(right, middle));
        let again = w::Button::new("Scan again").tall().enabled(idle).show(ui, Align2::RIGHT_CENTER, pos2(clean.rect.left() - 10.0, middle));
        let width = again.rect.left() - foot.left() - 20.0;
        let total = w::one_line(ui, &self.cleanup.total(), w::TOTAL, t.ink, width);
        let status = w::wrapped(ui, &self.cleanup.status, w::SMALL, t.muted, width);
        let height = total.size().y + 2.0 + status.size().y;
        let top = middle - height / 2.0;
        let total = w::put(ui, Align2::LEFT_TOP, pos2(foot.left(), top), total);
        if !self.cleanup.status.is_empty() {
            w::announce(&w::put(ui, Align2::LEFT_TOP, pos2(foot.left(), total.rect.bottom() + 2.0), status));
        }
        if again.clicked() {
            self.cleanup.status.clear();
            self.scan();
        }
        if clean.clicked() {
            self.ask_to_clean();
        }
    }
}
