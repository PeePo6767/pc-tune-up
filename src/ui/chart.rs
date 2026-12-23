//! The last two minutes of one measurement. Point at it to read an earlier value.

use std::collections::VecDeque;

use egui::epaint::{Mesh, PathStroke};
use egui::{Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::theme::theme;

const CAPACITY: usize = 60;
const SECONDS_PER_SAMPLE: usize = 2;
pub const HEIGHT: f32 = 48.0;

pub struct History {
    samples: VecDeque<Option<f64>>,
    /// Top of the scale, or None to fit the data.
    top: Option<f64>,
    /// With a fitted scale, stops tiny values from filling the chart.
    smallest_top: f64,
}

impl History {
    pub fn with_top(top: f64) -> Self {
        Self { samples: VecDeque::new(), top: Some(top), smallest_top: top }
    }

    pub fn fitted(smallest_top: f64) -> Self {
        Self { samples: VecDeque::new(), top: None, smallest_top }
    }

    /// None leaves a gap.
    pub fn add(&mut self, value: Option<f64>) {
        self.samples.push_back(value);
        if self.samples.len() > CAPACITY {
            self.samples.pop_front();
        }
    }

    /// Draws the chart. Returns the text for the value under the pointer, if there is one.
    pub fn show(&self, ui: &mut Ui, area: Rect, format: impl Fn(f64) -> String) -> Option<String> {
        let t = theme(ui);
        let id = ui.next_auto_id();
        ui.skip_ahead_auto_ids(1);
        let pointer = ui.interact(area, id, Sense::hover()).hover_pos();
        let painter = ui.painter().with_clip_rect(area.expand(2.0));
        let floor = area.bottom() - 1.0;
        painter.rect_filled(Rect::from_min_size(pos2(area.left(), floor), vec2(area.width(), 1.0)), 0.0, t.data_soft);

        let count = self.samples.len();
        if count == 0 {
            return None;
        }
        let largest = self.samples.iter().flatten().copied().fold(0.0, f64::max);
        let top = self.top.unwrap_or(self.smallest_top.max(largest * 1.15));
        // The line fills the width soon after the app opens, then squeezes up until two minutes fit.
        let step = (area.width() - 4.0) / (count - 1).max(5) as f32;
        let right = area.right() - 4.0;
        let at = |index: usize, value: f64| -> Pos2 {
            pos2(right - (count - 1 - index) as f32 * step, floor - (value / top).min(1.0) as f32 * (area.height() - 6.0))
        };

        let mut run: Vec<Pos2> = Vec::new();
        for index in 0..=count {
            if let Some(Some(value)) = self.samples.get(index) {
                run.push(at(index, *value));
                continue;
            }
            if run.len() > 1 {
                let mut area = Mesh::default();
                for (i, p) in run.iter().enumerate() {
                    area.colored_vertex(*p, t.data_soft);
                    area.colored_vertex(pos2(p.x, floor), t.data_soft);
                    if i > 0 {
                        let n = i as u32 * 2;
                        area.add_triangle(n - 2, n - 1, n);
                        area.add_triangle(n - 1, n, n + 1);
                    }
                }
                painter.add(Shape::mesh(area));
                painter.line(std::mem::take(&mut run), PathStroke::new(2.0, t.data));
            }
            run.clear();
        }

        // Counted back from the newest sample.
        let ago = pointer.map(|p| (((right - p.x) / step).round().max(0.0) as usize).min(count - 1));
        let marked = count - 1 - ago.unwrap_or(0);
        if let Some(value) = self.samples[marked] {
            let p = at(marked, value);
            if ago.is_some() {
                let line = Rect::from_min_size(pos2(p.x.round(), area.top()), vec2(1.0, area.height() - 1.0));
                painter.rect_filled(line, 0.0, t.edge);
            }
            painter.circle(p, 5.0, t.data, Stroke::new(2.0, t.surface));
        }
        ago.map(|ago| {
            let value = self.samples[marked].map_or("No answer".into(), format);
            let when = if ago == 0 { "now".into() } else { format!("{} seconds ago", ago * SECONDS_PER_SAMPLE) };
            format!("{value}, {when}")
        })
    }
}
