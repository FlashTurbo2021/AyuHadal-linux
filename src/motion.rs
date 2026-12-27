//! Native-size wallpaper surfaces. The clock stops when the window is inactive.
use crate::{
    gdi::Geo,
    model::{BOTTOM, HEAD},
    prefs_bundle::Personalization,
    wall,
};
use std::cell::RefCell;
use std::time::Instant;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    kind: u8,
    time: Option<u32>,
    speed: u16,
    intensity: u16,
}

#[derive(Default)]
pub struct Frame {
    pixels: Vec<u32>,
    bands: Option<wall::Bands>,
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    dw: i32,
    dh: i32,
    stamp: Option<Stamp>,
    tiled: bool,
    shapes: RefCell<Vec<(RECT, i32, u32)>>,
    mask_valid: std::cell::Cell<bool>,
}
impl Frame {
    pub fn release(&mut self) {
        *self = Self::default();
    }
    #[cfg(test)]
    pub fn update(&mut self, g: Geo, kind: u8, t: f32) {
        self.update_area(area(g), g.dpi, kind, t)
    }
    #[cfg(test)]
    fn update_area(&mut self, area: RECT, dpi: i32, kind: u8, t: f32) {
        self.update_styled(area, dpi, kind, Some(t), Personalization::default())
    }
    pub fn update_styled(
        &mut self,
        area: RECT,
        dpi: i32,
        kind: u8,
        time: Option<f32>,
        style: Personalization,
    ) {
        if self.x != area.left
            || self.y != area.top
            || self.dw != area.right - area.left
            || self.dh != area.bottom - area.top
        {
            self.mask_valid.set(false);
            self.shapes.get_mut().clear();
        }
        let dw = (area.right - area.left).max(1);
        let dh = (area.bottom - area.top).max(1);
        self.x = area.left;
        self.y = area.top;
        self.dw = dw;
        self.dh = dh;
        // A still has no time or speed in its cache key. Repeated patterns
        // depend on DPI. All other scenes follow the physical chat bounds.
        let time = time.filter(|_| {
            wall::animated(kind) && style.wallpaper_animated && style.wallpaper_intensity > 0
        });
        let tile = wall::tile_size(kind, dpi);
        self.tiled = tile.is_some();
        let (w, h) = tile.unwrap_or_else(|| wall::scene_size(dw, dh, time.is_some()));
        let speed = if time.is_some() {
            style.wallpaper_speed
        } else {
            100
        };
        let intensity = style.wallpaper_intensity;
        let stamp = Some(Stamp {
            kind,
            time: time.map(f32::to_bits),
            speed,
            intensity,
        });
        if self.w == w && self.h == h && self.stamp == stamp {
            return;
        }
        self.w = w;
        self.h = h;
        self.stamp = stamp;
        let len = w as usize * h as usize;
        if !self.tiled && len > wall::DIRECT_PIXELS {
            self.pixels = Vec::new();
            self.bands.get_or_insert_with(Default::default).reset(
                w as usize,
                h as usize,
                time.unwrap_or(0.),
                kind,
                speed,
                intensity,
            );
            return;
        }
        self.bands = None;
        if self.pixels.capacity() < len || self.pixels.capacity() > len * 2 {
            self.pixels = vec![0; len];
        } else {
            self.pixels.resize(len, 0);
        }
        wall::render_with(
            &mut self.pixels,
            w as usize,
            h as usize,
            time.unwrap_or(0.),
            kind,
            speed,
            intensity,
        );
    }
    pub unsafe fn paint(&self, dc: HDC) {
        self.shapes.borrow_mut().clear();
        self.mask_valid
            .set(self.stamp.is_some_and(|s| s.time.is_some()));
        self.blit(dc);
    }
    pub fn remember(&self, b: RECT, r: i32, c: u32) {
        if self.mask_valid.get() {
            self.shapes
                .borrow_mut()
                .push((b, r, crate::visual_system::resolve(c)));
        }
    }
    // Keep existing message pixels and glyphs on screen between WM_PAINT events.
    // Only the background and corners need new samples.
    #[cfg(test)]
    pub unsafe fn animate(&mut self, dc: HDC, g: Geo, kind: u8, t: f32) -> bool {
        self.animate_area(dc, area(g), g.dpi, kind, t)
    }
    #[cfg(test)]
    unsafe fn animate_area(&mut self, dc: HDC, a: RECT, dpi: i32, kind: u8, t: f32) -> bool {
        self.animate_styled(dc, a, dpi, kind, t, Personalization::default())
    }
    pub unsafe fn animate_styled(
        &mut self,
        dc: HDC,
        a: RECT,
        dpi: i32,
        kind: u8,
        t: f32,
        style: Personalization,
    ) -> bool {
        if !style.wallpaper_animated
            || style.wallpaper_intensity == 0
            || !wall::animated(kind)
            || !self.mask_valid.get()
            || self.x != a.left
            || self.y != a.top
            || self.dw != a.right - a.left
            || self.dh != a.bottom - a.top
        {
            return false;
        }
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        self.update_styled(a, dpi, kind, Some(t), style);
        IntersectClipRect(dc, a.left, a.top, a.right, a.bottom);
        if let Some(bands) = &self.bands {
            let mut ok = true;
            bands.stream(|top, rows, pixels| {
                let y = self.y + top as i32;
                let strip = RECT {
                    top: y,
                    bottom: y + rows as i32,
                    ..a
                };
                if !ok || RectVisible(dc, &strip) == 0 {
                    return;
                }
                let clip = SaveDC(dc);
                if clip == 0 {
                    ok = false;
                    return;
                }
                for &(b, _, _) in self.shapes.borrow().iter() {
                    if b.top < strip.bottom && b.bottom > strip.top {
                        ExcludeClipRect(dc, b.left, b.top, b.right, b.bottom);
                    }
                }
                if RectVisible(dc, &strip) != 0 {
                    ok = self.transfer(dc, y, rows, pixels);
                }
                RestoreDC(dc, clip);
                self.corners(dc, strip, |x, py| {
                    pixels[((py - y) * self.w + x - self.x) as usize]
                });
            });
            RestoreDC(dc, saved);
            return ok;
        }
        for &(b, _, _) in self.shapes.get_mut().iter() {
            ExcludeClipRect(dc, b.left, b.top, b.right, b.bottom);
        }
        self.blit(dc);
        RestoreDC(dc, saved);
        let saved = SaveDC(dc);
        if saved == 0 {
            return true;
        }
        IntersectClipRect(dc, a.left, a.top, a.right, a.bottom);
        self.corners(dc, a, |x, y| self.color(x, y));
        RestoreDC(dc, saved);
        true
    }
    unsafe fn corners(&self, dc: HDC, a: RECT, mut color: impl FnMut(i32, i32) -> u32) {
        let shapes = self.shapes.borrow();
        // A corner row is at most 96 device pixels (Pen::pill's bound).
        // Batch contiguous spans into one native DIB call, avoiding thousands
        // of SetPixelV calls per frame while retaining exact clipping/mixing.
        let mut tile = [0u32; 96];
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biHeight = -1;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        for &(b, r, c) in shapes.iter() {
            if r == 0 || b.top >= a.bottom || b.bottom <= a.top {
                continue;
            }
            debug_assert!(r <= 96);
            for j in 0..r {
                let dy = 2 * (r - j) - 1;
                for y in [b.top + j, b.bottom - 1 - j] {
                    if y < a.top || y >= a.bottom {
                        continue;
                    }
                    for right in [false, true] {
                        let x0 = if right { b.right - r } else { b.left };
                        let mut run = 0usize;
                        let mut start = 0i32;
                        let mut flush = |start: i32, run: usize, tile: &[u32; 96]| {
                            if run == 0 {
                                return;
                            }
                            info.bmiHeader.biWidth = run as i32;
                            if StretchDIBits(
                                dc,
                                start,
                                y,
                                run as i32,
                                1,
                                0,
                                0,
                                run as i32,
                                1,
                                tile.as_ptr().cast(),
                                &info,
                                DIB_RGB_COLORS,
                                SRCCOPY,
                            ) <= 0
                            {
                                for (i, pixel) in tile[..run].iter().enumerate() {
                                    SetPixelV(dc, start + i as i32, y, pixel.swap_bytes() >> 8);
                                }
                            }
                        };
                        for col in 0..r {
                            let x = x0 + col;
                            let i = if right { r - 1 - col } else { col };
                            let dx = 2 * (r - i) - 1;
                            let dd = dx * dx + dy * dy;
                            if dd < (2 * r - 1).pow(2)
                                || x < a.left
                                || x >= a.right
                                || shapes.iter().any(|(other, _, _)| {
                                    (other.left != b.left
                                        || other.top != b.top
                                        || other.right != b.right
                                        || other.bottom != b.bottom)
                                        && x >= other.left
                                        && x < other.right
                                        && y >= other.top
                                        && y < other.bottom
                                })
                            {
                                flush(start, run, &tile);
                                run = 0;
                                continue;
                            }
                            let coverage = if dd > (2 * r + 1).pow(2) {
                                0.0
                            } else {
                                ((2 * r + 1) as f32 - (dd as f32).sqrt()) * 0.5
                            };
                            let bg = color(x, y);
                            let mix = |shift: u32| {
                                let lo = ((bg >> shift) & 255) as f32;
                                let hi = ((c >> shift) & 255) as f32;
                                ((lo + (hi - lo) * coverage + 0.5) as u32) << shift
                            };
                            if run == 0 {
                                start = x;
                            }
                            tile[run] = mix(16) | mix(8) | mix(0);
                            run += 1;
                        }
                        flush(start, run, &tile);
                    }
                }
            }
        }
    }
    unsafe fn transfer(&self, dc: HDC, y: i32, rows: usize, pixels: &[u32]) -> bool {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = self.w;
        info.bmiHeader.biHeight = -(rows as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        SetDIBitsToDevice(
            dc,
            self.x,
            y,
            self.w as u32,
            rows as u32,
            0,
            0,
            0,
            rows as u32,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        ) != 0
    }
    unsafe fn blit(&self, dc: HDC) {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = self.w;
        info.bmiHeader.biHeight = -self.h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        if let Some(bands) = &self.bands {
            bands.show(
                |top, rows| {
                    let y = self.y + top as i32;
                    RectVisible(
                        dc,
                        &RECT {
                            left: self.x,
                            top: y,
                            right: self.x + self.w,
                            bottom: y + rows as i32,
                        },
                    ) != 0
                },
                |top, rows, pixels| {
                    self.transfer(dc, self.y + top as i32, rows, pixels);
                },
            );
            return;
        }
        if self.tiled {
            // Stagger alternating rows by half a repeat. Clip whole 1:1 DIB
            // copies, preserving the caller's dirty region and viewport origin.
            let saved = SaveDC(dc);
            let (right, bottom) = (self.x + self.dw, self.y + self.dh);
            if saved == 0 || IntersectClipRect(dc, self.x, self.y, right, bottom) == 0 {
                if saved != 0 {
                    RestoreDC(dc, saved);
                }
                // Never let an unclipped repeat overwrite neighbouring panels.
                return;
            }
            for y in (self.y..bottom).step_by(self.h as usize) {
                let left = self.x - self.row_shift(y);
                for x in (left..right).step_by(self.w as usize) {
                    let r = RECT {
                        left: x,
                        top: y,
                        right: x + self.w,
                        bottom: y + self.h,
                    };
                    if RectVisible(dc, &r) != 0 {
                        StretchDIBits(
                            dc,
                            x,
                            y,
                            self.w,
                            self.h,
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
                }
            }
            RestoreDC(dc, saved);
            return;
        }
        debug_assert_eq!((self.w, self.h), (self.dw, self.dh));
        self.transfer(dc, self.y, self.h as usize, &self.pixels);
    }
    fn row_shift(&self, y: i32) -> i32 {
        ((y - self.y).div_euclid(self.h) & 1) * (self.w / 2)
    }
    pub fn color(&self, x: i32, y: i32) -> u32 {
        if self.tiled {
            let cx = (x - self.x + self.row_shift(y)).rem_euclid(self.w);
            let cy = (y - self.y).rem_euclid(self.h);
            return self.pixels[(cy * self.w + cx) as usize];
        }
        let cx = (x - self.x).clamp(0, self.w - 1);
        let cy = (y - self.y).clamp(0, self.h - 1);
        if let Some(bands) = &self.bands {
            return bands.color(cx as usize, cy as usize);
        }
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

#[cfg(test)]
mod tests{
 use super::*;use crate::gdi::{Fonts,Pen};
 struct Canvas{dc:HDC,bmp:HBITMAP,old:HGDIOBJ,bits:*mut u32,w:i32,h:i32}
 impl Canvas{unsafe fn new(screen:HDC,w:i32,h:i32)->Self{let dc=CreateCompatibleDC(screen);let mut bi:BITMAPINFO=std::mem::zeroed();bi.bmiHeader.biSize=size_of::<BITMAPINFOHEADER>()as u32;bi.bmiHeader.biWidth=w;bi.bmiHeader.biHeight=-h;bi.bmiHeader.biPlanes=1;bi.bmiHeader.biBitCount=32;let mut bits=std::ptr::null_mut();let bmp=CreateDIBSection(screen,&bi,DIB_RGB_COLORS,&mut bits,std::ptr::null_mut(),0);assert!(!dc.is_null()&&!bmp.is_null()&&!bits.is_null());let old=SelectObject(dc,bmp);Self{dc,bmp,old,bits:bits.cast(),w,h}}
 unsafe fn pixels(&self)->Vec<u32>{GdiFlush();std::slice::from_raw_parts(self.bits,(self.w*self.h)as usize).iter().map(|p|p&0x00ff_ffff).collect()}}
 impl Drop for Canvas{fn drop(&mut self){unsafe{SelectObject(self.dc,self.old);DeleteObject(self.bmp);DeleteDC(self.dc);}}}
 #[test]
 fn wallpaper_cache_keeps_static_repeats_and_reacts_to_style_changes() {
    let mut frame=Frame::default();
    let mut style=Personalization::default();
    let rect=RECT{left:10,top:4,right:302,bottom:175};
    for kind in [wall::DEPTH,10,15]{
        style.wallpaper_animated=false;
        frame.update_styled(rect,96,kind,Some(3.),style);
        let marker=0xff12_3456;
        frame.pixels[0]=marker;
        style.wallpaper_speed=125;
        frame.update_styled(rect,96,kind,Some(21.),style);
        assert_eq!(frame.color(rect.left,rect.top),marker);
        assert_eq!(frame.color(rect.left-frame.w/2,rect.top+frame.h),marker);
        style.wallpaper_intensity=75;
        frame.update_styled(rect,96,kind,Some(21.),style);
        assert_ne!(frame.pixels[0],marker);
        style=Personalization::default();
    }
    style.wallpaper_animated=false;
    frame.update_styled(rect,96,1,Some(2.),style);
    frame.pixels[0]=0xff12_3456;
    frame.update_styled(rect,96,1,Some(12.),style);
    assert_eq!(frame.pixels[0],0xff12_3456);
    style.wallpaper_animated=true;
    frame.update_styled(rect,96,1,Some(12.),style);
    assert_ne!(frame.pixels[0],0xff12_3456);
    frame.pixels[0]=0xff12_3456;
    style.wallpaper_speed=200;
    frame.update_styled(rect,96,1,Some(12.),style);
    assert_ne!(frame.pixels[0],0xff12_3456);
 }
 #[test]
 fn every_design_can_switch_motion_without_changing_the_wallpaper() {
    let area=RECT{left:0,top:0,right:377,bottom:227};
    let mut frame=Frame::default();
    let live=Personalization::default();
    let still=Personalization{wallpaper_animated:false,..live};
    for kind in 1..=wall::MAX_WALLPAPER {
        frame.update_styled(area,96,kind,Some(0.),live);
        let reference=frame.pixels.clone();
        frame.update_styled(area,96,kind,Some(3.2),live);
        assert!(reference!=frame.pixels,"no motion in {}",wall::name(kind));
        frame.update_styled(area,96,kind,Some(3.2),still);
        assert!(reference==frame.pixels,"still frame mismatch in {}",wall::name(kind));
        assert_eq!(frame.stamp.unwrap().time,None);
        frame.pixels[0]=0xff00ff;
        frame.update_styled(area,96,kind,Some(43.2),still);
        assert_eq!(frame.pixels[0],0xff00ff);
        frame.update_styled(area,96,kind,None,live);
        assert_eq!(frame.pixels[0],0xff00ff);
    }
    let large=RECT{left:0,top:0,right:3840,bottom:2160};
    frame.update_styled(large,144,1,Some(0.),still);
    assert_eq!((frame.w,frame.h),(3840,2160));
    assert!(frame.pixels.is_empty()&&frame.bands.is_some());
    frame.update_styled(large,192,1,Some(0.),live);
    assert_eq!((frame.w,frame.h),(3840,2160));
    assert!(frame.pixels.is_empty()&&frame.bands.is_some());
    frame.update_styled(area,96,1,Some(1.),live);
    assert!(frame.bands.is_none());
    assert_eq!(frame.pixels.len(),377*227);
 }
 #[test]
 fn depth_reuses_one_bounded_repeat_until_dpi_changes() {
    let mut frame = Frame::default();
    let mut rect = RECT { left: 47, top: 81, right: 350, bottom: 233 };
    let still=Personalization{wallpaper_animated:false,..Default::default()};
    frame.update_styled(rect,96,wall::DEPTH,Some(0.),still);
    assert_eq!((frame.w, frame.h), (576, 384));
    // A sentinel distinguishes a true cache hit from an identical reraster.
    frame.pixels[0] = 0xff00ff;
    rect.right = 4013;
    rect.bottom = 2171;
    frame.update_styled(rect,96,wall::DEPTH,Some(30.),still);
    assert_eq!(frame.color(rect.left, rect.top), 0xff00ff);
    frame.update_styled(rect,192,wall::DEPTH,Some(30.),still);
    assert_ne!(frame.color(rect.left, rect.top), 0xff00ff);
    assert_eq!((frame.w, frame.h), (1152, 768));
    assert!(frame.pixels.len() <= 1152 * 820);
    assert_eq!(wall::depth::size(384), (frame.w, frame.h));
    frame.release();
    assert!(frame.pixels.is_empty());
 }

 #[test]
 fn depth_native_blits_match_corner_samples_across_staggered_seams() {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        assert!(!screen.is_null());
        for dpi in [96, 120, 144, 168, 192] {
            let (tw, th) = wall::depth::size(dpi);
            let (w, h) = (tw + 137, th + 155);
            let canvas = Canvas::new(screen, w, h);
            let mut frame = Frame::default();
            let area = RECT { left: 31, top: 15, right: w - 24, bottom: h - 17 };
            let still=Personalization{wallpaper_animated:false,..Default::default()};
            frame.update_styled(area,dpi,wall::DEPTH,Some(0.),still);
            assert_ne!(PatBlt(canvas.dc, 0, 0, w, h, WHITENESS), 0);
            let clip = SaveDC(canvas.dc);
            IntersectClipRect(canvas.dc, 0, 25, w, h);
            frame.paint(canvas.dc);
            RestoreDC(canvas.dc, clip);
            let pixels = canvas.pixels();
            for y in (0..h).step_by(17).chain([15, 24, 25, th+14, th+15, th+16, h-18, h-17]) {
                for x in 0..w {
                    let expected = if (31..area.right).contains(&x) && (25..area.bottom).contains(&y) {
                        frame.color(x, y)
                    } else { 0xffffff };
                    assert_eq!(pixels[(y*w+x) as usize], expected, "at {x},{y} {dpi} dpi");
                }
            }
            frame.remember(area, 10, 0xabcdef);
            assert!(frame.shapes.borrow().is_empty());
            assert!(!frame.animate_area(canvas.dc, area, dpi, wall::DEPTH, 5.));
            // Turning motion back on uses the same repeat and excludes foreground.
            frame.update_area(area,dpi,wall::DEPTH,0.);
            frame.paint(canvas.dc);
            let card = RECT{left:60,top:60,right:260,bottom:141};
            frame.remember(card,0,0xabcdef);
            PatBlt(canvas.dc,card.left,card.top,200,81,WHITENESS);
            assert!(frame.animate_area(canvas.dc,area,dpi,wall::DEPTH,5.));
            let live=canvas.pixels();
            for y in (area.top..area.bottom).step_by(13) {
                for x in (area.left..area.right).step_by(9) {
                    let expected=if (card.left..card.right).contains(&x) && (card.top..card.bottom).contains(&y){0xffffff}else{frame.color(x,y)};
                    assert_eq!(live[(y*w+x) as usize],expected,"live tile at {x},{y}, {dpi} dpi");
                }
            }
        }
        ReleaseDC(std::ptr::null_mut(), screen);
    }
 }
 #[test]fn scaled_wallpaper_direct_frame_matches_forced_full_reference(){unsafe{
  let screen=GetDC(std::ptr::null_mut());assert!(!screen.is_null());
  for (w,h,dpi) in [(900,580,96),(1800,1050,144),(2300,1300,192)]{
   let a=Canvas::new(screen,w,h);let b=Canvas::new(screen,w,h);let geo=Geo::from_pixels(w,h,dpi);let region=RECT{left:0,top:0,right:w,bottom:h};let fonts=Fonts::new(dpi);let mut first=Frame::default();let mut reference=Frame::default();
   let draw=|dc:HDC,frame:&Frame|{frame.paint(dc);let p=Pen{dc,g:geo,fonts:&fonts,underlay:Some(frame)};p.pill(30,40,220,95,14,0x363636,0x141414);p.pill(290,180,260,95,14,0x505050,0x141414);p.pill(580,164,203,72,16,0x505050,0x141414);};
   first.update_area(region,dpi,1,0.);draw(a.dc,&first);let old=a.pixels();
   assert!(first.animate_area(a.dc,region,dpi,1,1.2));reference.update_area(region,dpi,1,1.2);draw(b.dc,&reference);
   let direct=a.pixels();let full=b.pixels();let changed=old.iter().zip(&direct).filter(|(a,b)|a!=b).count();assert!(changed>100);
   let differences=direct.iter().zip(&full).filter(|(a,b)|a!=b).count();assert_eq!(differences,0,"scaled direct vs forced-full at {w}x{h}, DPI {dpi}; first difference {:?}",direct.iter().zip(&full).position(|(a,b)|a!=b));
  }
  ReleaseDC(std::ptr::null_mut(),screen);
 }}
}
