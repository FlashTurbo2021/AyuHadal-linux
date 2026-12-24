//! One reusable, bounded texture. The clock stops when the window is inactive.
use crate::{
    gdi::Geo,
    model::{BOTTOM, HEAD},
    wall,
};
use std::cell::RefCell;
use std::time::Instant;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

#[derive(Default)]
pub struct Frame {
    pixels: Vec<u32>,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    dw: i32,
    dh: i32,
    stamp: Option<(u8, u32)>,
    shapes: RefCell<Vec<(RECT, i32, u32)>>,
}
impl Frame {
    pub fn release(&mut self) {
        *self = Self::default();
    }
    pub fn update(&mut self, g: Geo, kind: u8, t: f32) {
        let area = g.rect(
            g.side,
            HEAD,
            g.w - g.side + 1,
            g.h - HEAD - BOTTOM - g.extra,
        );
        let dw = (area.right - area.left).max(1);
        let dh = (area.bottom - area.top).max(1);
        self.x = area.left;
        self.y = area.top;
        self.dw = dw;
        self.dh = dh;
        let w = dw.min(1152);
        let h = dh.min(820);
        let stamp = Some((kind, t.to_bits()));
        if self.w == w && self.h == h && self.stamp == stamp {
            return;
        }
        self.w = w;
        self.h = h;
        self.stamp = stamp;
        let len = (w * h) as usize;
        if self.pixels.capacity() < len || self.pixels.capacity() > len * 2 {
            self.pixels = vec![0; len];
        } else {
            self.pixels.resize(len, 0);
        }
        wall::render(&mut self.pixels, w as usize, h as usize, t, kind);
    }
    pub unsafe fn paint(&self, dc: HDC) {
        self.shapes.borrow_mut().clear();
        self.blit(dc);
    }
    pub fn remember(&self, b: RECT, r: i32, c: u32) {
        self.shapes.borrow_mut().push((b, r, c));
    }
    // Keep existing message pixels and glyphs on screen between WM_PAINT events.
    // Only the background and corners need new samples. For scaled surfaces,
    // fall back to the full renderer so that text always stays at native DPI.
    pub unsafe fn animate(&mut self, dc: HDC, g: Geo, kind: u8, t: f32) -> bool {
        let a = area(g);
        if self.w != self.dw
            || self.h != self.dh
            || self.x != a.left
            || self.y != a.top
            || self.w != a.right - a.left
            || self.h != a.bottom - a.top
            || self.shapes.get_mut().is_empty()
        {
            return false;
        }
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        self.update(g, kind, t);
        for &(b, r, c) in self.shapes.get_mut().iter() {
            ExcludeClipRect(dc, b.left + r, b.top, b.right - r, b.bottom);
            ExcludeClipRect(dc, b.left, b.top + r, b.right, b.bottom - r);
            for j in 0..r {
                for i in 0..r {
                    let dx = 2 * (r - i) - 1;
                    let dy = 2 * (r - j) - 1;
                    let dd = dx * dx + dy * dy;
                    if dd > (2 * r + 1).pow(2) {
                        continue;
                    }
                    let coverage = if dd < (2 * r - 1).pow(2) {
                        1.0
                    } else {
                        ((2 * r + 1) as f32 - (dd as f32).sqrt()) * 0.5
                    };
                    for y in [b.top + j - self.y, b.bottom - 1 - j - self.y] {
                        if !(0..self.h).contains(&y) {
                            continue;
                        }
                        for x in [b.left + i - self.x, b.right - 1 - i - self.x] {
                            if !(0..self.w).contains(&x) {
                                continue;
                            }
                            let pixel = &mut self.pixels[(y * self.w + x) as usize];
                            // Foreground and wallpaper share the same neutral palette.
                            let lo = (*pixel & 255) as f32;
                            *pixel =
                                ((lo + ((c & 255) as f32 - lo) * coverage + 0.5) as u32) * 0x10101;
                        }
                    }
                }
            }
        }
        self.blit(dc);
        self.stamp = None;
        RestoreDC(dc, saved);
        true
    }
    unsafe fn blit(&self, dc: HDC) {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = self.w;
        info.bmiHeader.biHeight = -self.h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let scaled = self.dw != self.w || self.dh != self.h;
        if scaled {
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
        }
        StretchDIBits(
            dc,
            self.x,
            self.y,
            self.dw,
            self.dh,
            0,
            0,
            self.w,
            self.h,
            self.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    pub fn color(&self, x: i32, y: i32) -> u32 {
        let cx = ((x - self.x) * self.w / self.dw).clamp(0, self.w - 1);
        let cy = ((y - self.y) * self.h / self.dh).clamp(0, self.h - 1);
        self.pixels[(cy * self.w + cx) as usize]
    }
}
#[derive(Default)]
pub struct Clock {
    pub time: f32,
    pub last: Option<Instant>,
    pub ticks: usize,
}
impl Clock {
    pub fn advance(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last.replace(now) {
            self.time += (now - last).as_secs_f32().min(0.2);
        }
        self.ticks += 1;
    }
}
pub fn area(g: Geo) -> RECT {
    g.rect(
        g.side,
        HEAD,
        g.w - g.side + 1,
        g.h - HEAD - BOTTOM - g.extra,
    )
}
