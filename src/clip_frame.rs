//! Camera and local-player frames. Only the newest sample crosses the thread
//! boundary. The DIB belongs to the UI thread and lives for a single frame.
use crate::{pictures::Bitmap, Pen};
use std::cell::{OnceCell, RefCell};

pub(crate) struct Sample {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Sample {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        if !(1..=2048).contains(&width)
            || !(1..=2048).contains(&height)
            || pixels.len() != (width * height * 4) as usize
        {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    /// The camera may have a wide sensor. Preserve the central square, never
    /// stretch it into a circle. Alpha from a BGRX surface is unspecified.
    fn finish(mut self, circle: bool) -> Self {
        let w = self.width as usize;
        let h = self.height as usize;
        let (dw, dh) = if circle { (w.min(h), w.min(h)) } else { (w, h) };
        let (x0, y0) = ((w - dw) / 2, (h - dh) / 2);
        let radius = if circle {
            dw as f32 * 0.5
        } else {
            (dw.min(dh) as f32 * 0.06).min(24.0)
        };
        for y in 0..dh {
            let at = ((y0 + y) * w + x0) * 4;
            if w != dw || h != dh {
                self.pixels.copy_within(at..at + 4 * dw, y * dw * 4);
            }
            let row = &mut self.pixels[y * dw * 4..(y + 1) * dw * 4];
            for px in row.chunks_exact_mut(4) {
                px[3] = 255;
            }
            let dy = radius - y.min(dh - y - 1) as f32 - 0.5;
            if dy <= 0.0 {
                continue;
            }
            // Only the two edge spans need antialiasing. Do not compute a
            // distance for every pixel of a playing movie.
            let outer = ((radius + 0.5).powi(2) - dy * dy).max(0.0).sqrt();
            let inner = ((radius - 0.5).powi(2) - dy * dy).max(0.0).sqrt();
            let clear = ((radius - outer - 0.5).max(0.0) as usize).min(dw / 2);
            let edge = ((radius - inner + 0.5).ceil() as usize).min(dw / 2);
            row[..clear * 4].fill(0);
            row[(dw - clear) * 4..].fill(0);
            for x in clear..edge {
                let coverage = (radius + 0.5 - (radius - x as f32 - 0.5).hypot(dy)).clamp(0.0, 1.0);
                for i in [x, dw - 1 - x] {
                    for v in &mut row[i * 4..i * 4 + 4] {
                        *v = (*v as f32 * coverage + 0.5) as u8;
                    }
                }
            }
        }
        self.pixels.truncate(dw * dh * 4);
        self.width = dw as u32;
        self.height = dh as u32;
        self
    }
}

pub(crate) struct Frame {
    size: (i32, i32),
    data: RefCell<Option<Sample>>,
    bitmap: OnceCell<Option<Bitmap>>,
}
impl Frame {
    pub fn new(sample: Sample) -> Self {
        Self {
            size: (sample.width as i32, sample.height as i32),
            data: RefCell::new(Some(sample)),
            bitmap: OnceCell::new(),
        }
    }
    #[cfg(test)]
    pub(crate) fn bgra(w: u32, h: u32, bytes: Vec<u8>) -> Option<Self> {
        Sample::new(w, h, bytes).map(Self::new)
    }
    pub fn width(&self) -> i32 {
        self.size.0
    }
    pub fn height(&self) -> i32 {
        self.size.1
    }
    pub unsafe fn paint(&self, p: &Pen, [x, y, w, h]: [i32; 4], circle: bool) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        let area = p.g.rect(x, y, w, h);
        let bitmap = self.bitmap.get_or_init(|| {
            let sample = self.data.borrow_mut().take()?.finish(circle);
            Bitmap::video(sample.width, sample.height, sample.pixels)
        });
        bitmap.as_ref().is_some_and(|b| b.draw_video(p.dc, area))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matte_centres_opaque_bgrx_and_rejects_bad_stride() {
        assert!(Sample::new(1024, 1024, vec![0; 4]).is_none());
        let mut v = vec![0u8; 24 * 16 * 4];
        for row in v.chunks_exact_mut(24 * 4) {
            for (i, p) in row.chunks_exact_mut(4).enumerate() {
                p[0] = i as u8;
            }
        }
        let s = Sample::new(24, 16, v).unwrap().finish(true);
        assert_eq!((s.width, s.height), (16, 16));
        assert_eq!(&s.pixels[0..4], &[0, 0, 0, 0]);
        assert_eq!(&s.pixels[544..548], &[12, 0, 0, 255]);
        assert!(s.pixels.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
    }
}
