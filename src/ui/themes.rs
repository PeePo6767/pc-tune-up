//! How this app looks. Every theme comes with an animal.

use egui::{Align2, CornerRadius, Rect, Ui, pos2, vec2};

use super::theme::{self, Look, theme};
use super::{App, scene, widgets as w};

impl App {
    pub(super) fn show_themes(&mut self, ui: &mut Ui) {
        let mut picked = None;
        w::scroll(ui, "themes", |ui| {
            ui.add_space(4.0);
            w::page_head(ui, "Themes", "Changes how this app looks. Every theme has its own animal, which comes along to every page. You can pick it up and throw it.");
            ui.add_space(20.0);
            picked = show_cards(ui, self.look, self.dark, self.animate);
            ui.add_space(24.0);
        });
        if let Some(look) = picked {
            self.wear(look);
        }
    }

    fn wear(&mut self, look: Look) {
        self.look = look;
        theme::wear(&self.ctx, look.theme(self.dark));
        self.color_title_bar();
        if let Err(why) = look.save(&self.pc.look) {
            self.tell(format!("The theme could not be saved for the next time. {why}"));
        }
        self.ctx.request_repaint();
    }
}

/// One card for each theme, with a view of it in its own colors. Returns the one the user picks.
fn show_cards(ui: &mut Ui, chosen: Look, dark: bool, animate: bool) -> Option<Look> {
    const GAP: f32 = 14.0;
    const SIDE: f32 = 16.0;
    const SAMPLE: f32 = 150.0;
    let t = theme(ui);
    let mut picked = None;
    let columns = if ui.available_width() < 720.0 { 2 } else { 3 };
    let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
    for (row, looks) in Look::ALL.chunks(columns).enumerate() {
        if row > 0 {
            ui.add_space(GAP);
        }
        let stacks: Vec<_> = looks.iter().map(|l| w::Stack::new(ui, l.name(), l.detail(), width - SIDE * 2.0)).collect();
        let text = stacks.iter().map(w::Stack::height).fold(0.0, f32::max);
        let area = w::block(ui, SAMPLE + 12.0 + text + SIDE);
        for (i, (look, stack)) in looks.iter().zip(stacks).enumerate() {
            let card = Rect::from_min_size(pos2(area.left() + i as f32 * (width + GAP), area.top()), vec2(width, area.height()));
            let on = *look == chosen;
            if w::choice_card(ui, card, on, look.name()) && !on {
                picked = Some(*look);
            }
            let sample = Rect::from_min_size(card.min, vec2(width, SAMPLE)).shrink(5.0);
            let own = look.theme(dark);
            ui.painter().rect_filled(sample, CornerRadius::same(6), own.bg);
            // The animal under the pointer shows how it moves.
            let lively = animate && ui.rect_contains_pointer(card);
            scene::show_sample(ui, sample, own, lively.then(|| (ui.input(|i| i.time) % 3600.0) as f32));
            if lively {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(14));
            }
            if on {
                let note = w::one_line(ui, "In use", w::SMALL, t.muted, width);
                w::put(ui, Align2::RIGHT_TOP, pos2(card.right() - SIDE, card.top() + SAMPLE + 13.0), note);
            }
            let height = stack.height();
            stack.show(ui, card.left() + SIDE, card.top() + SAMPLE + 12.0 + height / 2.0);
        }
    }
    picked
}
