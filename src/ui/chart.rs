//! The last two minutes of one measurement, as columns of dots. Point at it to read an earlier value.

use std::collections::VecDeque;

use egui::{Rect, Sense, Ui, pos2};

use super::dots::Dots;
use super::theme::theme;

const CAPACITY: usize = 60;
pub const HEIGHT: f32 = 48.0;
/// Distance between two dots.
const PITCH: f32 = 4.0;

pub struct History {
    samples: VecDeque<Option<f64>>,
    /// Top of the scale, or None to fit the data.
    top: Option<f64>,
    /// None when it only matters what the values were, and not when.
    seconds_apart: Option<usize>,
    /// Shows everything from start to end, however long that is.
    is_whole: bool,
    /// With a fitted scale, stops tiny values from filling the chart.
    smallest_top: f64,
}

impl History {
    pub fn with_top(top: f64) -> Self {
        Self { samples: VecDeque::new(), top: Some(top), seconds_apart: Some(2), is_whole: false, smallest_top: top }
    }

    pub fn fitted(smallest_top: f64) -> Self {
        Self { samples: VecDeque::new(), top: None, seconds_apart: Some(2), is_whole: false, smallest_top }
    }

    /// For something that was measured once.
    pub fn trace(smallest_top: f64) -> Self {
        Self { seconds_apart: None, ..Self::fitted(smallest_top) }
    }

    /// For something that is over, given as shares from 0 to 1.
    pub fn whole(shares: &[f32]) -> Self {
        Self { samples: shares.iter().map(|s| Some(*s as f64)).collect(), seconds_apart: None, is_whole: true, ..Self::with_top(1.0) }
    }

    /// None leaves a gap.
    pub fn add(&mut self, value: Option<f64>) {
        self.samples.push_back(value);
        if self.samples.len() > CAPACITY {
            self.samples.pop_front();
        }
    }

    /// Draws the newest samples that fit, one column each. Returns the text for the value under the pointer, if there is one.
    pub fn show(&self, ui: &mut Ui, area: Rect, format: impl Fn(f64) -> String) -> Option<String> {
        let t = theme(ui);
        let id = ui.next_auto_id();
        ui.skip_ahead_auto_ids(1);
        let pointer = ui.interact(area, id, Sense::hover()).hover_pos();
        let columns = ((area.width() / PITCH) as usize).min(CAPACITY);
        let rows = (area.height() / PITCH) as usize;
        let count = self.samples.len();
        // Counted back from the end, like the columns.
        let sample_at = |column: usize| if self.is_whole { column * count / columns.max(1) } else { column };
        let largest = self.samples.iter().rev().take(columns).flatten().copied().fold(0.0, f64::max);
        let top = self.top.unwrap_or(self.smallest_top.max(largest * 1.15));

        // Counted back from the newest sample, which is at the right.
        let ago = pointer.map(|p| ((area.right() - p.x) / PITCH) as usize).filter(|column| *column < columns && sample_at(*column) < count);
        let mut dots = Dots::new(ui, columns * rows / 2);
        for column in 0..columns {
            let sample = count.checked_sub(sample_at(column) + 1).and_then(|i| self.samples[i]);
            // Anything above zero shows at least one dot.
            let filled = sample.map_or(0, |v| ((v / top).min(1.0) * rows as f64).ceil() as usize);
            let x = area.right() - (column as f32 + 0.5) * PITCH;
            let strong = ago.is_none_or(|ago| ago == column);
            for row in 0..filled.max(1) {
                let color = match () {
                    _ if filled == 0 => t.data_soft,
                    _ if !strong => t.edge,
                    // The newest one stands out, and so does the outline of the rest.
                    _ if row + 1 == filled || column == 0 || ago.is_some() => t.data,
                    _ => t.data.gamma_multiply(0.4),
                };
                dots.add(pos2(x, area.bottom() - (row as f32 + 0.5) * PITCH), 1.45, color);
            }
        }
        dots.show(ui.painter());
        ago.map(|ago| {
            let value = self.samples[count - 1 - sample_at(ago)].map_or("No answer".into(), format);
            match self.seconds_apart {
                None => value,
                Some(_) if ago == 0 => format!("{value}, now"),
                Some(seconds) => format!("{value}, {} seconds ago", ago * seconds),
            }
        })
    }
}
