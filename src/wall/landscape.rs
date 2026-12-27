//! Landscapes and abstract surfaces. All displacement terms vanish at t = 0.
use super::canvas::{mix, Pt, Scene, Seed};

pub(super) fn draw(c: &mut Scene<'_>, kind: u8, t: f32) {
    match kind {
        9 => contours(c, t),
        11 => forest(c, t),
        12 => glass(c, t),
        13 => lighthouse(c, t),
        14 => harbor(c, t),
        _ => unreachable!(),
    }
}

fn wave(t: f32, phase: f32) -> f32 {
    (phase + t).sin() - phase.sin()
}

fn contours(c: &mut Scene<'_>, time: f32) {
    // A continuous depth field. Its analytic slope keeps the fine isobaths
    // one pen-width wide on steep banks as well as over the continental shelf.
    let basins = [
        (0.13, 0.26, 13., 16., 21.),
        (0.35, 0.09, 32., 13., 11.),
        (0.78, 0.60, 16., 8., 19.),
        (0.90, 0.84, 36., 18., 13.),
        (0.46, 0.67, 14., 17., -17.),
        (0.68, 0.02, 25., 15., -14.),
        (0.07, 0.96, 42., 23., 14.),
    ];
    let [deep, shoal, fine, index] = [0x0b1626, 0x153539, 0x417887, 0x92815e].map(|p| c.ink(p));
    let scale = c.s.max(0.66);
    let water: [u32; 26] = std::array::from_fn(|i| mix(deep, shoal, i as f32 / 25.));
    let major = 0.5 + 0.76 * scale;
    let minor = 0.5 + 0.49 * scale;
    // Sample the continuous field at a fixed logical spacing. Pen edges
    // always use device coordinates irrespective of the sampling interval.
    let stride = (6. * c.s).min(8.).max(4. * c.s).round().clamp(1., 24.) as usize;
    let inv = 1. / stride as f32;
    let (w, h) = (c.w, c.h);
    let tide = 0.39 * (time * 0.49).sin();
    for (j, row) in c.pixels.chunks_exact_mut(c.width).enumerate() {
        let v = ((j + c.top) as f32 + 0.5) / h;
        let ((s1, c1), (s2, c2)) = (
            (9. * v + 0.29 * time).sin_cos(),
            (19. * v - 0.31 * time).sin_cos(),
        );
        let drift = s1 * 0.028 + c2 * 0.011;
        let drift_rate = c1 * 0.252 - s2 * 0.209;
        let relief = |i: usize| {
            let u = (i as f32 + 0.5) / w + drift;
            let mut z = 0.;
            let (mut dx, mut dy) = (0., 0.);
            for &(x, y, a, b, weight) in &basins {
                let (qx, qy) = (u - x, v - y);
                let inv = 1. / (1. + a * qx * qx + b * qy * qy);
                z += weight * inv;
                let k = 2. * weight * inv * inv;
                dx += k * a * qx;
                dy += k * b * qy;
            }
            let slope = ((dx / w).powi(2) + ((dy + dx * drift_rate) / h).powi(2))
                .sqrt()
                .max(0.001);
            (z * 0.67, slope * 0.67)
        };
        let mut start = relief(0);
        for (k, span) in row.chunks_mut(stride).enumerate() {
            let end = relief((k + 1) * stride);
            // Most intervals are entirely between two isobaths. Reuse a
            // single water colour unless a contour could touch this run.
            let level = start.0 + 100. + tide;
            let fill = level as i32;
            let padding = start.1.max(end.1) * major;
            let other = end.0 + 100. + tide;
            if level.min(other) > fill as f32 + padding
                && level.max(other) < (fill + 1) as f32 - padding
            {
                span.fill(water[(fill - 92).clamp(0, 25) as usize]);
                start = end;
                continue;
            }
            let (dz, ds) = ((end.0 - start.0) * inv, (end.1 - start.1) * inv);
            for (i, p) in span.iter_mut().enumerate() {
                let z = start.0 + dz * i as f32;
                let slope = start.1 + ds * i as f32;
                // Offset to positive values so integer truncation yields
                // floor without calling a floating-point library function.
                let level = z + 100. + tide;
                let nearest = (level + 0.5) as i32;
                let delta = (level - nearest as f32).abs();
                let fill = water[(level as i32 - 92).clamp(0, 25) as usize];
                *p = if delta >= major * slope {
                    fill
                } else if nearest % 5 == 0 {
                    mix(fill, index, (major - delta / slope).min(1.) * 0.57)
                } else {
                    mix(fill, fine, (minor - delta / slope).min(1.) * 0.58)
                };
            }
            start = end;
        }
    }
}

fn birds(c: &mut Scene<'_>, x: f32, y: f32, size: f32, color: u32, t: f32) {
    let wingspan = 58. * size;
    let travel = c.w + 2. * wingspan;
    let mut x = x + (t * 16. * size).rem_euclid(travel);
    if x > c.w + wingspan {
        x -= travel
    }
    let y = y + size * (11. * (t * 0.44).sin() + 4. * (t * 0.91).sin());
    for (u, v, r) in [
        (-22., 9., 0.74),
        (0., 0., 1.),
        (21., -12., 0.63),
        (38., -5., 0.54),
    ] {
        let (x, y) = (
            x + u * size,
            y + v * size + 2.4 * size * wave(t * 0.8, u * 0.4),
        );
        let lift = (t * (3. + r)).sin() * 3.5 * r * size;
        for direction in [-1., 1.] {
            let wing = (
                x + direction * 4. * r * size,
                y - 3.3 * r * size + lift * 0.32,
            );
            c.line((x, y), wing, size * 1.35, color, 0.87);
            c.line(
                wing,
                (x + direction * 8.6 * r * size, y - 4. * r * size + lift),
                size,
                color,
                0.87,
            );
        }
    }
}

fn pine(c: &mut Scene<'_>, x: f32, y: f32, h: f32, color: u32, rng: &mut Seed, t: f32) {
    let w = h * (0.098 + 0.064 * rng.unit());
    let lean = rng.unit() - 0.5;
    if y <= c.top as f32 || y - h >= c.bottom as f32 {
        return;
    }
    // At ground level the trunk stays still. Wind passes across the ridge
    // in successive gusts, reaching the large foreground trees last.
    let wind = 0.19 * wave(t * 0.78, x / c.w * 5.) + 0.07 * wave(t * 1.52, x / c.w * 16.);
    let slant = lean * w * 0.29 + w * wind;
    // One silhouette rather than a stack of overlapping triangles. The
    // branch tiers on the two sides are slightly offset from each other.
    for j in ((y - h) as usize).max(c.top)..(y as usize).min(c.bottom) {
        let u = 1. - (y - j as f32 - 0.5) / h;
        let pos = x + slant * (1. - u);
        let envelope = (u * 1.1).max(0.) * w;
        let tier = |v: f32| {
            if u < 0.92 {
                envelope * (0.59 + 0.41 * v.fract())
            } else {
                w * 0.095
            }
        };
        c.span(
            j as i32,
            pos - tier(u * 7. + 0.26),
            pos + tier(u * 7.),
            color,
            1.,
        );
    }
}

fn forest(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    c.gradient(&[
        (0., 0x121f29),
        (0.37, 0x36545a),
        (0.66, 0x859384),
        (1., 0x364e51),
    ]);
    let moon = c.ink(0xb1bbaa);
    c.glow(
        0.33 * w,
        0.29 * h,
        117. * s,
        117. * s,
        moon,
        0.25 + 0.08 * (t * 0.59).sin(),
    );
    c.disc(0.33 * w, 0.29 * h, 28. * s, moon, 0.86);
    birds(c, 0.52 * w, 0.34 * h, s * 1.12, c.ink(0x263936), t);
    let mut rng = Seed(6621);
    for (i, shade) in [0x536e6c, 0x3e5a5a, 0x2d494a, 0x1d383d, 0x10282f, 0x0b1c23]
        .into_iter()
        .enumerate()
    {
        let color = c.ink(shade);
        let n = i as f32;
        let profile = |u: f32| {
            h * (0.455
                + n * 0.119
                + 0.092 * (u * 5.2 + n * 1.64).sin()
                + 0.031 * (u * 12. + n * 1.05).cos()
                + 0.009 * (u * 48. + n).sin())
        };
        if c.bottom as f32 > h * (0.323 + 0.119 * n) {
            c.ridge(h, color, profile);
        }
        if i >= 2 {
            let mut x = 0.;
            while x < w {
                let height = (8. + (n - 2.).powi(2) * 13.) * s * (0.42 + rng.unit() * 0.87);
                pine(
                    c,
                    x,
                    profile(x / w) + height * 0.12,
                    height,
                    color,
                    &mut rng,
                    t,
                );
                x += (height * (0.1 + rng.unit() * 0.18)).max(1.7);
            }
        }
    }
    for (u, height) in [(0.01, 290.), (0.075, 192.), (0.92, 198.), (0.985, 253.)] {
        pine(
            c,
            w * u,
            h * 1.045,
            height * s,
            c.ink(0x081820),
            &mut rng,
            t,
        );
    }
}

fn glass(c: &mut Scene<'_>, t: f32) {
    let (w, h) = (c.w, c.h);
    let pitch = (c.s * 83.).max(17.);
    let swing = (0.63 * t).sin();
    let vertex = |x: i32, y: i32| -> Pt {
        let mut rng = Seed((x as u32).wrapping_mul(7801) ^ (y as u32).wrapping_mul(40009));
        let (ox, oy) = (rng.unit() * 0.55, rng.unit() * 0.49);
        // Move each shared vertex by the same amount in adjacent facets.
        // The envelope tends to zero at either edge of its original cell.
        let ox = ox + swing * (oy * 4. - 1.) * ox * (0.55 - ox);
        let oy = oy + swing * (ox * 3.6 - 1.) * oy * (0.49 - oy);
        (
            (x as f32 + ox + 0.5 * (y & 1) as f32) * pitch,
            (y as f32 + oy) * pitch * 0.83,
        )
    };
    let mut rng = Seed(0xa0133);
    let [dark, left, right, glint] = [0x101324, 0x295666, 0x5d416a, 0x8789bc].map(|p| c.ink(p));
    super::canvas::solid(c.pixels, dark);
    let mut triangle = |a: Pt, b: Pt, d: Pt| {
        let u = (a.0 + b.0 + d.0) / (3. * w);
        let v = (a.1 + b.1 + d.1) / (3. * h);
        let gem = mix(
            left,
            right,
            (0.5 + 0.52 * (u * 5.5 + v * 2.7 + t * 0.31).sin()).clamp(0., 1.),
        );
        let light = 0.28 + 0.18 * (v * 7. + u * 4. - t * 0.73).sin() + 0.43 * rng.unit();
        let color = mix(dark, gem, light);
        c.shape(&[a, b, d], color, 1.);
        if rng.unit() < 0.17 {
            c.line(a, d, c.s * 0.8, glint, 0.26);
        }
    };
    for y in -2..=(h / (pitch * 0.83)) as i32 {
        for x in -2..=(w / pitch) as i32 {
            let a = vertex(x, y);
            let b = vertex(x + 1, y);
            let d = vertex(x + (y & 1), y + 1);
            let e = vertex(x + 1 + (y & 1), y + 1);
            triangle(a, b, d);
            triangle(d, b, e);
        }
    }
}

fn surface(c: &mut Scene<'_>, horizon: f32, light_x: f32, sky: u32, sun: u32, t: f32) {
    if c.bottom as f32 <= horizon {
        return;
    }
    let mut rng = Seed(70822);
    for _ in 0..286 {
        let rel = rng.unit();
        let y = horizon + rel * (c.h - horizon);
        let crest = wave(t * (0.68 + 0.59 * rel), rel * 41.);
        let x = rng.unit() * c.w + c.s * 8. * crest;
        let width = (4. + rng.unit() * 29.) * c.s * (1. + 0.21 * crest);
        c.rect(
            x - width,
            y,
            width,
            c.s * (0.78 + rel * 0.68),
            sky,
            rng.unit() * 0.22 * (1. + 0.35 * crest),
        );
    }
    for _ in 0..105 {
        let rel = rng.unit();
        let y = horizon + rel * (c.h - horizon);
        let glint = wave(t * (0.87 + 0.65 * rel), rel * 85.);
        let x = light_x + (rng.unit() - 0.5) * (49. + rel * 175.) * c.s + 9. * c.s * glint;
        let width = (4. + rng.unit() * 32.) * c.s * (1. + glint * 0.32);
        c.rect(
            x - width * 0.5,
            y,
            width,
            c.s * (1. + rel * 1.1),
            sun,
            (1. - rel) * (0.12 + 0.29 * rng.unit()) * (1. + 0.41 * glint),
        );
    }
}

fn lighthouse(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    let horizon = h * 0.663;
    c.gradient(&[
        (0., 0x0d152c),
        (0.43, 0x243650),
        (0.66, 0x76505b),
        (0.665, 0x2a4057),
        (1., 0x0c1b2b),
    ]);
    c.stars(horizon * 0.92, 163, 1.9 + 0.64 * t);
    let x = w * 0.766;
    // Sink the foundation below the cliff's lowest possible point at the
    // tower (0.567 + 0.023 + 0.013 + 0.006) even in a portrait window.
    let base = h * 0.61;
    let tower = base - 109. * s;
    let lens = tower - 12. * s;
    let [warm, dark, paint, stripe] = [0xffc882, 0x101b2c, 0x958784, 0x783c50].map(|p| c.ink(p));
    // Both sides of the rotating beam share the focal point. The distant
    // end sweeps farther than the lantern, even in a very wide chat.
    let sweep = (0.50 * t).sin();
    let slope = 0.061 + 0.28 * sweep * (1.55 * h / w).min(1.);
    let glow = (0.91 * t).sin();
    for i in 0..c.width {
        let d = x - i as f32;
        let reach = (d.abs() / w).min(1.);
        let cy = lens + d * slope;
        let size = d.abs() * 0.094 + 1.;
        let scale = if d > 0. {
            0.26 + 0.092 * glow
        } else {
            0.12 - 0.058 * glow
        };
        for y in ((cy - size) as usize).max(c.top)..((cy + size) as usize).min(c.bottom) {
            let f = ((y as f32 - cy) / size).abs();
            let alpha = (1. - f).max(0.) * (1. - reach) * scale;
            c.dot(i as i32, y as i32, warm, alpha);
        }
    }
    c.glow(x, lens, 45. * s, 38. * s, warm, 0.35 + glow * 0.12);
    surface(c, horizon, x, c.ink(0x7294b1), warm, t);
    let cliffs = [0x273148, 0x1d2b41, 0x111f34];
    for (n, pigment) in cliffs.into_iter().enumerate() {
        let n = n as f32;
        if c.bottom as f32 <= h * (0.564 + 0.038 * n) {
            continue;
        }
        c.ridge(h * (0.67 + 0.012 * n), c.ink(pigment), |u| {
            h * (0.60
                + 0.038 * n
                + 0.15 * u
                + 0.021 * (u * 16. + n * 1.7).sin()
                + 0.014 * (u * 44. + n).cos())
        });
    }
    for (n, shade) in [0x1a2535, 0x101c2c, 0x0a1524].into_iter().enumerate() {
        let n = n as f32;
        if c.bottom as f32 <= h * (0.524 + 0.115 * n) {
            continue;
        }
        c.ridge(h, c.ink(shade), |u| {
            let bank = (0.735 - u).max(0.);
            h * (0.567
                + 0.115 * n
                + bank * (1.9 + 0.61 * n)
                + 0.023 * (26. * u + 4. * n).cos()
                + 0.013 * (78. * u + n).sin()
                + 0.006 * (127. * u + n).sin())
        });
    }
    let p = |u: f32, v: f32| (x + u * s, base + v * s);
    let house = [
        p(10., -38.),
        p(25., -52.),
        p(61., -52.),
        p(75., -38.),
        p(75., 6.),
        p(10., 6.),
    ];
    c.shape(&house, dark, 1.);
    c.shape(
        &[p(6., -37.), p(24., -55.), p(64., -55.), p(79., -37.)],
        stripe,
        1.,
    );
    for a in [30., 45., 60.] {
        c.rect(x + a * s, base - 26. * s, 5. * s, 9. * s, warm, 0.6);
    }
    c.shape(
        &[p(-11., -109.), p(11., -109.), p(19., 0.), p(-19., 0.)],
        paint,
        1.,
    );
    for y in [-82., -44.] {
        let r = 11. + (109. + y) * 8. / 109.;
        c.shape(
            &[p(-r, y), p(r, y), p(r + 1.6, y + 22.), p(-r - 1.6, y + 22.)],
            stripe,
            1.,
        );
    }
    c.shape(
        &[p(2., -109.), p(11., -109.), p(19., 0.), p(5., 0.)],
        dark,
        0.47,
    );
    for n in [52., 92.] {
        c.rect(x - 4. * s, base - n * s, 4. * s, 7. * s, dark, 0.89);
    }
    c.disc(x - 4. * s, base - 12. * s, 4. * s, dark, 1.);
    c.rect(x - 8. * s, base - 12. * s, 8. * s, 12. * s, dark, 1.);
    c.shape(
        &[p(-20., 0.), p(20., 0.), p(22., 5.), p(-22., 5.)],
        dark,
        1.,
    );
    c.rect(x - 17. * s, tower - 4. * s, 34. * s, 6. * s, dark, 1.);
    c.line(p(-17., -119.), p(17., -119.), 1.35 * s, dark, 1.);
    for a in [-16., -12., 12., 16.] {
        c.line(p(a, -119.), p(a, -112.), s, dark, 1.);
    }
    c.rect(x - 10. * s, tower - 20. * s, 20. * s, 16. * s, dark, 1.);
    c.rect(x - 8. * s, tower - 18. * s, 16. * s, 12. * s, warm, 0.98);
    c.rect(x - 1. * s, tower - 18. * s, 2. * s, 12. * s, dark, 0.72);
    c.shape(&[p(-15., -129.), p(0., -141.), p(15., -129.)], dark, 1.);
    c.line(p(0., -140.), p(0., -150.), 1.8 * s, dark, 1.);
    c.glow(x, lens, s * 15., s * 13., warm, 0.61);
}

fn sail(c: &mut Scene<'_>, x: f32, y: f32, s: f32, color: u32, t: f32) {
    let mast = c.ink(0x466878);
    let phase = x / c.w * 10.;
    let x = x + s * (47. * (t * 0.24).sin() + 9. * wave(t * 0.46, phase));
    let y = y + s * 2.9 * wave(t * 1.14, phase);
    let roll = s * 0.043 * wave(t * 1.24, phase + 0.54);
    let p = |u: f32, v: f32| (x + u * s + v * roll, y + v * s - u * roll);
    c.shape(
        &[p(-40., 0.), p(43., 0.), p(31., 10.), p(-29., 10.)],
        mast,
        1.,
    );
    c.line(p(0., -99.), p(0., 0.), 1.8 * s, mast, 1.);
    c.shape(
        &[
            p(-3., -93.),
            p(-3., -7.),
            p(-35., -7.),
            p(-28., -38.),
            p(-18., -65.),
        ],
        color,
        1.,
    );
    c.shape(&[p(4., -78.), p(38., -7.), p(4., -7.)], c.ink(0xfff9ea), 1.);
    c.shape(&[p(1., -99.), p(18., -96.), p(1., -92.)], color, 1.);
    for j in 0..6 {
        let shift = j as f32 * 0.91;
        let dx = (shift + t * 1.5).sin() * 8.;
        c.rect(
            x + (dx - 26.) * s,
            y + (12. + j as f32 * 5.) * s,
            (53. - 4. * shift) * s,
            1.6 * s,
            mast,
            0.39 - shift * 0.06,
        );
    }
}

fn harbor(c: &mut Scene<'_>, t: f32) {
    let (w, h, s) = (c.w, c.h, c.s);
    let horizon = h * 0.606;
    c.gradient(&[
        (0., 0xb8dae5),
        (0.40, 0xffe6cc),
        (0.604, 0xf5c4aa),
        (0.607, 0x94c9cc),
        (1., 0x5da2b1),
    ]);
    let cream = c.ink(0xfffae7);
    let x = w * 0.36;
    c.glow(x, 0.436 * h, 142. * s, 135. * s, cream, 0.64);
    c.disc(x, 0.436 * h, 48. * s, cream, 1.);
    let mut rng = Seed(76077);
    for _ in 0..28 {
        let y = h * (0.1 + rng.unit() * 0.303);
        let x = w * rng.unit() + 52. * s * (t * 0.18).sin();
        let r = (9. + rng.unit() * 55.) * s;
        c.rect(x - r, y, r * 2., 1.4 * s, cream, 0.44);
    }
    birds(c, 0.64 * w, 0.28 * h, s * 1.25, c.ink(0x6a8292), t);
    for (i, rgb) in [0xc1b8ae, 0x9eaeb0, 0x7d9ca6, 0x5f8792]
        .into_iter()
        .enumerate()
    {
        let n = i as f32;
        if c.bottom as f32 <= h * (0.369 + 0.038 * n) {
            continue;
        }
        c.ridge(horizon, c.ink(rgb), |u| {
            let shore = (u - 0.44).abs();
            h * (0.58 + 0.038 * n - 0.30 * shore
                + 0.033 * (12. * u + 1.5 * n).sin()
                + 0.009 * (42. * u + 1.5 * n).cos())
        });
    }
    surface(c, horizon, x, cream, cream, t);
    sail(c, w * 0.23, h * 0.68, s * 0.38, cream, t);
    sail(c, w * 0.74, h * 0.762, s, c.ink(0xd37459), t);
    sail(c, w * 0.57, h * 0.657, s * 0.25, cream, t);
    for (n, color) in [0xffebcc, 0xe9c2a4, 0xd4a08c].into_iter().enumerate() {
        let n = n as f32;
        if c.bottom as f32 <= h * (0.850 + 0.046 * n) {
            continue;
        }
        c.ridge(h, c.ink(color), |u| {
            h * (0.876 + 0.27 * u + 0.046 * n + 0.025 * (u * 10. + 2.5 * n).sin())
        });
    }
}
