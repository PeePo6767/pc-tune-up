//! Choosing and removing files that can go.

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::tide::Tide;
use super::{App, WINDOWS_SYMBOL, widgets as w};
use crate::advisor::Page;
use crate::cleaner::{self, CleanResult, CleanTarget};
use crate::format;

/// Which part of the page a row is in.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// Can be ticked. Everything starts here, until the first scan is done.
    Found,
    /// Waits until an app is closed.
    Blocked,
    Empty,
}

struct CleanRow {
    target: CleanTarget,
    on: bool,
    place: Place,
    /// None until the first scan has reached it.
    scan: Option<CleanResult>,
}

/// From a crumb to a mountain at about 60 GB. In steps, so it isn't rebuilt for every few files.
fn heap_size(bytes: u64) -> f32 {
    let size = (bytes as f64 / (60u64 << 30) as f64).powf(0.4).clamp(0.05, 1.0);
    (size * 24.0).ceil() as f32 / 24.0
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

    fn belongs(&self) -> Place {
        match self.bytes() {
            0 => Place::Empty,
            _ if self.allowed() => Place::Found,
            _ => Place::Blocked,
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
    /// A scan is done, but the rows have not moved to their new places yet.
    out_of_place: bool,
}

#[derive(Default)]
struct Cleaned {
    bytes: u64,
    left_alone: u64,
    blocked: Vec<String>,
}

impl Cleanup {
    pub fn new(targets: &[CleanTarget]) -> Self {
        let rows = targets.iter().map(|t| CleanRow { target: t.clone(), on: t.on_by_default, place: Place::Found, scan: None }).collect();
        Self { rows, work: Work::Idle, scanned: false, status: String::new(), under_pointer: false, out_of_place: false }
    }

    pub fn is_cleaning(&self) -> bool {
        matches!(self.work, Work::Cleaning(_))
    }

    /// Bytes of ordinary junk and of shader cache, once everything has been scanned.
    pub fn found(&self) -> Option<(u64, u64)> {
        let sum = |wanted: &dyn Fn(&CleanRow) -> bool| self.rows.iter().filter(|r| wanted(r)).map(CleanRow::bytes).sum();
        self.scanned.then(|| (sum(&|r| r.target.on_by_default && r.allowed()), sum(&|r| r.target.id == "shaders")))
    }

    /// Bytes that are ticked, and bytes that could be.
    fn chosen(&self) -> (u64, u64) {
        let sum = |wanted: fn(&CleanRow) -> bool| self.rows.iter().filter(|r| wanted(r)).map(CleanRow::bytes).sum();
        (sum(CleanRow::is_chosen), sum(CleanRow::allowed))
    }

    fn total(&self) -> String {
        match &self.work {
            Work::Scanning => "Scanning...".into(),
            Work::Cleaning(name) => format!("Cleaning {}...", name.to_lowercase()),
            Work::Idle => match self.chosen().0 {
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
            self.scan_next(self.cleanup.rows.iter().rev().map(|r| r.target.clone()).collect());
        }
    }

    /// Scans the last one in the list, then goes on with the rest.
    fn scan_next(&mut self, mut targets: Vec<CleanTarget>) {
        if let Some(target) = targets.pop() {
            let scan = self.pc.scan;
            self.spawn(move || (scan(&target), target.id), move |app, (result, id)| {
                // By id, because the rows may have moved in the meantime.
                if let Some(row) = app.cleanup.rows.iter_mut().find(|r| r.target.id == id) {
                    row.scan = Some(result);
                }
                app.scan_next(targets);
            });
            return;
        }
        self.cleanup.out_of_place = true;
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
        if self.animate && so_far.bytes >= 1 << 20 {
            self.tide = Some(Tide::new(format!("{} freed", format::size(so_far.bytes))));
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
        let (chosen, all) = self.cleanup.chosen();
        let share = if all == 0 { 0.0 } else { (chosen as f64 / all as f64) as f32 };
        self.scene.show_stage(ui, &Stage {
            title: "Cleanup",
            lead: "Choose what to remove. Your documents, photos and downloads are never included.",
            news: "",
            picture: Picture::new(Subject::Heap).parts([heap_size(all)]).shares(share, 0.0).busy(self.cleanup.work != Work::Idle),
            margin: w::SCROLL_MARGIN,
        }, |_| Some(format!("{} of dust, {} chosen", format::size(all), format::size(chosen))));

        const FOOT: f32 = 110.0;
        let rest = ui.available_rect_before_wrap();
        let (list, foot) = rest.split_top_bottom_at_y(rest.bottom() - FOOT);
        const VALUE: f32 = 140.0;
        // Rows never move under the pointer: that could put a different tick box there.
        if self.cleanup.out_of_place && !self.cleanup.under_pointer && self.cleanup.work == Work::Idle {
            self.cleanup.out_of_place = false;
            for row in &mut self.cleanup.rows {
                row.place = row.belongs();
            }
            self.cleanup.rows.sort_by_key(|r| std::cmp::Reverse(r.bytes()));
        }
        let mut open_care = false;
        w::inside(ui, list, "list", |ui| {
            w::scroll(ui, "cleanup", |ui| {
                let rows = &mut self.cleanup.rows;
                let largest = rows.iter().filter(|r| r.place == Place::Found).map(CleanRow::bytes).max().unwrap_or(0).max(1);
                let icons = &mut self.icons;
                let before = ui.cursor().top();
                let count = |rows: &[CleanRow], place| rows.iter().filter(|r| r.place == place).count();
                if count(rows, Place::Found) > 0 {
                    w::list(ui, |ui| {
                        for (i, clean) in rows.iter_mut().filter(|r| r.place == Place::Found).enumerate() {
                            let blocked = clean.scan.as_ref().and_then(|s| s.blocked.as_deref());
                            let detail = blocked.unwrap_or(&clean.target.detail);
                            let stack = w::Stack::new(ui, &clean.target.name, detail, ui.available_width() - 84.0 - 24.0 - VALUE);
                            let area = w::row(ui, i == 0, 13.0, stack.height());
                            let middle = area.center().y;
                            if w::tick_box(ui, area.left(), middle, clean.on, clean.allowed(), &clean.target.name) {
                                clean.on = !clean.on;
                            }
                            w::tile(ui, icons, area.left() + 38.0, middle, clean.target.icon.as_deref(), clean.symbol());
                            stack.show(ui, area.left() + 84.0, middle);
                            let value = w::one_line(ui, &clean.value(), w::FIGURE.sized(15.0), t.ink, VALUE);
                            let color = if clean.is_chosen() { t.accent } else { t.data };
                            w::amount(ui, area.right_center(), value, clean.bytes() as f32 / largest as f32, color);
                        }
                    });
                } else {
                    w::list(ui, |ui| w::text_row(ui, true, "\u{E73E}", "Nothing to clear right now", "New files turn up here as you use the PC."));
                }
                let whole = Rect::from_x_y_ranges(ui.max_rect().x_range(), before..=ui.cursor().top());
                self.cleanup.under_pointer = ui.rect_contains_pointer(whole);

                if count(rows, Place::Blocked) > 0 {
                    w::section(ui, "Close these apps first", 28.0, 2.0);
                    w::paragraph(ui, "Their files are in use. Close an app, then choose Scan again.", w::LEAD_SMALL, t.muted, w::READING_WIDTH);
                    ui.add_space(12.0);
                    w::list(ui, |ui| {
                        for (i, clean) in rows.iter().filter(|r| r.place == Place::Blocked).enumerate() {
                            let area = w::row(ui, i == 0, 9.0, 30.0);
                            let middle = area.center().y;
                            w::tile(ui, icons, area.left(), middle, clean.target.icon.as_deref(), clean.symbol());
                            let name = w::one_line(ui, &clean.target.name, w::STRONG, t.ink, area.width() - 46.0 - 24.0 - VALUE);
                            w::put(ui, Align2::LEFT_CENTER, pos2(area.left() + 46.0, middle - 1.5), name);
                            let value = w::one_line(ui, &clean.value(), w::FIGURE.sized(15.0), t.muted, VALUE);
                            w::put(ui, Align2::RIGHT_CENTER, area.right_center(), value);
                        }
                    });
                }
                ui.add_space(18.0);
                let empty: Vec<&str> = rows.iter().filter(|r| r.place == Place::Empty).map(|r| r.target.name.as_str()).collect();
                if !empty.is_empty() {
                    let note = w::wrapped(ui, &format!("Already empty: {}.", empty.join(", ")), w::LEAD_SMALL, t.muted, ui.available_width() - 40.0);
                    let area = w::block(ui, note.size().y);
                    w::put(ui, Align2::LEFT_TOP, area.min + vec2(20.0, 0.0), note);
                    ui.add_space(12.0);
                }
                open_care = w::footnote(ui, "Old files from Windows updates are on the Drive care page, because Windows has to remove those itself.", "Open Drive care");
                ui.add_space(20.0);
            });
        });
        if open_care {
            self.go(Page::Care);
        }

        // What is ticked, as a part of everything that can go.
        let idle = self.cleanup.work == Work::Idle;
        let strip = Rect::from_min_max(pos2(foot.left(), foot.top() + 6.0), pos2(foot.right() - w::SCROLL_MARGIN, foot.bottom() - 20.0));
        let ready = idle && self.cleanup.rows.iter().any(CleanRow::is_chosen);
        let (again, clean) = w::board(ui, strip, "strip", |ui| {
            let (chosen, all) = self.cleanup.chosen();
            let share = if all == 0 { 0.0 } else { (chosen as f64 / all as f64) as f32 };
            let seconds = if self.animate { 0.2 } else { 0.0 };
            let share = ui.ctx().animate_value_with_time(ui.scope_id().with("share"), share, seconds);
            let middle = strip.center().y;
            let clean = w::Button::primary("Clean up").enabled(ready).show(ui, Align2::RIGHT_CENTER, pos2(strip.right() - 20.0, middle));
            let again = w::Button::new("Scan again").tall().enabled(idle).show(ui, Align2::RIGHT_CENTER, pos2(clean.rect.left() - 10.0, middle));
            let left = strip.left() + 20.0;
            let width = again.rect.left() - left - 24.0;
            let total = w::one_line(ui, &self.cleanup.total(), w::TOTAL, t.ink, width);
            let news = if self.cleanup.status.is_empty() { format!("of {} that can go", format::size(all)) } else { self.cleanup.status.clone() };
            let news = w::one_line(ui, &news, w::SMALL, t.muted, width);
            let top = middle - (total.size().y + 1.0 + news.size().y + 14.0) / 2.0;
            let total = w::put(ui, Align2::LEFT_TOP, pos2(left, top), total);
            let news = w::put(ui, Align2::LEFT_TOP, pos2(left, total.rect.bottom() + 1.0), news);
            if !self.cleanup.status.is_empty() {
                w::announce(&news);
                news.clone().on_hover_text(&self.cleanup.status); // it may be too long for the line
            }
            w::dots(ui, Rect::from_min_size(pos2(left, news.rect.bottom() + 9.0), vec2(width, 5.0)), &[(0.0, share, t.accent)]);
            (again, clean)
        });
        if again.clicked() {
            self.cleanup.status.clear();
            self.scan();
        }
        if clean.clicked() {
            self.ask_to_clean();
        }
    }
}
