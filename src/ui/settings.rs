//! Power plans and Windows settings that affect speed.

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::theme::theme;
use super::{App, widgets as w};
use crate::format;
use crate::hardware::Hardware;
use crate::settings::{self, PowerPlan, Switches, Tweak};

#[derive(Default)]
pub struct Settings {
    plans: Vec<PowerPlan>,
    tweaks: Vec<(Tweak, bool)>,
    /// There are settings from before "Use fastest settings" to go back to.
    can_put_back: bool,
}

impl App {
    pub(super) fn load_settings(&mut self) {
        self.settings.plans = settings::power_plans();
        self.load_tweaks();
        self.load_checkup();
    }

    fn load_tweaks(&mut self) {
        let switches = &self.pc.switches;
        self.settings.tweaks = Tweak::available().map(|t| (t, (switches.read)(t))).collect();
        self.settings.can_put_back = !switches.remembered().is_empty();
    }

    fn choose_plan(&mut self, index: usize) {
        for (i, plan) in self.settings.plans.iter_mut().enumerate() {
            plan.active = i == index;
        }
        let id = self.settings.plans[index].id;
        self.spawn_in_order(move || settings::activate_plan(&id), |app, done| {
            if let Err(why) = done {
                app.tell(format!("Windows would not switch the power plan. {why}"));
            }
            app.settings.plans = settings::power_plans();
            app.load_checkup();
        });
    }

    fn flip_tweak(&mut self, index: usize) {
        let (tweak, on) = &mut self.settings.tweaks[index];
        *on = !*on;
        // Windows tells every open window about the change and waits for them, this one included.
        let (tweak, on, switches) = (*tweak, *on, self.pc.switches.clone());
        self.spawn_in_order(move || ((switches.write)(tweak, on), (switches.read)(tweak)), move |app, (done, now)| {
            if let Err(why) = done {
                app.tell(format!("Windows would not change that setting. {why}"));
            }
            for (t, on) in &mut app.settings.tweaks {
                if *t == tweak {
                    *on = now;
                }
            }
            app.animate = settings::animations_on();
        });
    }

    fn change_all(&mut self, change: impl FnOnce(&Switches) -> Result<(), String> + Send + 'static) {
        let switches = self.pc.switches.clone();
        self.spawn_in_order(move || change(&switches), |app, done| {
            if let Err(why) = done {
                app.tell(format!("Windows would not change every setting.\n\n{why}"));
            }
            app.load_tweaks();
            app.animate = settings::animations_on();
        });
    }

    fn ask_for_speed(&mut self) {
        let slow = self.pc.switches.slow();
        let names: Vec<String> = slow.iter().map(|t| format!("•  {}: {}", t.name(), if t.fast() { "on" } else { "off" })).collect();
        let text = format!("{}\n\nYour settings are remembered, so you can put them back later.", names.join("\n"));
        self.ask("Use the fastest settings?", text, "Change them", "Cancel", move |app, yes| {
            if yes {
                app.change_all(move |switches| switches.speed_up(&slow));
            }
        });
    }

    pub(super) fn show_settings(&mut self, ui: &mut Ui) {
        let (mut plan, mut tweak) = (None, None);
        let (mut speed_up, mut put_back, mut open_display) = (false, false, false);
        w::scroll(ui, "settings", |ui| {
            ui.add_space(4.0);
            w::page_head(ui, "Speed settings", "Windows settings that affect speed. Changes apply straight away and can be switched back.");
            w::section(ui, "Power plan", 24.0, 12.0);
            plan = show_plans(ui, &self.settings.plans);
            w::section(ui, "Effects and games", 32.0, 12.0);
            w::list(ui, |ui| {
                let slow = self.settings.tweaks.iter().filter(|(t, on)| *on != t.fast()).count() as u64;
                let detail = match slow {
                    0 => "Every switch below is already in its fastest position.".into(),
                    1 => "1 switch below is not in its fastest position.".into(),
                    n => format!("{n} switches below are not in their fastest position."),
                };
                speed_up = w::action_row(ui, true, "\u{E945}", "Everything at once", &detail, w::Button::new("Use fastest settings").enabled(slow > 0));
                if self.settings.can_put_back {
                    let detail = "Returns the switches to how they were before you used the fastest settings.";
                    put_back = w::action_row(ui, false, "\u{E81C}", "Your earlier settings", detail, w::Button::new("Put them back"));
                }
                for (i, (t, on)) in self.settings.tweaks.iter().enumerate() {
                    if w::switch_row(ui, false, symbol(*t), t.name(), t.detail(), *on, true) {
                        tweak = Some(i);
                    }
                }
            });
            if let Some(checkup) = &self.checkup {
                open_display = show_hardware(ui, &checkup.hardware);
            }
            ui.add_space(28.0);
        });
        if let Some(index) = plan {
            self.choose_plan(index);
        }
        if let Some(index) = tweak {
            self.flip_tweak(index);
        }
        if speed_up {
            self.ask_for_speed();
        }
        if put_back {
            self.change_all(Switches::put_back);
        }
        if open_display {
            self.open("ms-settings:display-advanced", "");
        }
    }
}

fn symbol(tweak: Tweak) -> &'static str {
    match tweak {
        Tweak::Animations => "\u{E737}",
        Tweak::MenuDelay => "\u{E700}",
        Tweak::Transparency => "\u{E793}",
        Tweak::Suggestions => "\u{E82F}",
        Tweak::GameMode => "\u{E7FC}",
        Tweak::WindowedGames => "\u{E8A7}",
        Tweak::GameCapture => "\u{E714}",
    }
}

/// One card for each plan, with dots for how hard it pushes the PC. Returns the plan the user picks.
fn show_plans(ui: &mut Ui, plans: &[PowerPlan]) -> Option<usize> {
    const GAP: f32 = 12.0;
    const SIDE: f32 = 16.0;
    const TEXT_TOP: f32 = SIDE + 14.0 + 12.0;
    let t = theme(ui);
    let mut picked = None;
    let columns = plans.len().clamp(1, if ui.available_width() < 720.0 { 2 } else { 4 });
    let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
    for (row, cards) in plans.chunks(columns).enumerate() {
        if row > 0 {
            ui.add_space(GAP);
        }
        let stacks: Vec<_> = cards.iter().map(|p| w::Stack::new(ui, &p.name, p.detail, width - SIDE * 2.0)).collect();
        let text = stacks.iter().map(w::Stack::height).fold(0.0, f32::max);
        let area = w::block(ui, TEXT_TOP + text + SIDE);
        for (i, (p, stack)) in cards.iter().zip(stacks).enumerate() {
            let card = Rect::from_min_size(pos2(area.left() + i as f32 * (width + GAP), area.top()), vec2(width, area.height()));
            let index = row * columns + i;
            if ui.push_id(("plan", index), |ui| w::choice_card(ui, card, p.active, &p.name)).inner && !p.active {
                picked = Some(index);
            }
            let color = if p.active { t.on } else { t.data };
            let push = Rect::from_min_size(pos2(card.left() + SIDE, card.top() + SIDE), vec2(60.0, 14.0));
            w::dots(ui, push, &[(0.0, p.push, color)]);
            if p.active {
                let note = w::one_line(ui, "In use", w::SMALL, t.muted, width);
                w::put(ui, Align2::RIGHT_CENTER, pos2(card.right() - SIDE, card.top() + SIDE + 6.5), note);
            }
            let middle = card.top() + TEXT_TOP + stack.height() / 2.0;
            stack.show(ui, card.left() + SIDE, middle);
        }
    }
    picked
}

/// Returns true when the user wants to change the screen.
fn show_hardware(ui: &mut Ui, hardware: &Hardware) -> bool {
    if hardware.screens.is_empty() && hardware.memory.is_none() {
        return false;
    }
    let mut open = false;
    w::section(ui, "Hardware", 32.0, 12.0);
    w::list(ui, |ui| {
        for (i, screen) in hardware.screens.iter().enumerate() {
            let name = if hardware.screens.len() > 1 { format!("Screen {}", i + 1) } else { "Screen".into() };
            if screen.is_held_back() {
                let detail = format!(
                    "Runs at {} Hz but can do {} Hz. Choose the higher refresh rate for smoother games and scrolling. On a battery, it uses more power.",
                    screen.now, screen.best
                );
                open |= ui.push_id(("screen", i), |ui| w::action_row(ui, i == 0, "\u{E7F4}", &name, &detail, w::Button::new("Open display settings"))).inner;
            } else {
                w::text_row(ui, i == 0, "\u{E7F4}", &name, &format!("Runs at {} Hz, the most it can do at this resolution.", screen.now));
            }
        }
        if let Some(memory) = hardware.memory {
            let now = format::number(memory.now.into());
            let detail = if memory.is_held_back() {
                format!(
                    "Runs at {now} MT/s but is rated for {}. Turning on XMP or EXPO in the PC's BIOS usually fixes that, and helps games most. Not every PC has it.",
                    format::number(memory.rated.into())
                )
            } else {
                format!("Runs at {now} MT/s, as fast as it should.")
            };
            w::text_row(ui, hardware.screens.is_empty(), "\u{E964}", "Memory", &detail);
        }
    });
    open
}
