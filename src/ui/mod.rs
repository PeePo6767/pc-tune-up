//! The window: the menu on the left, one page on the right, and questions on top.

mod care;
mod chart;
mod cleanup;
mod icons;
mod large;
mod network;
mod overview;
mod running;
mod settings;
mod startup;
mod theme;
mod widgets;

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::Frame as WindowFrame;
use egui::{Align2, Color32, Context, CornerRadius, Frame, Id, Margin, Modal, Rect, Ui, ViewportCommand, pos2, vec2};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};

use crate::advisor::Page;
use crate::services::{Checkup, Reading, Services};
use crate::system::{RunningApp, Vitals};
use crate::win::{self, Started};
use chart::History;
use icons::Icons;
use widgets as w;

const SAMPLE_EVERY: Duration = Duration::from_secs(2);
const SIDEBAR: f32 = 216.0;

/// Symbols from the Windows icon font, for rows without a real icon.
const WINDOWS_SYMBOL: &str = "\u{E770}";
const MISSING_SYMBOL: &str = "\u{E7BA}";
const FILE_SYMBOL: &str = "\u{E8A5}";

/// Page, symbol, name, and the distance to the next one.
const MENU: [(Page, &str, &str, f32); 8] = [
    (Page::Overview, "\u{EC4A}", "Overview", 16.0),
    (Page::Cleanup, "\u{E74D}", "Cleanup", 2.0),
    (Page::Large, "\u{E8B7}", "Large files", 2.0),
    (Page::Care, "\u{EDA2}", "Drive care", 16.0),
    (Page::Startup, "\u{E7E8}", "Startup apps", 2.0),
    (Page::Running, "\u{E71D}", "Running apps", 16.0),
    (Page::Network, "\u{E774}", "Network", 2.0),
    (Page::Settings, "\u{E713}", "Speed settings", 0.0),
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
    sampling: bool,
    next_sample: Instant,
    checkup: Option<Checkup>,

    cleanup: cleanup::Cleanup,
    large: large::Large,
    care: care::Care,
    startup: startup::Startup,
    running: running::Running,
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
    /// `dark`: None follows the Windows app theme. Returns None when Windows has no usable fonts.
    pub fn new(ctx: &Context, dark: Option<bool>, pc: Services) -> Option<Self> {
        if !theme::apply(ctx, dark.unwrap_or_else(crate::settings::windows_is_dark)) {
            return None;
        }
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
            sampling: false,
            next_sample: Instant::now(),
            checkup: None,
            large: Default::default(),
            care: Default::default(),
            startup: Default::default(),
            running: Default::default(),
            network: Default::default(),
            settings: Default::default(),
        };
        app.load_startup();
        app.load_checkup();
        app.scan();
        Some(app)
    }

    /// Makes the title bar part of the window. Windows 10 ignores the color and keeps its own.
    pub fn adopt_window(&mut self, window: isize) {
        self.window = window;
        win::set_window_icon(window);
        let dark = self.ctx.theme() == egui::Theme::Dark;
        let bg = theme::palette(dark).bg;
        let color = u32::from_le_bytes([bg.r(), bg.g(), bg.b(), 0]);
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
            self.next_sample = now + SAMPLE_EVERY;
            if !crate::settings::is_minimized(self.window) {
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
        let read = self.pc.read.clone();
        self.spawn(move || read(), |app, reading| {
            app.show_reading(reading);
            then(app);
        });
    }

    /// Shows one look at the PC and adds it to the charts.
    pub fn show_reading(&mut self, reading: Reading) {
        self.memory.add(Some(reading.vitals.memory_used_share()));
        self.processor.add(Some(reading.cpu));
        self.cpu = reading.cpu;
        self.vitals = Some(reading.vitals);
        self.apps = reading.apps;
        self.update_running(false);
    }

    /// Whether something is still on its way that will change the picture.
    pub fn is_settling(&self) -> bool {
        self.icons.is_loading() || self.cleanup.found().is_none() || self.vitals.is_none() || self.checkup.is_none()
    }

    // ---- Moving around ---------------------------------------------------------------------

    pub fn go(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.page = page;
        self.page_since = Instant::now();
        match page {
            Page::Startup => self.load_startup(),
            Page::Settings => self.load_settings(),
            Page::Running => self.update_running(true),
            Page::Network => self.open_network(),
            Page::Cleanup => self.scan(),
            Page::Large => self.open_large(),
            Page::Care => self.load_checkup(),
            Page::Overview => {}
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, theme::theme(ui).bg);
        let (left, right) = window.split_left_right_at_x(window.left() + SIDEBAR);

        let menu = Rect::from_min_max(pos2(left.left() + 12.0, left.top() + 16.0), pos2(left.right(), left.bottom() - 20.0));
        w::inside(ui, menu, "menu", |ui| self.show_menu(ui));

        let page = Rect::from_min_max(pos2(right.left() + 28.0, right.top() + 16.0), pos2(right.right() - 8.0, right.bottom()));
        w::inside(ui, page, MENU.iter().find(|m| m.0 == self.page).map_or("", |m| m.2), |ui| {
            self.fade_in(ui);
            match self.page {
                Page::Overview => self.show_overview(ui),
                Page::Cleanup => self.show_cleanup(ui),
                Page::Large => self.show_large(ui),
                Page::Care => self.show_care(ui),
                Page::Startup => self.show_startup(ui),
                Page::Running => self.show_running(ui),
                Page::Network => self.show_network(ui),
                Page::Settings => self.show_settings(ui),
            }
        });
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
            let rect = w::block(ui, 39.0);
            if w::menu_item(ui, rect, symbol, name, page == self.page) {
                self.go(page);
            }
            ui.add_space(below);
        }

        let foot = ui.max_rect();
        let (left, width) = (foot.left() + 8.0, foot.width() - 8.0);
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
        let t = theme::palette(ctx.theme() == egui::Theme::Dark);
        let frame = Frame::NONE.fill(t.surface).stroke(egui::Stroke::new(1.0, t.edge)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(24));
        let mut answer = None;
        let shown = Modal::new(Id::unique("question")).frame(frame).backdrop_color(Color32::from_black_alpha(130)).show(&ctx, |ui| {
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
    }
}

/// One measurement in its own panel: a name, a large figure, its history and a line of detail.
struct Meter<'a> {
    name: &'a str,
    value: &'a str,
    size: f32,
    history: &'a History,
    format: fn(f64) -> String,
    detail: &'a str,
}

/// Draws panels of the same size next to each other.
fn show_meters(ui: &mut Ui, meters: &[Meter]) {
    const GAP: f32 = 14.0;
    let t = theme::theme(ui);
    let width = (ui.available_width() - GAP * (meters.len() - 1) as f32) / meters.len() as f32;
    let size = meters.first().map_or(0.0, |m| m.size);
    let (name_height, value_height) = (w::one_line(ui, "0", w::SMALL, t.ink, 99.0).size().y, w::one_line(ui, "0", w::BIG_FIGURE.sized(size), t.ink, 99.0).size().y);
    let chart_top = 16.0 + name_height + 2.0 + value_height + 8.0;
    let area = w::block(ui, chart_top + chart::HEIGHT + 10.0 + name_height + 18.0);
    for (i, meter) in meters.iter().enumerate() {
        let panel = Rect::from_min_size(pos2(area.left() + i as f32 * (width + GAP), area.top()), vec2(width, area.height()));
        ui.painter().rect_filled(panel, 10.0, t.surface);
        let (left, inner) = (panel.left() + 20.0, width - 40.0);
        let name = w::one_line(ui, meter.name, w::SMALL, t.muted, inner);
        w::put(ui, Align2::LEFT_TOP, pos2(left, panel.top() + 16.0), name);
        let value = w::one_line(ui, meter.value, w::BIG_FIGURE.sized(size), t.ink, inner);
        w::put(ui, Align2::LEFT_TOP, pos2(left, panel.top() + 18.0 + name_height), value);
        let chart = Rect::from_min_size(pos2(left, panel.top() + chart_top), vec2(inner, chart::HEIGHT));
        let pointed = meter.history.show(ui, chart, meter.format);
        let detail = w::one_line(ui, pointed.as_deref().unwrap_or(meter.detail), w::SMALL, t.muted, inner);
        w::put(ui, Align2::LEFT_TOP, pos2(left, chart.bottom() + 10.0), detail);
    }
}
