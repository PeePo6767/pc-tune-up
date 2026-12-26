//! The biggest files on the drives inside this PC.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Align2, Ui, pos2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, FILE_SYMBOL, widgets as w};
use crate::files::{self, LargeFile};
use crate::{format, win};

const LARGE: u64 = 250 << 20;
const MOST: usize = 100;
const TOWERS: usize = 30;
const HUT: f32 = 0.12;

struct FileRow {
    path: PathBuf,
    name: String,
    folder: String,
    bytes: u64,
    size: String,
    changed: String,
}

#[derive(Default)]
pub struct Large {
    rows: Vec<FileRow>,
    status: String,
    /// The folder it is looking at.
    folder: String,
    searched: bool,
    /// Set to true to stop the search that is running.
    stop: Option<Arc<AtomicBool>>,
}

fn describe(file: &LargeFile) -> FileRow {
    let text = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    FileRow {
        name: text(file.path.file_name()),
        folder: text(file.path.parent().map(|p| p.as_os_str())),
        bytes: file.size,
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
        self.large.rows.clear();
        self.large.folder.clear();
        self.large.stop = Some(stop.clone());
        self.large.status = "Looking through your drives...".into();
        let (finish, ctx) = (self.finish.clone(), self.ctx.clone());
        let work = move || {
            let progress = |seen: u64, folder: String, found: Option<Vec<LargeFile>>| {
                let text = format!("{} files checked.", format::number(seen));
                let rows = found.map(|f| f.iter().map(describe).collect());
                let _ = finish.send(Box::new(move |app: &mut App| {
                    if app.large.stop.is_some() {
                        app.large.status = text;
                        app.large.folder = folder;
                        app.large.rows = rows.unwrap_or(std::mem::take(&mut app.large.rows));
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
                app.large.status = if app.large.rows.is_empty() { "Stopped." } else { "Stopped. These are the largest ones so far." }.into();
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
        let searching = self.large.stop.is_some();
        let rows = &self.large.rows;
        let largest = rows.first().map_or(1, |f| f.bytes.max(1));
        // The biggest file is the highest tower. While it searches there are huts, and towers grow out of them.
        let share = |f: &FileRow| (f.bytes as f64 / largest as f64) as f32;
        let mut towers: Vec<f32> = rows.iter().take(TOWERS).map(|f| ((share(f).sqrt() * 30.0).ceil() / 30.0).max(HUT)).collect();
        if searching || rows.is_empty() {
            towers.resize(TOWERS, HUT);
        }
        self.scene.show_stage(ui, &Stage {
            title: "Large files",
            lead: "The 100 biggest files over 250 MB. Nothing is deleted here; the button opens the folder so you can decide.",
            news: &self.large.status,
            picture: Picture::new(Subject::City).parts(towers).busy(searching),
            margin: w::SCROLL_MARGIN,
        }, |i| rows.get(i).map(|f| format!("{}, {}", f.name, f.size)));

        let head = w::shelf(ui, 46.0);
        let right = head.right();
        if w::Button::new(if searching { "Stop" } else { "Search again" }).show(ui, Align2::RIGHT_CENTER, head.right_center()).clicked() {
            if searching { self.stop_search() } else { self.search() }
        }
        if self.large.rows.is_empty() {
            if searching {
                let folder = w::one_line(ui, &self.large.folder, w::SMALL, t.muted, head.width() - 120.0);
                w::put(ui, Align2::LEFT_CENTER, head.left_center(), folder);
            }
            return;
        }
        let heading = |ui: &mut Ui, anchor, x: f32, text| {
            let text = w::one_line(ui, text, w::SMALL, t.muted, 200.0);
            w::put(ui, anchor, pos2(x, head.center().y), text);
        };
        heading(ui, Align2::LEFT_CENTER, head.left(), "File");
        heading(ui, Align2::RIGHT_CENTER, right - ACTION - SIZE, "Changed");
        heading(ui, Align2::RIGHT_CENTER, right - ACTION, "On disk");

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
                    w::amount(ui, pos2(right - ACTION, middle), size, share(file), t.data);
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
