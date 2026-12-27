//! Vector wallpapers rendered into the chat's bounded, reusable RGB surface.
use crate::visual_system::tone::WALL;
mod canvas;
pub(crate) mod depth;
mod landscape;
mod living;
#[cfg(test)]
mod tests;

pub const DEPTH: u8 = 3;
pub const MAX_WALLPAPER: u8 = (CATALOG.len() - 1) as u8;
pub const MIN_SPEED: u16 = 25;
pub const MAX_SPEED: u16 = 200;
pub const MAX_INTENSITY: u16 = 150;
const PAPER: u32 = 0xeff3f9;
const GRAPHITE: u32 = 0x131313;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    pub id: u8,
    pub name: &'static str,
    pub animated: bool,
    pub light: bool,
    tiled: bool,
}

// Indices are stable file IDs. Every drawing can run or hold at time zero.
// The UI owns playback preferences separately from this catalogue.
pub const CATALOG: [Wallpaper; 16] = {
    const fn scene(id: u8, name: &'static str, light: bool, tiled: bool) -> Wallpaper {
        Wallpaper {
            id,
            name,
            animated: id != 0,
            light,
            tiled,
        }
    }
    [
        scene(0, "Без обоев", false, false),
        scene(1, "Волны", false, false),
        scene(2, "Звёзды", false, false),
        scene(3, "Глубина", false, true),
        scene(4, "Сияние", false, false),
        scene(5, "Орбиты", false, false),
        scene(6, "Ливень", false, false),
        scene(7, "Стайка", false, false),
        scene(8, "Лепестки", false, false),
        scene(9, "Изобаты", false, false),
        scene(10, "Атлас", false, true),
        scene(11, "Хвоя", false, false),
        scene(12, "Витраж", false, false),
        scene(13, "Маяк", false, false),
        scene(14, "Гавань", true, false),
        scene(15, "Луг", true, true),
    ]
};

fn entry(kind: u8) -> Wallpaper {
    CATALOG.get(kind as usize).copied().unwrap_or(CATALOG[0])
}

pub fn name(kind: u8) -> &'static str {
    entry(kind).name
}

pub fn animated(kind: u8) -> bool {
    entry(kind).animated
}

pub fn light(kind: u8) -> bool {
    entry(kind).light
}

pub fn tiled(kind: u8) -> bool {
    entry(kind).tiled
}

pub fn tile_size(kind: u8, dpi: i32) -> Option<(i32, i32)> {
    tiled(kind).then(|| depth::size(dpi))
}

/// Fit both axes at the same scale so a circular sun stays circular after
/// the Win32 stretch. A still can use up to 9,830,400 bytes once per resize.
/// A live scene redraws at most 944,640 pixels per tick, even on a 4K monitor.
pub fn scene_size(dw: i32, dh: i32, animated: bool) -> (i32, i32) {
    let (w, h) = (i64::from(dw.max(1)), i64::from(dh.max(1)));
    let (max_w, max_h) = if animated { (1152, 820) } else { (1920, 1280) };
    if w <= max_w && h <= max_h {
        return (w as i32, h as i32);
    }
    if w * max_h >= h * max_w {
        (max_w as i32, ((h * max_w + w / 2) / w).max(1) as i32)
    } else {
        (((w * max_h + h / 2) / h).max(1) as i32, max_h as i32)
    }
}

// Classic Hadal ribbons and starlight use neutral luminance regardless of
// the selected UI palette. Accumulate in a single channel to prevent carries.
#[inline]
fn illuminate(px: &mut u32, light: u32, limit: u32) {
    *px = ((*px & 255) + light).min(limit) * 0x010101;
}

#[inline]
fn brighter(px: &mut u32, light: f32) {
    illuminate(px, (light + 0.5) as u32, 96);
}

fn silk(buf: &mut [u32], w: usize, h: usize, time: f32, intensity: f32) {
    // Keep steepest slopes close to one pixel per column on tall windows.
    let hf = (h as f32).min(w as f32 * 0.82);
    let margin = (h as f32 - hf) * 0.5;
    let phase = time * 0.34;
    let a = (phase * 0.77).sin();
    let b = (phase * 0.53 + 0.9).sin();
    let c = (phase * 0.85 + 1.5).sin();
    let d = (phase * 0.95 - 0.8).cos();
    let step = ((hf / 570.).max(1.0) * 0.46).clamp(0.45, 0.96);
    // Relative offsets and luminance along each ribbon stay constant across columns.
    let mut lines = [[(0f32, 0f32); 24]; 2];
    let params = [(24usize, 0.87 * intensity), (16, 0.54 * intensity)];
    for (n, (density, light)) in params.into_iter().enumerate() {
        for (i, pair) in lines[n][..density].iter_mut().enumerate() {
            let l = i as f32 / (density - 1) as f32;
            *pair = (
                l * (0.39 + 0.61 * l),
                light * (1. - 0.65 * l) * (if i == 0 { 59. } else { 30. }) * step * 1.7,
            );
        }
    }
    for x in 0..w {
        let u = x as f32 / w as f32;
        let s = (u * 5.2 + phase * 0.68).sin();
        let q = (u * 7.4 - phase * 0.58).sin();
        let z = (u * 8.6 + 1.7 + a * 0.76).sin();
        let r = (u * 5.7 + 0.55 + b * 0.88).sin();
        let f = (u * 3.8 - 0.2 + 0.71 * d).cos();
        let g = (u * 7.9 + 0.12 - 0.7 * c).cos();
        let k1 = 0.76 - u * 0.53 + 0.110 * r + 0.038 * q + 0.031 * s;
        let k2 = 0.62 - u * 0.23 + 0.125 * z - 0.025 * q - 0.024 * s;
        let k3 = 0.17 + u * 0.64 - 0.092 * g - 0.046 * s;
        let k4 = 0.39 + u * 0.31 + 0.17 * f + 0.063 * q;
        for (sheet, (start, end)) in [(k1, k2), (k3, k4)].into_iter().enumerate() {
            let (density, light) = params[sheet];
            let y0 = margin + hf * start;
            let span = hf * (end - start);
            let width = span.abs().max(1.);
            let taper = (width * 0.042).min(1.0);
            let fade = light * taper;
            // Fixed-point shading lets the sheets overlap without transcendentals per pixel.
            let n = (width * 0.68) as i32;
            let peak = (fade * 16.0 * 65536.) as i32;
            let delta = peak / (n + 1);
            let dir = if span < 0. { -(w as i32) } else { w as i32 };
            let mut value = peak;
            let base = y0 as i32;
            let a = if span < 0. {
                y0 - base as f32
            } else {
                1. - (y0 - base as f32)
            };
            let mut ix = base * w as i32 + x as i32;
            if let Some(px) = buf.get_mut(ix as usize) {
                brighter(px, fade * 16. * a.abs());
            }
            ix += dir;
            for _ in 0..n {
                if let Some(px) = buf.get_mut(ix as usize) {
                    illuminate(px, (value >> 16) as u32, 96);
                }
                value -= delta;
                ix += dir;
            }
            // Split each fine line between rows by fractional coverage.
            for &(v, energy) in &lines[sheet][..density] {
                let y = y0 + span * v;
                let top = y as i32;
                let yt = top as f32;
                if y < 0. || yt + 1. >= h as f32 {
                    continue;
                }
                let ix = (top as usize) * w + x;
                let alpha = taper * energy;
                brighter(&mut buf[ix], alpha * (1. - (y - yt)));
                brighter(&mut buf[ix + w], alpha * (y - yt));
            }
        }
    }
}

fn dust(buf: &mut [u32], w: usize, h: usize, t: f32, dense: bool, intensity: f32, sample: bool) {
    let mut seed = 9641u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216.
    };
    let spacing = if dense && sample {
        320
    } else if dense {
        2400
    } else {
        6000
    };
    let amount = (w * h / spacing).clamp(20, 670);
    for _ in 0..amount {
        let size = rnd();
        let speed = 0.35 + size * size;
        let phase = rnd() * std::f32::consts::TAU;
        let x = (rnd() * w as f32 + t * speed * 1.75 + 4. * (phase + t * 0.26).sin())
            .rem_euclid(w as f32);
        let y = (rnd() * h as f32 - t * speed * 3.0).rem_euclid(h as f32);
        let lum = (0.62 + 0.38 * (phase + t * (0.5 + size)).sin()) * (35. + 140. * size * size);
        let radius = (0.28 + size * size * 0.61) * if dense { 1.3 } else { 0.95 };
        for j in (y as usize).saturating_sub(2)..(y as usize + 4).min(h) {
            for i in (x as usize).saturating_sub(2)..(x as usize + 4).min(w) {
                let dist = ((i as f32 - x).powi(2) + (j as f32 - y).powi(2)) / (radius * radius);
                let gain = intensity * lum / (1. + dist).powi(2);
                illuminate(&mut buf[j * w + i], (gain + 0.5) as u32, 237);
            }
        }
    }
}

#[cfg(test)]
pub fn render(buf: &mut [u32], width: usize, height: usize, time: f32, kind: u8) {
    render_with(buf, width, height, time, kind, 100, 100);
}

pub fn render_with(
    buf: &mut [u32],
    width: usize,
    height: usize,
    time: f32,
    kind: u8,
    speed: u16,
    intensity: u16,
) {
    paint(
        buf,
        width,
        height,
        phase(time, speed),
        kind,
        intensity,
        false,
    );
}

fn phase(time: f32, speed: u16) -> f32 {
    if time.is_finite() {
        time.clamp(0., 1e9_f32) * (speed.clamp(MIN_SPEED, MAX_SPEED) as f32 * 0.01)
    } else {
        0.
    }
}

/// A stopped gallery card is identical to the first playback frame.
pub fn preview(buf: &mut [u32], width: usize, height: usize, kind: u8, intensity: u16) {
    preview_at(buf, width, height, 0., kind, 100, intensity);
}

/// Retain thin pen strokes by cropping the 576 × 384 DIP repeat. The
/// preview clock, speed and intensity follow the same rules as the chat.
pub fn preview_at(
    buf: &mut [u32],
    width: usize,
    height: usize,
    time: f32,
    kind: u8,
    speed: u16,
    intensity: u16,
) {
    paint(
        buf,
        width,
        height,
        phase(time, speed),
        kind,
        intensity,
        true,
    );
}

fn background(kind: u8) -> u32 {
    match kind {
        1 | 2 => GRAPHITE,
        _ if light(kind) => PAPER,
        _ => WALL,
    }
}

fn paint(
    buf: &mut [u32],
    width: usize,
    height: usize,
    time: f32,
    kind: u8,
    intensity: u16,
    sample: bool,
) {
    if width == 0 || height == 0 || buf.len() / width < height {
        return;
    }
    let buf = &mut buf[..width * height];
    let base = background(kind);
    if intensity == 0 || kind == 0 || kind > MAX_WALLPAPER {
        buf.fill(base);
        return;
    }
    let gain = intensity.min(MAX_INTENSITY) as f32 * 0.01;
    if tiled(kind) {
        depth::pattern(buf, width, height, kind, gain, sample, time);
        return;
    }
    if kind >= 4 {
        let mut scene = canvas::Scene::new(buf, width, height, base, gain);
        if kind <= 8 {
            living::draw(&mut scene, kind, time);
        } else {
            landscape::draw(&mut scene, kind, time);
        }
        return;
    }
    fn clear<const BG: u32>(buf: &mut [u32]) {
        let mut chunks = buf.chunks_exact_mut(16);
        for chunk in &mut chunks {
            chunk.copy_from_slice(&[BG; 16]);
        }
        chunks.into_remainder().fill(BG);
    }
    clear::<GRAPHITE>(buf);
    if kind == 1 {
        silk(buf, width, height, time, gain);
    }
    dust(buf, width, height, time, kind == 2, gain, sample);
}
