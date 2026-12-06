//! Colours from Noctalia.
//!
//! Noctalia generates a palette from the wallpaper and writes it, among other
//! places, to ~/.config/gtk-4.0/noctalia.css as `@define-color name #rrggbb;`.
//! We read that file and re-read it when it changes, so Undercurrent follows
//! wallpaper changes live. Without it (everyone not on Noctalia) we use the
//! built-in Harbor theme: the deep navy and Harbor blue shared by the icon and
//! the rest of the Harbor family. UNDERCURRENT_THEME=harbor forces it.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

/// Use the built-in Harbor theme even when desktop colours exist
/// (config `theme = "harbor"`, or UNDERCURRENT_THEME=harbor).
static FORCE_HARBOR: AtomicBool = AtomicBool::new(false);

pub fn set_force_harbor(on: bool) {
    FORCE_HARBOR.store(on, Ordering::Relaxed);
}

pub fn force_harbor() -> bool {
    FORCE_HARBOR.load(Ordering::Relaxed)
}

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
            "Undercurrent",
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
    /// The built-in Harbor theme (colours from Harbor's own stylesheet).
    fn default() -> Self {
        let rgb = |n: u32| Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8);
        Self {
            bg: rgb(0x06131d),       // deep navy
            fg: rgb(0xe7eef7),
            fg_dim: rgb(0x9aafc1),
            accent: rgb(0x42a8ff),   // Harbor blue
            on_accent: rgb(0x06131d),
            surface: rgb(0x0c1e2a),  // panels
            danger: rgb(0xff7a7a),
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

/// Read Noctalia's colours, or `None` if the file is missing or incomplete
/// (or the Harbor theme is forced).
pub fn load() -> Option<Colors> {
    if FORCE_HARBOR.load(Ordering::Relaxed)
        || std::env::var("UNDERCURRENT_THEME").is_ok_and(|t| t.eq_ignore_ascii_case("harbor"))
    {
        return None;
    }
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
