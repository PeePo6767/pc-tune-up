//! The window: the menu on the left, one page on the right, and questions on top.

mod animals;
mod care;
mod chart;
mod checks;
mod cleanup;
mod dots;
mod gaming;
mod icons;
mod large;
mod network;
mod overview;
mod pet;
mod pictures;
mod report;
mod running;
mod scene;
mod settings;
mod speed;
mod startup;
mod theme;
mod themes;
mod tide;
mod uninstall;
mod widgets;

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::Frame as WindowFrame;
use egui::{Align2, Color32, Context, CornerRadius, Frame, Id, Margin, Modal, Rect, Stroke, StrokeKind, Ui, ViewportCommand, pos2, vec2};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};

use crate::advisor::Page;
use crate::monitor::CardLoad;
use crate::services::{Checkup, Reading, Services};
use crate::system::{RunningApp, Vitals};
use crate::win::{self, Started};
use chart::History;
use icons::Icons;
use theme::Look;
use scene::Scene;
use tide::Tide;
use widgets as w;

const SAMPLE_EVERY: Duration = Duration::from_secs(2);
const SAMPLE_DURING_GAMES: Duration = Duration::from_secs(5);
const SIDEBAR: f32 = 200.0;

/// Symbols from the Windows icon font, for rows without a real icon.
const WINDOWS_SYMBOL: &str = "\u{E770}";
const MISSING_SYMBOL: &str = "\u{E7BA}";
const FILE_SYMBOL: &str = "\u{E8A5}";

/// Page, symbol, name, and the distance to the next one.
const MENU: [(Page, &str, &str, f32); 11] = [
    (Page::Overview, "\u{EC4A}", "Overview", 14.0),
    (Page::Cleanup, "\u{E74D}", "Cleanup", 2.0),
    (Page::Large, "\u{E8B7}", "Large files", 2.0),
    (Page::Care, "\u{EDA2}", "Drive care", 14.0),
    (Page::Uninstall, "\u{ECAA}", "Uninstall apps", 2.0),
    (Page::Startup, "\u{E7E8}", "Startup apps", 2.0),
    (Page::Running, "\u{E71D}", "Running apps", 14.0),
    (Page::Gaming, "\u{E7FC}", "Gaming", 2.0),
    (Page::Network, "\u{E774}", "Network", 2.0),
    (Page::Settings, "\u{E713}", "Speed settings", 14.0),
    (Page::Themes, "\u{E790}", "Themes", 0.0),
];

/// What to do in the window once work in the background is finished.
type Then = Box<dyn FnOnce(&mut App) + Send>;
type Job = Box<dyn FnOnce() + Send>;
/// What to do with the answer to a question: true is yes.
type Answer = Box<dyn FnOnce(&mut App, bool)>;

pub struct App {
    pc: Services,
    ctx: Context,
    finished: Receiver<Then>,
    finish: Sender<Then>,
    changes: Sender<Job>,
    dialogs: VecDeque<Dialog>,
    icons: Icons,
    elevated: bool,
    window: isize,

    page: Page,
    page_since: Instant,
    animate: bool,

    vitals: Option<Vitals>,
    apps: Vec<RunningApp>,
    memory: History,
    processor: History,
    cpu: f64,
    card: Option<CardLoad>,
    sampling: bool,
    next_sample: Instant,
    checkup: Option<Checkup>,
    look: Look,
    /// Whether the theme that has both is dark.
    dark: bool,
    /// The picture at the top of each page, and the animal in it.
    scene: Scene,
    tide: Option<Tide>,

    cleanup: cleanup::Cleanup,
    large: large::Large,
    care: care::Care,
    uninstall: uninstall::Uninstall,
    startup: startup::Startup,
    running: running::Running,
    gaming: gaming::Gaming,
    network: network::Network,
    settings: settings::Settings,
}

/// A question or a message on top of the window.
struct Dialog {
    title: String,
    text: String,
    /// None when there is nothing to decide.
    yes: Option<&'static str>,
    no: &'static str,
    then: Answer,
    shown: bool,
}

impl App {
    /// `dark`: None follows the Windows app theme. Only one theme has both. Returns None when Windows has no usable fonts.
    pub fn new(ctx: &Context, dark: Option<bool>, pc: Services) -> Option<Self> {
        let (look, dark) = (Look::read(&pc.look), dark.unwrap_or_else(crate::settings::windows_is_dark));
        if !theme::apply(ctx, look.theme(dark)) {
            return None;
        }
        let diary = pc.diary.clone();
        let (finish, finished) = channel();
        let (changes, waiting) = channel::<Job>();
        std::thread::spawn(move || waiting.into_iter().for_each(|job| job()));
        let mut app = Self {
            cleanup: cleanup::Cleanup::new(&pc.clean_targets),
            pc,
            ctx: ctx.clone(),
            finished,
            finish,
            changes,
            dialogs: VecDeque::new(),
            icons: Icons::new(ctx.clone()),
            elevated: win::is_elevated(),
            window: 0,
            page: Page::Overview,
            page_since: Instant::now() - Duration::from_secs(1),
            animate: crate::settings::animations_on(),
            vitals: None,
            apps: Vec::new(),
            memory: History::with_top(1.0),
            processor: History::with_top(1.0),
            cpu: 0.0,
            card: None,
            sampling: false,
            next_sample: Instant::now(),
            checkup: None,
            look,
            dark,
            scene: Default::default(),
            tide: None,
            large: Default::default(),
            care: Default::default(),
            uninstall: Default::default(),
            startup: Default::default(),
            running: Default::default(),
            gaming: gaming::Gaming::new(&diary),
            network: Default::default(),
            settings: Default::default(),
        };
        app.load_startup();
        app.load_checkup();
        app.scan();
        app.start_gaming();
        Some(app)
    }

    /// Makes the title bar part of the window. Windows 10 ignores the color and keeps its own.
    pub fn adopt_window(&mut self, window: isize) {
        self.window = window;
        win::set_window_icon(window);
        self.color_title_bar();
    }

    fn color_title_bar(&self) {
        let window = self.window;
        if window == 0 {
            return;
        }
        let t = theme::current(&self.ctx);
        let (dark, frame) = (t.dark, t.frame);
        let color = u32::from_le_bytes([frame.r(), frame.g(), frame.b(), 0]);
        let set = |attribute: DWMWINDOWATTRIBUTE, value: u32| {
            // SAFETY: the window belongs to this app, and both attributes are four bytes long.
            unsafe { let _ = DwmSetWindowAttribute(HWND(window as *mut _), attribute, (&raw const value).cast(), 4); }
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
        set(DWMWA_CAPTION_COLOR, color);
    }

    // ---- Work in the background ------------------------------------------------------------

    /// Runs `work` without holding up the window, then hands its result to `then`, back in the window.
    fn spawn<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        std::thread::spawn(self.job(work, then));
    }

    /// The same for changes to Windows, one after the other, so quick clicks can't overtake each other.
    fn spawn_in_order<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        let _ = self.changes.send(Box::new(self.job(work, then)));
    }

    fn job<T: Send + 'static>(
        &self, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static,
    ) -> impl FnOnce() + Send + 'static {
        let (finish, ctx) = (self.finish.clone(), self.ctx.clone());
        move || {
            let result = work();
            let _ = finish.send(Box::new(move |app: &mut App| then(app, result)));
            ctx.request_repaint();
        }
    }

    /// Called before every frame, and also while the window is hidden.
    pub fn tick(&mut self) {
        while let Ok(then) = self.finished.try_recv() {
            then(self);
        }
        let now = Instant::now();
        if now >= self.next_sample {
            let is_minimized = crate::settings::is_minimized(self.window);
            // During a game, this app is background work as well.
            let is_playing = self.gaming.status.game.is_some() && !self.gaming.status.ending;
            let is_away = is_playing && (is_minimized || !self.ctx.input(|i| i.focused));
            self.next_sample = now + if is_away { SAMPLE_DURING_GAMES } else { SAMPLE_EVERY };
            if !is_minimized || self.gaming.is_watching() {
                self.sample();
                if self.page == Page::Network {
                    self.sample_network();
                }
            }
        }
        self.ctx.request_repaint_after(self.next_sample.saturating_duration_since(now));
    }

    fn sample(&mut self) {
        if !self.sampling {
            self.sampling = true;
            self.sample_then(|app| app.sampling = false);
        }
    }

    /// Looks at the PC again, whatever else is going on, and then runs `then`.
    fn sample_then(&self, then: impl FnOnce(&mut App) + Send + 'static) {
        let (read, boost) = (self.pc.read.clone(), self.pc.boost.clone());
        self.spawn(move || {
            let reading = read();
            let status = boost.update(&reading.apps);
            (reading, status)
        }, |app, (reading, status)| {
            app.show_reading(reading);
            app.show_boost(status);
            then(app);
        });
    }

    /// Shows one look at the PC and adds it to the charts.
    pub fn show_reading(&mut self, reading: Reading) {
        self.memory.add(Some(reading.vitals.memory_used_share()));
        self.processor.add(Some(reading.cpu));
        self.cpu = reading.cpu;
        self.card = reading.card;
        self.vitals = Some(reading.vitals);
        self.apps = reading.apps;
        self.update_running(false);
    }

    /// Whether something is still on its way that will change the picture.
    pub fn is_settling(&self) -> bool {
        self.scene.moving || self.icons.is_loading() || self.cleanup.found().is_none() || self.vitals.is_none() || self.checkup.is_none()
    }

    // ---- Moving around ---------------------------------------------------------------------

    pub fn go(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.page = page;
        self.page_since = Instant::now();
        match page {
            Page::Uninstall => self.load_apps(),
            Page::Startup => self.load_startup(),
            Page::Settings => self.load_settings(),
            Page::Running => self.update_running(true),
            Page::Gaming => self.open_gaming(),
            Page::Network => self.open_network(),
            Page::Cleanup => self.scan(),
            Page::Large => self.open_large(),
            Page::Care => self.load_checkup(),
            Page::Overview | Page::Themes => {}
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let window = ui.max_rect();
        let t = theme::theme(ui);
        ui.painter().rect_filled(window, 0.0, t.frame);
        let (left, right) = window.split_left_right_at_x(window.left() + SIDEBAR);
        // The outline runs along the menu and the title bar. Its other two sides are outside the window.
        let sheet = Rect::from_min_max(right.min, right.max + vec2(2.0, 2.0));
        ui.painter().rect(sheet, CornerRadius { nw: 10, ..CornerRadius::ZERO }, t.bg, Stroke::new(1.0, t.line), StrokeKind::Inside);
        self.scene.tick(ui, self.animate);
        self.scene.show_specks(ui, window);

        let menu = Rect::from_min_max(pos2(left.left() + 10.0, left.top() + 10.0), pos2(left.right() - 10.0, left.bottom() - 14.0));
        w::inside(ui, menu, "menu", |ui| self.show_menu(ui));

        let page = Rect::from_min_max(pos2(right.left() + 28.0, right.top() + 20.0), pos2(right.right() - 8.0, right.bottom()));
        w::inside(ui, page, MENU.iter().find(|m| m.0 == self.page).map_or("", |m| m.2), |ui| {
            self.fade_in(ui);
            match self.page {
                Page::Overview => self.show_overview(ui),
                Page::Cleanup => self.show_cleanup(ui),
                Page::Large => self.show_large(ui),
                Page::Care => self.show_care(ui),
                Page::Uninstall => self.show_uninstall(ui),
                Page::Startup => self.show_startup(ui),
                Page::Running => self.show_running(ui),
                Page::Gaming => self.show_gaming(ui),
                Page::Network => self.show_network(ui),
                Page::Settings => self.show_settings(ui),
                Page::Themes => self.show_themes(ui),
            }
        });
        if self.dialogs.is_empty() {
            self.scene.show_pet(ui, right);
        }
        self.scene.ask_for_next_frame(ui);
        if self.tide.as_mut().is_some_and(|tide| !tide.show(ui.ctx())) {
            self.tide = None;
        }
        self.show_dialog();
    }

    fn fade_in(&self, ui: &mut Ui) {
        const SECONDS: f32 = 0.14;
        let age = self.page_since.elapsed().as_secs_f32();
        if self.animate && age < SECONDS {
            ui.set_opacity(0.2 + 0.8 * age / SECONDS);
            ui.ctx().request_repaint();
        }
    }

    fn show_menu(&mut self, ui: &mut Ui) {
        let t = theme::theme(ui);
        for (page, symbol, name, below) in MENU {
            let rect = w::block(ui, 34.0);
            if w::menu_item(ui, rect, symbol, name, page == self.page) {
                self.go(page);
            }
            ui.add_space(below);
        }
        let foot = ui.max_rect();
        let (left, width) = (foot.left() + 4.0, foot.width() - 8.0);
        if self.elevated {
            let note = w::wrapped(ui, "Running as administrator.", w::SMALL, t.muted, width);
            w::put(ui, Align2::LEFT_BOTTOM, pos2(left, foot.bottom()), note);
            return;
        }
        let button = w::Button::new("Restart as admin").symbol("\u{EA18}");
        let height = button.size(ui).y;
        if button.show(ui, Align2::LEFT_BOTTOM, pos2(left, foot.bottom())).clicked() {
            self.restart_as_admin();
        }
        let note = w::wrapped(ui, "Some system files and startup apps need administrator rights.", w::SMALL, t.muted, width);
        w::put(ui, Align2::LEFT_BOTTOM, pos2(left, foot.bottom() - height - 12.0), note);
    }

    fn restart_as_admin(&mut self) {
        if self.cleanup.is_cleaning() {
            self.tell("Wait for the cleanup to finish first.");
            return;
        }
        if self.uninstall.is_busy() {
            self.tell("Finish uninstalling first.");
            return;
        }
        match win::start_as_admin("") {
            Ok(Started::Yes(_)) => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            Ok(Started::Refused) => {}
            Err(why) => self.tell(format!("Windows could not restart the app. {why}")),
        }
    }

    fn open(&mut self, file: &str, arguments: &str) {
        if let Err(why) = win::open(file, arguments) {
            self.tell(format!("Windows could not open that. {why}"));
        }
    }

    // ---- Questions -------------------------------------------------------------------------

    /// Asks before something that is hard to undo. `no` is the safe answer, and what Esc means.
    fn ask(&mut self, title: impl Into<String>, text: impl Into<String>, yes: &'static str, no: &'static str, then: impl FnOnce(&mut App, bool) + 'static) {
        self.dialogs.push_back(Dialog { title: title.into(), text: text.into(), yes: Some(yes), no, then: Box::new(then), shown: false });
        self.ctx.request_repaint();
    }

    fn tell(&mut self, text: impl Into<String>) {
        let then = Box::new(|_: &mut App, _| {});
        self.dialogs.push_back(Dialog { title: "PC Tune-Up".into(), text: text.into(), yes: None, no: "OK", then, shown: false });
        self.ctx.request_repaint();
    }

    fn show_dialog(&mut self) {
        let Some(dialog) = self.dialogs.front_mut() else { return };
        let ctx = self.ctx.clone();
        let t = theme::current(&ctx);
        let frame = Frame::NONE.fill(t.surface).stroke(Stroke::new(1.0, t.chosen_edge)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(22));
        let mut answer = None;
        let shown = Modal::new(Id::unique("question")).frame(frame).backdrop_color(Color32::from_rgba_unmultiplied(2, 6, 5, 170)).show(&ctx, |ui| {
            ui.set_width(440.0);
            w::announce(&w::paragraph(ui, &dialog.title, w::SECTION, t.ink, f32::INFINITY));
            ui.add_space(10.0);
            w::announce(&w::paragraph(ui, &dialog.text, w::LEAD, t.ink, f32::INFINITY));
            ui.add_space(22.0);

            let row = w::block(ui, w::Button::primary(dialog.no).size(ui).y);
            let no = w::Button::new(dialog.no).tall();
            let mut right = row.right();
            if let Some(yes) = dialog.yes {
                let button = w::Button::primary(yes);
                right -= no.size(ui).x + 10.0;
                if button.show(ui, Align2::RIGHT_CENTER, pos2(right, row.center().y)).clicked() {
                    answer = Some(true);
                }
                right = row.right();
            }
            let no = no.show(ui, Align2::RIGHT_CENTER, pos2(right, row.center().y));
            if !dialog.shown {
                no.request_focus(); // Enter must never confirm by accident
            }
            if no.clicked() {
                answer = Some(false);
            }
        });
        dialog.shown = true;
        if shown.should_close() {
            answer = answer.or(Some(false));
        }
        if let Some(answer) = answer
            && let Some(dialog) = self.dialogs.pop_front()
        {
            (dialog.then)(self, answer);
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, _ctx: &Context, _frame: &mut WindowFrame) {
        self.tick();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut WindowFrame) {
        self.show(ui);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        self.stop_search();
        self.stop_waiting();
        self.pc.boost.close();
        self.gaming.close();
    }
}

/// One measurement: a name, a large figure, its history and a line of detail.
struct Meter<'a> {
    name: &'a str,
    value: &'a str,
    history: &'a History,
    format: fn(f64) -> String,
    detail: &'a str,
    /// It is being measured right now.
    is_active: bool,
}

/// Draws measurements next to each other on one panel.
fn show_meters(ui: &mut Ui, meters: &[Meter]) {
    const SIDE: f32 = 20.0;
    let (name_height, value_height) = (w::one_line(ui, "0", w::SMALL, Color32::WHITE, 99.0).size().y, w::one_line(ui, "0", w::BIG_FIGURE, Color32::WHITE, 99.0).size().y);
    let chart_top = 16.0 + name_height + 1.0 + value_height + 10.0;
    let area = w::block(ui, chart_top + chart::HEIGHT + 10.0 + name_height + 16.0);
    w::board(ui, area, "meters", |ui| {
        let t = theme::theme(ui);
        let width = area.width() / meters.len() as f32;
        for (i, meter) in meters.iter().enumerate() {
            let left = area.left() + i as f32 * width;
            if i > 0 {
                let line = Rect::from_min_size(pos2(left, area.top() + 1.0), vec2(1.0, area.height() - 2.0));
                ui.painter().rect_filled(line, 0.0, t.edge);
            }
            let (left, inner) = (left + SIDE, width - SIDE * 2.0);
            let name = w::one_line(ui, meter.name, w::SMALL, t.muted, inner);
            let name = w::put(ui, Align2::LEFT_TOP, pos2(left, area.top() + 16.0), name);
            if meter.is_active {
                ui.painter().circle_filled(name.rect.right_center() + vec2(10.0, 0.5), 3.5, t.accent);
            }
            let value = w::one_line(ui, meter.value, w::BIG_FIGURE, t.ink, inner);
            w::put(ui, Align2::LEFT_TOP, pos2(left, area.top() + 17.0 + name_height), value);
            let chart = Rect::from_min_size(pos2(left, area.top() + chart_top), vec2(inner, chart::HEIGHT));
            let pointed = meter.history.show(ui, chart, meter.format);
            let detail = w::one_line(ui, pointed.as_deref().unwrap_or(meter.detail), w::SMALL, t.muted, inner);
            w::put(ui, Align2::LEFT_TOP, pos2(left, chart.bottom() + 10.0), detail);
        }
    });
}
