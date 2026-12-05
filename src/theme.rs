//! Colours from Noctalia.
//!
//! Noctalia generates a palette from the wallpaper and writes it, among other
//! places, to ~/.config/gtk-4.0/noctalia.css as `@define-color name #rrggbb;`.
//! We read that file and re-read it when it changes, so Undercurrent follows
//! wallpaper changes live. Without it we fall back to a built-in dark theme.

use std::{path::PathBuf, time::SystemTime};

use iced::{Color, Theme, theme::Palette};

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub bg: Color,
    pub fg: Color,
    /// Text dimmed for secondary info (artists, durations).
    pub fg_dim: Color,
    pub accent: Color,
    /// Text/icons drawn on top of the accent colour.
    pub on_accent: Color,
    /// Slightly lifted surface for the sidebar and player bar.
    pub surface: Color,
    pub danger: Color,
}

impl Colors {
    pub fn theme(&self) -> Theme {
        Theme::custom(
            "Noctalia",
            Palette {
                background: self.bg,
                text: self.fg,
                primary: self.accent,
                success: self.accent,
                warning: self.accent,
                danger: self.danger,
            },
        )
    }
}

impl Default for Colors {
    /// Fallback: Tokyo Night's colours, what Undercurrent used before theming.
    fn default() -> Self {
        let p = Theme::TokyoNight.palette();
        Self {
            bg: p.background,
            fg: p.text,
            fg_dim: mix(p.text, p.background, 0.4),
            accent: p.primary,
            on_accent: p.background,
            surface: mix(p.background, p.text, 0.06),
            danger: p.danger,
        }
    }
}

pub fn css_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("gtk-4.0/noctalia.css"))
}

/// When the colours file last changed, to notice wallpaper changes cheaply.
pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(css_path()?).ok()?.modified().ok()
}

/// Read Noctalia's colours, or `None` if the file is missing or incomplete.
pub fn load() -> Option<Colors> {
    let css = std::fs::read_to_string(css_path()?).ok()?;
    let get = |name: &str| -> Option<Color> {
        css.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("@define-color ")?;
            let (key, value) = rest.split_once(char::is_whitespace)?;
            (key == name).then(|| hex(value.trim().trim_end_matches(';')))?
        })
    };
    let bg = get("window_bg_color")?;
    let fg = get("window_fg_color")?;
    Some(Colors {
        bg,
        fg,
        fg_dim: mix(fg, bg, 0.4),
        accent: get("accent_bg_color")?,
        on_accent: get("accent_fg_color")?,
        surface: get("sidebar_bg_color").or(get("card_bg_color"))?,
        danger: get("destructive_bg_color").or(get("error_bg_color")).unwrap_or(fg),
    })
}

/// Parse `#rrggbb`. (Noctalia only writes this form; anything else is skipped.)
fn hex(s: &str) -> Option<Color> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// Perceived brightness, 0 (black) to 1 (white).
pub fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// Blend `a` towards `b` by `t` (0 = a, 1 = b).
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}
