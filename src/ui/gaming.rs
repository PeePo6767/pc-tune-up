//! More of the PC for games: the boost, the games it works for, and what else decides how smoothly they run.

use std::time::{Duration, Instant};

use egui::{Align2, Ui, pos2};
use windows::Win32::Foundation::SYSTEMTIME;

use super::settings::{Picked, show_hardware_rows, show_group};
use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, SAMPLE_EVERY, WINDOWS_SYMBOL, widgets as w};
use crate::boost::{self, Choices, Status};
use crate::care::{self, Job};
use crate::format;
use crate::games::Game;
use crate::graphics::{Card, Graphics};
use crate::settings::Group;
use crate::system::RunningApp;
use crate::win;

const GAME_SYMBOL: &str = "\u{E7FC}";
/// How many games to show before the user asks for all.
const FEW: usize = 5;
/// New games count for the boost after this time, even when nobody opens the page.
const LOOK_AGAIN: Duration = Duration::from_secs(10 * 60);
/// In months. By then, a driver has usually missed a few that were made for new games.
const OLD_DRIVER: u32 = 6;

struct GameRow {
    game: Game,
    /// It is on a hard disk, while this PC also has a solid-state drive.
    could_load_faster: bool,
}

#[derive(Default)]
enum Lag {
    #[default]
    Unknown,
    Checking,
    Known(&'static str, String),
}

#[derive(Default)]
pub struct Gaming {
    choices: Choices,
    pub(super) status: Status,
    /// None until they have been looked up.
    games: Option<Vec<GameRow>>,
    looked: Option<Instant>,
    /// The user pressed Play, so watch for a game even with the switch off.
    expecting: Option<Instant>,
    all_games: bool,
    choosing: bool,
    note: String,
    graphics: Option<Graphics>,
    lag: Lag,
    changing_scheduling: bool,
}

impl Gaming {
    /// Whether to keep looking at what runs while the window is minimized.
    pub(super) fn is_watching(&self) -> bool {
        self.choices.on || self.status.game.is_some() || self.expecting.is_some_and(|since| since.elapsed() < LOOK_AGAIN)
    }
}

impl App {
    /// Called once, when the app starts.
    pub(super) fn start_gaming(&mut self) {
        self.pc.boost.recover();
        self.gaming.choices = self.pc.boost.choices();
        if self.gaming.choices.on {
            self.load_games();
        }
    }

    pub(super) fn open_gaming(&mut self) {
        self.load_tweaks();
        self.load_driver_tweaks();
        self.load_games();
        self.load_checkup();
        self.load_graphics();
    }

    fn load_graphics(&mut self) {
        let read = self.pc.graphics;
        self.spawn(read, |app, graphics| app.gaming.graphics = Some(graphics));
    }

    fn load_games(&mut self) {
        self.gaming.looked = Some(Instant::now());
        let shops = self.pc.shops.clone();
        self.spawn(move || {
            let mut drives = std::collections::HashMap::new();
            let mut is_fast = |drive: String| *drives.entry(drive).or_insert_with_key(|d| care::is_solid_state(d));
            let has_fast = is_fast(care::windows_drive()) == Some(true);
            shops.games().into_iter().map(|game| {
                let drive = game.folder().map(|f| f.to_string_lossy().chars().take(2).collect::<String>()).filter(|d| d.ends_with(':'));
                GameRow { could_load_faster: has_fast && drive.is_some_and(|d| is_fast(d) == Some(false)), game }
            }).collect::<Vec<_>>()
        }, |app, games| {
            app.pc.boost.set_games(games.iter().map(|g| g.game.clone()).collect());
            app.gaming.games = Some(games);
        });
    }

    /// Called after every look at the PC.
    pub(super) fn show_boost(&mut self, status: Status) {
        if status.game.is_some() {
            self.gaming.note.clear(); // "Starting ..." is over
        } else if let Some(game) = &self.gaming.status.game {
            self.gaming.note = format!("{game} has ended, and everything is as it was before.");
            self.gaming.expecting = None;
        }
        if status.ending {
            // Look again soon, so everything is back quickly after a game.
            self.next_sample = self.next_sample.min(Instant::now() + SAMPLE_EVERY);
        }
        self.gaming.status = status;
        let is_stale = self.gaming.looked.is_none_or(|at| at.elapsed() > LOOK_AGAIN);
        if self.gaming.choices.on && is_stale && self.gaming.status.game.is_none() {
            self.load_games();
        }
    }

    fn turn_boost(&mut self) {
        let on = !self.gaming.choices.on;
        let done = self.pc.boost.turn(on);
        self.report_choice(done);
        if !on {
            self.gaming.expecting = None;
        }
        self.sample();
    }

    fn report_choice(&mut self, done: Result<(), String>) {
        self.gaming.choices = self.pc.boost.choices();
        if let Err(why) = done {
            self.tell(format!("That works for now, but could not be saved for the next time. {why}"));
        }
    }

    fn play(&mut self, game: &Game) {
        let Some((file, arguments)) = &game.start else { return };
        self.pc.boost.expect_game();
        self.gaming.expecting = Some(Instant::now());
        match (self.pc.play)(file, arguments) {
            Ok(()) => self.gaming.note = format!("Starting {}. The boost begins as soon as its window is there.", game.name),
            Err(why) => self.tell(format!("Windows could not start {}. {why}", game.name)),
        }
    }

    fn add_game(&mut self) {
        let (pick, window, shops) = (self.pc.pick_program, self.window, self.pc.shops.clone());
        self.spawn(move || {
            let program = pick(window)?;
            Some(if !program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
                Err("Choose the program of the game. Its name ends in .exe.".to_owned())
            } else if win::is_in_windows(&program) {
                Err("That program is a part of Windows. The boost would never end with it.".into())
            } else {
                shops.add(&program)
            })
        }, |app, added| match added {
            None => {}
            Some(Ok(())) => {
                app.gaming.all_games = true;
                app.load_games();
            }
            Some(Err(why)) => app.tell(why),
        });
    }

    fn forget_game(&mut self, game: &Game) {
        if let Some(Err(why)) = game.added().map(|program| self.pc.shops.forget(program)) {
            self.tell(format!("The list could not be saved. {why}"));
        }
        self.load_games();
    }

    fn check_lag(&mut self) {
        self.gaming.lag = Lag::Checking;
        let measure = self.pc.lag;
        self.spawn(move || measure().map(|lag| lag.verdict()), |app, verdict| {
            let (title, detail) = verdict.unwrap_or(("Offline", "This PC is not connected to a network.".into()));
            app.gaming.lag = Lag::Known(title, detail);
        });
    }

    fn flip_scheduling(&mut self) {
        let Some(now) = self.gaming.graphics.as_ref().and_then(|g| g.scheduling) else { return };
        let job = if now.after_restart { Job::SchedulingOff } else { Job::SchedulingOn };
        self.gaming.changing_scheduling = true;
        let (change, read) = (self.pc.care, self.pc.graphics);
        self.spawn(move || (change(job), read()), |app, (done, graphics)| {
            app.gaming.changing_scheduling = false;
            app.gaming.graphics = Some(graphics);
            match done {
                Ok(true) => app.gaming.note = "Restart the PC to finish changing graphics card scheduling.".into(),
                Ok(false) => app.gaming.note = "Nothing was changed, because Windows did not get permission.".into(),
                Err(why) => app.tell(format!("Windows would not change that setting. {why}")),
            }
        });
    }

    fn ask_to_restart_driver(&mut self) {
        let text = "The screen goes black for a moment and comes back. Games that are open can crash, so close them first.";
        self.ask("Restart the graphics driver?", text, "Restart it", "Cancel", |app, yes| {
            if yes && let Err(why) = (app.pc.restart_driver)() {
                app.tell(format!("The driver could not be restarted. {why}"));
            }
        });
    }

    pub(super) fn show_gaming(&mut self, ui: &mut Ui) {
        let mut wish = None;
        w::scroll(ui, "gaming", |ui| {
            let news = match &self.gaming.status {
                Status { game: Some(game), held, full_power, .. } => playing_text(game, held.len(), *full_power),
                _ => self.gaming.note.clone(),
            };
            self.scene.show_stage(ui, &Stage {
                title: "Gaming",
                lead: "Gives a game more of the PC while you play, and puts everything back afterwards. The game itself is never touched.",
                news: &news,
                picture: Picture::new(Subject::Road).shares(if self.gaming.choices.on { 1.0 } else { 0.0 }, 0.0),
                margin: 0.0,
            }, |_| None);
            self.show_boost_rows(ui, &mut wish);
            self.show_games(ui, &mut wish);
            self.show_game_switches(ui, &mut wish);
            self.show_checks(ui, &mut wish);
            ui.add_space(28.0);
        });
        match wish {
            None => {}
            Some(Wish::Boost) => self.turn_boost(),
            Some(Wish::Choose) => self.gaming.choosing = !self.gaming.choosing,
            Some(Wish::Hold(process, hold)) => {
                let done = self.pc.boost.choose(&process, hold);
                self.report_choice(done);
            }
            Some(Wish::Play(game)) => self.play(&game),
            Some(Wish::Forget(game)) => self.forget_game(&game),
            Some(Wish::ShowAll) => self.gaming.all_games = true,
            Some(Wish::Add) => self.add_game(),
            Some(Wish::Switches(group, picked)) => self.change_switches(group, picked),
            Some(Wish::Scheduling) => self.flip_scheduling(),
            Some(Wish::Lag) => self.check_lag(),
            Some(Wish::RestartDriver) => self.ask_to_restart_driver(),
            Some(Wish::Open(place)) => self.open(place, ""),
        }
    }

    fn show_boost_rows(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let g = &self.gaming;
        w::list(ui, |ui| {
            let detail = "Notices when a game starts. Holds back the apps you choose, and keeps the processor at full speed until the game ends. PC Tune-Up has to stay open for that, but can be minimized.";
            if w::switch_row(ui, true, "\u{E945}", "Game boost", detail, g.choices.on, true) {
                *wish = Some(Wish::Boost);
            }
            let mut apps: Vec<&RunningApp> = self.apps.iter().filter(|a| boost::is_offered(a)).collect();
            let held: Vec<&str> = apps.iter().filter(|a| g.choices.holds(&a.process)).map(|a| a.name.as_str()).collect();
            let detail = match &held[..] {
                [] => "They stay open, but everything else goes first. None of the chosen apps is open now.".into(),
                _ => format!("They stay open, but everything else goes first. Open now: {}.", format::names(&held, 4)),
            };
            let button = w::Button::new(if g.choosing { "Done" } else { "Choose apps" });
            if w::action_row(ui, false, "\u{E769}", "Apps to hold back", &detail, button) {
                *wish = Some(Wish::Choose);
            }
            if !g.choosing {
                return;
            }
            // Small helpers without a window hardly slow anything down, and would make a long list.
            apps.retain(|a| !a.windows.is_empty() || a.memory >= 50 << 20 || g.choices.holds(&a.process));
            apps.sort_by_key(|a| a.name.to_lowercase());
            let t = theme(ui);
            for app in apps {
                let area = w::row(ui, false, 6.0, 30.0);
                let middle = area.center().y;
                let on = g.choices.holds(&app.process);
                if ui.push_id(&app.process, |ui| w::tick_box(ui, area.left() + 5.0, middle, on, true, &app.name)).inner {
                    *wish = Some(Wish::Hold(app.process.clone(), !on));
                }
                w::tile(ui, &mut self.icons, area.left() + 46.0, middle, app.path.as_deref(), WINDOWS_SYMBOL);
                let memory = w::one_line(ui, &format::size(app.memory), w::FIGURE, t.muted, 90.0);
                w::put(ui, Align2::RIGHT_CENTER, pos2(area.right(), middle), memory);
                let name = w::one_line(ui, &app.name, w::STRONG, t.ink, area.width() - 90.0 - 100.0);
                w::put(ui, Align2::LEFT_CENTER, pos2(area.left() + 90.0, middle), name);
            }
        });
    }

    fn show_games(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        w::section(ui, "Your games", 32.0, 12.0);
        let Some(games) = &self.gaming.games else {
            w::status(ui, "Looking for games...", w::BODY, theme(ui).muted, 0.0, 12.0);
            return;
        };
        if !games.is_empty() {
            w::list(ui, |ui| {
                let shown = if self.gaming.all_games || games.len() <= FEW + 1 { games.len() } else { FEW };
                for (i, row) in games.iter().take(shown).enumerate() {
                    let game = &row.game;
                    let is_playing = self.gaming.status.game.as_ref() == Some(&game.name);
                    let play = game.start.as_ref().map(|_| w::Button::new("Play").name(format!("Play {}", game.name)).enabled(!is_playing));
                    let remove = game.added().map(|_| w::Button::new("Remove").name(format!("Remove {}", game.name)));
                    let aside: f32 = [&play, &remove].into_iter().flatten().map(|b| b.size(ui).x + 8.0).sum();
                    let stack = w::Stack::compact(ui, &game.name, &about(row, is_playing), ui.available_width() - 44.0 - aside - 16.0);
                    let area = w::row(ui, i == 0, 9.0, stack.height().max(38.0));
                    let middle = area.center().y;
                    w::tile(ui, &mut self.icons, area.left(), middle, game.icon.as_deref(), GAME_SYMBOL);
                    stack.show(ui, area.left() + 44.0, middle);
                    let mut right = area.right();
                    for (button, then) in [(play, Wish::Play(game.clone())), (remove, Wish::Forget(game.clone()))] {
                        if let Some(button) = button {
                            let shown = ui.push_id(("game", i), |ui| button.show(ui, Align2::RIGHT_CENTER, pos2(right, middle))).inner;
                            right = shown.rect.left() - 8.0;
                            if shown.clicked() {
                                *wish = Some(then);
                            }
                        }
                    }
                }
                if shown < games.len() {
                    let area = w::row(ui, false, 9.0, 30.0);
                    let text = format!("Show all {} games", games.len());
                    if w::Button::new(&text).show(ui, Align2::LEFT_CENTER, area.left_center()).clicked() {
                        *wish = Some(Wish::ShowAll);
                    }
                }
            });
            ui.add_space(12.0);
        }
        let text = if games.is_empty() { "No games found. Add the program of a game, and the boost works for it." } else { "Is one missing? Add its program, and the boost works for it too." };
        if w::footnote(ui, text, "Add a game") {
            *wish = Some(Wish::Add);
        }
    }

    fn show_game_switches(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        w::section(ui, "Windows settings for games", 32.0, 12.0);
        w::list(ui, |ui| {
            if let Some(picked) = show_group(ui, &self.settings, Group::Games) {
                *wish = Some(Wish::Switches(Group::Games, picked));
            }
            if let Some(scheduling) = self.gaming.graphics.as_ref().and_then(|g| g.scheduling) {
                let permission = if self.elevated { "" } else { " Windows asks for permission first." };
                let restart = if scheduling.now != scheduling.after_restart { " Restart the PC to finish the change." } else { "" };
                let detail = format!("Best left on with a newer card. The card plans its own work, and NVIDIA's frame generation needs that.{permission}{restart}");
                if w::switch_row(ui, false, "\u{E950}", "Graphics card scheduling", &detail, scheduling.after_restart, !self.gaming.changing_scheduling) {
                    *wish = Some(Wish::Scheduling);
                }
            }
        });
        if self.settings.has(Group::Nvidia) {
            w::section(ui, "NVIDIA driver", 32.0, 12.0);
            w::list(ui, |ui| {
                if let Some(picked) = show_group(ui, &self.settings, Group::Nvidia) {
                    *wish = Some(Wish::Switches(Group::Nvidia, picked));
                }
            });
        }
    }

    fn show_checks(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        w::section(ui, "Worth checking", 32.0, 12.0);
        w::list(ui, |ui| {
            let (name, detail, action, enabled) = match &self.gaming.lag {
                Lag::Unknown => ("Lag", "Asks your router and the internet 30 times each, and tells you where lag comes from. Takes a few seconds.", "Check for lag", true),
                Lag::Checking => ("Lag", "Checking. Pause downloads for a fair result...", "Checking...", false),
                Lag::Known(title, detail) => (*title, detail.as_str(), "Check again", true),
            };
            if w::action_row(ui, true, "\u{E704}", name, detail, w::Button::new(action).enabled(enabled)) {
                *wish = Some(Wish::Lag);
            }
            let Some(graphics) = &self.gaming.graphics else { return };
            for (i, card) in graphics.cards.iter().enumerate() {
                let (detail, is_old) = driver_text(card, win::date_number(win::now()).unwrap_or(0));
                match card.maker.page().filter(|_| is_old) {
                    Some(page) => {
                        let button = w::Button::new("Get a newer one").name(format!("Get a newer driver for {}", card.name));
                        if ui.push_id(("card", i), |ui| w::action_row(ui, false, "\u{E950}", &card.name, &detail, button)).inner {
                            *wish = Some(Wish::Open(page));
                        }
                    }
                    None => w::text_row(ui, false, "\u{E950}", &card.name, &detail),
                }
            }
            if graphics.cards.len() > 1 {
                let detail = "Windows picks one for each game. If a game is slow, choose High performance for it in the graphics settings.";
                if w::action_row(ui, false, "\u{E9E9}", "This PC has more than one graphics card", detail, w::Button::new("Open graphics settings")) {
                    *wish = Some(Wish::Open("ms-settings:display-advancedgraphics"));
                }
            }
            let detail = "Restarting the graphics driver often helps, without restarting the PC.";
            if w::action_row(ui, false, "\u{E7F4}", "Frozen or flickering picture", detail, w::Button::new("Restart driver")) {
                *wish = Some(Wish::RestartDriver);
            }
            if graphics.on_battery {
                let detail = "Games run much slower then. Plug in the charger, and the boost can speed up the processor too.";
                w::text_row(ui, false, "\u{E83F}", "This PC runs on its battery", detail);
            }
            if graphics.memory_integrity {
                let detail = "It protects Windows from harmful drivers, and can cost some speed in games. Best left on: some anti-cheat programs ask for it.";
                if w::action_row(ui, false, "\u{EA18}", "Memory integrity is on", detail, w::Button::new("Open Windows Security")) {
                    *wish = Some(Wish::Open("windowsdefender://coreisolation"));
                }
            }
            if let Some(checkup) = &self.checkup
                && show_hardware_rows(ui, &checkup.hardware, false, true)
            {
                *wish = Some(Wish::Open("ms-settings:display-advanced"));
            }
        });
    }
}

/// What the user clicked. It happens after the page is drawn.
enum Wish {
    Boost,
    Choose,
    Hold(String, bool),
    Play(Game),
    Forget(Game),
    ShowAll,
    Add,
    Switches(Group, Picked),
    Scheduling,
    Lag,
    RestartDriver,
    Open(&'static str),
}

fn playing_text(game: &str, held: usize, full_power: bool) -> String {
    let apps = match held {
        0 => "No other app needs holding back".into(),
        1 => "1 app is held back".into(),
        n => format!("{n} apps are held back"),
    };
    let power = if full_power { ", and the processor stays at full speed" } else { "" };
    format!("Playing {game}. {apps}{power}.")
}

/// The line below the name of a game.
fn about(row: &GameRow, is_playing: bool) -> String {
    let game = &row.game;
    if is_playing {
        return "Playing now".into();
    }
    if game.start.is_none() {
        return "Start it the usual way, and the boost notices it.".into();
    }
    let mut parts = vec![game.shop.unwrap_or("Added by you").to_owned()];
    parts.extend(game.size.map(format::size));
    if game.played > 0 {
        parts.push(format!("last played {}", win::short_date(win::from_unix(game.played))));
    }
    let slow = if row.could_load_faster { ". On a hard disk: it loads faster from your solid-state drive" } else { "" };
    format!("{}{slow}", parts.join(", "))
}

/// What to say about a driver, and whether there is probably a newer one.
fn driver_text(card: &Card, today: u32) -> (String, bool) {
    let Some(date) = card.date else { return (format!("Driver {}.", card.driver), false) };
    let parts = SYSTEMTIME { wYear: (date / 10_000) as u16, wMonth: (date / 100 % 100) as u16, wDay: (date % 100) as u16, ..Default::default() };
    let from = format!("Driver {} from {}.", card.driver, win::date_text(&parts));
    match card.driver_age(today) {
        Some(months) if months >= OLD_DRIVER => (format!("{from} That is {months} months old, and newer ones often make new games run better."), true),
        Some(_) => (format!("{from} That is recent enough."), false),
        None => (from, false),
    }
}
