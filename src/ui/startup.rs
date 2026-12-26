//! Apps that start with Windows.

use egui::{Align2, Ui, pos2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, MISSING_SYMBOL, widgets as w};
use crate::format;
use crate::startup::StartupEntry;
use crate::system::RunningApp;

#[derive(Default)]
pub struct Startup {
    entries: Vec<StartupEntry>,
    /// Goes up with every load and every click, so a list that was read before a click is not shown after it.
    version: u32,
}

impl Startup {
    /// Leaves out entries whose program is gone, since nothing starts.
    pub fn count_on(&self) -> usize {
        self.entries.iter().filter(|e| e.enabled && e.exe.is_some()).count()
    }
}

fn memory_of(entry: &StartupEntry, apps: &[RunningApp]) -> u64 {
    let process = entry.process.as_deref().unwrap_or_default();
    apps.iter().find(|a| a.process.eq_ignore_ascii_case(process)).map_or(0, |a| a.memory)
}

impl App {
    pub(super) fn load_startup(&mut self) {
        let manager = self.pc.startup.clone();
        self.startup.version += 1;
        let version = self.startup.version;
        self.spawn(move || manager.list(), move |app, mut entries| {
            if app.startup.version != version {
                return;
            }
            // Apps that are on come first, and among those the ones using most memory: that is where turning off helps.
            entries.sort_by_key(|e| std::cmp::Reverse((e.enabled && e.exe.is_some(), memory_of(e, &app.apps))));
            app.startup.entries = entries;
        });
    }

    fn flip_startup(&mut self, index: usize) {
        self.startup.version += 1;
        let entry = &mut self.startup.entries[index];
        if let Err(why) = self.pc.startup.set_enabled(entry, !entry.enabled) {
            let message = format!("Windows would not change {}. {why}", entry.name);
            self.tell(message);
        }
    }

    pub(super) fn show_startup(&mut self, ui: &mut Ui) {
        const MEMORY: f32 = 120.0;
        const STATE: f32 = 110.0;
        let t = theme(ui);
        let title = match self.startup.count_on() {
            0 => "No apps start with Windows".into(),
            1 => "1 app starts with Windows".into(),
            n => format!("{n} apps start with Windows"),
        };
        let memory: Vec<u64> = self.startup.entries.iter().map(|e| memory_of(e, &self.apps)).collect();
        let largest = memory.iter().copied().max().unwrap_or(1).max(1);
        // One ray for each app. The more memory it takes, the longer it is.
        let rays = self.startup.entries.iter().zip(&memory).map(|(e, bytes)| if e.enabled { 0.2 + 0.8 * (*bytes as f64 / largest as f64).sqrt() as f32 } else { 0.0 });
        self.scene.show_stage(ui, &Stage {
            title: &title,
            lead: "Turn off the ones you don't need straight away. They still open normally when you launch them.",
            news: "",
            picture: Picture::new(Subject::Sun).parts(rays.map(|r| (r * 16.0).ceil() / 16.0)),
            margin: w::SCROLL_MARGIN,
        }, |i| self.startup.entries.get(i).map(|e| format!("{}, {}", e.name, if e.enabled { "starts with Windows" } else { "off" })));

        let head = w::shelf(ui, 34.0);
        let right = head.right();
        for (anchor, x, text) in [
            (Align2::LEFT_CENTER, head.left(), "App"),
            (Align2::RIGHT_CENTER, right - STATE, "Memory now"),
            (Align2::RIGHT_CENTER, right, "At startup"),
        ] {
            let text = w::one_line(ui, text, w::SMALL, t.muted, 200.0);
            w::put(ui, anchor, pos2(x, head.center().y), text);
        }

        let (mut flipped, mut open_settings) = (None, false);
        w::scroll(ui, "startup", |ui| {
            w::list(ui, |ui| {
                for (i, entry) in self.startup.entries.iter().enumerate() {
                    let locked = entry.for_all_users && !self.elevated;
                    let mut detail = match (&entry.exe, &entry.publisher) {
                        (None, _) => "Program not found, so this entry does nothing".to_owned(),
                        (_, Some(publisher)) => publisher.clone(),
                        _ => "Unknown publisher".into(),
                    };
                    if locked {
                        detail += ". Needs administrator rights to change";
                    }
                    let stack = w::Stack::new(ui, &entry.name, &detail, ui.available_width() - 44.0 - 24.0 - MEMORY - STATE);
                    let area = w::row(ui, i == 0, 12.0, stack.height());
                    let middle = area.center().y;
                    w::tile(ui, &mut self.icons, area.left(), middle, entry.icon.as_deref(), MISSING_SYMBOL);
                    let text = stack.show(ui, area.left() + 44.0, middle);
                    ui.interact(text, ui.scope_id().with(("command", i)), egui::Sense::hover()).on_hover_text(&entry.command);
                    let at = pos2(area.right() - STATE, middle);
                    match memory[i] {
                        0 => {
                            let text = w::one_line(ui, "Not running", w::SMALL, t.muted, MEMORY);
                            w::put(ui, Align2::RIGHT_CENTER, at, text);
                        }
                        bytes => {
                            let size = w::one_line(ui, &format::size(bytes), w::FIGURE, t.ink, MEMORY);
                            w::amount(ui, at, size, bytes as f32 / largest as f32, t.data);
                        }
                    }
                    let flips = ui.push_id(("entry", i), |ui| w::switch(ui, area.right(), middle, entry.enabled, !locked, &entry.name)).inner;
                    if flips {
                        flipped = Some(i);
                    }
                }
            });
            ui.add_space(16.0);
            open_settings = w::footnote(ui, "These are the same switches as in Windows settings and Task Manager.", "Open Startup settings");
            ui.add_space(24.0);
        });
        if let Some(index) = flipped {
            self.flip_startup(index);
        }
        if open_settings {
            self.open("ms-settings:startupapps", "");
        }
    }
}
