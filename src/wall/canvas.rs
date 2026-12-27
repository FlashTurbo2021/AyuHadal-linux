//! Small, allocation-free drawing operations used by the landscape scenes.
//! Pixel centres are at half integers. Colours are already resolved RGB.

pub(super) type Pt = (f32, f32);

// Size-optimised builds do not always vectorise variable-colour fills.
// Copy complete cache lines for the flat areas of large scenes.
#[inline]
pub(super) fn solid(row: &mut [u32], color: u32) {
    let block = [color; 16];
    let mut groups = row.chunks_exact_mut(16);
    for group in &mut groups {
        group.copy_from_slice(&block);
    }
    groups.into_remainder().fill(color);
}

pub(super) struct Seed(pub u32);
impl Seed {
    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 * (1. / 16777216.)
    }
}

#[inline]
pub(super) fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let t = (amount * 256. + 0.5) as u32;
    if t >= 256 {
        return b;
    }
    // Put green above red/blue. Each 16-bit lane fits the entire weighted
    // sum and rounding bias without a carry into the neighbouring channel.
    let lanes = |p: u32| (p & 0xff00ff) as u64 | (((p & 0xff00) as u64) << 24);
    let sum = lanes(a) * (256 - t) as u64 + lanes(b) * t as u64 + 0x80_0080_0080;
    ((sum >> 8) as u32 & 0xff00ff) | ((sum >> 32) as u32 & 0xff00)
}

pub(super) fn tint(base: u32, rgb: u32, gain: f32) -> u32 {
    if gain <= 1. {
        return mix(base, rgb, gain);
    }
    let channel = |shift: u32| {
        let low = ((base >> shift) & 255) as f32;
        let high = ((rgb >> shift) & 255) as f32;
        ((low + gain * (high - low) + 0.5).clamp(0., 255.) as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub(super) struct Scene<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
    pub top: usize,
    pub bottom: usize,
    pub w: f32,
    pub h: f32,
    pub s: f32,
    base: u32,
    gain: f32,
}

impl<'a> Scene<'a> {
    pub fn new(
        pixels: &'a mut [u32],
        width: usize,
        height: usize,
        base: u32,
        gain: f32,
        top: usize,
    ) -> Self {
        let (w, h) = (width as f32, height as f32);
        let bottom = top + pixels.len() / width;
        debug_assert!(bottom <= height);
        Self {
            pixels,
            width,
            height,
            top,
            bottom,
            w,
            h,
            s: (w / 770.).min(h / 480.).max(0.06),
            base,
            gain,
        }
    }

    #[inline]
    pub fn ink(&self, rgb: u32) -> u32 {
        tint(self.base, rgb, self.gain)
    }

    /// Shade a full row with one palette interpolation, including intensity.
    pub fn gradient(&mut self, stops: &[(f32, u32)]) {
        let mut segment = 1;
        for y in self.top..self.bottom {
            let v = (y as f32 + 0.5) / self.h;
            while segment + 1 < stops.len() && v > stops[segment].0 {
                segment += 1;
            }
            let (start, a) = stops[segment - 1];
            let (end, b) = stops[segment];
            let color = self.ink(mix(a, b, (v - start) / (end - start)));
            let offset = (y - self.top) * self.width;
            solid(&mut self.pixels[offset..offset + self.width], color);
        }
    }

    #[inline]
    pub fn dot(&mut self, x: i32, y: i32, color: u32, a: f32) {
        if x < 0 || y < self.top as i32 || x as usize >= self.width || y as usize >= self.bottom {
            return;
        }
        let p = &mut self.pixels[(y as usize - self.top) * self.width + x as usize];
        *p = mix(*p, color, a);
    }

    pub fn span(&mut self, y: i32, l: f32, r: f32, color: u32, a: f32) {
        if y < self.top as i32 || y as usize >= self.bottom {
            return;
        }
        let (l, r) = (l.max(0.), r.min(self.w));
        if l >= r {
            return;
        }
        let (x0, x1) = (l as usize, r as usize);
        if x0 == x1 {
            self.dot(x0 as i32, y, color, a * (r - l));
            return;
        }
        self.dot(x0 as i32, y, color, a * (x0 as f32 + 1. - l));
        self.dot(x1 as i32, y, color, a * (r - x1 as f32));
        let start = (y as usize - self.top) * self.width;
        let row = &mut self.pixels[start + x0 + 1..start + x1];
        if a >= 1. {
            solid(row, color)
        } else {
            for p in row {
                *p = mix(*p, color, a);
            }
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32, a: f32) {
        let y0 = (y as usize).max(self.top);
        let y1 = ((y + h).ceil() as usize).min(self.bottom);
        for row in y0..y1 {
            let coverage = (y + h).min(row as f32 + 1.) - y.max(row as f32);
            self.span(row as i32, x, x + w, color, a * coverage);
        }
    }

    /// Traverse the long axis once. The inner loop only visits a thin band
    /// of pixels even along the long, shallow lines of rain and orbit paths.
    pub fn line(&mut self, from: Pt, to: Pt, thickness: f32, color: u32, a: f32) {
        let vertical = (to.1 - from.1).abs() > (to.0 - from.0).abs();
        let swap = |p: Pt| if vertical { (p.1, p.0) } else { p };
        let (mut p, mut q) = (swap(from), swap(to));
        if p.0 > q.0 {
            std::mem::swap(&mut p, &mut q);
        }
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let slope = dy / dx.max(0.0001);
        let norm = (1. + slope * slope).sqrt();
        let half = 0.5 * thickness.max(1.) * norm;
        let alpha = a * thickness.min(1.);
        if !vertical
            && (p.1.max(q.1) + half <= self.top as f32 || p.1.min(q.1) - half >= self.bottom as f32)
        {
            return;
        }
        let limit = if vertical { self.bottom } else { self.width };
        let first = if vertical { self.top } else { 0 };
        let end = (q.0.ceil() as usize).min(limit);
        for i in (p.0 as usize).max(first)..end {
            let u = i as f32 + 0.5;
            let along = (u - p.0).clamp(0., dx);
            let cross = p.1 + slope * along;
            let fade = q.0.min(u + 0.5) - p.0.max(u - 0.5);
            let left = cross - half;
            let right = cross + half;
            for j in (left as usize)..right.ceil() as usize {
                let coverage = right.min(j as f32 + 1.) - left.max(j as f32);
                let (x, y) = if vertical { (j, i) } else { (i, j) };
                self.dot(x as i32, y as i32, color, alpha * coverage * fade);
            }
        }
    }

    pub fn disc(&mut self, x: f32, y: f32, r: f32, color: u32, a: f32) {
        if r < 0. {
            return;
        }
        let y0 = ((y - r - 0.5) as usize).max(self.top);
        let y1 = ((y + r + 0.5).ceil() as usize).min(self.bottom);
        for j in y0..y1 {
            let dy = (y - j as f32 - 0.5).abs();
            let half = ((r + 0.5).powi(2) - dy * dy).max(0.).sqrt();
            let begin = (x - half) as usize;
            let end = ((x + half).ceil() as usize).min(self.width);
            for i in begin..end {
                let d = ((i as f32 + 0.5 - x).powi(2) + dy * dy).sqrt();
                let coverage = (r + 0.5 - d).clamp(0., 1.);
                let p = &mut self.pixels[(j - self.top) * self.width + i];
                *p = mix(*p, color, a * coverage);
            }
        }
    }

    /// A compact quadratic radial falloff with no exp/sqrt in the inner loop.
    pub fn glow(&mut self, x: f32, y: f32, rx: f32, ry: f32, color: u32, a: f32) {
        let (sx, sy) = (1. / rx.max(0.7), 1. / ry.max(0.7));
        if x + rx <= 0. || x - rx >= self.w {
            return;
        }
        for j in ((y - ry) as usize).max(self.top)..((y + ry).ceil() as usize).min(self.bottom) {
            let dy = (j as f32 + 0.5 - y) * sy;
            let falloff = 1. - dy * dy;
            if falloff <= 0. {
                continue;
            }
            let half = if rx > 8. { rx * falloff.sqrt() } else { rx };
            let start = (x - half) as usize;
            let end = ((x + half).ceil() as usize).min(self.width);
            if start >= end {
                continue;
            }
            let offset = (j - self.top) * self.width;
            let row = &mut self.pixels[offset + start..offset + end];
            let mut dx = (start as f32 + 0.5 - x) * sx;
            for p in row {
                let d = falloff - dx * dx;
                if d > 0. {
                    *p = mix(*p, color, d * d * a);
                }
                dx += sx;
            }
        }
    }

    /// Four subrows with exact horizontal coverage. Accumulate in a short
    /// scratch span and blend once, preserving opacity at shallow angles.
    pub fn shape(&mut self, points: &[Pt], color: u32, alpha: f32) {
        let (mut low, mut high, mut left, mut right) = (self.h, 0f32, self.w, 0f32);
        for &(x, y) in points {
            low = low.min(y);
            high = high.max(y);
            left = left.min(x);
            right = right.max(x);
        }
        if high <= self.top as f32 || low >= self.bottom as f32 {
            return;
        }
        const SPAN: usize = 192;
        // Signed edge deltas avoid filling a wide polygon four times.
        // An edge at the right boundary may also touch the two sentinels.
        let mut delta = [0i16; SPAN + 2];
        let end = (right.ceil() as usize).min(self.width);
        for start in (left as usize..end).step_by(SPAN) {
            let len = (end - start).min(SPAN);
            for py in (low as usize).max(self.top)..(high.ceil() as usize).min(self.bottom) {
                delta[..len + 2].fill(0);
                let (mut begin, mut stop) = (len, 0usize);
                let (mut inside, mut outside) = (0usize, len);
                for sub in [0.125, 0.375, 0.625, 0.875] {
                    let y = py as f32 + sub;
                    let mut edges = [0.; 16];
                    let mut count = 0;
                    let mut last = points[points.len() - 1];
                    for &next in points {
                        if (last.1 > y) != (next.1 > y) && count < edges.len() {
                            let t = (y - last.1) / (next.1 - last.1);
                            let x = last.0 + t * (next.0 - last.0);
                            let mut k = count;
                            while k > 0 && x < edges[k - 1] {
                                edges[k] = edges[k - 1];
                                k -= 1;
                            }
                            edges[k] = x;
                            count += 1;
                        }
                        last = next;
                    }
                    if count != 2 {
                        outside = 0
                    }
                    for cut in edges[..count].chunks_exact(2) {
                        let x = |v: f32| ((v - start as f32) * 64. + 0.5) as usize;
                        let (l, r) = (x(cut[0]), x(cut[1]).min(len * 64));
                        if r <= l {
                            outside = 0;
                            continue;
                        }
                        inside = inside.max(l.div_ceil(64));
                        outside = outside.min(r / 64);
                        let (first, last) = (l / 64, r / 64);
                        let (a, b) = ((l % 64) as i16, (r % 64) as i16);
                        delta[first] += 64 - a;
                        delta[first + 1] += a;
                        delta[last] -= 64 - b;
                        delta[last + 1] -= b;
                        begin = begin.min(first);
                        stop = stop.max(r.div_ceil(64));
                    }
                }
                if begin >= stop {
                    continue;
                }
                let base = (py - self.top) * self.width + start;
                let row = &mut self.pixels[base..base + len];
                let edge = |row: &mut [u32], start: usize, stop: usize, mut a: i16| {
                    for (p, &d) in row[start..stop].iter_mut().zip(&delta[start..stop]) {
                        a += d;
                        if a == 256 && alpha >= 1. {
                            *p = color;
                        } else if a != 0 {
                            *p = mix(*p, color, a as f32 * (alpha / 256.));
                        }
                    }
                };
                // The intersection of all four subrows is fully covered.
                // Only the two edge spans need per-pixel compositing.
                if alpha >= 1. && inside + 8 < outside {
                    edge(row, begin, inside, 0);
                    solid(&mut row[inside..outside], color);
                    edge(row, outside, stop, 256);
                } else {
                    edge(row, begin, stop, 0);
                }
            }
        }
    }

    /// Fill the silhouette below a continuous profile, including fractional
    /// coverage along the skyline. Colour is supplied in the scene palette.
    pub fn ridge(&mut self, bottom: f32, color: u32, profile: impl Fn(f32) -> f32) {
        let end = (bottom as usize).min(self.bottom);
        if self.top >= end {
            return;
        }
        // Bound strided writes to a narrow strip at the edge. Fill the rest
        // horizontally to keep page traffic low on tall, high-DPI surfaces.
        // Integral of clamp(z, 0, 1). Subtracting at the two ends of the
        // pixel gives area coverage of even a nearly vertical cliff face.
        let integral = |z: f32| {
            if z <= 0. {
                0.
            } else if z >= 1. {
                z - 0.5
            } else {
                0.5 * z * z
            }
        };
        let mut heights = [0; 64];
        let mut left = profile(0.);
        for start in (0..self.width).step_by(heights.len()) {
            let len = (self.width - start).min(heights.len());
            let mut last = 0;
            for (i, y) in heights[..len].iter_mut().enumerate() {
                let x = start + i;
                let right = profile((x + 1) as f32 / self.w);
                let (lo, hi) = (left.min(right), left.max(right));
                left = right;
                *y = (hi.ceil() as usize).clamp(self.top, end);
                last = last.max(*y);
                for j in (lo as usize).max(self.top)..*y {
                    let bottom = (j + 1) as f32;
                    let coverage = if hi - lo <= 0.001 {
                        bottom - (lo + hi) * 0.5
                    } else {
                        (integral(bottom - lo) - integral(bottom - hi)) / (hi - lo)
                    };
                    self.dot(x as i32, j as i32, color, coverage);
                }
            }
            for (x, &y) in heights[..len].iter().enumerate() {
                for j in y..last {
                    self.pixels[(j - self.top) * self.width + start + x] = color;
                }
            }
            for j in last..end {
                let offset = (j - self.top) * self.width + start;
                solid(&mut self.pixels[offset..offset + len], color);
            }
        }
    }

    pub fn stars(&mut self, horizon: f32, count: usize, time: f32) {
        let mut rng = Seed(0xa41f933);
        let color = self.ink(0xaecde5);
        // Avoid crowding tiny previews. A prefix of the same star field
        // keeps the existing points in place as the scene grows.
        let count = count.min((self.width * self.height / 380).max(44));
        for i in 0..count {
            let x = rng.unit() * self.w;
            let y = rng.unit() * horizon;
            let size = rng.unit();
            let bright = 0.44 + 0.32 * (time * (0.32 + size) + 26. * rng.unit()).sin();
            let r = ((1.2 + size * size * 1.8) * self.s).max(1.05);
            self.glow(x, y, r, r, color, bright * 0.74);
            if i % 17 == 0 {
                self.glow(x, y, r * 2.8, r * 0.65, color, 0.32 * bright);
                self.glow(x, y, r * 0.65, r * 3.2, color, 0.38 * bright);
            }
        }
    }
}
