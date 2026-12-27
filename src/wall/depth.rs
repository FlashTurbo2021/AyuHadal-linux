//! A hand-drawn half-drop repeat. A single opaque DIB doubles as a temporary
//! coverage mask during construction. No image decoder or animation clock.
use super::WALL;
use std::f32::consts::TAU;
mod art;
use art::ART;

const WIDTH: f32 = 576.;
const HEIGHT: f32 = 384.;

pub fn size(dpi: i32) -> (i32, i32) {
    // Keep the entire repeat within the animated renderer's 1152 × 820 cap.
    let dpi = dpi.clamp(72, 192);
    (6 * dpi, 4 * dpi)
}

pub fn tile(pixels: &mut [u32], w: usize, h: usize) {
    let scale = w as f32 / WIDTH;
    render(pixels, w, h, scale, 0.69 * scale, 1.);
}

pub fn preview(pixels: &mut [u32], w: usize, h: usize) {
    // Crop the first few motifs. Keep a little more ink on small screens.
    let scale = h as f32 / 156.;
    render(pixels, w, h, scale, (0.8 * scale).max(0.52), 1.65);
}

#[derive(Clone, Copy)]
enum Stroke {
    M(i8, i8),
    L(i8, i8),
    C(i8, i8, i8, i8, i8, i8),
    O(i8, i8, u8),
}
use Stroke::*;
type Point = (f32, f32);

struct Mask<'a> {
    pixels: &'a mut [u32],
    w: usize,
    h: usize,
    radius: f32,
}

impl Mask<'_> {
    // Distance to a line segment gives round caps. Max coverage at joins
    // keeps the fine pen weight even when two curves meet or cross.
    fn line(&mut self, a: Point, b: Point) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let inv = 1. / (dx * dx + dy * dy).max(0.0001);
        let reach = self.radius + 0.5;
        let left = (a.0.min(b.0) - reach) as usize;
        let right = (a.0.max(b.0) + reach + 1.) as usize;
        let top = (a.1.min(b.1) - reach) as usize;
        let bottom = (a.1.max(b.1) + reach + 1.) as usize;
        for y in top..bottom.min(self.h) {
            let py = y as f32 + 0.5 - a.1;
            for x in left..right.min(self.w) {
                let px = x as f32 + 0.5 - a.0;
                let t = ((px * dx + py * dy) * inv).clamp(0., 1.);
                let (u, v) = (px - t * dx, py - t * dy);
                let coverage = (reach - (u * u + v * v).sqrt()).clamp(0., 1.);
                let dst = &mut self.pixels[y * self.w + x];
                *dst = (*dst).max((coverage * 255. + 0.5) as u32);
            }
        }
    }

    fn curve(&mut self, a: Point, b: Point, c: Point, d: Point) {
        // A straight or tiny arc needs very few chords. Bound the second
        // derivative in device pixels so that large curves stay smooth.
        let bend = |a: Point, b: Point, c: Point| {
            (a.0 - 2. * b.0 + c.0).abs() + (a.1 - 2. * b.1 + c.1).abs()
        };
        let steps = ((bend(a, b, c).max(bend(b, c, d)) * 6.).sqrt() as usize + 1).min(48);
        let mut last = a;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let u = 1. - t;
            let bezier = |a, b, c, d| u * u * (u * a + 3. * t * b) + t * t * (3. * u * c + t * d);
            let next = (bezier(a.0, b.0, c.0, d.0), bezier(a.1, b.1, c.1, d.1));
            self.line(last, next);
            last = next;
        }
    }

    fn draw(&mut self, path: &[Stroke], x: f32, y: f32, scale: f32, angle: i16) {
        let (s, c) = (angle as f32).to_radians().sin_cos();
        let point = |u: i8, v: i8| {
            let (u, v) = (u as f32 * scale, v as f32 * scale.abs());
            (x + c * u - s * v, y + s * u + c * v)
        };
        let mut at = (x, y);
        for &stroke in path {
            match stroke {
                M(u, v) => at = point(u, v),
                L(u, v) => {
                    let to = point(u, v);
                    self.line(at, to);
                    at = to;
                }
                C(i, j, k, l, u, v) => {
                    let to = point(u, v);
                    self.curve(at, point(i, j), point(k, l), to);
                    at = to;
                }
                O(u, v, r) => {
                    let (x, y) = point(u, v);
                    let r = r as f32 * scale.abs();
                    let k = r * 0.552285;
                    self.curve((x - r, y), (x - r, y - k), (x - k, y - r), (x, y - r));
                    self.curve((x, y - r), (x + k, y - r), (x + r, y - k), (x + r, y));
                    self.curve((x + r, y), (x + r, y + k), (x + k, y + r), (x, y + r));
                    self.curve((x, y + r), (x - k, y + r), (x - r, y + k), (x - r, y));
                }
            }
        }
    }
}

fn render(pixels: &mut [u32], w: usize, h: usize, scale: f32, radius: f32, intensity: f32) {
    pixels.fill(0);
    let mut mask = Mask {
        pixels,
        w,
        h,
        radius,
    };
    for &(path, x, y, percent, angle) in ART {
        let size = scale * percent as f32 / 100.;
        let pad = 46. * size.abs() + 2.;
        for row in -1..=1 {
            let cy = (y as f32 + row as f32 * HEIGHT) * scale;
            if cy < -pad || cy > h as f32 + pad {
                continue;
            }
            for col in -1..=1 {
                let offset = col as f32 + (row & 1) as f32 * 0.5;
                let cx = (x as f32 + offset * WIDTH) * scale;
                if cx >= -pad && cx <= w as f32 + pad {
                    mask.draw(path, cx, cy, size, angle);
                }
            }
        }
    }
    // Both phases close at the tile boundaries, including the half-width
    // shift on the next row. Shade only the covered pixels, not the graphite.
    for (y, line) in mask.pixels.chunks_exact_mut(w).enumerate() {
        let v = (y as f32 + 0.5) / (HEIGHT * scale);
        let tide = 0.5 + 0.5 * (TAU * (v + 0.21)).sin();
        for (x, ink) in line.iter_mut().enumerate() {
            if *ink == 0 {
                *ink = WALL;
                continue;
            }
            let u = (x as f32 + 0.5) / (WIDTH * scale);
            let phase = 0.5 + 0.5 * (TAU * (u + v * 0.5 - 0.17)).sin();
            let a = *ink as f32 * (intensity / 255.);
            let gain = |n: f32| (n * a + 0.5) as u32;
            let red = gain(7. + 27. * phase + 4. * tide);
            let green = gain(28. - 14. * phase + 5. * tide);
            let blue = gain(41. - 15. * tide + 60. * phase * (1. - phase) + 6. * phase);
            *ink = WALL + (red << 16) + (green << 8) + blue;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_is_still_and_has_soft_coloured_contours_across_the_chat() {
        let (w, h) = size(96);
        let mut a = vec![0; (w * h) as usize];
        let mut b = vec![u32::MAX; a.len()];
        assert!(!crate::wall::animated(crate::wall::DEPTH));
        for (dst, time) in [(&mut a, 0.), (&mut b, 123.5)] {
            crate::wall::render(dst, w as usize, h as usize, time, crate::wall::DEPTH);
        }
        assert_eq!(a, b);
        let mut cyan = 0;
        let mut purple = 0;
        let mut edge = 0;
        for &c in &a {
            let (r, g, b) = (c >> 16, (c >> 8) & 255, c & 255);
            assert!(r <= 64 && g <= 64 && b < 90);
            cyan += usize::from(g > r + 12);
            purple += usize::from(r > g + 6);
            edge += usize::from(c != WALL && b < (WALL & 255) + 10);
        }
        assert!(cyan > 100 && purple > 100 && edge > 100);
        // Every square inch has ink, and graphite remains the dominant colour.
        for y in (0..h as usize).step_by(96) {
            for x in (0..w as usize).step_by(96) {
                let mut ink = 0;
                for j in y..y + 96 {
                    let start = j * w as usize + x;
                    ink += a[start..start + 96].iter().filter(|&&c| c != WALL).count();
                }
                assert!((200..3000).contains(&ink), "coverage at {x},{y}: {ink}");
            }
        }
    }
}
