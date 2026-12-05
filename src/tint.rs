//! The now-playing panel's colour, taken from the cover art like Spotify does.
//!
//! We download the small (64 px) cover, find its most prominent *colourful*
//! hue (so a red logo on a black sleeve gives red, not black), then set its
//! brightness so the panel's text stays readable.

use iced::Color;

/// Download a cover and pick its colour; `None` if anything fails.
pub async fn cover_color(url: String) -> Option<Color> {
    let bytes = reqwest::get(&url).await.ok()?.error_for_status().ok()?.bytes().await.ok()?;
    let img = imgdecode::load_from_memory(&bytes).ok()?.to_rgb8();
    dominant(img.as_raw())
}

/// Most prominent colour in RGB pixel data (0..1 per channel).
fn dominant(pixels: &[u8]) -> Option<Color> {
    const BINS: usize = 12;
    // Per hue bin: weighted sum of r, g, b, and the total weight.
    let mut bins = [[0.0f32; 4]; BINS];
    let mut all = [0.0f32; 3];
    let mut count = 0.0f32;
    for px in pixels.chunks_exact(3) {
        let (r, g, b) = (px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
        all[0] += r;
        all[1] += g;
        all[2] += b;
        count += 1.0;
        let (h, s, v) = hsv(r, g, b);
        if s < 0.2 || v < 0.15 {
            continue; // greys, black, white: no hue to speak of
        }
        let weight = s * s * v; // favour vivid colours
        let bin = &mut bins[((h / 360.0 * BINS as f32) as usize).min(BINS - 1)];
        bin[0] += r * weight;
        bin[1] += g * weight;
        bin[2] += b * weight;
        bin[3] += weight;
    }
    if count == 0.0 {
        return None;
    }
    let best = bins.iter().max_by(|a, b| a[3].total_cmp(&b[3]))?;
    // Mostly grey cover (barely any colourful pixels): use its average.
    if best[3] < count * 0.03 {
        return Some(Color::from_rgb(all[0] / count, all[1] / count, all[2] / count));
    }
    Some(Color::from_rgb(best[0] / best[3], best[1] / best[3], best[2] / best[3]))
}

/// Make a cover colour usable as a background behind `fg` text: same hue,
/// saturation capped, lightness set for a dark or light theme.
pub fn for_background(c: Color, dark_theme: bool) -> Color {
    let (h, s, _) = hsl(c.r, c.g, c.b);
    let (s, l) = if dark_theme { (s.min(0.6), 0.28) } else { (s.min(0.5), 0.82) };
    from_hsl(h, s, l)
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 0.0 { d / max } else { 0.0 };
    (hue(r, g, b, max, d), s, max)
}

fn hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    (hue(r, g, b, max, d), s, l)
}

fn hue(r: f32, g: f32, b: f32, max: f32, d: f32) -> f32 {
    if d == 0.0 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h * 60.0
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::from_rgb(r + m, g + m, b + m)
}
