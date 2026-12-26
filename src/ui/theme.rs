//! Colors and fonts.
//!
//! Every theme is nearly one color: very dark or very pale, with thin outlines, and measurements drawn as dots.
//! Color rule: the accent marks what the page is about, such as what can be cleared, the busiest apps or the speed. `on` is something that is switched on. Everything else is ink.
//! The theme also decides who lives on the ring, and what is in the air.
//! Type rule: one family, Segoe UI. Titles and figures are its display cut.

use std::path::Path;
use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Id, Stroke, TextStyle, Ui};
use windows::Win32::UI::Shell::FOLDERID_Fonts;

use super::animals::{Animal, BAT, BUNNY, CAT, FOX, OCTOPUS, PENGUIN};
use crate::{settings, win};

/// The themes to choose from.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Look {
    /// Light or dark, as Windows is.
    #[default]
    Dust,
    Night,
    Ember,
    Sea,
    Frost,
    Blossom,
}

impl Look {
    pub const ALL: [Self; 6] = [Self::Dust, Self::Night, Self::Ember, Self::Sea, Self::Frost, Self::Blossom];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dust => "Dust",
            Self::Night => "Night",
            Self::Ember => "Ember",
            Self::Sea => "Deep sea",
            Self::Frost => "Frost",
            Self::Blossom => "Blossom",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Dust => "The dust bunny. Light or dark, like Windows.",
            Self::Night => "Dark purple, with a bat and stars.",
            Self::Ember => "Dark and warm, with a fox and sparks.",
            Self::Sea => "Dark blue, with an octopus and bubbles.",
            Self::Frost => "Light and icy, with a penguin and snow.",
            Self::Blossom => "Light pink, with a cat and petals.",
        }
    }

    /// `dark` only matters for the theme that has both.
    pub fn theme(self, dark: bool) -> &'static Theme {
        match self {
            Self::Dust if dark => &DARK,
            Self::Dust => &LIGHT,
            Self::Night => &NIGHT,
            Self::Ember => &EMBER,
            Self::Sea => &SEA,
            Self::Frost => &FROST,
            Self::Blossom => &BLOSSOM,
        }
    }

    /// Reads the user's choice. Anything unknown is the usual one.
    pub fn read(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        Self::ALL.into_iter().find(|look| look.name() == text.trim()).unwrap_or_default()
    }

    pub fn save(self, file: &Path) -> Result<(), String> {
        let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder.and_then(|()| std::fs::write(file, self.name())).map_err(|e| e.to_string())
    }
}

/// What floats behind everything.
pub struct Air {
    pub color: Color32,
    pub size: f32,
    /// How fast it falls, next to dust. Below zero it rises.
    pub fall: f32,
    /// How far it swings from side to side, as a share of the window.
    pub sway: f32,
    /// How much it flickers, from 0 to 1.
    pub twinkle: f32,
    /// Long and turning, instead of round.
    pub petals: bool,
}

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
    pub animal: &'static Animal,
    pub fur: Color32,
    /// Two more colors of the animal, and its eyes.
    pub trim: Color32,
    pub blush: Color32,
    pub eye: Color32,
    /// What it loses when it lands.
    pub crumb: Color32,
    pub air: Air,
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
    animal: &BUNNY,
    fur: rgb(0xB6F01A),
    trim: rgb(0xB6F01A),
    blush: rgb(0xB6F01A),
    eye: rgb(0x0A120E),
    crumb: rgb(0xB6F01A),
    air: Air { color: rgb(0xEDF4F3), size: 1.0, fall: 1.0, sway: 0.0, twinkle: 0.0, petals: false },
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
    animal: &BUNNY,
    fur: rgb(0x8FCB00),
    trim: rgb(0x8FCB00),
    blush: rgb(0x8FCB00),
    eye: rgb(0x0A120E),
    crumb: rgb(0x8FCB00),
    air: Air { color: rgb(0x0E1713), size: 1.0, fall: 1.0, sway: 0.0, twinkle: 0.0, petals: false },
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

/// Dark purple. A bat flutters through it.
static NIGHT: Theme = Theme {
    dark: true,
    frame: rgb(0x0F061C),
    chosen: rgb(0x4C3873),
    chosen_edge: rgb(0x6E569C),
    bg: rgb(0x150A27),
    surface: rgb(0x1C1034),
    field: rgb(0x241541),
    raised: rgb(0x2B1A4C),
    line: rgb(0x322056),
    edge: rgb(0x4A3572),
    control: rgb(0x9888BA),
    ink: rgb(0xF3EEFB),
    muted: rgb(0xB4A8CB),
    accent: rgb(0xC08BFF),
    on_accent: rgb(0x160A26),
    animal: &BAT,
    fur: rgb(0xA470F5),
    trim: rgb(0xFFFFFF),
    blush: rgb(0xFF9AD5),
    eye: rgb(0x160A26),
    crumb: rgb(0xC08BFF),
    air: Air { color: rgb(0xE9DCFF), size: 1.0, fall: 0.25, sway: 0.0, twinkle: 0.7, petals: false },
    primary: rgb(0xEDE6F7),
    on_primary: rgb(0x160A26),
    on: rgb(0x5FD6B4),
    on_on: rgb(0x05140F),
    data: rgb(0xD8CFE6),
    data_soft: rgb(0x392759),
    bad: rgb(0xFF7B8E),
    tide: rgb(0xCDBDEA),
    tide_deep: rgb(0xAF98DA),
    foam: rgb(0xFFFFFF),
    on_tide: rgb(0x160A26),
};

/// Dark and warm, like a fire that is nearly out.
static EMBER: Theme = Theme {
    dark: true,
    frame: rgb(0x0D0705),
    chosen: rgb(0x523A2E),
    chosen_edge: rgb(0x775646),
    bg: rgb(0x120A07),
    surface: rgb(0x1A100B),
    field: rgb(0x221610),
    raised: rgb(0x281A13),
    line: rgb(0x33221A),
    edge: rgb(0x4C3428),
    control: rgb(0xA08676),
    ink: rgb(0xFAF1EB),
    muted: rgb(0xB8A499),
    accent: rgb(0xFF8A3D),
    on_accent: rgb(0x1C0E08),
    animal: &FOX,
    fur: rgb(0xFF8A3D),
    trim: rgb(0xFFF1E4),
    blush: rgb(0x1C0E08),
    eye: rgb(0x1C0E08),
    crumb: rgb(0xFFB066),
    air: Air { color: rgb(0xFF9A4D), size: 1.1, fall: -2.2, sway: 0.012, twinkle: 0.4, petals: false },
    primary: rgb(0xF5EAE3),
    on_primary: rgb(0x1C0E08),
    on: rgb(0x8FD08A),
    on_on: rgb(0x0A160A),
    data: rgb(0xE6D8CF),
    data_soft: rgb(0x38271E),
    bad: rgb(0xFF6F91),
    tide: rgb(0xE6C9AE),
    tide_deep: rgb(0xCBA07C),
    foam: rgb(0xFFFFFF),
    on_tide: rgb(0x1C0E08),
};

/// Dark blue, with light from the animal alone.
static SEA: Theme = Theme {
    dark: true,
    frame: rgb(0x020B13),
    chosen: rgb(0x21455B),
    chosen_edge: rgb(0x3A6880),
    bg: rgb(0x04101A),
    surface: rgb(0x081824),
    field: rgb(0x0C202F),
    raised: rgb(0x0F2637),
    line: rgb(0x143042),
    edge: rgb(0x24485E),
    control: rgb(0x7393A6),
    ink: rgb(0xEAF5FA),
    muted: rgb(0x97AFBD),
    accent: rgb(0x2EE6CF),
    on_accent: rgb(0x04201D),
    animal: &OCTOPUS,
    fur: rgb(0x2EE6CF),
    trim: rgb(0xFFFFFF),
    blush: rgb(0xFFA3B5),
    eye: rgb(0x04202A),
    crumb: rgb(0x8FF5E8),
    air: Air { color: rgb(0x9FE8F0), size: 1.5, fall: -1.3, sway: 0.010, twinkle: 0.0, petals: false },
    primary: rgb(0xDFEDF4),
    on_primary: rgb(0x04202A),
    on: rgb(0x6CB8FF),
    on_on: rgb(0x041423),
    data: rgb(0xCCDFE8),
    data_soft: rgb(0x163346),
    bad: rgb(0xFF7F7A),
    tide: rgb(0xA9D6DC),
    tide_deep: rgb(0x7DB6C2),
    foam: rgb(0xFFFFFF),
    on_tide: rgb(0x04202A),
};

/// Pale blue, like ice in the morning.
static FROST: Theme = Theme {
    dark: false,
    frame: rgb(0xCBDCE8),
    chosen: rgb(0xF5F9FC),
    chosen_edge: rgb(0x94AEC0),
    bg: rgb(0xE9F1F7),
    surface: rgb(0xF5F9FC),
    field: rgb(0xFDFEFF),
    raised: rgb(0xFDFEFF),
    line: rgb(0xDAE6EF),
    edge: rgb(0xB2C6D5),
    control: rgb(0x5F7485),
    ink: rgb(0x0E1B26),
    muted: rgb(0x435665),
    accent: rgb(0x0B6FB8),
    on_accent: rgb(0xFFFFFF),
    animal: &PENGUIN,
    fur: rgb(0x26405A),
    trim: rgb(0xFFFFFF),
    blush: rgb(0xFF9A2E),
    eye: rgb(0x0E1B26),
    crumb: rgb(0x5BB0E8),
    air: Air { color: rgb(0x6FA8D0), size: 1.6, fall: 3.2, sway: 0.012, twinkle: 0.0, petals: false },
    primary: rgb(0x0E1B26),
    on_primary: rgb(0xF5F9FC),
    on: rgb(0x1F8049),
    on_on: rgb(0xFFFFFF),
    data: rgb(0x2A3B49),
    data_soft: rgb(0xCADAE6),
    bad: rgb(0xB3122F),
    tide: rgb(0x14405F),
    tide_deep: rgb(0x0D2C43),
    foam: rgb(0x7CC8F5),
    on_tide: rgb(0xF2F9FE),
};

/// Pale pink.
static BLOSSOM: Theme = Theme {
    dark: false,
    frame: rgb(0xF0D3DC),
    chosen: rgb(0xFFF7F9),
    chosen_edge: rgb(0xCF9BAC),
    bg: rgb(0xFBEEF2),
    surface: rgb(0xFFF7F9),
    field: rgb(0xFFFDFD),
    raised: rgb(0xFFFDFD),
    line: rgb(0xF5DFE6),
    edge: rgb(0xDDB5C2),
    control: rgb(0x86606D),
    ink: rgb(0x2A121B),
    muted: rgb(0x6B4753),
    accent: rgb(0xC42467),
    on_accent: rgb(0xFFFFFF),
    animal: &CAT,
    fur: rgb(0xEE6E9C),
    trim: rgb(0xFFFFFF),
    blush: rgb(0xFFC9DA),
    eye: rgb(0x3A1522),
    crumb: rgb(0xF090B4),
    air: Air { color: rgb(0xE4709B), size: 2.5, fall: 1.6, sway: 0.020, twinkle: 0.0, petals: true },
    primary: rgb(0x2A121B),
    on_primary: rgb(0xFFF7F9),
    on: rgb(0x1F7A49),
    on_on: rgb(0xFFFFFF),
    data: rgb(0x4A2A36),
    data_soft: rgb(0xF0D2DB),
    bad: rgb(0xA01F10),
    tide: rgb(0x8E1B4C),
    tide_deep: rgb(0x6B1238),
    foam: rgb(0xFF9CC0),
    on_tide: rgb(0xFFF1F5),
};

pub fn theme(ui: &Ui) -> &'static Theme {
    current(ui.ctx())
}

/// The one that `wear` put on last.
pub fn current(ctx: &Context) -> &'static Theme {
    ctx.data(|d| d.get_temp(Id::unique("theme"))).unwrap_or(&DARK)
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
pub fn apply(ctx: &Context, t: &'static Theme) -> bool {
    let has_fonts = install_fonts(ctx);
    if has_fonts {
        wear(ctx, t);
    }
    has_fonts
}

/// Changes all colors, also of a window that is open.
pub fn wear(ctx: &Context, t: &'static Theme) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("theme"), t));
    ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How well two colors can be told apart, from 1 to 21, as accessibility rules count it.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let part = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b()) + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn every_theme_is_readable() {
        for look in Look::ALL {
            for t in [look.theme(true), look.theme(false)] {
                let checks = [
                    ("text on the page", t.ink, t.bg, 7.0),
                    ("text on panels", t.ink, t.surface, 7.0),
                    ("the chosen menu item", t.ink, t.chosen, 7.0),
                    ("quiet text on the page", t.muted, t.bg, 4.5),
                    ("quiet text on panels", t.muted, t.field, 4.5),
                    ("quiet text in the menu", t.muted, t.frame, 4.5),
                    ("text on buttons", t.ink, t.raised, 7.0),
                    ("text on the main button", t.on_primary, t.primary, 7.0),
                    ("problems", t.bad, t.surface, 4.5),
                    ("text on the tide", t.on_tide, t.tide, 4.5),
                    ("text deep in the tide", t.on_tide, t.tide_deep, 4.5),
                    ("ticks", t.on_accent, t.accent, 4.0),
                    ("the accent", t.accent, t.surface, 3.0),
                    ("switches that are on", t.on, t.surface, 3.0),
                    ("the knob in them", t.on_on, t.on, 3.0),
                    ("outlines of controls", t.control, t.surface, 3.0),
                    ("measurements", t.data, t.surface, 7.0),
                    ("eyes", t.eye, if matches!(look, Look::Frost) { t.trim } else { t.fur }, 4.0),
                ];
                for (what, a, b, least) in checks {
                    assert!(contrast(a, b) >= least, "{}: {what} only has {:.1}", look.name(), contrast(a, b));
                }
            }
        }
    }

    #[test]
    fn the_choice_is_kept() {
        let folder = std::env::temp_dir().join(format!("pc-tune-up-look-{}", std::process::id()));
        let file = folder.join("new").join("look.txt");
        assert_eq!(Look::read(&file), Look::Dust);
        for look in Look::ALL {
            look.save(&file).unwrap();
            assert_eq!(Look::read(&file), look);
        }
        std::fs::write(&file, "Something else").unwrap();
        assert_eq!(Look::read(&file), Look::Dust);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
