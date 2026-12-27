//! Hand-drawn half-drop repeats. A single opaque DIB doubles as a temporary
//! coverage mask during construction. A repeated motif always receives the
//! same transformation on either side of an edge, including the half-drop.
use super::WALL;
use std::f32::consts::TAU;
mod art;
mod atlas;
mod meadow;
use super::canvas::{mix, tint};

const WIDTH: f32 = 576.;
const HEIGHT: f32 = 384.;

pub fn size(dpi: i32) -> (i32, i32) {
    // Keep the entire repeat within the animated renderer's 1152 × 820 cap.
    let dpi = dpi.clamp(72, 192);
    (6 * dpi, 4 * dpi)
}

type Motif = (&'static [Stroke], i16, i16, i16, i16);

#[derive(Clone, Copy, PartialEq)]
enum Stroke {
    M(i8, i8),
    L(i8, i8),
    C(i8, i8, i8, i8, i8, i8),
    O(i8, i8, u8),
}
use Stroke::*;
type Point = (f32, f32);

struct Pose {
    x: f32,
    y: f32,
    angle: f32,
    stretch: f32,
}

fn pose(kind: u8, motif: Motif, t: f32) -> Pose {
    let (path, x, y, _, angle) = motif;
    let mut p = Pose {
        x: x as f32,
        y: y as f32,
        angle: angle as f32,
        stretch: 1.,
    };
    if t == 0. {
        return p;
    }
    let u = TAU * (p.x / WIDTH + 0.5 * p.y / HEIGHT);
    let v = TAU * p.y / HEIGHT;
    let wave = |speed: f32, phase: f32| (speed * t + phase).sin() - phase.sin();
    match kind {
        3 => {
            // A current carries neighbouring creatures together. Individual
            // pulses and small rotations give the swimmers their own motion.
            p.x += 8. * (t * 0.36).sin() + 2.1 * wave(0.61, v);
            p.y += 3.2 * wave(0.50, u) + 4. * (t * 0.32).sin();
            p.angle += 1.65 * wave(0.58, u - v);
            if path == art::JELLY {
                p.stretch += 0.076 * wave(1.75, u);
                p.y -= 2.2 * wave(1.75, u);
            } else if path == art::FISH {
                p.angle += 3. * wave(1.8, v);
            } else if path == art::BUBBLES {
                p.y -= 2.7 * wave(1.26, u);
            }
        }
        10 => {
            // The compass and wheel rotate about their own centres. The
            // chart itself stays put while the plotted boats ride the waves.
            if path == atlas::SHIP_WHEEL {
                p.angle += 29. * (t * 0.65).sin();
            } else if path == atlas::ROSE {
                p.angle += 9. * (t * 0.78).sin() + 3. * (t * 1.53).sin();
            } else if path == atlas::SAIL || path == art::WAVE || path == art::CURRENT {
                p.y += 1.6 * wave(1.17, u);
                p.angle += 4.8 * (t * 1.09).sin();
            }
        }
        15 => {
            let wind = 0.68 * wave(0.97, u) + 0.32 * wave(1.7, v);
            p.x += 2.2 * wind;
            p.angle += 3.7 * wind;
            if path == meadow::BUTTERFLY {
                p.stretch -= 0.18 * (1. - (t * 2.85).cos());
                p.y += 2. * wave(1.44, u);
            } else if path == meadow::BEE || path == meadow::LEAF {
                p.angle += 5.2 * (t * 1.37).sin();
                p.y += 1.45 * wave(1.52, v);
            }
        }
        _ => {}
    }
    if path == art::GLINT || path == art::SPARK {
        p.angle += 16. * wave(1.34, u + v);
    }
    p
}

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
        // A sample lies at a pixel centre. Round the envelope to its
        // nearest centres so tiny Bézier chords need fewer distance tests.
        let left = (a.0.min(b.0) - reach + 0.5) as usize;
        let right = ((a.0.max(b.0) + reach + 0.5) as usize).min(self.w);
        if left >= right {
            return;
        }
        let top = (a.1.min(b.1) - reach + 0.5) as usize;
        let bottom = (a.1.max(b.1) + reach + 0.5) as usize;
        // Long diagonal strokes of the charts visit only a narrow band
        // around their intersection with this scan line.
        let narrow = dy.abs() > 5. && dx.abs() > 5.;
        let slope = if narrow { dx / dy } else { 0. };
        let half = reach * (1. + slope.abs());
        for y in top..bottom.min(self.h) {
            let py = y as f32 + 0.5 - a.1;
            let (left, right) = if narrow {
                let center = a.0 + py * slope + 0.5;
                (
                    left.max((center - half) as usize),
                    right.min((center + half) as usize),
                )
            } else {
                (left, right)
            };
            if left >= right {
                continue;
            }
            let offset = y * self.w;
            for (i, dst) in self.pixels[offset + left..offset + right]
                .iter_mut()
                .enumerate()
            {
                let px = (i + left) as f32 + 0.5 - a.0;
                let t = ((px * dx + py * dy) * inv).clamp(0., 1.);
                let (u, v) = (px - t * dx, py - t * dy);
                let d2 = u * u + v * v;
                if d2 < reach * reach {
                    let coverage = (reach - d2.sqrt()).min(1.);
                    *dst = (*dst).max((coverage * 255. + 0.5) as u32);
                }
            }
        }
    }

    fn curve(&mut self, a: Point, b: Point, c: Point, d: Point, live: bool) {
        // A straight or tiny arc needs very few chords. Bound the second
        // derivative in device pixels so that large curves stay smooth.
        let bend = |a: Point, b: Point, c: Point| {
            let dx = a.0 - 2. * b.0 + c.0;
            let dy = a.1 - 2. * b.1 + c.1;
            // Euclidean curvature keeps the number of segments stable as
            // motifs turn. Live arcs stay within 0.2 px of their chords.
            if live {
                3.8 * (dx * dx + dy * dy).sqrt()
            } else {
                6. * (dx.abs() + dy.abs())
            }
        };
        let steps = (bend(a, b, c).max(bend(b, c, d)).sqrt() as usize + 1).min(48);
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

    // Sample a circular stroke directly during playback. Its small details
    // (eyes, bubbles, pins) otherwise need four separate curves each.
    fn ring(&mut self, x: f32, y: f32, r: f32) {
        let reach = self.radius + 0.5;
        let outer = r + reach;
        let inner2 = (r - reach).max(0.).powi(2);
        for j in (y - outer + 0.5) as usize..((y + outer + 0.5) as usize).min(self.h) {
            let dy = j as f32 + 0.5 - y;
            let half = (outer * outer - dy * dy).max(0.).sqrt();
            for i in (x - half + 0.5) as usize..((x + half + 0.5) as usize).min(self.w) {
                let dx = i as f32 + 0.5 - x;
                let d2 = dx * dx + dy * dy;
                if d2 >= inner2 {
                    let coverage = (reach - (d2.sqrt() - r).abs()).min(1.);
                    let dst = &mut self.pixels[j * self.w + i];
                    *dst = (*dst).max((coverage * 255. + 0.5) as u32);
                }
            }
        }
    }

    fn draw(&mut self, path: &[Stroke], x: f32, y: f32, scale: f32, pose: &Pose, live: bool) {
        let (s, c) = pose.angle.to_radians().sin_cos();
        let point = |u: i8, v: i8| {
            let (u, v) = (u as f32 * scale * pose.stretch, v as f32 * scale.abs());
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
                    self.curve(at, point(i, j), point(k, l), to, live);
                    at = to;
                }
                O(u, v, r) => {
                    let (x, y) = point(u, v);
                    let r = r as f32 * scale.abs();
                    if live {
                        self.ring(x, y, r);
                        continue;
                    }
                    let k = r * 0.552285;
                    self.curve(
                        (x - r, y),
                        (x - r, y - k),
                        (x - k, y - r),
                        (x, y - r),
                        false,
                    );
                    self.curve(
                        (x, y - r),
                        (x + k, y - r),
                        (x + r, y - k),
                        (x + r, y),
                        false,
                    );
                    self.curve(
                        (x + r, y),
                        (x + r, y + k),
                        (x + k, y + r),
                        (x, y + r),
                        false,
                    );
                    self.curve(
                        (x, y + r),
                        (x - k, y + r),
                        (x - r, y + k),
                        (x - r, y),
                        false,
                    );
                }
            }
        }
    }
}

pub(super) fn pattern(
    pixels: &mut [u32],
    w: usize,
    h: usize,
    kind: u8,
    gain: f32,
    sample: bool,
    time: f32,
) {
    let scale = if sample {
        (h as f32 / 156.).max(w as f32 / WIDTH)
    } else {
        (w as f32 / WIDTH).max(h as f32 / HEIGHT)
    };
    let radius = if sample {
        (0.8 * scale).max(0.52)
    } else {
        0.69 * scale
    };
    let mut mask = Mask {
        pixels,
        w,
        h,
        radius,
    };
    mask.render(kind, gain, sample, time, scale, (0., 0.));
}

impl Mask<'_> {
    fn render(&mut self, kind: u8, gain: f32, sample: bool, time: f32, scale: f32, origin: Point) {
        let (w, h) = (self.w, self.h);
        let art = match kind {
            10 => atlas::ART,
            15 => meadow::ART,
            _ => art::ART,
        };
        let intensity = gain * if sample { 1.65 } else { 1. };
        let base = match kind {
            10 => tint(WALL, 0x101923, gain),
            15 => tint(super::PAPER, 0xf6f0e5, gain),
            _ => WALL,
        };
        self.pixels.fill(0);
        for &motif in art {
            let (path, _, _, percent, _) = motif;
            let pose = pose(kind, motif, time);
            let size = scale * percent as f32 / 100.;
            let pad = 49. * size.abs() + 2.;
            for row in -1..=1 {
                let cy = (pose.y + row as f32 * HEIGHT) * scale - origin.1;
                if cy < -pad || cy > h as f32 + pad {
                    continue;
                }
                for col in -1..=1 {
                    let offset = col as f32 + (row & 1) as f32 * 0.5;
                    let cx = (pose.x + offset * WIDTH) * scale - origin.0;
                    if cx >= -pad && cx <= w as f32 + pad {
                        self.draw(path, cx, cy, size, &pose, time > 0.);
                    }
                }
            }
        }
        // Both phases close at the tile boundaries, including the half-width
        // shift on the next row. Shade only the covered pixels, not the graphite.
        let flow = (time
            * match kind {
                10 => 0.62,
                15 => 0.29,
                _ => 0.39,
            })
        .rem_euclid(TAU);
        let drift = (time * 0.32).rem_euclid(TAU);
        // Interpolate a single turn of the moving colour wave. Cost stays
        // bounded by 512 sine evaluations instead of one per covered pixel.
        // Keep the original static sample arithmetic when playback is stopped.
        const TURN: usize = 512;
        let mut wave = [0f32; TURN + 1];
        if time > 0. {
            for (i, p) in wave.iter_mut().enumerate() {
                *p = 0.5 + 0.5 * (TAU * (i as f32 / TURN as f32 - 0.17) - flow).sin();
            }
        }
        let step = TURN as f32 / (WIDTH * scale);
        for (y, line) in self.pixels.chunks_exact_mut(w).enumerate() {
            let v = (origin.1 + y as f32 + 0.5) / (HEIGHT * scale);
            let tide = 0.5 + 0.5 * (TAU * (v + 0.21) + drift).sin();
            let shift = (origin.0 + 0.5) * step + (TURN / 2) as f32 * v;
            for (x, ink) in line.iter_mut().enumerate() {
                if *ink == 0 {
                    *ink = base;
                    continue;
                }
                let phase = if time > 0. {
                    let z = shift + x as f32 * step;
                    let i = z as usize;
                    let n = i % TURN;
                    wave[n] + (wave[n + 1] - wave[n]) * (z - i as f32)
                } else {
                    let u = (origin.0 + x as f32 + 0.5) / (WIDTH * scale);
                    0.5 + 0.5 * (TAU * (u + v * 0.5 - 0.17)).sin()
                };
                let a = *ink as f32 * (intensity / 255.);
                if kind == 10 || kind == 15 {
                    let pigment = if kind == 10 {
                        mix(mix(0x398689, 0x9a7951, phase), 0x52769a, tide * 0.68)
                    } else {
                        mix(mix(0x5c8876, 0xbd745b, phase), 0x87708b, tide * 0.47)
                    };
                    *ink = mix(base, pigment, a * if kind == 10 { 0.42 } else { 0.35 });
                    continue;
                }
                let gain = |n: f32| (n * a + 0.5) as u32;
                let red = gain(7. + 27. * phase + 4. * tide);
                let green = gain(28. - 14. * phase + 5. * tide);
                let blue = gain(41. - 15. * tide + 60. * phase * (1. - phase) + 6. * phase);
                *ink = WALL + (red << 16) + (green << 8) + blue;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_returns_to_its_original_soft_coloured_contours_at_time_zero() {
        let (w, h) = size(96);
        let mut a = vec![0; (w * h) as usize];
        let mut b = vec![u32::MAX; a.len()];
        assert!(crate::wall::animated(crate::wall::DEPTH));
        for (dst, time) in [(&mut a, 0.), (&mut b, 123.5)] {
            crate::wall::render(dst, w as usize, h as usize, time, crate::wall::DEPTH);
        }
        assert!(a != b);
        crate::wall::render(&mut b, w as usize, h as usize, 0., crate::wall::DEPTH);
        assert!(a == b);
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

    #[test]
    fn animated_repeats_match_unclipped_art_across_both_seams() {
        // Compare a strip rasterised in one view with the application's two
        // adjacent copies of the reference tile, including the row offset.
        for (dpi, time) in [(96, 2.84), (120, 5.63)] {
            let (w, h) = size(dpi);
            let (w, h) = (w as usize, h as usize);
            let scale = w as f32 / WIDTH;
            let mut tile = vec![0; w * h];
            for id in [3, 10, 15] {
                pattern(&mut tile, w, h, id, 1., false, time);
                for (x, y, sw, sh) in [(w - 6, 0, 12, h), (0, h - 6, w, 12)] {
                    let mut strip = vec![0; sw * sh];
                    Mask {
                        pixels: &mut strip,
                        w: sw,
                        h: sh,
                        radius: 0.69 * scale,
                    }
                    .render(id, 1., false, time, scale, (x as f32, y as f32));
                    for (i, p) in strip.into_iter().enumerate() {
                        let yy = y + i / sw;
                        let xx = x + i % sw + (yy / h % 2) * (w / 2);
                        let expected = tile[(yy % h) * w + xx % w];
                        // Translation before rasterisation may change a
                        // fractional edge by one RGB quantisation step.
                        for k in [0u32, 8, 16] {
                            assert!(
                                ((expected >> k) & 255).abs_diff((p >> k) & 255) <= 2,
                                "pattern {id}, {dpi} dpi, ({xx}, {yy}), {p:x} vs {expected:x}"
                            );
                        }
                    }
                }
            }
        }
    }
}
