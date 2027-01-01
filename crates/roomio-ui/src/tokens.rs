//! Design tokens. The look is a drafting table: quiet neutral chrome, ink for
//! what you read, and tape-measure yellow for the one thing you are holding.

use gpui::{App, Global, Hsla, Pixels, px, rgb, rgba};
use gpui_component::{Theme, ThemeMode};

/// Spacing, on a 4 px rhythm.
pub mod space {
    use super::*;
    pub const XS: Pixels = px(4.0);
    pub const S: Pixels = px(8.0);
    pub const M: Pixels = px(12.0);
    pub const L: Pixels = px(16.0);
    pub const XL: Pixels = px(24.0);
}

/// Type sizes. Three are enough for a tool: read, label, title.
pub mod text {
    use super::*;
    pub const LABEL: Pixels = px(12.0);
    pub const BODY: Pixels = px(13.0);
    pub const TITLE: Pixels = px(15.0);
}

/// Fixed chrome sizes.
pub mod chrome {
    use super::*;
    pub const PANEL_WIDTH: Pixels = px(272.0);
    pub const CONTROL: Pixels = px(32.0);
    pub const TOOL: Pixels = px(36.0);
    /// A material to choose, five in a row of a panel.
    pub const SWATCH: Pixels = px(44.0);
    /// A material seen up close.
    pub const CLOSE_UP: Pixels = px(240.0);
    pub const APP_ICON: Pixels = px(24.0);
    pub const BAR: Pixels = px(48.0);
    pub const STATUS: Pixels = px(28.0);
    pub const RADIUS: Pixels = px(6.0);
}

/// Every colour in the app.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Panels, toolbars, inputs.
    pub surface: Hsla,
    /// Behind panels; also hovered rows.
    pub sunken: Hsla,
    pub line: Hsla,
    pub ink: Hsla,
    pub ink_soft: Hsla,
    /// The held tool and the chosen option. Always pair with `on_accent`.
    pub accent: Hsla,
    pub on_accent: Hsla,
    /// Accent for thin lines on the canvas, where yellow would vanish.
    pub accent_line: Hsla,
    pub danger: Hsla,
    pub ok: Hsla,
    // Drawing canvas
    pub paper: Hsla,
    pub grid: Hsla,
    pub grid_major: Hsla,
    pub wall: Hsla,
    pub room: Hsla,
    pub room_selected: Hsla,
    pub furniture: Hsla,
    pub furniture_line: Hsla,
    pub glass: Hsla,
}

impl Global for Palette {}

impl Palette {
    pub fn light() -> Self {
        Self {
            surface: rgb(0xFCFDFD).into(),
            sunken: rgb(0xEEF1F1).into(),
            line: rgb(0xD9DFDF).into(),
            ink: rgb(0x20262B).into(),
            ink_soft: rgb(0x5C686E).into(),
            accent: rgb(0xF4C21F).into(),
            on_accent: rgb(0x20262B).into(),
            accent_line: rgb(0xB17900).into(),
            danger: rgb(0xC0392F).into(),
            ok: rgb(0x2C7A55).into(),
            paper: rgb(0xF4F6F6).into(),
            grid: rgb(0xE6EAEA).into(),
            grid_major: rgb(0xD6DCDC).into(),
            wall: rgb(0x2B3338).into(),
            room: rgb(0xFFFFFF).into(),
            room_selected: rgb(0xFDF3CF).into(),
            furniture: rgb(0xE9EEED).into(),
            furniture_line: rgb(0x76858A).into(),
            glass: rgb(0x8FC3D6).into(),
        }
    }

    pub fn dark() -> Self {
        Self {
            surface: rgb(0x20262B).into(),
            sunken: rgb(0x2B3338).into(),
            line: rgb(0x3A444A).into(),
            ink: rgb(0xEDF1F1).into(),
            ink_soft: rgb(0x9DABB0).into(),
            accent: rgb(0xF4C21F).into(),
            on_accent: rgb(0x20262B).into(),
            accent_line: rgb(0xF4C21F).into(),
            danger: rgb(0xF0776C).into(),
            ok: rgb(0x63C296).into(),
            paper: rgb(0x171B1F).into(),
            grid: rgb(0x1F2529).into(),
            grid_major: rgb(0x2B3338).into(),
            wall: rgb(0xD5DCDC).into(),
            room: rgb(0x242B30).into(),
            room_selected: rgb(0x3B3620).into(),
            furniture: rgb(0x343E44).into(),
            furniture_line: rgb(0x8B9AA0).into(),
            glass: rgb(0x5E9DB3).into(),
        }
    }
}

/// The active palette.
pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

/// Switches between the light and dark themes, including `gpui-component`.
pub fn set_dark(dark: bool, cx: &mut App) {
    let p = if dark { Palette::dark() } else { Palette::light() };
    cx.set_global(p);
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        // `gpui-component` sizes everything from this and writes its controls at
        // 0.875 of it, which has to come out as our body size.
        t.font_size = text::BODY / 0.875;
        t.radius = chrome::RADIUS;
        t.radius_lg = px(10.0);
        let c = &mut t.colors;
        c.background = p.surface;
        c.foreground = p.ink;
        c.border = p.line;
        c.input = p.line;
        c.muted = p.sunken;
        c.muted_foreground = p.ink_soft;
        c.popover = p.surface;
        c.popover_foreground = p.ink;
        c.accent = p.sunken;
        c.accent_foreground = p.ink;
        c.ring = p.accent_line;
        c.caret = p.ink;
        c.selection = p.accent.opacity(0.35);
        c.primary = p.ink;
        c.primary_hover = p.ink.opacity(0.88);
        c.primary_active = p.ink.opacity(0.78);
        c.primary_foreground = p.surface;
        c.button_primary = p.ink;
        c.button_primary_hover = p.ink.opacity(0.88);
        c.button_primary_active = p.ink.opacity(0.78);
        c.button_primary_foreground = p.surface;
        c.secondary = p.sunken;
        c.secondary_hover = p.line;
        c.secondary_active = p.line;
        c.secondary_foreground = p.ink;
        c.button_secondary = p.sunken;
        c.button_secondary_hover = p.line;
        c.button_secondary_active = p.line;
        c.button_secondary_foreground = p.ink;
        c.danger = p.danger;
        c.danger_foreground = p.surface;
        c.button_danger = p.danger;
        c.button_danger_hover = p.danger.opacity(0.88);
        c.button_danger_active = p.danger.opacity(0.78);
        c.button_danger_foreground = p.surface;
        c.success = p.ok;
        c.list = p.surface;
        c.list_hover = p.sunken;
        c.list_active = p.sunken;
        c.list_active_border = p.accent_line;
        c.slider_bar = p.ink;
        c.slider_thumb = p.surface;
        c.switch = p.line;
        c.title_bar = p.surface;
        c.title_bar_border = p.line;
        c.overlay = rgba(0x11151899).into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Hsla) -> f32 {
        let c = c.to_rgb();
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_and_lines_are_legible_in_both_themes() {
        for p in [Palette::light(), Palette::dark()] {
            for (fg, bg, min) in [
                (p.ink, p.surface, 7.0),
                (p.ink, p.sunken, 7.0),
                (p.ink_soft, p.surface, 4.5),
                (p.ink_soft, p.sunken, 4.5),
                (p.on_accent, p.accent, 7.0),
                (p.danger, p.surface, 4.5),
                (p.ok, p.surface, 4.5),
                (p.accent_line, p.paper, 3.0),
                (p.accent_line, p.room, 3.0),
                (p.furniture_line, p.furniture, 3.0),
            ] {
                let got = contrast(fg, bg);
                assert!(got >= min, "{fg:?} on {bg:?}: {got:.2} < {min}");
            }
        }
    }
}
