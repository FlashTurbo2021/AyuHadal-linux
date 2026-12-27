//! Native-resolution paint cache for large surfaces. Generate one strip at a
//! time and pass it straight to the display. Retain the exact 24-bit colours
//! as horizontal runs for exposes, scrolling and message corner sampling.
use std::cell::RefCell;

pub(crate) const DIRECT_PIXELS: usize = 1920 * 1280;
const WORK_PIXELS: usize = 1024 * 768;
const BLOCK: usize = 256;

#[derive(Default)]
pub(crate) struct Bands {
    width: usize,
    height: usize,
    time: f32,
    kind: u8,
    intensity: u16,
    cache: RefCell<Cache>,
}

#[derive(Default)]
struct Cache {
    ready: bool,
    scratch: Vec<u32>,
    offsets: Vec<u32>,
    runs: Vec<u32>,
    sky: super::living::Sky,
}

fn prepare(scratch: &mut Vec<u32>, len: usize) {
    // A window resize can increase the strip by a few pixels. Do not
    // double the allocation when the working set is already at its limit.
    if scratch.capacity() < len {
        scratch.reserve_exact(len - scratch.len());
    }
    scratch.resize(len, 0);
}

impl Bands {
    pub(crate) fn reset(
        &mut self,
        width: usize,
        height: usize,
        time: f32,
        kind: u8,
        speed: u16,
        intensity: u16,
    ) {
        debug_assert!(!super::tiled(kind));
        self.width = width;
        self.height = height;
        self.time = super::phase(time, speed);
        self.kind = kind;
        self.intensity = intensity;
        self.cache.get_mut().ready = false;
        self.cache.get_mut().sky.reset(width, kind);
    }

    /// During an animation-only repaint the compositor already knows all
    /// message bounds. Sample their corners while the strip is still in
    /// memory. Nothing needs to be compressed or decoded on this path.
    pub(crate) fn stream(&self, mut present: impl FnMut(usize, usize, &[u32])) {
        let w = self.width;
        let h = self.height;
        let rows = (WORK_PIXELS / w).max(1).min(h);
        let mut cache = self.cache.borrow_mut();
        let Cache { scratch, sky, .. } = &mut *cache;
        prepare(scratch, rows * w);
        for top in (0..h).step_by(rows) {
            let count = rows.min(h - top);
            let pixels = &mut scratch[..count * w];
            super::draw_rows(
                pixels,
                w,
                h,
                self.time,
                self.kind,
                self.intensity,
                false,
                top,
                sky,
            );
            present(top, count, pixels);
        }
    }

    pub(crate) fn show(
        &self,
        mut visible: impl FnMut(usize, usize) -> bool,
        mut present: impl FnMut(usize, usize, &[u32]),
    ) {
        let w = self.width;
        let h = self.height;
        if w == 0 || h == 0 {
            return;
        }
        let stride = w.div_ceil(BLOCK);
        let rows = (WORK_PIXELS / w).max(1).min(h);
        let Cache {
            ready,
            scratch,
            offsets,
            runs,
            sky,
        } = &mut *self.cache.borrow_mut();
        if !*ready {
            prepare(scratch, w * rows);
            offsets.clear();
            offsets.reserve_exact(stride * h + 1);
            runs.clear();
        }
        for top in (0..h).step_by(rows) {
            let count = rows.min(h - top);
            let pixels = &mut scratch[..w * count];
            let paint = visible(top, count);
            if !*ready {
                super::draw_rows(
                    pixels,
                    w,
                    h,
                    self.time,
                    self.kind,
                    self.intensity,
                    false,
                    top,
                    sky,
                );
                for row in pixels.chunks_exact(w) {
                    for block in row.chunks(BLOCK) {
                        offsets.push(runs.len() as u32);
                        pack(block, runs);
                    }
                }
            } else if paint {
                let first = offsets[top * stride] as usize;
                let last = offsets[(top + count) * stride] as usize;
                let mut i = 0;
                for &run in &runs[first..last] {
                    let end = i + 1 + (run >> 24) as usize;
                    pixels[i..end].fill(run & 0xffffff);
                    i = end;
                }
                debug_assert_eq!(i, pixels.len());
            }
            if paint {
                present(top, count, pixels)
            }
        }
        if !*ready {
            offsets.push(runs.len() as u32);
            *ready = true;
        }
    }

    pub(crate) fn color(&self, x: usize, y: usize) -> u32 {
        if !self.cache.borrow().ready {
            self.show(|_, _| false, |_, _, _| {});
        }
        let cache = self.cache.borrow();
        let index = y * self.width.div_ceil(BLOCK) + x / BLOCK;
        let mut i = cache.offsets[index] as usize;
        let mut col = x % BLOCK;
        loop {
            let run = cache.runs[i];
            let len = 1 + (run >> 24) as usize;
            if col < len {
                return run & 0xffffff;
            }
            col -= len;
            i += 1;
        }
    }

    #[cfg(test)]
    pub(crate) fn allocated_bytes(&self) -> usize {
        let cache = self.cache.borrow();
        (cache.runs.capacity() + cache.offsets.capacity() + cache.scratch.capacity()) * 4
            + cache.sky.bytes()
    }
}

// Each block is independently addressable. The unused DIB byte stores
// length minus one, so even 256 equal pixels fit in a single word.
fn pack(mut pixels: &[u32], runs: &mut Vec<u32>) {
    while let Some(&pixel) = pixels.first() {
        let mut len = 1;
        while len + 4 <= pixels.len() && pixels[len..len + 4] == [pixel; 4] {
            len += 4
        }
        while len < pixels.len() && pixels[len] == pixel {
            len += 1
        }
        runs.push(pixel | (((len - 1) as u32) << 24));
        pixels = &pixels[len..];
    }
}
