//! Colors and fonts.
//!
//! Color rule: yellow (accent) marks what the user can act on. Measurements are drawn in data, a neutral.
//! Type rule: Bahnschrift for titles and figures, Segoe UI for everything that is read as a sentence.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Stroke, TextStyle, Ui};
use windows::Win32::UI::Shell::FOLDERID_Fonts;

use crate::{settings, win};

pub struct Theme {
    pub bg: Color32,
    /// Panels.
    pub surface: Color32,
    /// Buttons, icon plates and the selected menu item.
    pub raised: Color32,
    pub line: Color32,
    pub edge: Color32,
    /// Outlines of unticked boxes and switches.
    pub control: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    /// Yellow alone is too faint on white, so light mode outlines it.
    pub accent_edge: Color32,
    pub on_accent: Color32,
    pub data: Color32,
    pub data_soft: Color32,
    pub bad: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static DARK: Theme = Theme {
    bg: rgb(0x141517),
    surface: rgb(0x1E2023),
    raised: rgb(0x2C2F33),
    line: rgb(0x2C2F33),
    edge: rgb(0x50545B),
    control: rgb(0x8C9198),
    ink: rgb(0xF4F4F1),
    muted: rgb(0xA4A8AE),
    accent: rgb(0xFFC61A),
    accent_edge: rgb(0xFFC61A),
    on_accent: rgb(0x16181B),
    data: rgb(0xC6CAD0),
    data_soft: rgb(0x34383D),
    bad: rgb(0xFF8272),
};

static LIGHT: Theme = Theme {
    bg: rgb(0xEEEFF1),
    surface: rgb(0xFFFFFF),
    raised: rgb(0xD9DCE1),
    line: rgb(0xE3E5E8),
    edge: rgb(0xB9BDC4),
    control: rgb(0x6B7078),
    ink: rgb(0x16181B),
    muted: rgb(0x5A5F67),
    accent: rgb(0xFFC61A),
    accent_edge: rgb(0x16181B),
    on_accent: rgb(0x16181B),
    data: rgb(0x3B4048),
    data_soft: rgb(0xDDE0E4),
    bad: rgb(0xBF2A1B),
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
    Gauge,
    GaugeStrong,
    GaugeNarrow,
    Symbols,
}

impl Face {
    const ALL: [Self; 6] = [Self::Text, Self::Strong, Self::Gauge, Self::GaugeStrong, Self::GaugeNarrow, Self::Symbols];

    fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Strong => "strong",
            Self::Gauge => "gauge",
            Self::GaugeStrong => "gauge-strong",
            Self::GaugeNarrow => "gauge-narrow",
            Self::Symbols => "symbols",
        }
    }

    /// Font files in the order to try them, with the weight and width to use if the file can vary.
    /// The later ones cover Windows 10, and the last ones exist on every Windows.
    #[allow(clippy::type_complexity)] // it only spells out the table below
    fn files(self) -> &'static [(&'static str, &'static [(&'static [u8; 4], f32)])] {
        match self {
            Self::Text => &[("SegUIVar.ttf", &[(b"wght", 400.0), (b"opsz", 10.5)]), ("segoeui.ttf", &[]), ("arial.ttf", &[])],
            Self::Strong => &[("SegUIVar.ttf", &[(b"wght", 600.0), (b"opsz", 10.5)]), ("seguisb.ttf", &[]), ("arialbd.ttf", &[])],
            Self::Gauge => &[("bahnschrift.ttf", &[(b"wght", 400.0), (b"wdth", 100.0)]), ("segoeui.ttf", &[])],
            Self::GaugeStrong => &[("bahnschrift.ttf", &[(b"wght", 600.0), (b"wdth", 100.0)]), ("seguisb.ttf", &[])],
            Self::GaugeNarrow => &[("bahnschrift.ttf", &[(b"wght", 600.0), (b"wdth", 87.5)]), ("seguisb.ttf", &[])],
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
            // Bahnschrift sits high in its line. Lowering it puts figures level with the text next to them.
            let y_offset_factor = if *file == "bahnschrift.ttf" { 0.09 } else { 0.0 };
            Some(FontData::from_blob(bytes, 0).tweak(FontTweak { coords, y_offset_factor, ..Default::default() }))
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
            .map(|s| (s, Face::Text.at(13.0)))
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
