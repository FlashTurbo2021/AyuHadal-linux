//! Small native rasters for the waveform and the playback ring. The ring
//! owns no media pixels. Its angular lookup table is rebuilt only on resize.
use super::{angle, Pen, Rect};
use crate::visual_system::{high_contrast, resolve};
use std::{cell::RefCell, ptr::null_mut};
use windows_sys::Win32::Graphics::Gdi::*;

thread_local! {
    static WAVE: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static RING: RefCell<Option<Ring>> = const { RefCell::new(None) };
}

fn info(w: i32, h: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info
}

fn peak(samples: &[u8], i: usize, n: usize) -> u8 {
    let start = i * samples.len() / n;
    let end = ((i + 1) * samples.len() / n).max(start + 1);
    samples[start..end]
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .min(31)
}

pub(super) unsafe fn wave(
    p: &Pen,
    [x, y, w, h]: Rect,
    samples: &[u8],
    progress: f64,
    bg: u32,
    played: u32,
    track: u32,
) {
    let area = p.g.rect(x, y, w, h);
    if samples.is_empty() || w < 1 || h < 1 || RectVisible(p.dc, &area) == 0 {
        return;
    }
    let width = (area.right - area.left).clamp(1, 1024) as usize;
    let height = (area.bottom - area.top).clamp(1, 96) as usize;
    let count = (w / 4).clamp(1, 100).min(width as i32) as usize;
    let (base, done, rest) = (resolve(bg), resolve(played), resolve(track));
    let threshold = (progress * width as f64).round() as usize;
    let contrast = high_contrast();
    let scale = height as f32 / h as f32;
    let gap = (width as f32 / w as f32 * 1.35).round().max(1.) as usize;
    WAVE.with(|scratch| {
        let mut pixels = scratch.borrow_mut();
        pixels.resize(width * height, base);
        pixels.fill(base);
        for i in 0..count {
            let a = i * width / count;
            let b = ((i + 1) * width / count).saturating_sub(gap).max(a + 1);
            let value = f32::from(peak(samples, i, count)) / 31.;
            let bar = scale * 3. + (height as f32 - 8. * scale).max(0.) * value;
            let bar = if contrast && a >= threshold {
                bar * 0.68
            } else {
                bar
            };
            let r = ((b - a) as f32 / 2.).min(bar / 2.);
            let top = ((height as f32 - bar) / 2.).floor().max(0.) as usize;
            let center = height as f32 / 2.;
            for col in a..b {
                let fg = if col < threshold { done } else { rest };
                let dx = ((col as f32 + 0.5 - (a + b) as f32 / 2.).abs() - (b - a) as f32 / 2. + r)
                    .max(0.);
                // The straight part of each bar needs only a store.
                for row in top..height - top {
                    let dy = (row as f32 + 0.5 - center).abs() - bar / 2. + r;
                    pixels[row * width + col] = if dy <= 0. {
                        fg
                    } else {
                        let alpha = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                        crate::spoiler_data::mix(base, fg, (alpha * 255.) as u32)
                    };
                }
            }
        }
        StretchDIBits(
            p.dc,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            0,
            0,
            width as i32,
            height as i32,
            pixels.as_ptr().cast(),
            &info(width as i32, height as i32),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    });
}

#[derive(Clone, Copy)]
struct ArcPixel {
    index: u32,
    angle: u16,
    alpha: u8,
}

// Space beneath the ring stores a translucent circle. Reuse its end caps
// and centre column for the duration, play, and expand buttons.
const CAP: i32 = 72;
pub(super) struct Ring {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
    side: i32,
    edge: Vec<ArcPixel>,
    last: Option<(u32, u32, usize)>,
}

impl Drop for Ring {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn premultiplied(rgb: u32, alpha: u8) -> u32 {
    let a = u32::from(alpha);
    let component = |shift: u32| ((((rgb >> shift) & 255) * a + 127) / 255) << shift;
    (a << 24) | component(16) | component(8) | component(0)
}

impl Ring {
    unsafe fn new(target: HDC, side: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &info(side, side + CAP),
            DIB_RGB_COLORS,
            &mut pixels,
            null_mut(),
            0,
        );
        if bitmap.is_null() || pixels.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        if old.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        let pixels = pixels.cast::<u32>();
        pixels.write_bytes(0, (side * (side + CAP)) as usize);
        let center = (side - 1) as f32 / 2.;
        let line = (side as f32 / 72.).max(2.);
        let radius = center - line / 2.;
        let mut edge = Vec::with_capacity((side as f32 * 3.2 * (line + 1.)) as usize);
        for y in 0..side {
            let dy = y as f32 - center;
            let inner = (radius - line / 2. - 0.5).max(0.);
            let outer = radius + line / 2. + 0.5;
            let x0 = (center - (outer * outer - dy * dy).max(0.).sqrt())
                .floor()
                .max(0.) as i32;
            let x1 = (center - (inner * inner - dy * dy).max(0.).sqrt()).ceil() as i32;
            for x in x0..=x1.min((side - 1) / 2) {
                let dx = x as f32 - center;
                let coverage =
                    (line / 2. + 0.5 - ((dx * dx + dy * dy).sqrt() - radius).abs()).clamp(0., 1.);
                if coverage <= 0. {
                    continue;
                }
                let alpha = (coverage * 255.) as u8;
                let phase = (angle(f64::from(dx), f64::from(dy)) * 65535.) as u16;
                edge.push(ArcPixel {
                    index: (y * side + x) as u32,
                    angle: phase,
                    alpha,
                });
                if x != side - 1 - x {
                    edge.push(ArcPixel {
                        index: ((y + 1) * side - x - 1) as u32,
                        angle: 65535 - phase,
                        alpha,
                    });
                }
            }
        }
        edge.sort_unstable_by_key(|pixel| pixel.angle);
        for y in 0..CAP {
            let dy = (2 * y - CAP + 1) as f32 / 2.;
            for x in 0..CAP {
                let dx = (2 * x - CAP + 1) as f32 / 2.;
                let alpha = (CAP as f32 / 2. + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                pixels
                    .add(((y + side) * side + x) as usize)
                    .write(premultiplied(0x0b121d, (181. * alpha) as u8));
            }
        }
        Some(Self {
            dc,
            bitmap,
            old,
            pixels,
            side,
            edge,
            last: None,
        })
    }

    unsafe fn blit(&self, p: &Pen, [x, y, w, h]: Rect, [sx, sy, sw, sh]: Rect) {
        if w < 1 || h < 1 {
            return;
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        GdiAlphaBlend(p.dc, x, y, w, h, self.dc, sx, sy, sw, sh, blend);
    }

    unsafe fn paint(&mut self, p: &Pen, [x, y, w, h]: Rect, progress: f64, ink: u32, track: u32) {
        // The edge is in playback order. Updating 0:08 to 0:09 only writes
        // the newly played arc, even on a large high-DPI surface.
        let phase = (progress * 65535.).round() as u16;
        let end = if phase == u16::MAX {
            self.edge.len()
        } else {
            self.edge.partition_point(|p| p.angle < phase)
        };
        let key = (resolve(ink), resolve(track), end);
        if self.last != Some(key) {
            // The DIB can still be queued as a source by the previous draw.
            if self.last.is_some() {
                GdiFlush();
            }
            let range = match self.last {
                Some((done, track, old)) if (done, track) == (key.0, key.1) => {
                    old.min(end)..old.max(end)
                }
                _ => 0..self.edge.len(),
            };
            let start = range.start;
            for (i, pixel) in self.edge[range].iter().enumerate() {
                let fg = if start + i < end { key.0 } else { key.1 };
                self.pixels
                    .add(pixel.index as usize)
                    .write(premultiplied(fg, pixel.alpha));
            }
            self.last = Some(key);
        }
        let r = p.g.rect(x, y, w, h);
        self.blit(
            p,
            [r.left, r.top, r.right - r.left, r.bottom - r.top],
            [0, 0, self.side, self.side],
        );
    }

    pub(super) unsafe fn plate(&self, p: &Pen, [x, y, w, h]: Rect) {
        if high_contrast() {
            p.fill(x, y, w, h, crate::view::theme().base);
            return;
        }
        let r = p.g.rect(x, y, w, h);
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        if width <= height + 1 {
            self.blit(p, [r.left, r.top, width, height], [0, self.side, CAP, CAP]);
        } else {
            let half = height / 2;
            self.blit(
                p,
                [r.left, r.top, half, height],
                [0, self.side, CAP / 2, CAP],
            );
            self.blit(
                p,
                [r.left + half, r.top, width - 2 * half, height],
                [CAP / 2, self.side, 1, CAP],
            );
            self.blit(
                p,
                [r.right - half, r.top, half, height],
                [CAP / 2, self.side, CAP / 2, CAP],
            );
        }
    }
}

pub(super) unsafe fn fallback(p: &Pen, [x, y, w, h]: Rect, color: u32) {
    let r = p.g.rect(x, y, w, h);
    let pen = SelectObject(p.dc, GetStockObject(NULL_PEN));
    let brush = SelectObject(p.dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(p.dc, crate::gdi::rgb(color));
    Ellipse(p.dc, r.left, r.top, r.right, r.bottom);
    SelectObject(p.dc, brush);
    SelectObject(p.dc, pen);
}

pub(super) unsafe fn video(
    p: &Pen,
    rect: Rect,
    progress: f64,
    ink: u32,
    track: u32,
    controls: impl FnOnce(&Ring),
) -> bool {
    let side = p.g.s(rect[2].min(rect[3])).clamp(CAP, 640);
    RING.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_none_or(|s| s.side != side) {
            *slot = Ring::new(p.dc, side);
        }
        let Some(ring) = slot.as_mut() else {
            return false;
        };
        ring.paint(p, rect, progress, ink, track);
        controls(ring);
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waveform_downsampling_keeps_the_loudest_transient_and_uses_real_samples() {
        let data = [0, 31, 2, 4, 0, 3, 7, 9, 16, 5];
        assert_eq!(
            (0..3).map(|i| peak(&data, i, 3)).collect::<Vec<_>>(),
            [31, 4, 16]
        );
        assert_eq!(
            (0..6).map(|i| peak(&[3, 12], i, 6)).collect::<Vec<_>>(),
            [3, 3, 3, 12, 12, 12]
        );
    }
}
