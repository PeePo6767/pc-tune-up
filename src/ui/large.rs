//! The biggest files on the drives inside this PC.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Align2, Ui, pos2};

use super::theme::theme;
use super::{App, FILE_SYMBOL, widgets as w};
use crate::files::{self, LargeFile};
use crate::{format, win};

const LARGE: u64 = 250 << 20;
const MOST: usize = 100;

struct FileRow {
    path: PathBuf,
    name: String,
    folder: String,
    size: String,
    changed: String,
}

#[derive(Default)]
pub struct Large {
    rows: Vec<FileRow>,
    status: String,
    searched: bool,
    /// Set to true to stop the search that is running.
    stop: Option<Arc<AtomicBool>>,
}

fn describe(file: &LargeFile) -> FileRow {
    let text = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    FileRow {
        name: text(file.path.file_name()),
        folder: text(file.path.parent().map(|p| p.as_os_str())),
        size: format::size(file.size),
        changed: win::short_date(file.modified),
        path: file.path.clone(),
    }
}

impl App {
    pub(super) fn open_large(&mut self) {
        if !self.large.searched {
            self.search();
        }
    }

    pub(super) fn stop_search(&mut self) {
        if let Some(stop) = &self.large.stop {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn search(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        self.large.searched = true;
        self.large.stop = Some(stop.clone());
        self.large.status = "Looking through your drives...".into();
        let (finish, ctx) = (self.finish.clone(), self.ctx.clone());
        let work = move || {
            let progress = |seen: u64, folder: String| {
                let text = format!("{} files checked. {folder}", format::number(seen));
                let _ = finish.send(Box::new(move |app: &mut App| {
                    if app.large.stop.is_some() {
                        app.large.status = text;
                    }
                }));
                ctx.request_repaint();
            };
            files::find(&files::drives(), LARGE, MOST, &stop, &progress).map(|found| {
                let total = found.iter().map(|f| f.size).sum::<u64>();
                (found.iter().map(describe).collect::<Vec<_>>(), total)
            })
        };
        self.spawn(work, |app, found| {
            app.large.stop = None;
            let Some((rows, total)) = found else {
                app.large.status = "Stopped.".into();
                return;
            };
            app.large.status = match rows.len() {
                0 => "No files over 250 MB.".into(),
                n => format!("{}, {} in total.", format::count(n as u64, "file"), format::size(total)),
            };
            app.large.rows = rows;
        });
    }

    pub(super) fn show_large(&mut self, ui: &mut Ui) {
        const CHANGED: f32 = 96.0;
        const SIZE: f32 = 92.0;
        const ACTION: f32 = 140.0;
        let t = theme(ui);
        ui.add_space(4.0);
        let top = ui.cursor().top();
        w::page_head(ui, "Large files", "The 100 biggest files over 250 MB. Nothing is deleted here; the button opens the folder so you can decide.");
        let corner = pos2(ui.max_rect().right() - w::SCROLL_MARGIN, ui.cursor().top().max(top));
        let searching = self.large.stop.is_some();
        if w::Button::new(if searching { "Stop" } else { "Search again" }).tall().show(ui, Align2::RIGHT_BOTTOM, corner).clicked() {
            if searching { self.stop_search() } else { self.search() }
        }
        ui.add_space(14.0);
        let status = w::one_line(ui, &self.large.status, w::STRONG, t.ink, ui.available_width() - w::SCROLL_MARGIN);
        let area = w::block(ui, status.size().y);
        w::put(ui, Align2::LEFT_TOP, area.min, status);
        ui.add_space(20.0);
        if self.large.rows.is_empty() {
            return;
        }

        let head = w::block(ui, 17.0);
        let right = head.right() - w::SCROLL_MARGIN - 20.0;
        let heading = |ui: &mut Ui, anchor, x: f32, text| {
            let text = w::one_line(ui, text, w::SMALL, t.muted, 200.0);
            w::put(ui, anchor, pos2(x, head.center().y), text);
        };
        heading(ui, Align2::LEFT_CENTER, head.left() + 20.0, "File");
        heading(ui, Align2::RIGHT_CENTER, right - ACTION - SIZE, "Changed");
        heading(ui, Align2::RIGHT_CENTER, right - ACTION, "On disk");
        ui.add_space(8.0);

        let mut open = None;
        w::scroll(ui, "large", |ui| {
            w::list(ui, |ui| {
                for (i, file) in self.large.rows.iter().enumerate() {
                    let width = ui.available_width() - 44.0 - 20.0 - CHANGED - SIZE - ACTION;
                    let stack = w::Stack::compact(ui, &file.name, &file.folder, width);
                    let area = w::row(ui, i == 0, 10.0, stack.height());
                    let (middle, right) = (area.center().y, area.right());
                    w::tile(ui, &mut self.icons, area.left(), middle, Some(&file.path), FILE_SYMBOL);
                    let text = stack.show(ui, area.left() + 44.0, middle);
                    ui.interact(text, ui.scope_id().with(("path", i)), egui::Sense::hover()).on_hover_text(file.path.to_string_lossy());
                    let changed = w::one_line(ui, &file.changed, w::FIGURE.sized(14.0), t.muted, CHANGED);
                    w::put(ui, Align2::RIGHT_CENTER, pos2(right - ACTION - SIZE, middle), changed);
                    let size = w::one_line(ui, &file.size, w::FIGURE, t.ink, SIZE);
                    w::put(ui, Align2::RIGHT_CENTER, pos2(right - ACTION, middle), size);
                    let button = w::Button::new("Show in folder").name(format!("Show in folder {}", file.name));
                    if ui.push_id(i, |ui| button.show(ui, Align2::RIGHT_CENTER, pos2(right, middle)).clicked()).inner {
                        open = Some(format!("/select,\"{}\"", file.path.display()));
                    }
                }
            });
            ui.add_space(24.0);
        });
        if let Some(arguments) = open {
            self.open("explorer.exe", &arguments);
        }
    }
}
