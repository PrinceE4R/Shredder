use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::prelude::Resource;
use bevy_egui::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Rect, Shape,
    Stroke, StrokeKind,
    epaint::{Mesh, RectShape, TessellationOptions, Tessellator},
};

/// Global Dark/Light UI & viewport mode, tonal accented switch, and primary theme accent color.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShredderThemeState {
    pub light_mode: bool,
    pub accented_mode: bool,
    pub primary_color: Color32,
}

impl Default for ShredderThemeState {
    fn default() -> Self {
        Self {
            light_mode: false,
            accented_mode: false,
            primary_color: palette::ACCENT_BLUE,
        }
    }
}

impl ShredderThemeState {
    #[inline]
    pub fn is_dark(&self) -> bool {
        !self.light_mode
    }
}

/// Core Shredder UI palette constants derived from `UI_DESIGN_SPEC.txt`.
pub mod palette {
    use super::Color32;

    pub const CANVAS_BG: Color32 = Color32::BLACK;
    pub const CARD_TOP: Color32 = Color32::from_rgb(0x15, 0x15, 0x15);
    pub const CARD_BOTTOM: Color32 = Color32::from_rgb(0x10, 0x10, 0x10);
    pub const SURFACE: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
    pub const SURFACE_HOVER: Color32 = Color32::from_rgb(0x2D, 0x2D, 0x2D);
    pub const SURFACE_PRESSED: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
    pub const SURFACE_DISABLED: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);

    pub const TEXT_PRIMARY: Color32 = Color32::WHITE;
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x88, 0x88, 0x88);
    pub const TEXT_SUBTLE: Color32 = Color32::from_rgb(0x62, 0x62, 0x62);
    pub const DISABLED_FG: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);

    pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x00, 0x54, 0xA5);
    pub const ACCENT_BLUE_HOVER: Color32 = Color32::from_rgb(0x0B, 0x67, 0xC2);
    pub const ACCENT_MAGENTA: Color32 = Color32::from_rgb(0xB0, 0x00, 0x95);
    pub const ACCENT_GREEN: Color32 = Color32::from_rgb(0x14, 0xA9, 0x50);
    pub const ACCENT_RED: Color32 = Color32::from_rgb(0xCC, 0x00, 0x00);
    pub const ACCENT_WHITE: Color32 = Color32::WHITE;
    pub const FG_ON_WHITE: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x0E);

    pub const MODAL_BACKDROP: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 170);
    pub const DIVIDER: Color32 = Color32::from_rgb(0x2D, 0x2D, 0x2D);
}

/// Complete theme color set used by all Shredder widgets.
/// Supports both the default neutral dark palette and tonal primary-accented palettes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShredderPalette {
    pub canvas_bg: Color32,
    pub card_top: Color32,
    pub card_bottom: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_pressed: Color32,
    pub surface_disabled: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub text_subtle: Color32,
    pub disabled_fg: Color32,
    pub accent_primary: Color32,
    pub accent_primary_hover: Color32,
    pub accent_secondary: Color32,
    pub accent_green: Color32,
    pub accent_red: Color32,
    pub accent_white: Color32,
    pub fg_on_white: Color32,
    pub accent_fg: Color32,
    pub modal_backdrop: Color32,
    pub divider: Color32,
}

impl ShredderPalette {
    /// Standard Shredder dark UI palette matching `UI_DESIGN_SPEC.txt`.
    pub const fn dark_default() -> Self {
        Self {
            canvas_bg: palette::CANVAS_BG,
            card_top: palette::CARD_TOP,
            card_bottom: palette::CARD_BOTTOM,
            surface: palette::SURFACE,
            surface_hover: palette::SURFACE_HOVER,
            surface_pressed: palette::SURFACE_PRESSED,
            surface_disabled: palette::SURFACE_DISABLED,
            text_primary: palette::TEXT_PRIMARY,
            text_muted: palette::TEXT_MUTED,
            text_subtle: palette::TEXT_SUBTLE,
            disabled_fg: palette::DISABLED_FG,
            accent_primary: palette::ACCENT_BLUE,
            accent_primary_hover: palette::ACCENT_BLUE_HOVER,
            accent_secondary: palette::ACCENT_MAGENTA,
            accent_green: palette::ACCENT_GREEN,
            accent_red: palette::ACCENT_RED,
            accent_white: palette::ACCENT_WHITE,
            fg_on_white: palette::FG_ON_WHITE,
            accent_fg: Color32::WHITE,
            modal_backdrop: palette::MODAL_BACKDROP,
            divider: palette::DIVIDER,
        }
    }

    /// Calm studio-slate light UI palette inspired by low-glare architectural mist tones,
    /// preserving Shredder's borderless frosted geometry and multi-color accents.
    pub const fn light_default() -> Self {
        Self {
            canvas_bg: Color32::from_rgb(0xB2, 0xB8, 0xC0),
            card_top: Color32::from_rgb(0xC6, 0xCC, 0xD3),
            card_bottom: Color32::from_rgb(0xBB, 0xC1, 0xC9),
            surface: Color32::from_rgb(0xD3, 0xD8, 0xDF),
            surface_hover: Color32::from_rgb(0xDE, 0xE2, 0xE8),
            surface_pressed: Color32::from_rgb(0xC4, 0xCA, 0xD2),
            surface_disabled: Color32::from_rgb(0xC3, 0xC9, 0xD1),
            text_primary: Color32::from_rgb(0x14, 0x18, 0x1E),
            text_muted: Color32::from_rgb(0x3E, 0x45, 0x50),
            text_subtle: Color32::from_rgb(0x55, 0x5D, 0x69),
            disabled_fg: Color32::from_rgb(0x76, 0x7E, 0x8A),
            accent_primary: palette::ACCENT_BLUE,
            accent_primary_hover: palette::ACCENT_BLUE_HOVER,
            accent_secondary: palette::ACCENT_MAGENTA,
            accent_green: palette::ACCENT_GREEN,
            accent_red: palette::ACCENT_RED,
            accent_white: Color32::from_rgb(0x16, 0x1B, 0x22),
            fg_on_white: Color32::from_rgb(0xE4, 0xE8, 0xEE),
            accent_fg: Color32::WHITE,
            modal_backdrop: Color32::from_rgba_premultiplied(10, 13, 16, 108),
            divider: Color32::from_rgb(0x9E, 0xA6, 0xB0),
        }
    }

    /// Generates an accent-themed palette from a single primary color (`primary`),
    /// replacing darks, greys, and white with tonal shades and tints of `primary`.
    pub fn from_primary(primary: Color32) -> Self {
        let (h, s, l) = rgb_to_hsl(primary);
        let sat_dark = (s * 0.72).clamp(0.42, 0.85);
        let sat_mid = (s * 0.82).clamp(0.50, 0.92);
        let sat_vivid = s.max(0.75);
        let primary_l = l.clamp(0.32, 0.48);

        let canvas_bg = hsl_to_rgb(h, sat_dark, 0.055);
        let card_top = hsl_to_rgb(h, sat_dark, 0.085);
        let card_bottom = hsl_to_rgb(h, sat_dark, 0.065);
        let surface = hsl_to_rgb(h, sat_mid, 0.135);
        let surface_hover = hsl_to_rgb(h, sat_mid, 0.195);
        let surface_pressed = hsl_to_rgb(h, sat_mid, 0.105);
        let surface_disabled = hsl_to_rgb(h, sat_dark * 0.50, 0.095);

        let text_primary = hsl_to_rgb(h, (s * 0.92).clamp(0.65, 1.0), 0.91);
        let text_muted = hsl_to_rgb(h, sat_mid * 0.72, 0.62);
        let text_subtle = hsl_to_rgb(h, sat_mid * 0.62, 0.47);
        let disabled_fg = hsl_to_rgb(h, sat_dark * 0.50, 0.50);

        let accent_primary = hsl_to_rgb(h, sat_vivid, primary_l);
        let accent_primary_hover = hsl_to_rgb(h, sat_vivid, (primary_l + 0.08).min(0.58));
        let accent_secondary = hsl_to_rgb(h, sat_vivid, (primary_l + 0.13).clamp(0.46, 0.62));

        let accent_fg = if relative_luminance(accent_primary) > 0.40 {
            palette::FG_ON_WHITE
        } else {
            Color32::WHITE
        };

        Self {
            canvas_bg,
            card_top,
            card_bottom,
            surface,
            surface_hover,
            surface_pressed,
            surface_disabled,
            text_primary,
            text_muted,
            text_subtle,
            disabled_fg,
            accent_primary,
            accent_primary_hover,
            accent_secondary,
            accent_green: palette::ACCENT_GREEN,
            accent_red: palette::ACCENT_RED,
            accent_white: text_primary,
            fg_on_white: canvas_bg,
            accent_fg,
            modal_backdrop: Color32::from_rgba_unmultiplied(
                canvas_bg.r(),
                canvas_bg.g(),
                canvas_bg.b(),
                185,
            ),
            divider: surface_hover,
        }
    }

    /// Generates a low-glare studio-mist light tonal accented palette from `primary`,
    /// replacing neutral slates with calm tinted tones while preserving primary/secondary contrast.
    pub fn from_primary_light(primary: Color32) -> Self {
        let (h, s, l) = rgb_to_hsl(primary);
        let has_hue = s > 0.02;
        let sat_dark = if has_hue { (s * 0.72).clamp(0.42, 0.85) } else { 0.0 };
        let sat_mid = if has_hue { (s * 0.82).clamp(0.50, 0.92) } else { 0.0 };
        let sat_vivid = if has_hue { s.max(0.75) } else { 0.0 };
        let primary_l = l.clamp(0.32, 0.48);

        let sat_bg = if has_hue { (sat_dark * 0.34).clamp(0.08, 0.34) } else { 0.0 };
        let sat_card = if has_hue { (sat_dark * 0.30).clamp(0.08, 0.30) } else { 0.0 };
        let sat_surf = if has_hue { (sat_mid * 0.32).clamp(0.10, 0.34) } else { 0.0 };

        let canvas_bg = hsl_to_rgb(h, sat_bg, 0.725);
        let card_top = hsl_to_rgb(h, sat_card, 0.795);
        let card_bottom = hsl_to_rgb(h, sat_card, 0.760);
        let surface = hsl_to_rgb(h, sat_surf, 0.840);
        let surface_hover = hsl_to_rgb(h, (sat_surf * 1.08).min(0.38), 0.880);
        let surface_pressed = hsl_to_rgb(h, (sat_surf * 1.12).min(0.40), 0.780);
        let surface_disabled = hsl_to_rgb(h, sat_bg * 0.65, 0.775);

        let text_primary = hsl_to_rgb(h, if has_hue { (s * 0.72).clamp(0.28, 0.82) } else { 0.0 }, 0.11);
        let text_muted = hsl_to_rgb(h, if has_hue { (sat_mid * 0.45).clamp(0.14, 0.44) } else { 0.0 }, 0.29);
        let text_subtle = hsl_to_rgb(h, if has_hue { (sat_mid * 0.38).clamp(0.12, 0.36) } else { 0.0 }, 0.39);
        let disabled_fg = hsl_to_rgb(h, sat_dark * 0.28, 0.48);
        let divider = hsl_to_rgb(h, if has_hue { (sat_mid * 0.34).clamp(0.10, 0.34) } else { 0.0 }, 0.655);

        let accent_primary = hsl_to_rgb(h, sat_vivid, primary_l);
        let accent_primary_hover = hsl_to_rgb(h, sat_vivid, (primary_l + 0.08).min(0.58));
        let accent_secondary = hsl_to_rgb(h, sat_vivid, (primary_l + 0.13).clamp(0.46, 0.62));
        let accent_fg = if relative_luminance(accent_primary) > 0.40 {
            palette::FG_ON_WHITE
        } else {
            Color32::WHITE
        };

        Self {
            canvas_bg,
            card_top,
            card_bottom,
            surface,
            surface_hover,
            surface_pressed,
            surface_disabled,
            text_primary,
            text_muted,
            text_subtle,
            disabled_fg,
            accent_primary,
            accent_primary_hover,
            accent_secondary,
            accent_green: palette::ACCENT_GREEN,
            accent_red: palette::ACCENT_RED,
            accent_white: text_primary,
            fg_on_white: surface,
            accent_fg,
            modal_backdrop: Color32::from_rgba_unmultiplied(
                text_primary.r(),
                text_primary.g(),
                text_primary.b(),
                108,
            ),
            divider,
        }
    }

    /// Resolves the full [`ShredderPalette`] for a [`ShredderThemeState`].
    pub fn for_theme_state(state: &ShredderThemeState) -> Self {
        if state.accented_mode {
            if state.light_mode {
                Self::from_primary_light(state.primary_color)
            } else {
                Self::from_primary(state.primary_color)
            }
        } else {
            Self::for_theme(state.light_mode, state.primary_color)
        }
    }

    /// Returns a palette matching `light_mode` and overriding primary accents with `primary`.
    pub fn for_theme(light_mode: bool, primary: Color32) -> Self {
        let base = if light_mode {
            Self::light_default()
        } else {
            Self::dark_default()
        };
        base.with_primary_accent(primary)
    }

    /// Replaces primary accent, derived hover & secondary highlight tints, and contrast-safe
    /// foreground while keeping base dark/light neutrals intact.
    pub fn with_primary_accent(mut self, primary: Color32) -> Self {
        let primary = Color32::from_rgb(primary.r(), primary.g(), primary.b());
        if primary == palette::ACCENT_BLUE {
            self.accent_primary = palette::ACCENT_BLUE;
            self.accent_primary_hover = palette::ACCENT_BLUE_HOVER;
            self.accent_secondary = palette::ACCENT_MAGENTA;
            self.accent_fg = Color32::WHITE;
            return self;
        }
        let (h, s, l) = rgb_to_hsl(primary);
        let hover_l = if l > 0.72 {
            (l - 0.09).max(0.40)
        } else {
            (l + 0.08).min(0.84)
        };
        let sec_l = (l.clamp(0.32, 0.48) + 0.13).clamp(0.46, 0.62);
        self.accent_primary = primary;
        self.accent_primary_hover = hsl_to_rgb(h, s.max(0.18), hover_l);
        self.accent_secondary = hsl_to_rgb(h, s.max(0.75), sec_l);
        self.accent_fg = if relative_luminance(primary) > 0.40 {
            palette::FG_ON_WHITE
        } else {
            Color32::WHITE
        };
        self
    }
}

fn relative_luminance(c: Color32) -> f32 {
    let lin = |ch: u8| -> f32 {
        let s = ch as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

impl Default for ShredderPalette {
    fn default() -> Self {
        Self::dark_default()
    }
}

fn active_palette_id() -> Id {
    Id::new("shredder_active_palette")
}

/// Returns the currently scoped [`ShredderPalette`] (defaults to [`ShredderPalette::dark_default`]).
pub fn active_palette(ctx: &egui::Context) -> ShredderPalette {
    ctx.data(|d| d.get_temp::<ShredderPalette>(active_palette_id()))
        .unwrap_or_else(ShredderPalette::dark_default)
}

/// Sets the active palette globally on the `egui::Context` and syncs `egui::Theme`.
pub fn apply_theme_mode(ctx: &egui::Context, light_mode: bool) {
    let state = ShredderThemeState {
        light_mode,
        ..Default::default()
    };
    apply_theme_state(ctx, &state);
}

/// Applies the full [`ShredderThemeState`] (light/dark mode + accented tonal toggle + primary color).
pub fn apply_theme_state(ctx: &egui::Context, state: &ShredderThemeState) {
    let pal = ShredderPalette::for_theme_state(state);
    let prev = active_palette(ctx);
    ctx.data_mut(|d| d.insert_temp(active_palette_id(), pal));

    let egui_theme = if state.light_mode {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    let cur_style = ctx.style_of(egui_theme);
    let visuals_stale = cur_style.visuals.selection.bg_fill != pal.accent_primary
        || cur_style.visuals.panel_fill != pal.canvas_bg;
    if prev != pal || visuals_stale {
        let dark_pal = ShredderPalette::for_theme_state(&ShredderThemeState {
            light_mode: false,
            ..*state
        });
        let light_pal = ShredderPalette::for_theme_state(&ShredderThemeState {
            light_mode: true,
            ..*state
        });
        configure_theme_visuals(ctx, egui::Theme::Dark, &dark_pal);
        configure_theme_visuals(ctx, egui::Theme::Light, &light_pal);
    }
    ctx.set_theme(egui_theme);
}

/// Formats an opaque sRGB `#RRGGBB` string.
pub fn format_hex_rgb(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Parses `#RRGGBB` or `RRGGBB` into an opaque [`Color32`].
pub fn parse_hex_rgb(raw: &str) -> Option<Color32> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

/// Converts `(h: 0..1, s: 0..1, l: 0..1)` to opaque [`Color32`].
pub fn hsl_to_color32(h: f32, s: f32, l: f32) -> Color32 {
    hsl_to_rgb(h.rem_euclid(1.0), s, l)
}

/// Converts opaque [`Color32`] to `(h: 0..1, s: 0..1, l: 0..1)`.
pub fn color32_to_hsl(c: Color32) -> (f32, f32, f32) {
    rgb_to_hsl(c)
}

pub fn encode_theme_settings(state: &ShredderThemeState) -> String {
    format!(
        "primary_color={}\nlight_mode={}\naccented_mode={}\n",
        format_hex_rgb(state.primary_color),
        state.light_mode,
        state.accented_mode
    )
}

pub fn decode_theme_settings(text: &str) -> ShredderThemeState {
    let mut state = ShredderThemeState::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "primary_color" => {
                if let Some(c) = parse_hex_rgb(val) {
                    state.primary_color = c;
                }
            }
            "light_mode" => {
                if let Ok(b) = val.parse::<bool>() {
                    state.light_mode = b;
                }
            }
            "accented_mode" => {
                if let Ok(b) = val.parse::<bool>() {
                    state.accented_mode = b;
                }
            }
            _ => {}
        }
    }
    state
}

/// Returns the user configuration file path for persistent theme preferences.
pub fn theme_config_path() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
    {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))?;
        Some(PathBuf::from(base).join("SHREDDER").join("theme.cfg"))
    }
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("shredder").join("theme.cfg"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_theme_settings_to(path: &Path, state: &ShredderThemeState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, encode_theme_settings(state))
}

#[cfg(target_arch = "wasm32")]
pub fn save_theme_settings_to(_path: &Path, _state: &ShredderThemeState) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_theme_settings_from(path: &Path) -> ShredderThemeState {
    match std::fs::read_to_string(path) {
        Ok(content) => decode_theme_settings(&content),
        Err(_) => ShredderThemeState::default(),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn load_theme_settings_from(_path: &Path) -> ShredderThemeState {
    ShredderThemeState::default()
}

pub fn save_theme_settings(state: &ShredderThemeState) -> std::io::Result<()> {
    if let Some(path) = theme_config_path() {
        save_theme_settings_to(&path, state)?;
    }
    Ok(())
}

pub fn load_theme_settings() -> ShredderThemeState {
    theme_config_path()
        .map(|p| load_theme_settings_from(&p))
        .unwrap_or_default()
}

/// Temporarily overrides the active [`ShredderPalette`] for all widgets rendered inside `f`.
pub fn with_palette<R>(
    ctx: &egui::Context,
    pal: ShredderPalette,
    f: impl FnOnce() -> R,
) -> R {
    let prev = active_palette(ctx);
    ctx.data_mut(|d| d.insert_temp(active_palette_id(), pal));
    let ret = f();
    ctx.data_mut(|d| d.insert_temp(active_palette_id(), prev));
    ret
}

/// Consistent geometry constants across all Shredder UI elements.
pub mod metrics {
    use super::CornerRadius;

    /// 2px border width for linear objects excluding icons.
    pub const BORDER_WIDTH: f32 = 2.0;

    pub const CARD_RADIUS: f32 = 22.0;
    pub const MENU_RADIUS: f32 = 14.0;
    pub const SQUIRCLE_RADIUS: f32 = 9.0;
    pub const CHECKBOX_RADIUS: f32 = 6.0;
    pub const ITEM_RADIUS: f32 = 8.0;

    pub const BUTTON_HEIGHT: f32 = 44.0;
    pub const BUTTON_EXPAND_RATIO: f32 = 2.25;

    pub const SWITCH_SIZE: f32 = 30.0;
    pub const SLIDER_HEIGHT: f32 = 24.0;
    pub const SLIDER_PADDING: f32 = 5.0; // 10px total vertical/edge inset
    pub const LOADER_HEIGHT: f32 = 14.0;
    pub const FIELD_HEIGHT: f32 = 34.0;
    pub const DROPDOWN_HEIGHT: f32 = 34.0;
    pub const RADIO_HEIGHT: f32 = 28.0;
    pub const CHECKBOX_BOX_SIZE: f32 = 20.0;

    pub const ANIM_DURATION: f32 = 0.16;

    /// Full pill corner radius (`BR = 100%`).
    #[inline]
    pub fn pill_radius(height: f32) -> CornerRadius {
        CornerRadius::from(height * 0.5)
    }

    /// 60% border radius for horizontal loaders (`60%` of half-height).
    #[inline]
    pub fn loader_radius(height: f32) -> CornerRadius {
        CornerRadius::from(height * 0.30)
    }
}

/// Semantic accent color roles used across buttons, badges, and highlights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShredderAccent {
    #[default]
    Blue,
    Magenta,
    Green,
    Red,
    /// Bright high-contrast hover (white with dark foreground), ideal for Cancel buttons.
    White,
    Neutral,
}

impl ShredderAccent {
    #[inline]
    pub fn color(self) -> Color32 {
        self.color_in(&ShredderPalette::dark_default())
    }

    #[inline]
    pub fn color_in(self, pal: &ShredderPalette) -> Color32 {
        match self {
            Self::Blue => pal.accent_primary,
            Self::Magenta => pal.accent_secondary,
            Self::Green => pal.accent_green,
            Self::Red => pal.accent_red,
            Self::White => pal.accent_white,
            Self::Neutral => pal.surface_hover,
        }
    }

    #[inline]
    pub fn foreground_in(self, pal: &ShredderPalette) -> Color32 {
        match self {
            Self::White => pal.fg_on_white,
            Self::Neutral => pal.text_primary,
            Self::Blue | Self::Magenta | Self::Green | Self::Red => pal.accent_fg,
        }
    }
}

/// Font helper for Poppins Bold UI copy.
#[inline]
pub fn text_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Font helper targeting the Phosphor Filled icon font family.
#[inline]
pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("phosphor".into()))
}

/// Registers Poppins Bold + Phosphor Filled icons and applies global Shredder dark styling.
pub fn setup_shredder_ui(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "poppins_bold".to_owned(),
        FontData::from_static(include_bytes!("../../assets/fonts/Poppins-Bold.ttf")).into(),
    );

    if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
        proportional.insert(0, "poppins_bold".to_owned());
    }

    // Add Phosphor Filled after Poppins Bold so lowercase glyphs never resolve to blank ligature slots.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Fill);
    ctx.set_fonts(fonts);

    configure_theme_visuals(ctx, egui::Theme::Dark, &ShredderPalette::dark_default());
    configure_theme_visuals(ctx, egui::Theme::Light, &ShredderPalette::light_default());
    ctx.set_theme(egui::Theme::Dark);
}

fn configure_theme_visuals(ctx: &egui::Context, theme: egui::Theme, pal: &ShredderPalette) {
    ctx.style_mut_of(theme, |style| {
        let mut visuals = if theme == egui::Theme::Light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };

        visuals.panel_fill = pal.canvas_bg;
        visuals.window_fill = pal.card_top;
        visuals.extreme_bg_color = pal.surface;
        visuals.faint_bg_color = pal.card_bottom;
        visuals.code_bg_color = pal.surface;

        visuals.window_corner_radius = CornerRadius::from(metrics::CARD_RADIUS);
        visuals.window_stroke = Stroke::NONE;
        visuals.menu_corner_radius = CornerRadius::from(metrics::MENU_RADIUS);

        visuals.selection.bg_fill = pal.accent_primary;
        visuals.selection.stroke = Stroke::new(metrics::BORDER_WIDTH, pal.text_primary);
        visuals.text_cursor.stroke = Stroke::new(metrics::BORDER_WIDTH, pal.text_primary);
        visuals.override_text_color = Some(pal.text_primary);

        visuals.widgets.noninteractive.bg_fill = pal.surface;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text_primary);
        visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;

        visuals.widgets.inactive.bg_fill = pal.surface;
        visuals.widgets.inactive.weak_bg_fill = pal.surface;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text_primary);
        visuals.widgets.inactive.bg_stroke = Stroke::NONE;

        visuals.widgets.hovered.bg_fill = pal.surface_hover;
        visuals.widgets.hovered.weak_bg_fill = pal.surface_hover;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text_primary);
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.expansion = 0.0;

        visuals.widgets.active.bg_fill = pal.accent_primary;
        visuals.widgets.active.weak_bg_fill = pal.accent_primary;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, pal.accent_fg);
        visuals.widgets.active.bg_stroke = Stroke::NONE;
        visuals.widgets.active.expansion = 0.0;

        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(12.0, 10.0);
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.animation_time = metrics::ANIM_DURATION;
    });
}

#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[inline]
pub fn ease_in_out_sine(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    0.5 * (1.0 - (std::f32::consts::PI * t).cos())
}

#[inline]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let r = (a.r() as f32 * inv + b.r() as f32 * t).round() as u8;
    let g = (a.g() as f32 * inv + b.g() as f32 * t).round() as u8;
    let bl = (a.b() as f32 * inv + b.b() as f32 * t).round() as u8;
    let al = (a.a() as f32 * inv + b.a() as f32 * t).round() as u8;
    Color32::from_rgba_unmultiplied(r, g, bl, al)
}

fn rgb_to_hsl(c: Color32) -> (f32, f32, f32) {
    let r = c.r() as f32 / 255.0;
    let g = c.g() as f32 / 255.0;
    let b = c.b() as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;

    if d <= 1e-5 {
        return (0.0, 0.0, l);
    }

    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };

    let mut h = if (max - r).abs() <= 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Color32 {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s <= 1e-5 {
        let v = (l * 255.0).round() as u8;
        return Color32::from_rgb(v, v, v);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = (hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0).round() as u8;
    let g = (hue_to_rgb(p, q, h) * 255.0).round() as u8;
    let b = (hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0).round() as u8;
    Color32::from_rgb(r, g, b)
}

#[derive(Clone, PartialEq, Eq)]
struct GradientCacheKey {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    dpi: u32,
    corner: CornerRadius,
    top: Color32,
    bottom: Color32,
}

/// Builds a feathered vertical linear gradient rounded-rectangle [`Shape`], cached per frame geometry.
pub fn vertical_gradient_shape(
    ctx: &egui::Context,
    rect: Rect,
    corner_radius: impl Into<CornerRadius>,
    top_color: Color32,
    bottom_color: Color32,
) -> Shape {
    if !rect.is_positive() {
        return Shape::Noop;
    }

    let corner_radius = corner_radius.into();
    let dpi = ctx.pixels_per_point();
    let key = GradientCacheKey {
        min_x: rect.min.x.to_bits(),
        min_y: rect.min.y.to_bits(),
        max_x: rect.max.x.to_bits(),
        max_y: rect.max.y.to_bits(),
        dpi: dpi.to_bits(),
        corner: corner_radius,
        top: top_color,
        bottom: bottom_color,
    };

    let cache_id = Id::new("shredder_grad_mesh_cache");
    if let Some(cached) = ctx.data(|d| {
        d.get_temp::<Vec<(GradientCacheKey, Arc<Mesh>)>>(cache_id)
            .and_then(|v| v.into_iter().find(|(k, _)| *k == key).map(|(_, m)| m))
    }) {
        return Shape::mesh(cached);
    }

    let mut tessellator =
        Tessellator::new(dpi, TessellationOptions::default(), [1, 1], Vec::new());

    let mut mesh = Mesh::default();
    tessellator.tessellate_rect(
        &RectShape::filled(rect, corner_radius, Color32::WHITE),
        &mut mesh,
    );

    let height = rect.height().max(1.0);
    for v in &mut mesh.vertices {
        let t = ((v.pos.y - rect.top()) / height).clamp(0.0, 1.0);
        let grad = lerp_color(top_color, bottom_color, t);
        let alpha = ((grad.a() as f32 / 255.0) * v.color.a() as f32).round() as u8;
        v.color = Color32::from_rgba_unmultiplied(grad.r(), grad.g(), grad.b(), alpha);
    }

    let arc = Arc::new(mesh);
    ctx.data_mut(|d| {
        let mut cache = d
            .get_temp::<Vec<(GradientCacheKey, Arc<Mesh>)>>(cache_id)
            .unwrap_or_default();
        if cache.len() >= 16 {
            cache.remove(0);
        }
        cache.push((key, arc.clone()));
        d.insert_temp(cache_id, cache);
    });

    Shape::mesh(arc)
}

/// Paints an anti-aliased rounded rectangle with a vertical linear gradient (`top_color` -> `bottom_color`).
pub fn paint_vertical_gradient_rect(
    ui: &egui::Ui,
    rect: Rect,
    corner_radius: impl Into<CornerRadius>,
    top_color: Color32,
    bottom_color: Color32,
    stroke: Stroke,
) {
    let corner_radius = corner_radius.into();
    let shape = vertical_gradient_shape(ui.ctx(), rect, corner_radius, top_color, bottom_color);
    ui.painter().add(shape);

    if !stroke.is_empty() && rect.is_positive() {
        ui.painter()
            .rect_stroke(rect, corner_radius, stroke, StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_egui::egui::pos2;

    #[test]
    fn metrics_ratios_match_spec() {
        assert!((metrics::BUTTON_EXPAND_RATIO - 2.25).abs() < f32::EPSILON);
        assert!((metrics::BORDER_WIDTH - 2.0).abs() < f32::EPSILON);
        assert_eq!(metrics::pill_radius(44.0), CornerRadius::from(22.0));
        assert_eq!(metrics::loader_radius(20.0), CornerRadius::from(6.0));
    }

    #[test]
    fn gradient_shape_interpolates_top_to_bottom() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 100.0));
        let shape = vertical_gradient_shape(
            &ctx,
            rect,
            metrics::CARD_RADIUS,
            palette::CARD_TOP,
            palette::CARD_BOTTOM,
        );
        match shape {
            Shape::Mesh(mesh) => {
                assert!(!mesh.vertices.is_empty());
                assert!(!mesh.indices.is_empty());
                let opaque: Vec<_> = mesh.vertices.iter().filter(|v| v.color.a() == 255).collect();
                assert!(!opaque.is_empty());
                assert!(opaque.iter().all(|v| {
                    v.color.r() >= palette::CARD_BOTTOM.r() && v.color.r() <= palette::CARD_TOP.r()
                }));
            }
            _ => panic!("expected tessellated gradient mesh"),
        }
    }

    #[test]
    fn accent_palette_replaces_neutrals_with_primary_tones() {
        let blue_theme = ShredderPalette::from_primary(palette::ACCENT_BLUE);
        assert!(blue_theme.canvas_bg.b() > blue_theme.canvas_bg.r());
        assert!(blue_theme.card_top.b() > blue_theme.card_top.r());
        assert!(blue_theme.surface.b() > blue_theme.surface.r());
        assert!(blue_theme.text_primary.b() > blue_theme.text_primary.r());
        assert_ne!(blue_theme.text_primary, Color32::WHITE);
    }

    #[test]
    fn light_palette_keeps_white_fg_on_accent_buttons() {
        let light = ShredderPalette::light_default();
        assert!(light.canvas_bg.r() >= 165 && light.canvas_bg.r() <= 215);
        assert!(light.card_top.r() <= 220);
        assert!(light.text_primary.r() < 40);
        assert_eq!(ShredderAccent::Blue.foreground_in(&light), Color32::WHITE);
        assert_eq!(ShredderAccent::Red.foreground_in(&light), Color32::WHITE);
    }

    #[test]
    fn dividers_contrast_with_surface_across_palettes() {
        let dark = ShredderPalette::dark_default();
        let light = ShredderPalette::light_default();
        let themed = ShredderPalette::from_primary(palette::ACCENT_BLUE);
        assert_ne!(dark.divider, dark.surface);
        assert_ne!(light.divider, light.surface);
        assert_ne!(themed.divider, themed.surface);
    }

    #[test]
    fn primary_color_derives_contrast_foreground_and_hover() {
        let dark_crimson = ShredderPalette::for_theme(false, Color32::from_rgb(0xB9, 0x1C, 0x1C));
        assert_eq!(dark_crimson.accent_primary, Color32::from_rgb(0xB9, 0x1C, 0x1C));
        assert_ne!(dark_crimson.accent_primary_hover, dark_crimson.accent_primary);
        assert_eq!(dark_crimson.accent_fg, Color32::WHITE);

        let bright_yellow = ShredderPalette::for_theme(false, Color32::from_rgb(0xFA, 0xCC, 0x15));
        assert_eq!(bright_yellow.accent_fg, palette::FG_ON_WHITE);
    }

    #[test]
    fn theme_settings_round_trip_file_persistence() {
        let tmp_dir = std::env::temp_dir().join("shredder_theme_persistence_test");
        let cfg_path = tmp_dir.join("theme.cfg");
        let _ = std::fs::remove_file(&cfg_path);

        let saved = ShredderThemeState {
            light_mode: true,
            accented_mode: true,
            primary_color: Color32::from_rgb(0x14, 0xA9, 0x50),
        };
        save_theme_settings_to(&cfg_path, &saved).expect("write theme.cfg");
        let reloaded = load_theme_settings_from(&cfg_path);
        assert_eq!(reloaded, saved);

        let accented_pal = ShredderPalette::for_theme_state(&saved);
        assert!(accented_pal.canvas_bg.g() > accented_pal.canvas_bg.r());
        assert!(accented_pal.accent_secondary.g() > accented_pal.accent_secondary.r());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn light_studio_palette_maintains_low_glare_hierarchy_and_valid_backdrop() {
        let light = ShredderPalette::light_default();
        assert!(relative_luminance(light.canvas_bg) < relative_luminance(light.card_bottom));
        assert!(relative_luminance(light.card_bottom) < relative_luminance(light.card_top));
        assert!(relative_luminance(light.card_top) < relative_luminance(light.surface));
        assert!(light.card_top.r() <= 210 && light.surface.b() <= 226);
        assert!(light.modal_backdrop.a() < 150);
        assert_ne!(light.accent_primary, light.accent_secondary);
        assert_ne!(light.accent_green, light.accent_red);

        let accented_blue = ShredderPalette::from_primary_light(palette::ACCENT_BLUE);
        assert!(relative_luminance(accented_blue.canvas_bg) < relative_luminance(accented_blue.surface));
        assert!(accented_blue.card_top.r() <= 220);
        assert_ne!(accented_blue.divider, accented_blue.surface);

        let neutral_grey = ShredderPalette::from_primary_light(Color32::from_rgb(128, 128, 128));
        assert_eq!(neutral_grey.canvas_bg.r(), neutral_grey.canvas_bg.g());
        assert_eq!(neutral_grey.canvas_bg.g(), neutral_grey.canvas_bg.b());
    }
}
