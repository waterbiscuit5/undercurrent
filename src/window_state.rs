//! Remembering the window's size, position and maximized state between launches.
//!
//! No desktop does this for apps (and iced doesn't either), so we save the
//! window when it closes and ask for the same again on the next launch.
//!
//! - Windows and macOS: size, position and maximized state. The position is
//!   only used if it's still on a screen (a monitor may have been unplugged).
//! - Linux: tiling window managers (Hyprland, sway, i3…) place and size windows
//!   themselves, and Wayland apps can't choose their position at all. So only
//!   the size is restored, and only on known floating desktops (KDE, GNOME…).
//!   Anywhere else Undercurrent leaves the window alone.

use std::path::PathBuf;

use iced::{Point, Size, Task, window};
use serde::{Deserialize, Serialize};

/// The size Undercurrent opens at the first time.
pub const DEFAULT_SIZE: Size = Size::new(1100.0, 720.0);
/// Smaller saved sizes are ignored (something went wrong while saving).
const MIN_SIZE: Size = Size::new(480.0, 360.0);

/// What's saved in window.json. Sizes and positions are in logical pixels.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Saved {
    /// Size when last not maximized (0 = never seen one).
    #[serde(default)]
    width: f32,
    #[serde(default)]
    height: f32,
    /// Top-left corner of the window frame.
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
    /// Display scaling when the position was saved (Windows' on-screen check).
    #[serde(default)]
    scale: f32,
    #[serde(default)]
    maximized: bool,
}

/// The window as it was when closing.
#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    size: Size,
    position: Option<Point>,
    maximized: bool,
    minimized: Option<bool>,
    scale: f32,
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("undercurrent/window.json"))
}

fn load() -> Option<Saved> {
    serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()
}

/// Floating desktops where a restored size is welcome (matched against
/// XDG_CURRENT_DESKTOP, which can list several, e.g. "ubuntu:GNOME").
#[cfg(target_os = "linux")]
const FLOATING_DESKTOPS: &[&str] =
    &["KDE", "GNOME", "COSMIC", "X-Cinnamon", "XFCE", "MATE", "Budgie", "LXQt", "Pantheon", "Deepin"];

/// Whether to touch the window at all on this desktop.
fn enabled() -> bool {
    #[cfg(target_os = "linux")]
    {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        return desktop.split(':').any(|d| FLOATING_DESKTOPS.iter().any(|f| f.eq_ignore_ascii_case(d.trim())));
    }
    #[allow(unreachable_code)]
    true
}

/// Fill in the starting size/position/maximized from last time.
pub fn apply(settings: &mut window::Settings) {
    if !enabled() {
        return;
    }
    let Some(saved) = load() else { return };
    if saved.width >= MIN_SIZE.width && saved.height >= MIN_SIZE.height {
        settings.size = Size::new(saved.width, saved.height);
    }
    if cfg!(target_os = "linux") {
        return; // size only (see the top of this file)
    }
    settings.maximized = saved.maximized;
    if let (Some(x), Some(y)) = (saved.x, saved.y) {
        match fit_on_screen(Point::new(x, y), settings.size, saved.scale) {
            Some((pos, size)) => {
                settings.position = window::Position::Specific(pos);
                settings.size = size;
            }
            // Off every screen: let the system place it.
            None => settings.position = window::Position::Centered,
        }
    }
}

/// Windows: is the window's title bar still on a monitor? Shrinks the window
/// to fit that monitor's work area (taskbar excluded) if it's too big now.
#[cfg(windows)]
fn fit_on_screen(pos: Point, size: Size, scale: f32) -> Option<(Point, Size)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect};

    let scale = if scale > 0.0 { scale } else { 1.0 };
    let px = |v: f32| (v * scale).round() as i32;
    // The top strip of the window, where the title bar is: if that's on a
    // screen, the window can be grabbed and moved.
    let title_bar = RECT { left: px(pos.x), top: px(pos.y), right: px(pos.x + size.width), bottom: px(pos.y + 32.0) };
    // SAFETY: plain Win32 calls on stack values.
    unsafe {
        let monitor = MonitorFromRect(&title_bar, MONITOR_DEFAULTTONULL);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Some((pos, size));
        }
        let work = info.rcWork;
        let (w, h) = ((work.right - work.left) as f32 / scale, (work.bottom - work.top) as f32 / scale);
        let size = Size::new(size.width.min(w), size.height.min(h));
        // Keep the top edge below the work area's top (so the title bar shows).
        let pos = Point::new(pos.x, pos.y.max(work.top as f32 / scale));
        Some((pos, size))
    }
}

/// macOS (untested): AppKit keeps titled windows on a screen by itself.
#[cfg(not(windows))]
fn fit_on_screen(pos: Point, size: Size, _scale: f32) -> Option<(Point, Size)> {
    Some((pos, size))
}

/// Ask iced how the window is right now (for saving it on close).
pub fn snapshot(id: window::Id) -> Task<Snapshot> {
    window::size(id).then(move |size| {
        window::position(id).then(move |position| {
            window::is_maximized(id).then(move |maximized| {
                window::is_minimized(id).then(move |minimized| {
                    window::scale_factor(id)
                        .map(move |scale| Snapshot { size, position, maximized, minimized, scale })
                })
            })
        })
    })
}

/// Save the window for next time. While maximized or minimized, the size and
/// position aren't the real ones, so the previous ones are kept.
pub fn remember(s: Snapshot) {
    if !enabled() || s.minimized == Some(true) {
        return;
    }
    let Some(path) = path() else { return };
    let mut saved = load().unwrap_or_default();
    saved.maximized = s.maximized;
    if !s.maximized {
        saved.width = s.size.width;
        saved.height = s.size.height;
        if let Some(p) = s.position {
            saved.x = Some(p.x);
            saved.y = Some(p.y);
            saved.scale = s.scale;
        }
    }
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    if let Ok(json) = serde_json::to_string_pretty(&saved)
        && let Err(e) = std::fs::write(&path, json)
    {
        log::warn!("couldn't save the window size: {e}");
    }
}
