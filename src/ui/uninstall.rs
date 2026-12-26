//! Removing an app and what it leaves behind.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::tide::Tide;
use super::{App, WINDOWS_SYMBOL, widgets as w};
use crate::apps::{self, Ending, InstalledApp, Source, Watch};
use crate::leftovers::{Footprint, Leftover, Trace, What};
use crate::remove::{self, Removed};
use crate::{files, format};

const APP_SYMBOL: &str = "\u{ECAA}";

#[derive(Clone, Copy, PartialEq, Default)]
enum Order {
    #[default]
    Size,
    Name,
    Date,
}

#[derive(Default)]
pub struct Uninstall {
    apps: Vec<InstalledApp>,
    loaded: bool,
    /// Goes up with every load, so an older answer is not shown after a newer one.
    version: u32,
    /// Sizes that had to be measured, by the app's id. None while that is still to be done.
    measured: HashMap<String, Option<u64>>,
    stop_measuring: Arc<AtomicBool>,
    search: String,
    order: Order,
    /// The order of the rows on screen. It only changes on request, so nothing moves under the pointer.
    rows: Vec<usize>,
    step: Step,
}

#[derive(Default)]
enum Step {
    #[default]
    Choosing,
    /// The app's own uninstaller is at work.
    Waiting { app: InstalledApp, watch: Arc<Watch> },
    Searching(InstalledApp),
    Found(Box<Found>),
}

struct Found {
    print: Arc<Footprint>,
    rows: Vec<Row>,
    keep_copy: bool,
    removing: bool,
    /// How the last removal went.
    done: Option<Removed>,
}

struct Row {
    leftover: Leftover,
    on: bool,
}

impl Uninstall {
    /// Something is under way that a restart of the app would cut short.
    pub fn is_busy(&self) -> bool {
        !matches!(self.step, Step::Choosing) && !matches!(&self.step, Step::Found(found) if !found.removing)
    }

    fn size(&self, app: &InstalledApp) -> Option<u64> {
        app.size.or_else(|| self.measured.get(app.source.id()).copied().flatten())
    }

    fn sort(&mut self) {
        let mut rows: Vec<usize> = (0..self.apps.len()).collect();
        rows.sort_by_key(|&i| {
            let app = &self.apps[i];
            let first = match self.order {
                Order::Name => 0,
                Order::Size => u64::MAX - self.size(app).unwrap_or(0),
                Order::Date => u64::from(u32::MAX - app.installed.unwrap_or(0)),
            };
            (app.is_part, first, i) // the apps themselves are sorted by name
        });
        self.rows = rows;
    }
}

fn describe(what: What) -> (&'static str, &'static str) {
    match what {
        What::Program => ("\u{E8B7}", "Program folder"),
        What::Settings => ("\u{E77B}", "Settings and saved data"),
        What::SharedData => ("\u{E77B}", "Data for all users"),
        What::StartMenu => ("\u{E8B7}", "Start menu folder"),
        What::Shortcuts => ("\u{E71B}", "Shortcuts"),
        What::CrashDumps => ("\u{EBE8}", "Crash reports"),
        What::ListEntry => ("\u{E71D}", "Place on the list of installed apps"),
        What::Registry => ("\u{E713}", "Settings in the registry"),
        What::Startup => ("\u{E7E8}", "Startup entries"),
        What::Links => ("\u{E71B}", "File types, links and menu entries"),
        What::Service => ("\u{E912}", "Windows service"),
        What::Task => ("\u{E823}", "Scheduled task"),
        What::Firewall => ("\u{EA18}", "Firewall rules"),
        What::Notes => (WINDOWS_SYMBOL, "Windows' own notes about the app"),
    }
}

impl Row {
    /// One short line, for the question before removing. The places are on the page behind it.
    fn summary(&self) -> String {
        let what = describe(self.leftover.what).1;
        match self.leftover.traces.len() {
            _ if self.leftover.size > 0 => format!("•  {what} ({})", format::size(self.leftover.size)),
            1 => format!("•  {what}"),
            n => format!("•  {what} ({n} entries)"),
        }
    }

    fn detail(&self) -> String {
        let first = self.leftover.traces.first().map(Trace::place).unwrap_or_default();
        match self.leftover.traces.len() {
            1 => first,
            n => format!("{n} entries, such as {}", first.rsplit('\\').next().unwrap_or_default()),
        }
    }
}

/// How many apps the picture shows at most.
const PLANETS: usize = 26;

impl App {
    pub(super) fn load_apps(&mut self) {
        let places = self.pc.places.clone();
        self.uninstall.version += 1;
        let version = self.uninstall.version;
        self.spawn(move || places.apps(), move |app, list| {
            let page = &mut app.uninstall;
            if page.version != version {
                return;
            }
            page.apps = list;
            page.loaded = true;
            page.sort();
            app.measure_apps();
        });
    }

    /// Many games don't say how big they are. Their folders are measured one after the other, away from the window.
    fn measure_apps(&mut self) {
        let page = &mut self.uninstall;
        page.stop_measuring.store(true, Relaxed);
        page.stop_measuring = Default::default();
        let stop = page.stop_measuring.clone();
        let known = |app: &&InstalledApp| app.size.is_some() || page.measured.get(app.source.id()).is_some_and(Option::is_some);
        let list: Vec<(String, std::path::PathBuf)> =
            page.apps.iter().filter(|a| !known(a)).filter_map(|a| Some((a.source.id().to_owned(), a.folder.clone()?))).collect();
        for (id, _) in &list {
            page.measured.insert(id.clone(), None);
        }
        self.measure_next(list, stop);
    }

    fn measure_next(&self, mut list: Vec<(String, std::path::PathBuf)>, stop: Arc<AtomicBool>) {
        let Some((id, folder)) = list.pop() else { return };
        self.spawn(move || files::folder_size(&folder), move |app, size| {
            if stop.load(Relaxed) {
                return;
            }
            app.uninstall.measured.insert(id, Some(size));
            if list.is_empty() && app.uninstall.order == Order::Size && !app.uninstall.rows_are_pointed_at(&app.ctx) {
                app.uninstall.sort();
            }
            app.measure_next(list, stop);
        });
    }

    fn ask_to_uninstall(&mut self, index: usize) {
        let app = self.uninstall.apps[index].clone();
        let mut text = match app.source {
            Source::Store { .. } => "Windows removes the app and everything it saved on this PC. After that you see whether anything is left.".to_owned(),
            Source::Desktop { .. } => {
                "This starts the app's own uninstaller, so follow its steps. After that you see what it left behind, and choose what goes. Close the app first if it is open.".into()
            }
        };
        // Steam's uninstaller, for one, takes all games with it.
        let folder = app.folder.as_deref();
        let within: Vec<&str> = self.uninstall.apps.iter()
            .filter(|other| other.source != app.source && other.folder.as_deref().zip(folder).is_some_and(|(theirs, ours)| theirs != ours && theirs.starts_with(ours)))
            .map(|other| other.name.as_str()).collect();
        if let Some(first) = within.first() {
            text += &match within.len() {
                1 => format!("\n\n{first} is inside its folder, and will probably be removed too."),
                n => format!("\n\n{n} other apps on the list are inside its folder, such as {first}. They will probably be removed too."),
            };
        }
        if app.is_part {
            text += "\n\nOther apps may need this part, and could stop working without it.";
        }
        self.ask(format!("Uninstall {}?", app.name), text, "Uninstall", "Cancel", |this, yes| {
            if yes && !this.uninstall.is_busy() {
                this.start_uninstall(app);
            }
        });
    }

    fn start_uninstall(&mut self, app: InstalledApp) {
        self.uninstall.stop_measuring.store(true, Relaxed); // it would hold on to the app's folder
        let watch = Arc::new(Watch::default());
        self.uninstall.step = Step::Waiting { app: app.clone(), watch: watch.clone() };
        let places = self.pc.places.clone();
        self.spawn(
            move || {
                let print = Arc::new(Footprint::new(&places, &app));
                (apps::uninstall(&app, &watch), print, app)
            },
            |this, (ending, print, app)| {
                match ending {
                    Ok(Ending::Gone) => return this.search_leftovers(print, None, true),
                    Ok(Ending::Stopped) => {}
                    Ok(Ending::NoUninstaller) => {
                        let text = "Its uninstaller is not on this PC any more, so the app can't remove itself. PC Tune-Up can look for everything that belongs to it, and you choose what goes.";
                        this.ask(format!("{} has no uninstaller", app.name), text, "Look for it", "Cancel", |this, yes| {
                            if yes {
                                this.search_leftovers(print, None, true);
                            }
                        });
                    }
                    Err(why) => this.tell(format!("Windows could not uninstall {}. {why}", app.name)),
                }
                this.uninstall.step = Step::Choosing;
                this.load_apps();
            },
        );
    }

    fn search_leftovers(&mut self, print: Arc<Footprint>, done: Option<Removed>, keep_copy: bool) {
        self.uninstall.step = Step::Searching(print.app.clone());
        self.uninstall.search.clear(); // it names the app that is gone, so the list would look empty afterwards
        let places = self.pc.places.clone();
        self.spawn(move || (print.find_leftovers(&places), print), move |app, (found, print)| {
            let rows = found.into_iter().map(|leftover| Row { on: leftover.sure && done.is_none(), leftover }).collect();
            app.uninstall.step = Step::Found(Box::new(Found { print, rows, keep_copy, removing: false, done }));
            app.load_apps();
            app.load_startup();
        });
    }

    pub(super) fn stop_waiting(&mut self) {
        if let Step::Waiting { watch, .. } = &self.uninstall.step {
            watch.stop.store(true, Relaxed);
        }
        self.uninstall.stop_measuring.store(true, Relaxed);
    }

    fn ask_to_remove(&mut self) {
        let Step::Found(found) = &self.uninstall.step else { return };
        let chosen: Vec<&Row> = found.rows.iter().filter(|r| r.on).collect();
        if chosen.is_empty() || found.removing {
            return;
        }
        const SHOWN: usize = 7;
        let mut lines: Vec<String> = chosen.iter().take(SHOWN).map(|r| r.summary()).collect();
        if chosen.len() > SHOWN {
            lines.push(format!("•  and {} more", chosen.len() - SHOWN));
        }
        let has_data = chosen.iter().any(|r| matches!(r.leftover.what, What::Settings | What::SharedData));
        let data = if has_data { "This includes what the app saved, such as settings, sign-ins or game progress.\n\n" } else { "" };
        let after = if found.keep_copy {
            "Files go to the Recycle Bin, and registry entries are saved to a file first, so you can bring them back."
        } else {
            "Everything is deleted for good. This can't be undone."
        };
        let title = format!("Remove what is left of {}?", found.print.app.name);
        let yes = if found.keep_copy { "Remove" } else { "Delete for good" };
        self.ask(title, format!("{}\n\n{data}{after}", lines.join("\n")), yes, "Cancel", |app, yes| {
            if yes {
                app.remove_chosen();
            }
        });
    }

    fn remove_chosen(&mut self) {
        let Step::Found(found) = &mut self.uninstall.step else { return };
        if found.removing {
            return;
        }
        found.removing = true;
        let (print, keep_copy) = (found.print.clone(), found.keep_copy);
        let traces: Vec<Trace> = found.rows.iter().filter(|r| r.on).flat_map(|r| r.leftover.traces.clone()).collect();
        let bytes: u64 = found.rows.iter().filter(|r| r.on).map(|r| r.leftover.size).sum();
        let places = self.pc.places.clone();
        self.spawn(
            move || (remove::remove(&places, &print.app, &traces, keep_copy), print),
            move |app, (result, print)| match result {
                Ok(done) => {
                    if app.animate && done.left == 0 && !keep_copy && bytes >= 1 << 20 {
                        app.tide = Some(Tide::new(format!("{} freed", format::size(bytes))));
                    }
                    app.search_leftovers(print, Some(done), keep_copy);
                }
                Err(why) => {
                    if let Step::Found(found) = &mut app.uninstall.step {
                        found.removing = false;
                    }
                    app.tell(why);
                }
            },
        );
    }

    pub(super) fn show_uninstall(&mut self, ui: &mut Ui) {
        match &self.uninstall.step {
            Step::Choosing => self.show_apps(ui),
            Step::Waiting { .. } | Step::Searching(_) => self.show_waiting(ui),
            Step::Found(_) => self.show_leftovers(ui),
        }
    }

    // ---- The list --------------------------------------------------------------------------

    fn show_apps(&mut self, ui: &mut Ui) {
        const SIZE: f32 = 90.0;
        const DATE: f32 = 110.0;
        const ROW: f32 = 40.0;
        let t = theme(ui);
        let wanted = self.uninstall.search.trim().to_lowercase();
        let matches = |app: &InstalledApp| {
            wanted.is_empty() || app.name.to_lowercase().contains(&wanted) || app.publisher.as_ref().is_some_and(|p| p.to_lowercase().contains(&wanted))
        };
        // The biggest ones become planets.
        let page = &self.uninstall;
        let mut big: Vec<(u64, &InstalledApp)> = page.apps.iter().filter(|a| !a.is_part && matches(a)).map(|a| (page.size(a).unwrap_or(0), a)).collect();
        big.sort_by_key(|(bytes, _)| std::cmp::Reverse(*bytes));
        big.truncate(PLANETS);
        let largest = big.first().map_or(1, |b| b.0.max(1));
        let sizes = big.iter().map(|(bytes, _)| (((*bytes as f64 / largest as f64).powf(0.24) as f32).max(0.2) * 20.0).ceil() / 20.0);
        self.scene.show_stage(ui, &Stage {
            title: "Uninstall apps",
            lead: "Runs the app's own uninstaller, then finds the files, settings and registry entries left behind.",
            news: "",
            picture: Picture::new(Subject::Planets).parts(sizes),
            margin: w::SCROLL_MARGIN,
        }, |i| big.get(i).map(|(bytes, app)| if *bytes > 0 { format!("{}, {}", app.name, format::size(*bytes)) } else { app.name.clone() }));

        let button = w::Button::new("Uninstall").size(ui);
        let head = w::shelf(ui, w::TEXT_BOX_HEIGHT + 16.0);
        let right = head.right();
        let (size_at, date_at) = (right - button.x - 24.0, right - button.x - 24.0 - SIZE);
        let search = Rect::from_min_size(pos2(head.left() - 12.0, head.center().y - w::TEXT_BOX_HEIGHT / 2.0), vec2(240.0, w::TEXT_BOX_HEIGHT));
        let edited = w::text_box(ui, search, &mut self.uninstall.search, "Find an app");
        if self.uninstall.search.is_empty() && !edited.has_focus() {
            let hint = w::one_line(ui, "Find an app", w::BODY, t.muted, 200.0);
            ui.painter().galley(pos2(search.left() + 9.0, search.center().y - hint.size().y / 2.0), hint, t.muted);
        }
        let mut order = self.uninstall.order;
        for (anchor, x, text, its) in [
            (Align2::LEFT_CENTER, search.right() + 24.0, "Name", Order::Name), (Align2::RIGHT_CENTER, date_at, "Installed", Order::Date), (Align2::RIGHT_CENTER, size_at, "Size", Order::Size),
        ] {
            if w::column_head(ui, anchor, pos2(x, head.center().y), text, order == its) {
                order = its;
            }
        }
        if order != self.uninstall.order {
            self.uninstall.order = order;
            self.uninstall.sort();
        }

        let wanted = self.uninstall.search.trim().to_lowercase();
        let matches = |app: &InstalledApp| {
            wanted.is_empty() || app.name.to_lowercase().contains(&wanted) || app.publisher.as_ref().is_some_and(|p| p.to_lowercase().contains(&wanted))
        };
        let (mut chosen, mut open_settings) = (None, false);
        w::scroll(ui, "apps", |ui| {
            let page = &self.uninstall;
            let icons = &mut self.icons;
            let mut show = |ui: &mut Ui, rows: &[usize]| {
                w::list(ui, |ui| {
                    for (at, &i) in rows.iter().enumerate() {
                        let app = &page.apps[i];
                        let area = w::row(ui, at == 0, 10.0, ROW);
                        if !ui.is_rect_visible(area) {
                            continue; // there can be hundreds
                        }
                        let middle = area.center().y;
                        w::tile(ui, icons, area.left(), middle, app.icon.as_deref(), APP_SYMBOL);
                        let origin = if matches!(app.source, Source::Store { .. }) { Some("Microsoft Store") } else { None };
                        let facts = [app.publisher.as_deref(), app.version.as_deref(), origin];
                        let facts = facts.into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
                        let facts = if app.is_gone { "Its files are already gone. Only this entry is left" } else if facts.is_empty() { "No further details" } else { &facts };
                        let stack = w::Stack::compact(ui, &app.name, facts, date_at - DATE - area.left() - 60.0);
                        let text = stack.show(ui, area.left() + 44.0, middle);
                        if let Some(folder) = &app.folder {
                            ui.interact(text, ui.scope_id().with(("folder", i)), egui::Sense::hover()).on_hover_text(folder.to_string_lossy());
                        }
                        let date = w::one_line(ui, &app.date().unwrap_or_default(), w::SMALL, t.muted, DATE);
                        w::put(ui, Align2::RIGHT_CENTER, pos2(date_at, middle), date);
                        if let Some(bytes) = page.size(app) {
                            let size = w::one_line(ui, &format::size(bytes), w::FIGURE, t.ink, SIZE);
                            w::amount(ui, pos2(size_at, middle), size, bytes as f32 / largest as f32, t.data);
                        } else if page.measured.get(app.source.id()) == Some(&None) {
                            let text = w::one_line(ui, "Measuring", w::SMALL, t.muted, SIZE);
                            w::put(ui, Align2::RIGHT_CENTER, pos2(size_at, middle), text);
                        }
                        let button = w::Button::new("Uninstall").name(format!("Uninstall {}", app.name));
                        if ui.push_id(i, |ui| button.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked()).inner {
                            chosen = Some(i);
                        }
                    }
                });
            };
            let shown = |part: bool| page.rows.iter().copied().filter(|&i| page.apps[i].is_part == part && matches(&page.apps[i])).collect::<Vec<_>>();
            let (apps, parts) = (shown(false), shown(true));
            if !apps.is_empty() {
                show(ui, &apps);
            } else if parts.is_empty() {
                let (name, detail) = match page.loaded {
                    false => ("Reading the list of installed apps", "This takes a moment."),
                    true if wanted.is_empty() => ("No apps found", "Nothing on this PC says it can be uninstalled."),
                    true => ("No app matches", "Try a part of its name or of its maker's name."),
                };
                w::list(ui, |ui| w::text_row(ui, true, APP_SYMBOL, name, detail));
            }
            if !parts.is_empty() {
                w::section(ui, "Parts that other apps need", 28.0, 2.0);
                w::paragraph(ui, "Drivers and runtimes. Leave these alone unless you know that nothing uses them.", w::LEAD_SMALL, t.muted, w::READING_WIDTH);
                ui.add_space(12.0);
                show(ui, &parts);
            }
            ui.add_space(16.0);
            open_settings = w::footnote(ui, "Parts of Windows that can't be uninstalled are not on this list.", "Open Windows settings");
            ui.add_space(24.0);
        });
        if let Some(index) = chosen {
            self.ask_to_uninstall(index);
        }
        if open_settings {
            self.open("ms-settings:appsfeatures", "");
        }
    }

    // ---- While it runs ---------------------------------------------------------------------

    fn show_waiting(&mut self, ui: &mut Ui) {
        let (app, watch) = match &self.uninstall.step {
            Step::Waiting { app, watch } => (app, Some(watch)),
            Step::Searching(app) => (app, None),
            _ => return,
        };
        let (title, lead, name, detail) = match watch {
            None => (
                format!("Looking for what is left of {}", app.name), "In program folders, app data, shortcuts, the registry, services, scheduled tasks and the firewall.",
                "Searching", "This takes a few seconds.",
            ),
            Some(watch) if watch.closed.load(Relaxed) => (
                format!("Uninstalling {}", app.name), "This page goes on by itself when the app is gone.",
                "The app is still on this PC", "If its uninstaller is still open, finish it. If you cancelled it, choose Stop waiting.",
            ),
            Some(_) if matches!(app.source, Source::Store { .. }) => (
                format!("Uninstalling {}", app.name), "This page goes on by itself when the app is gone.", "Windows is removing the app", "This takes a few seconds.",
            ),
            Some(_) => (
                format!("Uninstalling {}", app.name), "This page goes on by itself when the app is gone.",
                "The app's own uninstaller is open", "Follow its steps. It may be behind this window or in the taskbar.",
            ),
        };
        let picture = Picture::new(Subject::Planets).parts([1.0]).busy(true);
        self.scene.show_stage(ui, &Stage { title: &title, lead, news: "", picture, margin: w::SCROLL_MARGIN }, |_| None);
        let mut stop = false;
        let width = ui.available_width() - w::SCROLL_MARGIN;
        ui.scope(|ui| {
            ui.set_max_width(width);
            w::list(ui, |ui| match watch {
                Some(_) => stop = w::action_row(ui, true, APP_SYMBOL, name, detail, w::Button::new("Stop waiting")),
                None => w::text_row(ui, true, "\u{E721}", name, detail),
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        if stop {
            self.stop_waiting();
        }
    }

    // ---- What is left ----------------------------------------------------------------------

    fn show_leftovers(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        let Step::Found(found) = &mut self.uninstall.step else { return };
        let name = found.print.app.name.clone();
        let is_gone = !found.rows.iter().any(|r| r.leftover.what == What::ListEntry);
        let count = found.rows.len() as u64;
        let (title, lead) = match () {
            _ if count == 0 => (format!("No trace of {name} is left"), "Nothing with its name or in its folder was found in the places where apps keep things."),
            _ if found.done.as_ref().is_some_and(|d| d.refused) => (
                format!("{} of {name} left", format::count(count, "thing")), "These need administrator rights, and Windows was told no when it asked.",
            ),
            _ if found.done.is_some() => (format!("{} of {name} left", format::count(count, "thing")), "These were not ticked, are in use, or are protected."),
            _ if is_gone => (format!("{name} is gone, but left {} behind", format::count(count, "thing")), "Choose what to remove. Things that might belong to another app are not ticked."),
            _ => (format!("{} of {name} found", format::count(count, "thing")), "Choose what to remove. Things that might belong to another app are not ticked."),
        };
        let on = found.rows.iter().filter(|r| r.on).count();
        let share = if count == 0 { 0.0 } else { on as f32 / count as f32 };
        let picture = Picture::new(Subject::Heap).parts([((count as f32 / 16.0).sqrt() * 0.8).clamp(0.05, 1.0)]).shares(share, 0.0).busy(found.removing);
        self.scene.show_stage(ui, &Stage { title: &title, lead, news: "", picture, margin: w::SCROLL_MARGIN }, |_| None);

        const FOOT: f32 = 110.0;
        const VALUE: f32 = 90.0;
        let rest = ui.available_rect_before_wrap();
        let (list, foot) = rest.split_top_bottom_at_y(rest.bottom() - FOOT);
        let (mut show, mut open_saved) = (None, false);
        let saved = found.done.as_ref().and_then(|d| d.saved.clone());
        w::inside(ui, list, "leftovers", |ui| {
            w::scroll(ui, "leftovers", |ui| {
                if found.rows.is_empty() {
                    w::list(ui, |ui| w::text_row(ui, true, "\u{E73E}", "Nothing left to remove", "Windows may keep a few records that name no app, such as its own event log."));
                } else {
                    w::list(ui, |ui| {
                        for (i, row) in found.rows.iter_mut().enumerate() {
                            let (symbol, what) = describe(row.leftover.what);
                            let mut detail = row.detail();
                            if !row.leftover.sure {
                                detail = format!("Might belong to another app. {detail}");
                            }
                            let folder = match &row.leftover.traces[..] {
                                [Trace::Folder(path)] => Some(path.clone()),
                                _ => None,
                            };
                            let button = w::Button::new("Show").size(ui).x;
                            let stack = w::Stack::new(ui, what, &detail, ui.available_width() - 84.0 - 24.0 - VALUE - button);
                            let area = w::row(ui, i == 0, 12.0, stack.height().max(30.0));
                            let middle = area.center().y;
                            if ui.push_id(i, |ui| w::tick_box(ui, area.left(), middle, row.on, !found.removing, &format!("{what}: {detail}"))).inner {
                                row.on = !row.on;
                            }
                            w::sign(ui, area.left() + 38.0, middle, symbol);
                            let text = stack.show(ui, area.left() + 84.0, middle);
                            if row.leftover.traces.len() > 1 {
                                let all = row.leftover.traces.iter().take(30).map(Trace::place).collect::<Vec<_>>().join("\n");
                                ui.interact(text, ui.scope_id().with(("all", i)), egui::Sense::hover()).on_hover_text(all);
                            }
                            if row.leftover.size > 0 {
                                let size = w::one_line(ui, &format::size(row.leftover.size), w::FIGURE, t.ink, VALUE);
                                w::put(ui, Align2::RIGHT_CENTER, pos2(area.right() - button - 16.0, middle), size);
                            }
                            if let Some(folder) = folder {
                                let button = w::Button::new("Show").name(format!("Show {}", folder.display()));
                                if button.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked() {
                                    show = Some(folder);
                                }
                            }
                        }
                    });
                }
                if saved.is_some() {
                    ui.add_space(16.0);
                    open_saved = w::footnote(ui, "Removed files are in the Recycle Bin. Open the saved registry file to put its entries back.", "Show saved file");
                }
                ui.add_space(20.0);
            });
        });

        let strip = Rect::from_min_max(pos2(foot.left(), foot.top() + 6.0), pos2(foot.right() - w::SCROLL_MARGIN, foot.bottom() - 20.0));
        let (mut back, mut go) = (false, false);
        w::board(ui, strip, "strip", |ui| {
            let middle = strip.center().y;
            let left = strip.left() + 20.0;
            if found.rows.is_empty() {
                back = w::Button::primary("Done").show(ui, Align2::RIGHT_CENTER, pos2(strip.right() - 20.0, middle)).clicked();
                let news = found.done.as_ref().map_or_else(|| format!("{name} removed everything itself."), |d| format!("{} removed.", format::count(d.gone as u64, "item")));
                let news = w::one_line(ui, &news, w::TOTAL, t.ink, strip.width() - 160.0);
                let news = w::put(ui, Align2::LEFT_CENTER, pos2(left, middle), news);
                w::announce(&news);
                return;
            }
            let chosen = found.rows.iter().filter(|r| r.on);
            let (number, bytes) = chosen.fold((0, 0), |(n, b), r| (n + 1, b + r.leftover.size));
            let button = w::Button::primary("Remove leftovers").enabled(number > 0 && !found.removing).show(ui, Align2::RIGHT_CENTER, pos2(strip.right() - 20.0, middle));
            go = button.clicked();
            let leave = w::Button::new("Leave the rest").tall().enabled(!found.removing).show(ui, Align2::RIGHT_CENTER, pos2(button.rect.left() - 10.0, middle));
            back = leave.clicked();
            let width = leave.rect.left() - left - 24.0;
            let total = match () {
                _ if found.removing => "Removing...".into(),
                _ if number == 0 => "Nothing selected".into(),
                _ if bytes == 0 => format!("{} selected", format::count(number, "thing")),
                _ => format!("{} selected, {}", format::count(number, "thing"), format::size(bytes)),
            };
            let total = w::one_line(ui, &total, w::TOTAL, t.ink, width);
            w::put(ui, Align2::LEFT_TOP, pos2(left, strip.top() + 14.0), total);
            let line = strip.bottom() - 25.0;
            if w::tick_box(ui, left, line, found.keep_copy, !found.removing, "Keep a way back") {
                found.keep_copy = !found.keep_copy;
            }
            let hint = if found.keep_copy { "Keep a way back (Recycle Bin, saved entries)" } else { "Keep a way back (now it's gone for good)" };
            let hint = w::one_line(ui, hint, w::SMALL, t.muted, width - 30.0);
            w::put(ui, Align2::LEFT_CENTER, pos2(left + 30.0, line), hint);
        });

        if go {
            self.ask_to_remove();
        }
        if back {
            self.uninstall.step = Step::Choosing;
            self.load_apps();
        }
        if let Some(folder) = show.or(saved.filter(|_| open_saved)) {
            self.open(&folder.to_string_lossy(), "");
        }
    }
}

impl Uninstall {
    /// Rows must not move while someone is about to click one.
    fn rows_are_pointed_at(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| i.pointer.has_pointer())
    }
}
