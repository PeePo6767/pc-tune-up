//! Power plans and Windows settings that affect speed.

use egui::{Align2, Rect, Ui, pos2, vec2};

use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::theme::theme;
use super::{App, widgets as w};
use crate::format;
use crate::hardware::Hardware;
use crate::settings::{self, Group, PowerPlan, Switches, Tweak};

#[derive(Default)]
pub struct Settings {
    plans: Vec<PowerPlan>,
    tweaks: Vec<(Tweak, bool)>,
    /// The pages with settings from before one button changed them all.
    can_put_back: Vec<Group>,
}

impl Settings {
    pub(super) fn has(&self, group: Group) -> bool {
        self.tweaks.iter().any(|(t, _)| t.group() == group)
    }

    /// How much is set for speed, from 0 to 1: the switches that are better for everyone, and the power plan.
    fn speed(&self) -> f32 {
        let switches = self.tweaks.iter().filter(|(t, _)| t.group() == Group::Windows && t.is_for_everyone());
        let plan = self.plans.iter().find(|p| p.active).map(|p| p.push);
        let all: Vec<f32> = switches.map(|(t, on)| if *on == t.fast() { 1.0 } else { 0.0 }).chain(plan).collect();
        all.iter().sum::<f32>() / all.len().max(1) as f32
    }
}

/// What the user clicked in a group of switches.
pub(super) enum Picked {
    One(Tweak),
    SpeedUp,
    PutBack,
}

impl App {
    pub(super) fn load_settings(&mut self) {
        self.settings.plans = settings::power_plans();
        self.load_tweaks();
        self.load_checkup();
    }

    pub(super) fn load_tweaks(&mut self) {
        let switches = &self.pc.switches;
        self.settings.tweaks.retain(|(t, _)| t.group() == Group::Nvidia);
        self.settings.tweaks.extend(Tweak::available().filter(|t| t.group() != Group::Nvidia).map(|t| (t, (switches.read)(t))));
        self.settings.can_put_back = [Group::Windows, Group::Games].into_iter().filter(|g| switches.can_put_back(*g)).collect();
    }

    /// The driver takes its time to answer, so it is asked without holding up the window.
    pub(super) fn load_driver_tweaks(&mut self) {
        let read = self.pc.switches.read;
        self.spawn_in_order(move || Tweak::available().filter(|t| t.group() == Group::Nvidia).map(|t| (t, read(t))).collect::<Vec<_>>(), |app, now| {
            app.settings.tweaks.retain(|(t, _)| t.group() != Group::Nvidia);
            app.settings.tweaks.extend(now);
        });
    }

    pub(super) fn change_switches(&mut self, group: Group, picked: Picked) {
        match picked {
            Picked::One(tweak) => self.flip_tweak(tweak),
            Picked::SpeedUp => self.ask_for_speed(group),
            Picked::PutBack => self.change_all(move |switches| switches.put_back(group)),
        }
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

    fn flip_tweak(&mut self, tweak: Tweak) {
        let Some((_, on)) = self.settings.tweaks.iter_mut().find(|(t, _)| *t == tweak) else { return };
        *on = !*on;
        // Windows tells every open window about the change and waits for them, this one included.
        let (on, switches) = (*on, self.pc.switches.clone());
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

    fn ask_for_speed(&mut self, group: Group) {
        let slow = self.pc.switches.slow(group);
        let names: Vec<String> = slow.iter().map(|t| format!("•  {}: {}", t.name(), if t.fast() { "on" } else { "off" })).collect();
        let text = format!("{}\n\nYour settings are remembered, so you can put them back later.", names.join("\n"));
        self.ask("Use the fastest settings?", text, "Change them", "Cancel", move |app, yes| {
            if yes {
                app.change_all(move |switches| switches.speed_up(&slow));
            }
        });
    }

    pub(super) fn show_settings(&mut self, ui: &mut Ui) {
        let (mut plan, mut picked, mut open_display) = (None, None, false);
        w::scroll(ui, "settings", |ui| {
            self.scene.show_stage(ui, &Stage {
                title: "Speed settings",
                lead: "Windows settings that affect speed. Changes apply straight away and can be switched back.",
                news: "",
                picture: Picture::new(Subject::Wind).shares(self.settings.speed(), 0.0),
                margin: 0.0,
            }, |_| None);
            w::list(ui, |ui| picked = show_shortcuts(ui, &self.settings, Group::Windows));
            w::section(ui, "Power plan", 32.0, 12.0);
            plan = show_plans(ui, &self.settings.plans);
            w::section(ui, "Effects", 32.0, 12.0);
            w::list(ui, |ui| picked = picked.take().or(show_switches(ui, &self.settings, Group::Windows, true)));
            if let Some(checkup) = &self.checkup {
                open_display = show_hardware(ui, &checkup.hardware);
            }
            ui.add_space(28.0);
        });
        if let Some(index) = plan {
            self.choose_plan(index);
        }
        if let Some(picked) = picked {
            self.change_switches(Group::Windows, picked);
        }
        if open_display {
            self.open("ms-settings:display-advanced", "");
        }
    }
}

/// Everything for one group: the button for all of them, and the switches.
pub(super) fn show_group(ui: &mut Ui, settings: &Settings, group: Group) -> Option<Picked> {
    let for_everyone = settings.tweaks.iter().any(|(t, _)| t.group() == group && t.is_for_everyone());
    let picked = show_shortcuts(ui, settings, group);
    let first = !for_everyone && !settings.can_put_back.contains(&group);
    show_switches(ui, settings, group, first).or(picked)
}

/// A button for all switches of one group, where that makes sense.
fn show_shortcuts(ui: &mut Ui, settings: &Settings, group: Group) -> Option<Picked> {
    let mut picked = None;
    let tweaks: Vec<(Tweak, bool)> = settings.tweaks.iter().filter(|(t, _)| t.group() == group).copied().collect();
    let for_everyone = tweaks.iter().any(|(t, _)| t.is_for_everyone());
    if for_everyone {
        let slow = tweaks.iter().filter(|(t, on)| t.is_for_everyone() && *on != t.fast()).count();
        let (has_taste, few) = (tweaks.iter().any(|(t, _)| !t.is_for_everyone()), slow == 1);
        let detail = match slow {
            0 if has_taste => "Everything that is better for everyone is set. The rest is up to you.".into(),
            0 => "Every switch below is already in its fastest position.".into(),
            _ if few => "1 switch below is not in its fastest position.".into(),
            n => format!("{n} switches below are not in their fastest position."),
        };
        if w::action_row(ui, true, "\u{E945}", "Everything at once", &detail, w::Button::new("Use fastest settings").enabled(slow > 0)) {
            picked = Some(Picked::SpeedUp);
        }
    }
    if settings.can_put_back.contains(&group) {
        let detail = "Returns the switches to how they were before you used the fastest settings.";
        if w::action_row(ui, false, "\u{E81C}", "Your earlier settings", detail, w::Button::new("Put them back")) {
            picked = Some(Picked::PutBack);
        }
    }
    picked
}

/// The switches of one group. `first` is false when something is above them in the same list.
fn show_switches(ui: &mut Ui, settings: &Settings, group: Group, first: bool) -> Option<Picked> {
    let mut picked = None;
    for (i, (t, on)) in settings.tweaks.iter().filter(|(t, _)| t.group() == group).copied().enumerate() {
        if w::switch_row(ui, first && i == 0, symbol(t), t.name(), t.detail(), on, true) {
            picked = Some(Picked::One(t));
        }
    }
    picked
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
        Tweak::StickyKeys => "\u{E765}",
        Tweak::MouseAcceleration => "\u{E962}",
        Tweak::EndTask => "\u{E711}",
        Tweak::LowLatency => "\u{E916}",
        Tweak::FullPower => "\u{E945}",
        Tweak::FrameLimit => "\u{E7F4}",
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
    w::section(ui, "Hardware", 32.0, 12.0);
    w::list(ui, |ui| show_hardware_rows(ui, hardware, true, false))
}

/// The screens and the memory, or only those that run below their full speed.
pub(super) fn show_hardware_rows(ui: &mut Ui, hardware: &Hardware, mut first: bool, only_slow: bool) -> bool {
    let mut open = false;
    for (i, screen) in hardware.screens.iter().enumerate().filter(|(_, s)| !only_slow || s.is_held_back()) {
        let name = if hardware.screens.len() > 1 { format!("Screen {}", i + 1) } else { "Screen".into() };
        if screen.is_held_back() {
            let detail = format!(
                "Runs at {} Hz but can do {} Hz. Choose the higher refresh rate for smoother games and scrolling. On a battery, it uses more power.",
                screen.now, screen.best
            );
            open |= ui.push_id(("screen", i), |ui| w::action_row(ui, first, "\u{E7F4}", &name, &detail, w::Button::new("Open display settings"))).inner;
        } else {
            w::text_row(ui, first, "\u{E7F4}", &name, &format!("Runs at {} Hz, the most it can do at this resolution.", screen.now));
        }
        first = false;
    }
    if let Some(memory) = hardware.memory.filter(|m| !only_slow || m.is_held_back()) {
        let now = format::number(memory.now.into());
        let detail = if memory.is_held_back() {
            format!(
                "Runs at {now} MT/s but is rated for {}. Turning on XMP or EXPO in the PC's BIOS usually fixes that, and helps games most. Not every PC has it.",
                format::number(memory.rated.into())
            )
        } else {
            format!("Runs at {now} MT/s, as fast as it should.")
        };
        w::text_row(ui, first, "\u{E964}", "Memory", &detail);
    }
    open
}
