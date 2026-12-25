//! The controls every page is built from. Each one tells screen readers its name and state.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Galley, Id, Margin, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    Ui, UiBuilder, Vec2, WidgetInfo, accesskit, pos2, vec2,
};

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

pub const VERDICT: Style = style(Face::GaugeNarrow, 44.0);
pub const PAGE_TITLE: Style = style(Face::GaugeStrong, 32.0);
pub const SECTION: Style = style(Face::GaugeStrong, 20.0);
pub const TOTAL: Style = style(Face::GaugeStrong, 24.0);
pub const BIG_FIGURE: Style = style(Face::Gauge, 34.0);
pub const FIGURE: Style = style(Face::Gauge, 16.0);
pub const BODY: Style = style(Face::Text, 14.0);
pub const STRONG: Style = style(Face::Strong, 14.0);
pub const SMALL: Style = style(Face::Text, 13.0);
pub const LEAD: Style = Style { face: Face::Text, size: 14.0, line: Some(21.0) };
pub const LEAD_LARGE: Style = Style { face: Face::Text, size: 15.0, line: Some(21.0) };
pub const LEAD_SMALL: Style = Style { face: Face::Text, size: 13.0, line: Some(19.0) };
const SYMBOL: Style = style(Face::Symbols, 16.0);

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
    paragraph(ui, title, PAGE_TITLE, t.ink, f32::INFINITY);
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
    let frame = Frame::NONE.fill(theme(ui).surface).corner_radius(CornerRadius::same(10)).inner_margin(padding);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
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
        None => {
            let t = theme(ui);
            ui.painter().rect_filled(plate, 6.0, t.raised);
            glyph(ui, plate.center(), symbol, 15.0, t.muted);
        }
    }
}

/// A plain bar: its length is the measurement, so it has no track.
pub fn bar(ui: &mut Ui, left: f32, middle: f32, width: f32, share: f64) -> Response {
    let area = Rect::from_min_size(pos2(left, middle - 10.0), vec2(width, 20.0));
    let filled = Rect::from_min_size(pos2(left, middle - 3.0), vec2(width * share.clamp(0.0, 1.0) as f32, 6.0));
    if filled.width() > 0.5 {
        ui.painter().rect_filled(filled, CornerRadius { nw: 0, sw: 0, ne: 3, se: 3 }, theme(ui).data);
    }
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    ui.interact(area, id, Sense::hover())
}

// ---- Controls ------------------------------------------------------------------------------

/// Only shown to people who use the keyboard: a click does not give a control the focus.
fn focus_ring(ui: &Ui, response: &Response, distance: f32, radius: f32) {
    if response.has_focus() {
        let stroke = Stroke::new(2.0, theme(ui).accent_edge);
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
        Self { text, symbol: None, name: text.into(), enabled: true, primary: false, padding: vec2(14.0, 7.0) }
    }

    /// The one button on a page that does what the page is for.
    pub fn primary(text: &'a str) -> Self {
        Self { primary: true, padding: vec2(20.0, 9.0), ..Self::new(text) }
    }

    /// As tall as a primary button, to stand next to one.
    pub fn tall(self) -> Self {
        Self { padding: vec2(16.0, 9.0), ..self }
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
        let (style, color) = if self.primary { (STRONG, t.on_accent) } else { (BODY, t.ink) };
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
            _ if response.is_pointer_button_down_on() => 0.65,
            _ if response.hovered() => 0.82,
            _ => 1.0,
        });
        painter.rect_filled(rect, 6.0, if self.primary { t.accent } else { t.raised });
        let label = self.label(ui);
        let mut left = rect.left() + self.padding.x;
        if let Some(symbol) = self.symbol {
            painter.text(pos2(left + 7.0, rect.center().y), Align2::CENTER_CENTER, symbol, SYMBOL.face.at(14.0), t.ink);
            left += 22.0;
        }
        painter.galley(pos2(left, rect.top() + self.padding.y), label, Color32::PLACEHOLDER);
        focus_ring(ui, &response, 3.0, 8.0);
        response
    }
}

/// Returns true when the user flips it.
pub fn tick_box(ui: &mut Ui, left: f32, middle: f32, on: bool, enabled: bool, name: &str) -> bool {
    let t = theme(ui);
    let rect = Rect::from_min_size(pos2(left, middle - 11.0), Vec2::splat(22.0));
    let response = interact(ui, rect, ui.scope_id().with(("tick", name)), enabled);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, name));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(if enabled { 1.0 } else { 0.35 });
    let edge = if on { t.accent_edge } else if response.hovered() && enabled { t.ink } else { t.control };
    painter.rect(rect, 5.0, if on { t.accent } else { t.surface }, Stroke::new(1.5, edge), StrokeKind::Inside);
    if on {
        painter.text(rect.center(), Align2::CENTER_CENTER, "\u{E73E}", SYMBOL.face.at(13.0), t.on_accent);
    }
    focus_ring(ui, &response, 3.0, 8.0);
    response.clicked()
}

pub const SWITCH_WIDTH: f32 = 78.0;

/// An on/off switch with its state in words. Returns true when the user flips it.
pub fn switch(ui: &mut Ui, right: f32, middle: f32, on: bool, enabled: bool, name: &str) -> bool {
    let t = theme(ui);
    let rect = Rect::from_min_max(pos2(right - SWITCH_WIDTH, middle - 11.0), pos2(right, middle + 11.0));
    let response = interact(ui, rect, ui.scope_id().with(("switch", name)), enabled);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, on, name));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(if enabled { 1.0 } else { 0.4 });

    let (word, color) = if on { ("On", t.ink) } else { ("Off", t.muted) };
    painter.text(pos2(rect.left() + 26.0, middle), Align2::RIGHT_CENTER, word, BODY.face.at(BODY.size), color);
    let track = Rect::from_min_max(pos2(right - 42.0, rect.top()), rect.max);
    let edge = if on { t.accent_edge } else if response.hovered() && enabled { t.ink } else { t.control };
    painter.rect(track, 11.0, if on { t.accent } else { t.surface }, Stroke::new(1.5, edge), StrokeKind::Inside);
    let knob = if on { pos2(track.right() - 11.0, middle) } else { pos2(track.left() + 11.0, middle) };
    painter.circle_filled(knob, 6.0, if on { t.on_accent } else { t.control });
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
    let edge = if on { t.accent_edge } else if response.hovered() && enabled { t.ink } else { t.control };
    ui.painter().circle(ring, 10.25, if on { t.accent } else { t.surface }, Stroke::new(1.5, edge));
    if on {
        ui.painter().circle_filled(ring, 4.0, t.on_accent);
    }
    focus_ring(ui, &response, 3.0, 8.0);
    response.clicked()
}

pub const TEXT_BOX_HEIGHT: f32 = 33.0;

pub fn text_box(ui: &mut Ui, rect: Rect, text: &mut String, name: &str) -> Response {
    let t = theme(ui);
    let id = ui.scope_id().with(("box", name));
    let edge = if ui.memory(|m| m.has_focus(id)) { t.accent_edge } else { t.control };
    ui.painter().rect(rect, 6.0, t.bg, Stroke::new(1.0, edge), StrokeKind::Inside);
    let edit = TextEdit::singleline(text)
        .id(id)
        .frame(Frame::NONE)
        .font(BODY.face.at(BODY.size))
        .text_color(t.ink)
        .margin(Margin::ZERO)
        .align(Align2::LEFT_CENTER)
        .desired_width(rect.width() - 18.0);
    ui.place(rect.shrink2(vec2(9.0, 7.0)), edit).accessible_name(name)
}

pub fn menu_item(ui: &mut Ui, rect: Rect, symbol: &str, text: &str, selected: bool) -> bool {
    let t = theme(ui);
    let response = interact(ui, rect, ui.scope_id().with(("menu", text)), true);
    response.widget_info(|| WidgetInfo::labeled(Role::Tab, true, text));
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_selected(selected));
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, 6.0, if selected { t.raised } else { t.surface });
    }
    if selected {
        let mark = Rect::from_center_size(pos2(rect.left() + 2.0, rect.center().y), vec2(4.0, 18.0));
        ui.painter().rect_filled(mark, 2.0, t.accent);
    }
    glyph(ui, pos2(rect.left() + 22.0, rect.center().y), symbol, 16.0, t.ink);
    let label = one_line(ui, text, if selected { STRONG } else { BODY }, t.ink, rect.width() - 50.0);
    let top = rect.center().y - label.size().y / 2.0;
    ui.painter().galley(pos2(rect.left() + 44.0, top), label, Color32::PLACEHOLDER);
    focus_ring(ui, &response, 0.0, 6.0);
    response.clicked()
}

/// A row with a button on the right, for actions that need a sentence of explanation.
pub fn action_row(ui: &mut Ui, first: bool, name: &str, detail: &str, button: Button) -> bool {
    let width = button.size(ui).x;
    let stack = Stack::new(ui, name, detail, ui.available_width() - width - 24.0);
    let area = row(ui, first, 12.0, stack.height().max(button.size(ui).y));
    stack.show(ui, area.left(), area.center().y);
    button.show(ui, Align2::RIGHT_CENTER, area.right_center()).clicked()
}

/// A row with a switch on the right. Returns true when the user flips it.
pub fn switch_row(ui: &mut Ui, first: bool, name: &str, detail: &str, on: bool, enabled: bool) -> bool {
    let stack = Stack::new(ui, name, detail, ui.available_width() - SWITCH_WIDTH - 24.0);
    let area = row(ui, first, 12.0, stack.height());
    stack.show(ui, area.left(), area.center().y);
    switch(ui, area.right(), area.center().y, on, enabled, name)
}

/// A row that only tells something.
pub fn text_row(ui: &mut Ui, first: bool, name: &str, detail: &str) {
    let stack = Stack::new(ui, name, detail, ui.available_width());
    let area = row(ui, first, 12.0, stack.height());
    stack.show(ui, area.left(), area.center().y);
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
