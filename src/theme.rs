//! Colours: match the desktop when we can, otherwise the built-in Harbor theme.
//!
//! "Match my desktop" looks, in order, for:
//! 1. Noctalia's full palette (generated from the wallpaper), which it writes to
//!    ~/.config/gtk-4.0/noctalia.css as `@define-color name #rrggbb;`
//! 2. The system accent colour: the XDG desktop portal on Linux (GNOME, KDE and
//!    others), then KDE's or GNOME's own setting when running that desktop;
//!    the accent colour setting on Windows and macOS
//! The app stays dark (like Spotify's) and builds its palette around the accent.
//! With none of those, or with `theme = "harbor"` / UNDERCURRENT_THEME=harbor,
//! it uses Harbor's navy and blue. Re-checked every few seconds, so changes
//! to the wallpaper or accent show up live.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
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

#[derive(Debug, Clone, Copy, PartialEq)]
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

fn css_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("gtk-4.0/noctalia.css"))
}


fn harbor_forced() -> bool {
    force_harbor() || std::env::var("UNDERCURRENT_THEME").is_ok_and(|t| t.eq_ignore_ascii_case("harbor"))
}

/// The colours to use now, and where the desktop's come from ("Noctalia",
/// "your KDE accent colour", …) if it has any, even when Harbor is forced.
pub fn current() -> (Colors, Option<&'static str>) {
    let desktop = desktop();
    let colors = match desktop {
        Some((c, _)) if !harbor_forced() => c,
        _ => Colors::default(),
    };
    (colors, desktop.map(|(_, name)| name))
}

/// The desktop's colours, if we can find any.
fn desktop() -> Option<(Colors, &'static str)> {
    if let Some(c) = noctalia() {
        return Some((c, "Noctalia"));
    }
    let (accent, name) = accent()?;
    Some((from_accent(accent), name))
}

/// A dark palette around an accent colour, faintly tinted by it.
fn from_accent(accent: Color) -> Colors {
    let rgb = |n: u32| Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8);
    let bg = mix(rgb(0x0b0e12), accent, 0.06);
    let fg = rgb(0xedf1f5);
    Colors {
        bg,
        fg,
        fg_dim: mix(fg, bg, 0.4),
        accent,
        on_accent: if luminance(accent) > 0.5 { rgb(0x0b0e12) } else { Color::WHITE },
        surface: mix(rgb(0x151a20), accent, 0.08),
        danger: rgb(0xff7a7a),
    }
}

/// The system accent colour and a name for where it came from.
#[cfg(target_os = "linux")]
fn accent() -> Option<(Color, &'static str)> {
    let session = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase();
    portal_accent()
        .map(|c| (c, "your system accent colour"))
        // Only trust a desktop's own setting while running it: GNOME's has a
        // default ("blue") even on machines that never chose one.
        .or_else(|| session.contains("KDE").then(kde_accent).flatten().map(|c| (c, "your KDE accent colour")))
        .or_else(|| session.contains("GNOME").then(gnome_accent).flatten().map(|c| (c, "your GNOME accent colour")))
}

/// The XDG desktop portal's accent colour (GNOME 47+, KDE Plasma 6, …):
/// `busctl` prints `v (ddd) 0.2 0.5 0.9`. Out-of-range values mean "unset".
#[cfg(target_os = "linux")]
fn portal_accent() -> Option<Color> {
    let out = std::process::Command::new("busctl")
        .args([
            "--user", "call", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings", "ReadOne", "ss", "org.freedesktop.appearance", "accent-color",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let v: Vec<f32> = text.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    let [r, g, b] = v.get(v.len().checked_sub(3)?..)? else { return None };
    [r, g, b].iter().all(|x| (0.0..=1.0).contains(*x)).then(|| Color::from_rgb(*r, *g, *b))
}

/// KDE: `AccentColor=r,g,b` under [General], else the selection colour.
#[cfg(target_os = "linux")]
fn kde_accent() -> Option<Color> {
    let text = std::fs::read_to_string(dirs::config_dir()?.join("kdeglobals")).ok()?;
    let mut section = "";
    let (mut accent, mut selection) = (None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if let Some((k, v)) = line.split_once('=') {
            match (section, k.trim()) {
                ("[General]", "AccentColor") => accent = rgb_list(v),
                ("[Colors:Selection]", "BackgroundNormal") => selection = rgb_list(v),
                _ => {}
            }
        }
    }
    accent.or(selection)
}

/// "247,177,222" -> colour.
#[cfg(target_os = "linux")]
fn rgb_list(v: &str) -> Option<Color> {
    let n: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (n.len() >= 3).then(|| Color::from_rgb8(n[0], n[1], n[2]))
}

/// GNOME 47+: a named accent; these are libadwaita's colours for each name.
#[cfg(target_os = "linux")]
fn gnome_accent() -> Option<Color> {
    let out = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "accent-color"])
        .output()
        .ok()?;
    let hex_value = match String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'') {
        "blue" => "#3584e4",
        "teal" => "#2190a4",
        "green" => "#3a944a",
        "yellow" => "#c88800",
        "orange" => "#ed5b00",
        "red" => "#e62d42",
        "pink" => "#d56199",
        "purple" => "#9141ac",
        "slate" => "#6f8396",
        _ => return None,
    };
    hex(hex_value)
}

/// Windows: the accent colour from Settings > Personalisation > Colours
/// (stored as 0xAABBGGRR).
#[cfg(windows)]
fn accent() -> Option<(Color, &'static str)> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Microsoft\\Windows\\DWM").ok()?;
    let v: u32 = key.get_value("AccentColor").ok()?;
    Some((Color::from_rgb8(v as u8, (v >> 8) as u8, (v >> 16) as u8), "your Windows accent colour"))
}

/// macOS: the accent picked in System Settings > Appearance. No value means
/// "Multicolour", which leaves it to the app: Harbor then.
#[cfg(target_os = "macos")]
fn accent() -> Option<(Color, &'static str)> {
    let out = std::process::Command::new("defaults").args(["read", "-g", "AppleAccentColor"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    // Apple's dark-mode system colours for each accent.
    let hex_value = match String::from_utf8_lossy(&out.stdout).trim() {
        "-1" => "#98989d", // graphite
        "0" => "#ff453a",  // red
        "1" => "#ff9f0a",  // orange
        "2" => "#ffd60a",  // yellow
        "3" => "#32d74b",  // green
        "4" => "#0a84ff",  // blue
        "5" => "#bf5af2",  // purple
        "6" => "#ff375f",  // pink
        _ => return None,
    };
    Some((hex(hex_value)?, "your macOS accent colour"))
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn accent() -> Option<(Color, &'static str)> {
    None
}

/// Noctalia's colours, or `None` if its file is missing or incomplete.
fn noctalia() -> Option<Colors> {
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn kde_accent_only_on_kde() {
        let _env = crate::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("undercurrent-theme-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("kdeglobals"), "[Colors:Selection]\nBackgroundNormal=1,2,3\n[General]\nAccentColor=61,174,233\n").unwrap();
        // SAFETY: this test is the only one touching these variables.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", &dir);
            std::env::set_var("XDG_CURRENT_DESKTOP", "KDE");
        }
        let (colors, source) = current();
        assert_eq!(source, Some("your KDE accent colour"));
        assert_eq!(colors.accent, Color::from_rgb8(61, 174, 233));
        assert!(luminance(colors.bg) < 0.1, "stays dark");

        // Not on KDE: its file is ignored (unless the portal has an accent).
        unsafe { std::env::set_var("XDG_CURRENT_DESKTOP", "Hyprland") };
        if portal_accent().is_none() {
            assert_eq!(current().1, None);
            assert_eq!(current().0, Colors::default());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn readable_text_on_accent() {
        assert_eq!(from_accent(Color::from_rgb8(255, 214, 10)).on_accent, Color::from_rgb8(0x0b, 0x0e, 0x12));
        assert_eq!(from_accent(Color::from_rgb8(10, 60, 160)).on_accent, Color::WHITE);
    }
}
