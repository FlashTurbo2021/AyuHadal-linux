//! Five independently animated scenes. Motion uses elapsed seconds and fixed
//! seeds so pausing, resuming and rendering a still never mutate scene state.
use super::canvas::{mix, Pt, Scene, Seed};
use std::f32::consts::{PI, TAU};

pub(super) fn draw(c: &mut Scene<'_>, kind: u8, t: f32, sky: &mut Sky) {
    match kind {
        4 => aurora(c, t, sky),
        5 => orbits(c, t),
        6 => rain(c, t),
        7 => shoal(c, t),
        8 => petals(c, t),
        _ => unreachable!(),
    }
}

const GROUP: usize = 32;
#[derive(Default)]
struct Rays {
    edge: [f32; GROUP],
    upper: [f32; GROUP],
    lower: [f32; GROUP],
    strength: [f32; GROUP],
    pigment: [u32; GROUP],
}

impl Rays {
    #[inline]
    fn shade(&self, row: &mut [u32], y: f32) {
        assert!(row.len() <= GROUP);
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            // SSE2 is a baseline feature of x86-64. All loads and stores
            // cover four elements of a complete chunk, even on odd widths.
            for (k, pixels) in row.chunks_exact_mut(4).enumerate() {
                let i = k * 4;
                unsafe {
                    let dy = _mm_sub_ps(_mm_set1_ps(y), _mm_loadu_ps(self.edge.as_ptr().add(i)));
                    let up = _mm_mul_ps(dy, _mm_loadu_ps(self.upper.as_ptr().add(i)));
                    let down = _mm_mul_ps(dy, _mm_loadu_ps(self.lower.as_ptr().add(i)));
                    let v = _mm_min_ps(
                        _mm_add_ps(_mm_set1_ps(1.), up),
                        _mm_sub_ps(_mm_set1_ps(1.), down),
                    );
                    let w = _mm_max_ps(v, _mm_setzero_ps());
                    let peak = _mm_loadu_ps(self.strength.as_ptr().add(i));
                    let gain = _mm_mul_ps(_mm_mul_ps(peak, w), w);
                    let t = _mm_cvttps_epi32(_mm_add_ps(
                        _mm_mul_ps(gain, _mm_set1_ps(256.)),
                        _mm_set1_ps(0.5),
                    ));
                    let weight = _mm_or_si128(t, _mm_slli_epi32::<16>(t));
                    let src = _mm_loadu_si128(pixels.as_ptr().cast());
                    let ink = _mm_loadu_si128(self.pigment.as_ptr().add(i).cast());
                    // Same 8.8 interpolation and rounding as canvas::mix.
                    let blend = |a, b| {
                        let delta = _mm_mullo_epi16(_mm_sub_epi16(b, a), weight);
                        let sum = _mm_add_epi16(_mm_slli_epi16::<8>(a), delta);
                        _mm_add_epi16(sum, _mm_set1_epi16(128))
                    };
                    let mask = _mm_set1_epi16(255);
                    let rb = blend(_mm_and_si128(src, mask), _mm_and_si128(ink, mask));
                    let g = blend(_mm_srli_epi16::<8>(src), _mm_srli_epi16::<8>(ink));
                    let result = _mm_or_si128(_mm_srli_epi16::<8>(rb), _mm_andnot_si128(mask, g));
                    _mm_storeu_si128(pixels.as_mut_ptr().cast(), result);
                }
            }
        }
        let start = if cfg!(target_arch = "x86_64") {
            row.len() / 4 * 4
        } else {
            0
        };
        if start < row.len() {
            self.shade_scalar(row, start, y);
        }
    }

    fn shade_scalar(&self, row: &mut [u32], start: usize, y: f32) {
        for (i, p) in row.iter_mut().enumerate().skip(start) {
            let dy = y - self.edge[i];
            let weight = if dy > 0. {
                1. - dy * self.lower[i]
            } else {
                1. + dy * self.upper[i]
            };
            if weight > 0. {
                *p = mix(*p, self.pigment[i], self.strength[i] * weight * weight);
            }
        }
    }
}

#[test]
fn native_light_rays_match_scalar_at_all_chunk_boundaries() {
    let mut rays = Rays::default();
    let mut rng = Seed(71281);
    for i in 0..GROUP {
        rays.edge[i] = rng.unit() * 250.;
        rays.upper[i] = 1. / (1. + rng.unit() * 152.);
        rays.lower[i] = rays.upper[i] * 4.;
        rays.strength[i] = rng.unit();
        rays.pigment[i] = (rng.unit() * 16777216.) as u32;
    }
    for count in 1..=GROUP {
        for j in 0..300 {
            let y = j as f32 + 0.5;
            let mut row: [u32; GROUP] = std::array::from_fn(|_| (rng.unit() * 16777216.) as u32);
            let mut reference = row;
            rays.shade_scalar(&mut reference[..count], 0, y);
            rays.shade(&mut row[..count], y);
            assert_eq!(row, reference, "row {j}, width {count}");
        }
    }
}

#[derive(Default)]
struct Curtain {
    rays: [Rays; 2],
    begin: [usize; 2],
    end: [usize; 2],
}

/// One small vector of column parameters for all strips of a large scene.
/// A direct render needs only a single stack-allocated group.
#[derive(Default)]
pub(super) struct Sky(Vec<Curtain>);

impl Sky {
    pub fn reset(&mut self, width: usize, kind: u8) {
        if kind == 4 {
            self.0.resize_with(width.div_ceil(GROUP), Default::default)
        } else {
            self.0 = Vec::new();
        }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<Curtain>()
    }
}

fn aurora(c: &mut Scene<'_>, t: f32, sky: &mut Sky) {
    let (w, h) = (c.w, c.h);
    c.gradient(&[
        (0., 0x0c1020),
        (0.47, 0x151f38),
        (0.83, 0x17334a),
        (1., 0x101623),
    ]);
    c.stars(h * 0.78, 179, t * 0.63);
    // The light ribbons are drawn as vertical rays along a pair of rolling
    // profiles. Modulate each curtain only once per column, not per pixel.
    let colors = [0x625eab, 0x49a29a, 0x3768a7, 0x87639c].map(|p| c.ink(p));
    // Work on short runs of adjacent rays at a time. Walking a whole
    // 4K frame vertically for every ray repeatedly evicts the same lines.
    let mut local = Curtain::default();
    let prepare = c.top == 0 || sky.0.is_empty();
    for (group, start) in (0..c.width).step_by(GROUP).enumerate() {
        let count = (c.width - start).min(GROUP);
        let Curtain { rays, begin, end } = sky.0.get_mut(group).unwrap_or(&mut local);
        if prepare {
            *begin = [c.height; 2];
            *end = [0; 2];
            for x in start..start + count {
                let u = (x as f32 + 0.5) / w;
                let bend = (6.2 * u - 0.22 * t).sin();
                let fold = (13. * u + 0.41 * t + bend * 1.6).sin();
                let flicker = 0.8
                    + 0.13 * (114. * u + 3. * fold - t * 0.49).sin()
                    + 0.07 * (173. * u - bend * 4. + t * 0.67).sin();
                for i in 0..2 {
                    let (y, span, pigment, peak) = if i == 0 {
                        (
                            0.28 + 0.32 * u + 0.068 * bend + 0.018 * fold,
                            0.28 + 0.063 * fold,
                            mix(colors[0], colors[3], 0.5 + 0.5 * bend),
                            0.31,
                        )
                    } else {
                        (
                            0.65 - 0.33 * u + 0.093 * bend + 0.034 * fold,
                            0.33 - 0.074 * bend,
                            mix(
                                colors[1],
                                colors[2],
                                0.44 + 0.43 * (5. * u + t * 0.19).cos(),
                            ),
                            0.58,
                        )
                    };
                    let edge = y * h;
                    let length = span * h;
                    let fade = (length * 0.15).max(1.);
                    let upper = 1. / length.max(1.);
                    let lower = 1. / fade;
                    let strength = flicker * peak;
                    let k = x - start;
                    rays[i].edge[k] = edge;
                    rays[i].upper[k] = upper;
                    rays[i].lower[k] = lower;
                    rays[i].strength[k] = strength;
                    rays[i].pigment[k] = pigment;
                    begin[i] = begin[i].min((edge - length) as usize);
                    end[i] = end[i].max((edge + fade).ceil() as usize);
                }
            }
        }
        for i in 0..2 {
            for j in begin[i].max(c.top)..end[i].min(c.bottom) {
                let offset = (j - c.top) * c.width + start;
                let row = &mut c.pixels[offset..offset + count];
                rays[i].shade(row, j as f32 + 0.5);
            }
        }
    }
    for (i, color) in [0x172b3e, 0x112131, 0x0a1422].into_iter().enumerate() {
        let n = i as f32;
        let level = 0.75 + 0.082 * n;
        if c.bottom as f32 <= h * (level - 0.15) {
            continue;
        }
        c.ridge(h * (level + 0.155), c.ink(color), |u| {
            h * (level + 0.067 * (u * 5.8 + n * 1.9).sin()
                - 0.063 * (u * 12.7 + n * 1.4).sin().abs()
                + 0.014 * (u * 39.4 + n * 0.8).cos()
                + 0.005 * (u * 124.6 + n * 2.7).sin())
        });
    }
}

#[derive(Clone, Copy)]
struct Orbit {
    x: f32,
    y: f32,
    rx: f32,
    ry: f32,
    angle: f32,
}

impl Orbit {
    fn at(self, phase: f32) -> Pt {
        let (s, c) = self.angle.sin_cos();
        let (v, u) = phase.sin_cos();
        (
            self.x + u * self.rx * c - v * self.ry * s,
            self.y + u * self.rx * s + v * self.ry * c,
        )
    }
    // At large sizes separately blended line segments leave seams. Intersect
    // the rotated ellipse with each scanline, then evaluate the implicit
    // curve and its screen-space gradient only near the two stroke edges.
    fn ellipse(self, c: &mut Scene<'_>, start: f32, end: f32, width: f32, color: u32, alpha: f32) {
        let (sn, cs) = self.angle.sin_cos();
        let (a, b) = (self.rx * self.rx, self.ry * self.ry);
        let ymax = (a * sn * sn + b * cs * cs).sqrt();
        let center = (a - b) * sn * cs / (ymax * ymax);
        let extent = self.rx * self.ry / ymax;
        let reach = 0.5 * width.max(1.) + 0.5;
        let padding = reach / self.rx.min(self.ry);
        let (lo, hi) = (1. - padding, 1. + padding);
        let opacity = alpha * width.min(1.);
        let top = ((self.y - ymax * hi) as usize).max(c.top);
        let bottom = ((self.y + ymax * hi).ceil() as usize).min(c.bottom);
        for j in top..bottom {
            let y = j as f32 + 0.5 - self.y;
            let mid = self.x + y * center;
            let k = (y / ymax).powi(2);
            let outside = extent * (hi * hi - k).max(0.).sqrt();
            let inside = extent * (lo * lo - k).max(0.).sqrt();
            for (l, r) in [(mid - outside, mid - inside), (mid + inside, mid + outside)] {
                for i in (l + 0.5) as usize..((r + 0.5) as usize).min(c.width) {
                    let x = i as f32 + 0.5 - self.x;
                    let v = y * cs - x * sn;
                    if (start == PI && v >= 0.) || (end == PI && v < 0.) {
                        continue;
                    }
                    let u = x * cs + y * sn;
                    let du = u / a;
                    let dv = v / b;
                    let norm = (u * du + v * dv).sqrt();
                    let distance = (norm - 1.).abs() * norm / (du * du + dv * dv).sqrt().max(1e-8);
                    let coverage = (reach - distance).clamp(0., 1.);
                    let p = &mut c.pixels[(j - c.top) * c.width + i];
                    *p = mix(*p, color, coverage * opacity);
                }
            }
        }
    }

    fn stroke(self, c: &mut Scene<'_>, start: f32, end: f32, width: f32, color: u32, alpha: f32) {
        if self.rx >= 140. && self.ry > width {
            self.ellipse(c, start, end, width, color, alpha);
            return;
        }
        let steps = ((self.rx.max(self.ry) * 1.3).sqrt() * (end - start))
            .ceil()
            .max(8.) as usize;
        if width > 1.2 && self.rx < 150. {
            let mut ring = [(0., 0.); 130];
            let steps = steps.clamp(24, 64);
            let half = width * 0.5;
            let outer = Orbit {
                rx: self.rx + half,
                ry: self.ry + half,
                ..self
            };
            let inner = Orbit {
                rx: self.rx - half,
                ry: self.ry - half,
                ..self
            };
            for i in 0..=steps {
                let a = start + (end - start) * (i as f32 / steps as f32);
                ring[i] = outer.at(a);
                ring[2 * steps + 1 - i] = inner.at(a);
            }
            c.shape(&ring[..2 * steps + 2], color, alpha);
            return;
        }
        let mut p = self.at(start);
        for i in 1..=steps {
            let q = self.at(start + (end - start) * (i as f32 / steps as f32));
            c.line(p, q, width, color, alpha);
            p = q;
        }
    }
}

fn planet(c: &mut Scene<'_>, x: f32, y: f32, r: f32, light: u32, shade: u32) {
    let (light, shade) = (c.ink(light), c.ink(shade));
    c.glow(x, y, r * 1.82, r * 1.82, light, 0.24);
    let rim = (r * 0.043).max(0.7);
    for j in ((y - r - 0.5) as usize).max(c.top)..((y + r + 0.5).ceil() as usize).min(c.bottom) {
        let dy = j as f32 + 0.5 - y;
        let v = dy / r;
        let dx = (1. - v * v).max(0.).sqrt() * r;
        let bands = 0.041 * (v * 17.).sin() + 0.015 * (v * 51.).sin();
        let pigment = mix(shade, light, 0.44 - v * 0.22 + bands);
        let night = mix(shade, pigment, 0.10);
        let edge = dx * (0.54 + v * 0.33);
        let outer = ((r + 0.5).powi(2) - dy * dy).max(0.).sqrt();
        // Blend the terminator and thin atmosphere before clipping to the
        // limb. The two edges meet smoothly at both poles at any scale.
        for i in (x - outer) as usize..((x + outer).ceil() as usize).min(c.width) {
            let u = i as f32 + 0.5 - x;
            let depth = r - (u * u + dy * dy).sqrt();
            let mut color = night;
            if u > edge - 0.5 {
                let sun = 0.56 + 0.44 * ((u - edge) / (r * 0.12)).clamp(0., 1.);
                color = mix(night, pigment, (u - edge + 0.5).min(1.) * sun);
                let glint = (rim + 0.5 - depth).clamp(0., 1.) * (u / (r * 0.5)).clamp(0., 1.);
                color = mix(color, light, glint * 0.64);
            }
            let p = &mut c.pixels[(j - c.top) * c.width + i];
            *p = mix(*p, color, depth + 0.5);
        }
    }
}

fn orbits(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    c.gradient(&[(0., 0x100f21), (0.54, 0x1e1a34), (1., 0x111424)]);
    c.glow(
        w * 0.24,
        h * 0.63,
        272. * s,
        242. * s,
        c.ink(0x51336e),
        0.38,
    );
    c.stars(h, 232, t * 0.77);
    let (x, y) = (w * 0.30, h * 0.62);
    for (i, (r, phase)) in [(166., 0.4), (236., 3.7), (320., -1.6), (413., 0.6)]
        .into_iter()
        .enumerate()
    {
        let n = i as f32;
        let orbit = Orbit {
            x,
            y,
            rx: r * s,
            ry: r * s * (0.39 + n * 0.045),
            angle: -0.39 + n * 0.037,
        };
        let color = c.ink([0xc593aa, 0x908fc5, 0x829fde, 0x898ad6][i]);
        orbit.stroke(c, 0., TAU, (s * 0.92).max(0.65), color, 0.28);
        let (mx, my) = orbit.at(phase + t * (0.142 - n * 0.026));
        let mr = (5. + (n * 8.4).sin().abs() * 6.) * s;
        c.glow(mx, my, mr * 3., mr * 3., color, 0.27);
        c.disc(mx, my, mr, color, 0.86);
        c.disc(
            mx - mr * 0.24,
            my + mr * 0.17,
            mr * 0.80,
            c.ink(0x332844),
            0.84,
        );
        let (px, py) = orbit.at(phase + 2.55 + t * (0.142 - n * 0.026));
        c.glow(px, py, 4. * s, 4. * s, color, 0.92);
    }
    planet(c, x, y, 56. * s, 0xc68a98, 0x20182f);
    let (x, y) = (w * 0.78, h * 0.245);
    let ring = Orbit {
        x,
        y,
        rx: 75. * s,
        ry: 14. * s,
        angle: -0.48,
    };
    let color = c.ink(0x9d9ede);
    ring.stroke(c, PI, TAU, 3.8 * s, color, 0.43);
    planet(c, x, y, 38. * s, 0x859cd4, 0x1c2041);
    ring.stroke(c, 0., PI, 3.8 * s, color, 0.60);
    Orbit {
        rx: 82. * s,
        ry: 17. * s,
        ..ring
    }
    .stroke(c, 0., PI, s, color, 0.56);
}

fn rain(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    c.gradient(&[
        (0., 0x0e1422),
        (0.54, 0x263552),
        (0.77, 0x503847),
        (0.8, 0x142235),
        (1., 0x0c1421),
    ]);
    let harbor = h * 0.78;
    c.glow(
        w * 0.64,
        h * 0.69,
        240. * s,
        150. * s,
        c.ink(0x9a7774),
        0.38,
    );
    let mut city = Seed(58108);
    for level in 0..3 {
        let mut x = -6. * s;
        let color = c.ink([0x263044, 0x1b2539, 0x111a2a][level]);
        let light = c.ink([0x92b0d7, 0xb69983, 0x8cacc2][level]);
        while x < w {
            let bw = (14. + city.unit() * 28. + level as f32 * 6.) * s;
            let bh = (26. + city.unit() * (94. - level as f32 * 21.)) * s;
            let y = harbor - bh;
            c.rect(x, y, bw, bh, color, 1.);
            if city.unit() > 0.39 {
                c.rect(x + bw * 0.26, y - s * 6., bw * 0.55, s * 7., color, 1.);
                c.line(
                    (x + bw * 0.4, y - s * 6.),
                    (x + bw * 0.4, y - s * 18.),
                    s,
                    color,
                    1.,
                );
            }
            if level > 0 {
                for j in 0..((bh / s - 9.) / 9.) as usize {
                    for i in 0..((bw / s - 6.) / 7.) as usize {
                        if city.unit() < 0.32 {
                            c.rect(
                                x + (4. + i as f32 * 7.) * s,
                                y + (6. + j as f32 * 9.) * s,
                                2.8 * s,
                                3.8 * s,
                                light,
                                0.18 + 0.41 * city.unit(),
                            );
                        }
                    }
                }
            }
            x += bw + s * (city.unit() * 6. - 2.);
        }
    }
    for (u, pigment) in [
        (0.19, 0xe29d73),
        (0.39, 0x999bdd),
        (0.71, 0xe5a369),
        (0.86, 0x7bb5c7),
    ] {
        let x = w * u;
        let color = c.ink(pigment);
        c.glow(x, harbor - 9. * s, 20. * s, 17. * s, color, 0.18);
        c.glow(x, harbor - 9. * s, 4. * s, 4. * s, color, 0.86);
        for i in 0..23 {
            let k = city.unit();
            let y = harbor + k * (h - harbor);
            let shift = (2. * k + t * 0.81 + i as f32).sin();
            let center = x + s * ((city.unit() - 0.5) * 35. * k + 4. * shift);
            let dx = (2. + city.unit() * 13.) * s;
            c.rect(
                center - dx,
                y,
                2. * dx,
                1.3 * s,
                color,
                (0.28 + 0.12 * shift) * (1. - k),
            );
        }
    }
    let drop = c.ink(0x8aa9d0);
    for _ in 0..136 {
        let k = city.unit();
        let len = (9. + k * 21.) * s;
        let speed = (48. + 87. * k) * s;
        let y = (city.unit() * (h + len * 2.) + t * speed).rem_euclid(h + len * 2.) - len;
        let x = (city.unit() * (w + len) - t * speed * 0.19).rem_euclid(w + len) - len * 0.45;
        c.line(
            (x + len * 0.19, y - len),
            (x, y),
            ((0.56 + 0.49 * k) * s).max(0.64),
            drop,
            0.11 + 0.24 * k,
        );
        c.glow(x, y, 1.1 * s, 1.45 * s, drop, k * 0.3);
    }
    for _ in 0..16 {
        let x = city.unit() * w;
        let y = harbor + (h - harbor) * city.unit();
        let age = (city.unit() + t * (0.32 + 0.18 * city.unit())).fract();
        let r = (2. + 21. * age) * s;
        Orbit {
            x,
            y,
            rx: r,
            ry: r * 0.24,
            angle: 0.,
        }
        .stroke(c, 0., TAU, s, drop, (age * PI).sin() * 0.22);
    }
}

fn shoal(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    c.gradient(&[
        (0., 0x1b5058),
        (0.31, 0x113843),
        (0.67, 0x0b2433),
        (1., 0x0b1528),
    ]);
    let beam = c.ink(0x58abac);
    // Narrow, tapering shafts. Only visit the part of each row under a ray.
    for (n, start) in [0.06, 0.18, 0.23, 0.46, 0.7, 0.77, 0.92, 1.11]
        .into_iter()
        .enumerate()
    {
        let phase = n as f32 * 2.9;
        let radius = w * (0.041 + 0.022 * phase.sin());
        let origin = w * (start + 0.023 * (t * 0.19 + phase).sin());
        let slope = -0.46 + 0.04 * (phase + t * 0.24).sin();
        let power = 0.12 + 0.071 * (phase + 0.23 * t).sin();
        for j in c.top..((h * 0.8) as usize).min(c.bottom) {
            let f = j as f32 / h;
            let cx = origin + j as f32 * slope;
            let r = radius * (1. + f * 1.6);
            let a = power * (1. - f * 1.25);
            let start = (cx - r) as usize;
            let end = ((cx + r) as usize).min(c.width);
            if end <= start {
                continue;
            }
            let offset = (j - c.top) * c.width;
            let inv = 1. / r;
            let mut u = (start as f32 - cx) * inv;
            for px in &mut c.pixels[offset + start..offset + end] {
                *px = mix(*px, beam, (1. - u * u) * a);
                u += inv;
            }
        }
    }
    let mut rng = Seed(33230);
    let deep = c.ink(0x091929);
    for _ in 0..24 {
        let x = rng.unit() * w;
        let size = (36. + rng.unit() * 112.) * s;
        let phase = 7. * rng.unit();
        let stem =
            |v: f32| x + v * s * (11. * (t * 0.41 + 4. * v + phase).sin() + 16. * phase.cos());
        let mut shape = [(0., 0.); 14];
        for i in 0..7 {
            let v = i as f32 / 6.;
            let r = s * (2. + 6. * (v * PI).sin()) * (1. - v.powi(5));
            let (cx, y) = (stem(v), h - size * v);
            shape[i] = (cx - r, y);
            shape[13 - i] = (cx + r, y);
        }
        c.shape(&shape, deep, 0.7);
    }
    // A reduced shoal keeps the silhouettes legible on a gallery card.
    // Preserve each fish's aspect ratio, stroke weight and turning radius.
    let columns = (w / 38.).round().clamp(3., 9.) as usize;
    let fish = s.max(0.31);
    for i in 0..columns * 3 {
        let a = rng.unit();
        let phase = rng.unit() * TAU;
        let lane = (i % 3) as f32;
        let speed = (9. + 4. * lane) * fish;
        let u = (i / 3) as f32 + lane * 0.43 + rng.unit() * 0.32;
        let x = (u / columns as f32 * (w + 130. * fish) + speed * t).rem_euclid(w + 130. * fish)
            - 65. * fish;
        let y = h
            * (0.30 + 0.135 * lane + 0.06 * rng.unit() + 0.115 * (x / w * 5. + t * 0.12).sin())
            + 6. * s * (phase + t * 0.8).sin();
        let size = fish * (9. + 20. * a);
        let ink = if i % 7 == 0 { c.ink(0x5ca7a0) } else { deep };
        let opacity = if i % 7 == 0 { 0.39 } else { 0.47 + 0.43 * a };
        let tilt = 0.19 * (x / w * 5. + t * 0.12).cos() + 0.05 * (phase + t * 0.9).cos();
        let point = |u: f32, v: f32| (x + u * size, y + (v + u * tilt) * size);
        let tail = 0.10 * (phase + t * 2.35).sin();
        let shape = [
            point(1., 0.),
            point(0.75, -0.18),
            point(0.38, -0.27),
            point(0.08, -0.27),
            point(-0.2, -0.37),
            point(-0.11, -0.22),
            point(-0.69, -0.04),
            point(-1.09, -0.33 + tail),
            point(-1., tail),
            point(-1.09, 0.31 + tail),
            point(-0.69, 0.04),
            point(-0.11, 0.2),
            point(0.29, 0.25),
            point(0.7, 0.18),
        ];
        c.shape(&shape, ink, opacity);
        let (ex, ey) = point(0.64, -0.05);
        c.glow(ex, ey, 1.25 * fish, 1.25 * fish, beam, 0.52);
    }
    for _ in 0..columns * 4 {
        let k = rng.unit();
        let radius = (1. + k * k * 4.) * s;
        let x = rng.unit() * w + (t * 0.6 + rng.unit() * 12.).sin() * s * 7.;
        let y = (rng.unit() * h - t * (6. + k * 11.) * s).rem_euclid(h + 2. * radius) - radius;
        Orbit {
            x,
            y,
            rx: radius,
            ry: radius,
            angle: 0.,
        }
        .stroke(c, 0., TAU, s * 0.85, beam, 0.32);
        c.glow(
            x + radius * 0.34,
            y - radius * 0.55,
            1.5 * s,
            1.4 * s,
            beam,
            0.42,
        );
    }
}

fn branch(c: &mut Scene<'_>, rng: &mut Seed, start: Pt, angle: f32, len: f32, depth: u8) {
    let (sin, cos) = angle.sin_cos();
    let end = (start.0 + cos * len, start.1 + sin * len);
    let bark = c.ink(0x211727);
    let width = (0.8 + depth as f32 * depth as f32 * 0.36) * c.s;
    // Both banks of a tapered, bowed branch share the same centreline.
    let bend = len * (0.018 + 0.057 * (angle * 4.3 + depth as f32 * 2.7).sin());
    let mut bough = [(0., 0.); 10];
    for i in 0..5 {
        let t = i as f32 / 4.;
        let bow = 4. * bend * t * (1. - t);
        let half = width * (0.62 - 0.24 * t);
        let point = |v: f32| {
            (
                start.0 + cos * len * t - sin * v,
                start.1 + sin * len * t + cos * v,
            )
        };
        bough[i] = point(bow + half);
        bough[9 - i] = point(bow - half);
    }
    c.shape(&bough, bark, 1.);
    c.disc(end.0, end.1, width * 0.38, bark, 1.);
    if depth > 0 {
        let spread = 0.39 + 0.35 * rng.unit();
        let turn = 0.36 * (rng.unit() - 0.5);
        branch(c, rng, end, angle - spread + turn, len * 0.73, depth - 1);
        branch(c, rng, end, angle + spread + turn, len * 0.68, depth - 1);
    } else {
        for i in 0..3 {
            let r = c.s * (1.9 + rng.unit() * 2.);
            let offset = len * 0.38 * i as f32;
            let x = end.0 + (rng.unit() - 0.5) * c.s * 19. - cos * offset;
            let y = end.1 + (rng.unit() - 0.5) * c.s * 17. - sin * offset;
            let color = c.ink([0x795061, 0x684053, 0xa76676][i]);
            for petal in 0..5 {
                let (s, co) = (petal as f32 * TAU / 5. + angle).sin_cos();
                c.disc(x + co * r, y + s * r, r * 0.83, color, 0.82);
            }
            c.disc(x, y, r * 0.38, c.ink(0xb38275), 0.93);
        }
    }
}

fn petals(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    c.gradient(&[
        (0., 0x261e37),
        (0.37, 0x4d2e47),
        (0.655, 0x845265),
        (0.66, 0x442f46),
        (1., 0x1b192d),
    ]);
    let sun = c.ink(0xce897a);
    let (x, y) = (0.71 * w, 0.47 * h);
    c.glow(x, y, s * 142., s * 133., sun, 0.32);
    c.disc(x, y, s * 42., sun, 0.87);
    let mut rng = Seed(0xefa19);
    for level in 0..3 {
        let n = level as f32;
        let color = c.ink([0x5a374d, 0x442b42, 0x2d2338][level]);
        if c.bottom as f32 <= h * (0.414 + 0.037 * n) {
            continue;
        }
        c.ridge(h * 0.662, color, |u| {
            h * (0.515
                + 0.037 * n
                + 0.072 * (4.8 * u + 4. + 0.7 * n).sin()
                + 0.022 * (15. * u + n).cos()
                + 0.006 * (53. * u + n).sin())
        });
    }
    for j in 0..92 {
        let v = rng.unit();
        let y = h * (0.669 + v * 0.321);
        let sway = (j as f32 * 12. + t * 0.53).sin();
        let cx = x + s * ((rng.unit() - 0.5) * (68. + v * 132.) + sway * 10.);
        let span = s * (3. + (1. + sway) * 8.);
        c.rect(
            cx - span,
            y,
            2. * span,
            s,
            sun,
            (1. - v) * (0.18 + 0.075 * sway),
        );
    }
    branch(c, &mut rng, (-8. * s, h * 0.26), -0.44, 93. * s, 5);
    branch(c, &mut rng, (w + 8. * s, h * 0.005), 2.52, 57. * s, 4);
    for i in 0..43 {
        let v = rng.unit();
        let phase = rng.unit() * TAU;
        let x = (w * rng.unit() + t * (4. + 12. * v) * s).rem_euclid(w + 64. * s) - 32. * s
            + (t * 0.57 + phase).sin() * s * 18.;
        let y = ((h + 24. * s) * rng.unit() + t * (6. + 10. * v) * s).rem_euclid(h + 24. * s)
            - 12. * s
            + (t * 0.77 + phase).cos() * s * 3.;
        let r = (2.1 + v * 4.4) * s;
        let (sin, cos) = (phase + 0.54 * t).sin_cos();
        let narrow = 0.24 + 0.31 * (0.7 * t + phase).sin().abs();
        let mut shape = [(0., 0.); 10];
        for (j, p) in shape.iter_mut().enumerate() {
            let (v, u) = (j as f32 * TAU / 10.).sin_cos();
            let v = v * narrow * (1. + 0.37 * u);
            *p = (x + (u * cos - v * sin) * r, y + (v * cos + u * sin) * r);
        }
        let color = c.ink([0xba7a85, 0xbd8e95, 0xb36a83][i % 3]);
        c.shape(&shape, color, 0.36 + v * 0.42);
    }
}
