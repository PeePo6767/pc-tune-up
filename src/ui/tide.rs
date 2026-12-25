//! After a cleanup, a tide of sand rises over the window, says how much was freed, and goes down again.

use std::time::Instant;

use egui::{Align2, Area, Color32, Context, Id, Mesh, Order, Rect, Sense, Shape, pos2, vec2};

use super::theme;
use super::widgets as w;

const RISES: f32 = 0.75;
const STAYS: f32 = 1.1;
const FALLS: f32 = 0.7;

pub struct Tide {
    text: String,
    since: Instant,
    /// Seconds to skip, after a click.
    ahead: f32,
}

impl Tide {
    pub fn new(text: String) -> Self {
        Self { text, since: Instant::now(), ahead: 0.0 }
    }

    /// Returns false once it is gone.
    pub fn show(&mut self, ctx: &Context) -> bool {
        let age = self.since.elapsed().as_secs_f32() + self.ahead;
        if age >= RISES + STAYS + FALLS {
            return false;
        }
        let up = match age {
            a if a < RISES => 1.0 - (1.0 - a / RISES).powi(3),
            a if a < RISES + STAYS => 1.0,
            a => 1.0 - ((a - RISES - STAYS) / FALLS).powi(2),
        };
        let window = ctx.content_rect();
        Area::new(Id::unique("tide")).order(Order::Foreground).fixed_pos(window.min).show(ctx, |ui| {
            // It covers the buttons, so a click must not reach them. It sends the tide back instead.
            let clicked = ui.interact(window, ui.scope_id().with("sea"), Sense::CLICK).clicked();
            if clicked && age < RISES + STAYS {
                self.ahead += RISES + STAYS - age;
            }
            let t = theme::theme(ui);
            // High enough at the top for the waves to leave the window.
            let level = window.bottom() + 40.0 - (window.height() + 140.0) * up;
            let surface = |x: f32| {
                let x = (x - window.left()) / 260.0;
                level + 30.0 * (x * 1.1 + age * 2.1).sin() + 17.0 * (x * 2.3 - age * 2.9).sin()
            };
            let (mut sand, mut foam) = (Mesh::default(), Mesh::default());
            let columns = (window.width() / 8.0).ceil() as u32;
            for i in 0..=columns {
                let x = window.left() + i as f32 * window.width() / columns as f32;
                let y = surface(x);
                sand.colored_vertex(pos2(x, y), t.tide);
                sand.colored_vertex(pos2(x, window.bottom().max(y)), t.tide_deep);
                // Thicker on the slopes that face the light.
                let slope = ((surface(x + 4.0) - surface(x - 4.0)) / 8.0).clamp(-0.4, 0.4);
                foam.colored_vertex(pos2(x, y - 1.0), t.foam);
                foam.colored_vertex(pos2(x, y + 2.0 + 5.0 * slope.max(0.0)), t.foam);
                if i > 0 {
                    for mesh in [&mut sand, &mut foam] {
                        let n = i * 2;
                        mesh.add_triangle(n - 2, n - 1, n);
                        mesh.add_triangle(n - 1, n, n + 1);
                    }
                }
            }
            ui.painter().extend([Shape::mesh(sand), Shape::mesh(foam)]);

            // The words are uncovered by the sand, and go under with it.
            let text = w::one_line(ui, &self.text, w::PAGE_TITLE.sized(44.0), t.on_tide, window.width() - 60.0);
            let place = Rect::from_center_size(window.center(), text.size());
            let seen = ((place.top() - surface(window.center().x) - 24.0) / 60.0).clamp(0.0, 1.0);
            let at = Align2::CENTER_CENTER.anchor_size(window.center() + vec2(0.0, 14.0 * (1.0 - seen)), text.size());
            ui.painter().add(egui::epaint::TextShape::new(at.min, text, Color32::PLACEHOLDER).with_opacity_factor(seen));
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(14));
        true
    }
}
