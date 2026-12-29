//! The controls every page is built from. Each one tells screen readers its name and state.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Galley, Id, Margin, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    Ui, UiBuilder, Vec2, WidgetInfo, accesskit, pos2, vec2,
};

use super::dots::Dots;
use super::icons::Icons;
use super::theme::{Face, theme};

// ---- Text ----------------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Style {
    pub face: Face,
    pub size: f32,
    /// Distance between lines, or None for what the font suggests.
    pub line: Option<f32>,
}

const fn style(face: Face, size: f32) -> Style {
    Style { face, size, line: None }
}

pub const VERDICT: Style = style(Face::Display, 23.0);
pub const PAGE_TITLE: Style = style(Face::Display, 26.0);
pub const STAGE_TITLE: Style = style(Face::Display, 31.0);
pub const SECTION: Style = style(Face::Strong, 15.0);
pub const TOTAL: Style = style(Face::Display, 19.0);
pub const BIG_FIGURE: Style = style(Face::Display, 26.0);
pub const FIGURE: Style = style(Face::Strong, 13.5);
pub const BODY: Style = style(Face::Text, 13.5);
pub const STRONG: Style = style(Face::Strong, 13.5);
pub const SMALL: Style = style(Face::Text, 12.5);
pub const LEAD: Style = Style { face: Face::Text, size: 13.5, line: Some(20.0) };
pub const LEAD_SMALL: Style = Style { face: Face::Text, size: 12.5, line: Some(18.0) };
const SYMBOL: Style = style(Face::Symbols, 15.0);

/// The widest a paragraph gets, so lines stay easy to read.
pub const READING_WIDTH: f32 = 620.0;

impl Style {
    pub fn sized(self, size: f32) -> Self {
        Self { size, ..self }
    }
}

fn lay_out(ui: &Ui, text: &str, style: Style, color: Color32, width: f32, max_rows: usize) -> Arc<Galley> {
    let format = TextFormat { font_id: style.face.at(style.size), color, line_height: style.line, ..Default::default() };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping { max_width: width.max(0.0), max_rows, break_anywhere: max_rows == 1, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// As many lines as it takes.
pub fn wrapped(ui: &Ui, text: &str, style: Style, color: Color32, width: f32) -> Arc<Galley> {
    lay_out(ui, text, style, color, width, usize::MAX)
}

/// A single line, cut short with "…" if it does not fit.
pub fn one_line(ui: &Ui, text: &str, style: Style, color: Color32, width: f32) -> Arc<Galley> {
    lay_out(ui, text, style, color, width, 1)
}

/// Draws text with the given corner or side at `at`.
pub fn put(ui: &mut Ui, anchor: Align2, at: Pos2, galley: Arc<Galley>) -> Response {
    let rect = anchor.anchor_size(at, galley.size());
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &galley.job.text));
    ui.painter().galley(rect.min, galley, Color32::PLACEHOLDER);
    response
}

/// Takes the next `height` of the page, over the full width.
pub fn block(ui: &mut Ui, height: f32) -> Rect {
    let size = vec2(ui.available_width(), height);
    ui.allocate_exact_size(size, Sense::hover()).0
}

/// A paragraph on its own lines.
pub fn paragraph(ui: &mut Ui, text: &str, style: Style, color: Color32, max_width: f32) -> Response {
    let galley = wrapped(ui, text, style, color, ui.available_width().min(max_width));
    let rect = block(ui, galley.size().y);
    put(ui, Align2::LEFT_TOP, rect.min, galley)
}

/// Text that screen readers announce when it changes. Takes no space when empty.
pub fn status(ui: &mut Ui, text: &str, style: Style, color: Color32, above: f32, below: f32) {
    if text.is_empty() {
        return;
    }
    ui.add_space(above);
    announce(&paragraph(ui, text, style, color, f32::INFINITY));
    ui.add_space(below);
}

pub fn announce(response: &Response) {
    response.ctx.accesskit_node_builder(response.id, |node| node.set_live(accesskit::Live::Polite));
}

pub fn page_head(ui: &mut Ui, title: &str, lead: &str) {
    let t = theme(ui);
    paragraph(ui, title, STAGE_TITLE, t.ink, f32::INFINITY);
    ui.add_space(4.0);
    paragraph(ui, lead, LEAD, t.muted, READING_WIDTH);
}

pub fn section(ui: &mut Ui, title: &str, above: f32, below: f32) {
    ui.add_space(above);
    paragraph(ui, title, SECTION, theme(ui).ink, f32::INFINITY);
    ui.add_space(below);
}

pub fn glyph(ui: &Ui, center: Pos2, symbol: &str, size: f32, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, symbol, SYMBOL.face.at(size), color);
}

/// A name with a line of detail under it.
pub struct Stack {
    name: Arc<Galley>,
    detail: Arc<Galley>,
}

impl Stack {
    const GAP: f32 = 2.0;

    pub fn new(ui: &Ui, name: &str, detail: &str, width: f32) -> Self {
        let t = theme(ui);
        Self { name: one_line(ui, name, STRONG, t.ink, width), detail: wrapped(ui, detail, SMALL, t.muted, width) }
    }

    /// Keeps the detail on one line too, for paths and lists that must stay even.
    pub fn compact(ui: &Ui, name: &str, detail: &str, width: f32) -> Self {
        let t = theme(ui);
        Self { name: one_line(ui, name, STRONG, t.ink, width), detail: one_line(ui, detail, SMALL, t.muted, width) }
    }

    pub fn height(&self) -> f32 {
        self.name.size().y + Self::GAP + self.detail.size().y
    }

    /// Draws both, centered on `middle`. Returns the space they take.
    pub fn show(self, ui: &mut Ui, left: f32, middle: f32) -> Rect {
        let top = middle - self.height() / 2.0;
        let detail_top = top + self.name.size().y + Self::GAP;
        let name = put(ui, Align2::LEFT_TOP, pos2(left, top), self.name);
        let detail = put(ui, Align2::LEFT_TOP, pos2(left, detail_top), self.detail);
        name.rect.union(detail.rect)
    }
}

// ---- Surfaces ------------------------------------------------------------------------------

pub fn panel<R>(ui: &mut Ui, padding: Margin, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme(ui);
    let frame = Frame::NONE.fill(t.surface).corner_radius(CornerRadius::same(9)).inner_margin(padding);
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    ui.painter().rect_stroke(shown.response.rect, 9.0, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    shown.inner
}

/// A panel with a fixed place, for measurements.
pub fn board<R>(ui: &mut Ui, area: Rect, id: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme(ui);
    ui.painter().rect(area, 9.0, t.surface, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    inside(ui, area, id, add)
}

/// A strip over a list, for the names of its columns. The picture of the page stands on it. Returns the space inside.
pub fn shelf(ui: &mut Ui, height: f32) -> Rect {
    let t = theme(ui);
    let area = block(ui, height).with_max_x(ui.max_rect().right() - SCROLL_MARGIN);
    ui.painter().rect(area, 9.0, t.field, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    ui.add_space(8.0);
    area.shrink2(vec2(20.0, 0.0))
}

/// A panel that holds rows.
pub fn list<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    panel(ui, Margin::symmetric(20, 0), add)
}

/// Takes space for one row and draws the line that separates it from the row above.
pub fn row(ui: &mut Ui, first: bool, padding: f32, content: f32) -> Rect {
    let line = if first { 0.0 } else { 1.0 };
    let rect = block(ui, line + padding * 2.0 + content);
    if !first {
        let top = Rect::from_min_size(rect.min, vec2(rect.width(), 1.0));
        ui.painter().rect_filled(top, 0.0, theme(ui).line);
    }
    Rect::from_min_max(pos2(rect.left(), rect.top() + line + padding), pos2(rect.right(), rect.bottom() - padding))
}

/// What the colors of the dots mean, side by side, with the left end at `at`.
pub fn key(ui: &mut Ui, at: Pos2, width: f32, entries: &[(Color32, String)]) {
    let t = theme(ui);
    let most = width / entries.len().max(1) as f32 - 14.0;
    let mut left = at.x;
    for (color, text) in entries {
        ui.painter().circle_filled(pos2(left + 3.5, at.y + 0.5), 3.5, *color);
        let text = one_line(ui, text, SMALL, t.ink, most);
        left = put(ui, Align2::LEFT_CENTER, pos2(left + 13.0, at.y), text).rect.right() + 20.0;
    }
}

/// Shares of a whole as rows of dots: from, to and color. What no part covers stays faint.
pub fn dots(ui: &Ui, area: Rect, parts: &[(f32, f32, Color32)]) {
    const PITCH: f32 = 5.0;
    let rest = theme(ui).data_soft;
    let (columns, rows) = ((area.width() / PITCH) as usize, ((area.height() / PITCH) as usize).max(1));
    let mut colors = vec![rest; columns];
    for &(from, to, color) in parts.iter().filter(|p| p.1 > p.0) {
        let from = ((from * columns as f32).round() as usize).min(columns.saturating_sub(1));
        let to = ((to * columns as f32).round() as usize).clamp(from + 1, columns.max(from + 1)); // even a sliver gets a dot
        colors.iter_mut().take(to).skip(from).for_each(|c| *c = color);
    }
    let left = area.left() + PITCH / 2.0;
    let top = area.center().y - (rows - 1) as f32 * PITCH / 2.0;
    let place = |i: usize| pos2(left + (i / rows) as f32 * PITCH, top + (i % rows) as f32 * PITCH);
    let mut dots = Dots::new(ui, columns * rows);
    (0..columns * rows).for_each(|i| dots.add(place(i), 1.8, colors[i / rows]));
    dots.show(ui.painter());
}

/// A size, and how it compares to the largest one in the list. Both end at `at`.
pub fn amount(ui: &mut Ui, at: Pos2, size: Arc<Galley>, share: f32, color: Color32) {
    const WIDTH: f32 = 75.0;
    let top = at.y - (size.size().y + 9.0) / 2.0;
    let bar = Rect::from_min_size(pos2(at.x - WIDTH + 1.0, top + size.size().y + 3.0), vec2(WIDTH, 5.0));
    put(ui, Align2::RIGHT_TOP, pos2(at.x, top), size);
    dots(ui, bar, &[(0.0, share, color)]);
}

/// The scroll bar sits in the right margin, so rows keep the same width as the column headings.
pub const SCROLL_MARGIN: f32 = 24.0;

pub fn scroll(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width() - SCROLL_MARGIN);
        add(ui);
    });
}

/// Draws inside `rect` without moving the page along.
pub fn inside<R>(ui: &mut Ui, rect: Rect, id: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(egui::Layout::top_down(Align::LEFT)));
    add(&mut child)
}

/// The icon at the start of a row: the real one, or a symbol until it is loaded.
pub fn tile(ui: &mut Ui, icons: &mut Icons, left: f32, middle: f32, path: Option<&std::path::Path>, symbol: &str) {
    let plate = Rect::from_center_size(pos2(left + 15.0, middle), Vec2::splat(30.0));
    match path.and_then(|p| icons.get(ui.ctx(), p)) {
        Some(texture) => {
            let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            ui.painter().image(texture, plate.shrink(1.0), all, Color32::WHITE);
        }
        None => sign(ui, left, middle, symbol),
    }
}

/// A symbol on a small plate, for rows that are not about an app.
pub fn sign(ui: &Ui, left: f32, middle: f32, symbol: &str) {
    let t = theme(ui);
    let plate = Rect::from_center_size(pos2(left + 15.0, middle), Vec2::splat(30.0));
    ui.painter().rect(plate, 7.0, t.raised, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    glyph(ui, plate.center(), symbol, 14.0, t.ink);
}

/// A bar of dots: its length is the measurement, so it has no track.
pub fn bar(ui: &mut Ui, left: f32, middle: f32, width: f32, share: f64) -> Response {
    let area = Rect::from_min_size(pos2(left, middle - 10.0), vec2(width, 20.0));
    let filled = Rect::from_min_size(area.min, vec2((width * share.clamp(0.0, 1.0) as f32).max(5.0), 20.0));
    if share > 0.002 {
        dots(ui, filled.shrink2(vec2(0.0, 5.0)), &[(0.0, 1.0, theme(ui).data)]);
    }
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    ui.interact(area, id, Sense::hover())
}

// ---- Controls ------------------------------------------------------------------------------

/// Only shown to people who use the keyboard: a click does not give a control the focus.
fn focus_ring(ui: &Ui, response: &Response, distance: f32, radius: f32) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, theme(ui).ink);
        ui.painter().rect_stroke(response.rect.expand(distance), radius, stroke, StrokeKind::Inside);
    }
}

fn interact(ui: &Ui, rect: Rect, id: Id, enabled: bool) -> Response {
    ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() })
}

pub struct Button<'a> {
    text: &'a str,
    symbol: Option<&'a str>,
    name: String,
    enabled: bool,
    primary: bool,
    padding: Vec2,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, symbol: None, name: text.into(), enabled: true, primary: false, padding: vec2(12.0, 6.0) }
    }

    /// The one button on a page that does what the page is for.
    pub fn primary(text: &'a str) -> Self {
        Self { primary: true, padding: vec2(16.0, 8.0), ..Self::new(text) }
    }

    /// As tall as a primary button, to stand next to one.
    pub fn tall(self) -> Self {
        Self { padding: vec2(14.0, 8.0), ..self }
    }

    pub fn symbol(self, symbol: &'a str) -> Self {
        Self { symbol: Some(symbol), ..self }
    }

    /// What screen readers say, where the text alone does not tell which row it belongs to.
    pub fn name(self, name: String) -> Self {
        Self { name, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    fn label(&self, ui: &Ui) -> Arc<Galley> {
        let t = theme(ui);
        let (style, color) = if self.primary { (STRONG, t.on_primary) } else { (BODY, t.ink) };
        one_line(ui, self.text, style, color, f32::INFINITY)
    }

    pub fn size(&self, ui: &Ui) -> Vec2 {
        let text = self.label(ui).size();
        let symbol = if self.symbol.is_some() { 22.0 } else { 0.0 };
        // Capitals sit high in the line, so one more pixel below keeps the text in the middle.
        vec2(text.x + symbol, text.y + 1.0) + self.padding * 2.0
    }

    /// Draws the button with the given corner or side at `at`.
    pub fn show(self, ui: &mut Ui, anchor: Align2, at: Pos2) -> Response {
        let t = theme(ui);
        let rect = anchor.anchor_size(at, self.size(ui));
        let response = interact(ui, rect, ui.scope_id().with(("button", &self.name)), self.enabled);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, &self.name));

        let mut painter = ui.painter().clone();
        painter.multiply_opacity(match () {
            _ if !self.enabled => 0.4,
            _ if response.is_pointer_button_down_on() => 0.7,
            _ if self.primary && response.hovered() => 0.86,
            _ => 1.0,
        });
        let edge = if self.primary { t.primary } else if response.hovered() && self.enabled { t.control } else { t.edge };
        painter.rect(rect, 7.0, if self.primary { t.primary } else { t.raised }, Stroke::new(1.0, edge), StrokeKind::Inside);
        let label = self.label(ui);
        let mut left = rect.left() + self.padding.x;
        if let Some(symbol) = self.symbol {
            painter.text(pos2(left + 7.0, rect.center().y), Align2::CENTER_CENTER, symbol, SYMBOL.face.at(13.0), t.ink);
            left += 22.0;
        }
        painter.galley(pos2(left, rect.top() + self.padding.y), label, Color32::PLACEHOLDER);
        focus_ring(ui, &response, 3.0, 10.0);
        response
    }
}

/// Returns true when the user flips it.
pub fn tick_box(ui: &mut Ui, left: f32, middle: f32, on: bool, enabled: bool, name: &str) -> bool {
    let t = theme(ui);
    let rect = Rect::from_min_size(pos2(left, middle - 10.0), Vec2::splat(20.0));
    let response = interact(ui, rect, ui.scope_id().with(("tick", name)), enabled);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, name));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(if enabled { 1.0 } else { 0.35 });
    let edge = if on { t.accent } else if response.hovered() && enabled { t.ink } else { t.control };
    painter.rect(rect, 6.0, if on { t.accent } else { t.field }, Stroke::new(1.25, edge), StrokeKind::Inside);
    if on {
        painter.text(rect.center(), Align2::CENTER_CENTER, "\u{E73E}", SYMBOL.face.at(12.0), t.on_accent);
    }
    focus_ring(ui, &response, 3.0, 8.0);
    response.clicked()
}

pub const SWITCH_WIDTH: f32 = 72.0;

/// An on/off switch with its state in words. Returns true when the user flips it.
pub fn switch(ui: &mut Ui, right: f32, middle: f32, on: bool, enabled: bool, name: &str) -> bool {
    let t = theme(ui);
    let rect = Rect::from_min_max(pos2(right - SWITCH_WIDTH, middle - 11.0), pos2(right, middle + 11.0));
    let response = interact(ui, rect, ui.scope_id().with(("switch", name)), enabled);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, on, name));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(if enabled { 1.0 } else { 0.4 });

    let (word, color) = if on { ("On", t.ink) } else { ("Off", t.muted) };
    painter.text(pos2(rect.left() + 26.0, middle - 1.5), Align2::RIGHT_CENTER, word, BODY.face.at(BODY.size), color);
    let track = Rect::from_min_max(pos2(right - 36.0, middle - 10.0), pos2(right, middle + 10.0));
    let edge = if on { t.on } else if response.hovered() && enabled { t.ink } else { t.control };
    painter.rect(track, 10.0, if on { t.on } else { t.field }, Stroke::new(1.25, edge), StrokeKind::Inside);
    let slid = ui.ctx().animate_bool_responsive(response.id, on);
    let knob = pos2(track.left() + 10.0 + (track.width() - 20.0) * slid, middle);
    painter.circle_filled(knob, 6.5, if on { t.on_on } else { t.control });
    focus_ring(ui, &response, 3.0, 8.0);
    response.clicked()
}

/// How far the text of a choice starts from its circle.
pub const CHOICE_INDENT: f32 = 38.0;

/// Makes a whole row one choice out of several. Returns true when the user picks it.
pub fn choice(ui: &mut Ui, area: Rect, on: bool, enabled: bool, name: &str) -> bool {
    let t = theme(ui);
    let response = interact(ui, area, ui.scope_id().with(("choice", name)), enabled);
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, name));
    let ring = pos2(area.left() + 11.0, area.center().y);
    let edge = if on { t.on } else if response.hovered() && enabled { t.ink } else { t.control };
    ui.painter().circle(ring, 9.0, if on { t.on } else { t.field }, Stroke::new(1.25, edge));
    if on {
        ui.painter().circle_filled(ring, 3.75, t.on_on);
    }
    focus_ring(ui, &response, 3.0, 8.0);
    response.clicked()
}

/// The same as a card of its own. Draws only the card, and returns true when the user picks it.
pub fn choice_card(ui: &mut Ui, area: Rect, on: bool, name: &str) -> bool {
    let t = theme(ui);
    let response = interact(ui, area, ui.scope_id().with(("card", name)), true);
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    let edge = match () {
        _ if on => Stroke::new(1.5, t.on),
        _ if response.hovered() => Stroke::new(1.0, t.control),
        _ => Stroke::new(1.0, t.edge),
    };
    ui.painter().rect(area, 9.0, if on { t.field } else { t.surface }, edge, StrokeKind::Inside);
    focus_ring(ui, &response, 4.0, 12.0);
    response.clicked()
}

/// The heading of a column that sorts the list. Returns true when the user picks it.
pub fn column_head(ui: &mut Ui, anchor: Align2, at: Pos2, text: &str, on: bool) -> bool {
    let t = theme(ui);
    let size = one_line(ui, text, SMALL, t.muted, 200.0).size();
    let rect = anchor.anchor_size(at, size);
    let response = interact(ui, rect.expand2(vec2(6.0, 4.0)), ui.scope_id().with(("sort", text)), true);
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("Sort by {}", text.to_lowercase())));
    let color = if on || response.hovered() { t.ink } else { t.muted };
    let label = one_line(ui, text, SMALL, color, 200.0);
    ui.painter().galley(rect.min, label, Color32::PLACEHOLDER);
    if on {
        let line = Rect::from_min_size(rect.left_bottom() + vec2(0.0, 1.0), vec2(rect.width(), 1.0));
        ui.painter().rect_filled(line, 0.0, t.ink);
    }
    focus_ring(ui, &response, 1.0, 6.0);
    response.clicked()
}

pub const TEXT_BOX_HEIGHT: f32 = 31.0;

pub fn text_box(ui: &mut Ui, rect: Rect, text: &mut String, name: &str) -> Response {
    let t = theme(ui);
    let id = ui.scope_id().with(("box", name));
    let edge = if ui.memory(|m| m.has_focus(id)) { Stroke::new(1.5, t.ink) } else { Stroke::new(1.0, t.control) };
    ui.painter().rect(rect, 7.0, t.field, edge, StrokeKind::Inside);
    let edit = TextEdit::singleline(text)
        .id(id)
        .frame(Frame::NONE)
        .font(BODY.face.at(BODY.size))
        .text_color(t.ink)
        .margin(Margin::ZERO)
        .align(Align2::LEFT_CENTER)
        .desired_width(rect.width() - 18.0);
    ui.place(rect.shrink2(vec2(9.0, 6.0)), edit).accessible_name(name)
}

pub fn menu_item(ui: &mut Ui, rect: Rect, symbol: &str, text: &str, selected: bool) -> bool {
    let t = theme(ui);
    let response = interact(ui, rect, ui.scope_id().with(("menu", text)), true);
    response.widget_info(|| WidgetInfo::labeled(Role::Tab, true, text));
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_selected(selected));
    if selected {
        ui.painter().rect(rect, 7.0, t.chosen, Stroke::new(1.0, t.chosen_edge), StrokeKind::Inside);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 7.0, t.chosen.gamma_multiply(0.4));
    }
    let color = if selected || response.hovered() { t.ink } else { t.muted };
    glyph(ui, pos2(rect.left() + 18.0, rect.center().y), symbol, 15.0, color);
    let label = one_line(ui, text, STRONG, color, rect.width() - 44.0);
    let top = rect.center().y - label.size().y / 2.0;
    ui.painter().galley(pos2(rect.left() + 38.0, top), label, Color32::PLACEHOLDER);
    focus_ring(ui, &response, 0.0, 8.0);
    response.clicked()
}

/// The parts of a page that has several. The picture of the page stands on it. Returns the one the user picks.
pub fn tabs(ui: &mut Ui, names: &[&str], chosen: usize) -> Option<usize> {
    const HEIGHT: f32 = 44.0;
    const EDGE: f32 = 5.0;
    let t = theme(ui);
    let area = block(ui, HEIGHT);
    ui.painter().rect(area, 9.0, t.field, Stroke::new(1.0, t.edge), StrokeKind::Inside);
    let inner = area.shrink(EDGE);
    let width = (inner.width() - EDGE * (names.len() - 1) as f32) / names.len() as f32;
    let mut picked = None;
    for (i, name) in names.iter().enumerate() {
        let rect = Rect::from_min_size(inner.min + vec2(i as f32 * (width + EDGE), 0.0), vec2(width, inner.height()));
        let selected = i == chosen;
        let response = interact(ui, rect, ui.scope_id().with(("tab", name)), true);
        response.widget_info(|| WidgetInfo::labeled(Role::Tab, true, *name));
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_selected(selected));
        if selected {
            ui.painter().rect(rect, 6.0, t.chosen, Stroke::new(1.0, t.chosen_edge), StrokeKind::Inside);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, t.chosen.gamma_multiply(0.4));
        }
        let color = if selected || response.hovered() { t.ink } else { t.muted };
        let label = one_line(ui, name, STRONG, color, width - 12.0);
        ui.painter().galley(rect.center() - label.size() / 2.0, label, Color32::PLACEHOLDER);
        focus_ring(ui, &response, 1.0, 7.0);
        if response.clicked() && !selected {
            picked = Some(i);
        }
    }
    picked
}

/// Draws a row's symbol, if it has one.
fn lead(ui: &Ui, area: Rect, symbol: &str) {
    if !symbol.is_empty() {
        sign(ui, area.left(), area.center().y, symbol);
    }
}

fn indent(symbol: &str) -> f32 {
    if symbol.is_empty() { 0.0 } else { 46.0 }
}

/// A row with a button on the right, for actions that need a sentence of explanation.
pub fn action_row(ui: &mut Ui, first: bool, symbol: &str, name: &str, detail: &str, button: Button) -> bool {
    let width = button.size(ui).x;
    let stack = Stack::new(ui, name, detail, ui.available_width() - indent(symbol) - width - 24.0);
    let area = row(ui, first, 14.0, stack.height().max(button.size(ui).y));
    lead(ui, area, symbol);
    stack.show(ui, area.left() + indent(symbol), area.center().y);
    button.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked()
}

/// A row for something that takes a while: how far it is, and a button to stop it.
pub fn progress_row(ui: &mut Ui, first: bool, symbol: &str, name: &str, detail: &str, share: f32, button: Button) -> bool {
    const BAR: f32 = 160.0;
    let width = button.size(ui).x + 24.0 + BAR;
    let stack = Stack::new(ui, name, detail, ui.available_width() - indent(symbol) - width - 24.0);
    let area = row(ui, first, 14.0, stack.height().max(button.size(ui).y));
    lead(ui, area, symbol);
    stack.show(ui, area.left() + indent(symbol), area.center().y);
    let button = button.show(ui, Align2::RIGHT_CENTER, area.right_center());
    let bar = Rect::from_min_size(pos2(button.rect.left() - 24.0 - BAR, area.center().y - 5.0), vec2(BAR, 10.0));
    dots(ui, bar, &[(0.0, share, theme(ui).accent)]);
    button.clicked()
}

/// A row with a switch on the right. Returns true when the user flips it.
pub fn switch_row(ui: &mut Ui, first: bool, symbol: &str, name: &str, detail: &str, on: bool, enabled: bool) -> bool {
    let stack = Stack::new(ui, name, detail, ui.available_width() - indent(symbol) - SWITCH_WIDTH - 24.0);
    let area = row(ui, first, 14.0, stack.height());
    lead(ui, area, symbol);
    stack.show(ui, area.left() + indent(symbol), area.center().y);
    switch(ui, area.right(), area.center().y, on, enabled, name)
}

/// A row that only tells something.
pub fn text_row(ui: &mut Ui, first: bool, symbol: &str, name: &str, detail: &str) {
    let stack = Stack::new(ui, name, detail, ui.available_width() - indent(symbol));
    let area = row(ui, first, 14.0, stack.height());
    lead(ui, area, symbol);
    stack.show(ui, area.left() + indent(symbol), area.center().y);
}

/// A sentence next to a button, under a list.
pub fn footnote(ui: &mut Ui, text: &str, action: &str) -> bool {
    let button = Button::new(action);
    let size = button.size(ui);
    let note = wrapped(ui, text, SMALL, theme(ui).muted, ui.available_width() - 20.0 - 24.0 - size.x);
    let area = block(ui, note.size().y.max(size.y));
    put(ui, Align2::LEFT_CENTER, pos2(area.left() + 20.0, area.center().y), note);
    button.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked()
}
