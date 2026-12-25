//! Colors and fonts.
//!
//! Nearly black with a hint of green, thin outlines, and measurements drawn as dots. The light theme is pale sage.
//! Color rule: lime (accent) marks what can be cleared. Green (on) is something that is switched on. Everything else is ink.
//! Type rule: one family, Segoe UI. Titles and figures are its display cut.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Stroke, TextStyle, Ui};
use windows::Win32::UI::Shell::FOLDERID_Fonts;

use crate::{settings, win};

pub struct Theme {
    pub dark: bool,
    /// The title bar and the menu, around the page.
    pub frame: Color32,
    /// The selected menu item, and its outline.
    pub chosen: Color32,
    pub chosen_edge: Color32,
    pub bg: Color32,
    /// Panels.
    pub surface: Color32,
    /// The part of a panel that says what is going on, and text boxes.
    pub field: Color32,
    /// Buttons and icon plates.
    pub raised: Color32,
    /// Between rows.
    pub line: Color32,
    /// Around panels and buttons.
    pub edge: Color32,
    /// Outlines of unticked boxes and switches.
    pub control: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// The dust bunny.
    pub lime: Color32,
    /// The one button a page is for.
    pub primary: Color32,
    pub on_primary: Color32,
    pub on: Color32,
    pub on_on: Color32,
    pub data: Color32,
    pub data_soft: Color32,
    pub bad: Color32,
    /// The sand after a cleanup, from the top down, with its crest and the words on it.
    pub tide: Color32,
    pub tide_deep: Color32,
    pub foam: Color32,
    pub on_tide: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static DARK: Theme = Theme {
    dark: true,
    frame: rgb(0x050A09),
    chosen: rgb(0x3B4140),
    chosen_edge: rgb(0x565D5B),
    bg: rgb(0x070E0D),
    surface: rgb(0x0A1311),
    field: rgb(0x101A15),
    raised: rgb(0x131D1A),
    line: rgb(0x18221F),
    edge: rgb(0x2A3431),
    control: rgb(0x7D8A86),
    ink: rgb(0xEDF4F3),
    muted: rgb(0x9AA5A2),
    accent: rgb(0xB6F01A),
    on_accent: rgb(0x0A1211),
    lime: rgb(0xB6F01A),
    primary: rgb(0xE8EBEB),
    on_primary: rgb(0x0A1211),
    on: rgb(0x6BD388),
    on_on: rgb(0x07130C),
    data: rgb(0xD3DAD8),
    data_soft: rgb(0x232D2A),
    bad: rgb(0xFF7B72),
    tide: rgb(0xC8D0BB),
    tide_deep: rgb(0xAEB89C),
    foam: rgb(0xFFFFFF),
    on_tide: rgb(0x0A1211),
};

static LIGHT: Theme = Theme {
    dark: false,
    frame: rgb(0xCBD3BE),
    chosen: rgb(0xF2F5EA),
    chosen_edge: rgb(0x9FAA8E),
    bg: rgb(0xE8ECDF),
    surface: rgb(0xF3F6EC),
    field: rgb(0xFBFCF7),
    raised: rgb(0xFBFCF7),
    line: rgb(0xDDE3D1),
    edge: rgb(0xB9C2AA),
    control: rgb(0x68735F),
    ink: rgb(0x0E1713),
    muted: rgb(0x4A554B),
    accent: rgb(0x5F8A00),
    on_accent: rgb(0xFFFFFF),
    lime: rgb(0x8FCB00),
    primary: rgb(0x0E1713),
    on_primary: rgb(0xF3F6EC),
    on: rgb(0x1F8049),
    on_on: rgb(0xFFFFFF),
    data: rgb(0x2C3831),
    data_soft: rgb(0xCDD5C0),
    bad: rgb(0xB3122F),
    tide: rgb(0x1B2A22),
    tide_deep: rgb(0x0E1713),
    foam: rgb(0x8FCB00),
    on_tide: rgb(0xEDF4F3),
};

pub fn theme(ui: &Ui) -> &'static Theme {
    palette(ui.visuals().dark_mode)
}

pub fn palette(dark: bool) -> &'static Theme {
    if dark { &DARK } else { &LIGHT }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Text,
    Strong,
    Display,
    Symbols,
}

impl Face {
    const ALL: [Self; 4] = [Self::Text, Self::Strong, Self::Display, Self::Symbols];

    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Strong => "strong",
            Self::Display => "display",
            Self::Symbols => "symbols",
        }
    }

    /// Font files in the order to try them, with the weight and optical size to use if the file can vary.
    /// The later ones cover Windows 10, and the last ones exist on every Windows.
    #[allow(clippy::type_complexity)] // it only spells out the table below
    fn files(self) -> &'static [(&'static str, &'static [(&'static [u8; 4], f32)])] {
        match self {
            Self::Text => &[("SegUIVar.ttf", &[(b"wght", 400.0), (b"opsz", 10.5)]), ("segoeui.ttf", &[]), ("arial.ttf", &[])],
            Self::Strong => &[("SegUIVar.ttf", &[(b"wght", 600.0), (b"opsz", 10.5)]), ("seguisb.ttf", &[]), ("arialbd.ttf", &[])],
            Self::Display => &[("SegUIVar.ttf", &[(b"wght", 620.0), (b"opsz", 28.0)]), ("seguisb.ttf", &[]), ("arialbd.ttf", &[])],
            Self::Symbols => &[("SegoeIcons.ttf", &[]), ("segmdl2.ttf", &[])],
        }
    }

    pub fn at(self, size: f32) -> FontId {
        FontId::new(size, FontFamily::Name(self.name().into()))
    }
}

/// Uses the fonts that come with Windows, so none need to be shipped. Returns false if there are none.
fn install_fonts(ctx: &Context) -> bool {
    let Some(folder) = win::known_folder(&FOLDERID_Fonts) else { return false };
    let mut files = std::collections::HashMap::new();
    let mut fonts = FontDefinitions::empty();
    let mut loaded = Vec::new();
    for face in Face::ALL {
        let found = face.files().iter().find_map(|(file, axes)| {
            // The same file serves several faces, and is kept in memory once.
            let bytes = files.entry(*file).or_insert_with(|| std::fs::read(folder.join(file)).ok().map(Arc::new)).clone()?;
            let coords = VariationCoords::new(axes.iter().copied());
            Some(FontData::from_blob(bytes, 0).tweak(FontTweak { coords, ..Default::default() }))
        });
        if let Some(data) = found {
            fonts.font_data.insert(face.name().into(), Arc::new(data));
            loaded.push(face.name().to_owned());
        }
    }
    if !loaded.iter().any(|name| name == Face::Text.name()) {
        return false;
    }
    for face in Face::ALL {
        // The other faces step in for characters this one lacks.
        let mut order: Vec<String> = loaded.iter().filter(|n| *n == face.name()).cloned().collect();
        order.extend(loaded.iter().filter(|n| *n != face.name()).cloned());
        fonts.families.insert(FontFamily::Name(face.name().into()), order);
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, loaded.clone());
    }
    ctx.set_fonts(fonts);
    true
}

/// Returns false if Windows has no usable fonts, in which case nothing can be shown.
pub fn apply(ctx: &Context, dark: bool) -> bool {
    if !install_fonts(ctx) {
        return false;
    }
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let t = palette(dark);
    let animate = settings::animations_on();
    ctx.all_styles_mut(|style| {
        style.text_styles = [TextStyle::Small, TextStyle::Body, TextStyle::Button, TextStyle::Heading, TextStyle::Monospace]
            .map(|s| (s, Face::Text.at(12.5)))
            .into();
        if !animate {
            style.animation_time = 0.0;
        }
        style.spacing.item_spacing = egui::Vec2::ZERO; // every page sets its own distances
        style.spacing.tooltip_width = 460.0;
        let scroll = &mut style.spacing.scroll;
        scroll.floating = true;
        scroll.bar_width = 6.0;
        scroll.floating_width = 6.0;
        scroll.floating_allocated_width = 0.0;
        scroll.bar_inner_margin = 0.0;
        scroll.bar_outer_margin = 3.0;
        scroll.handle_min_length = 32.0;
        scroll.foreground_color = true;
        scroll.dormant_background_opacity = 0.0;
        scroll.active_background_opacity = 0.0;
        scroll.interact_background_opacity = 0.0;
        scroll.dormant_handle_opacity = 1.0;
        scroll.active_handle_opacity = 1.0;
        scroll.interact_handle_opacity = 1.0;
        scroll.fade.strength = 0.0;

        let v = &mut style.visuals;
        v.override_text_color = Some(t.ink);
        v.panel_fill = t.bg;
        v.window_fill = t.raised;
        v.window_stroke = Stroke::new(1.0, t.edge);
        v.menu_corner_radius = CornerRadius::same(6);
        v.selection.bg_fill = t.accent.gamma_multiply(0.4);
        v.selection.stroke = Stroke::new(1.0, t.ink);
        v.text_cursor.stroke = Stroke::new(1.5, t.ink);
        // Only the scroll bar uses these.
        v.widgets.inactive.fg_stroke.color = t.edge;
        v.widgets.hovered.fg_stroke.color = t.control;
        v.widgets.active.fg_stroke.color = t.control;
    });
    true
}
