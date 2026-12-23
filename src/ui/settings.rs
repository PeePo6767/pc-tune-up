//! Power plans and Windows settings that affect speed.

use egui::Ui;

use super::{App, widgets as w};
use crate::settings::{self, PowerPlan, Tweak};

#[derive(Default)]
pub struct Settings {
    plans: Vec<PowerPlan>,
    tweaks: Vec<(Tweak, bool)>,
}

impl App {
    pub(super) fn load_settings(&mut self) {
        self.settings.plans = settings::power_plans();
        self.settings.tweaks = Tweak::ALL.map(|t| (t, t.read())).into();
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
        });
    }

    fn flip_tweak(&mut self, index: usize) {
        let (tweak, on) = &mut self.settings.tweaks[index];
        *on = !*on;
        // Windows tells every open window about the change and waits for them, this one included.
        let (tweak, on) = (*tweak, *on);
        self.spawn_in_order(move || (tweak.write(on), tweak.read()), move |app, (done, now)| {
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

    pub(super) fn show_settings(&mut self, ui: &mut Ui) {
        let (mut plan, mut tweak) = (None, None);
        w::scroll(ui, "settings", |ui| {
            ui.add_space(4.0);
            w::page_head(ui, "Speed settings", "Windows settings that affect speed. Changes apply straight away and can be switched back.");
            w::section(ui, "Power plan", 24.0, 12.0);
            w::list(ui, |ui| {
                for (i, p) in self.settings.plans.iter().enumerate() {
                    let stack = w::Stack::new(ui, &p.name, p.detail, ui.available_width() - w::CHOICE_INDENT);
                    let area = w::row(ui, i == 0, 12.0, stack.height());
                    if ui.push_id(("plan", i), |ui| w::choice(ui, area, p.active, true, &p.name)).inner && !p.active {
                        plan = Some(i);
                    }
                    stack.show(ui, area.left() + w::CHOICE_INDENT, area.center().y);
                }
            });
            w::section(ui, "Effects and games", 32.0, 12.0);
            w::list(ui, |ui| {
                for (i, (t, on)) in self.settings.tweaks.iter().enumerate() {
                    if w::switch_row(ui, i == 0, t.name(), t.detail(), *on) {
                        tweak = Some(i);
                    }
                }
            });
            ui.add_space(28.0);
        });
        if let Some(index) = plan {
            self.choose_plan(index);
        }
        if let Some(index) = tweak {
            self.flip_tweak(index);
        }
    }
}
