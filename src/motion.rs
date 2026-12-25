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
    mask_valid:std::cell::Cell<bool>,
}
impl Frame {
    pub fn release(&mut self) {
        *self = Self::default();
    }
    #[cfg(test)]pub fn update(&mut self,g:Geo,kind:u8,t:f32){self.update_area(area(g),kind,t)}
    pub fn update_area(&mut self,area:RECT,kind:u8,t:f32){
        if self.x!=area.left||self.y!=area.top||self.dw!=area.right-area.left||self.dh!=area.bottom-area.top{self.mask_valid.set(false);self.shapes.get_mut().clear();}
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
        self.shapes.borrow_mut().clear();self.mask_valid.set(true);
        self.blit(dc);
    }
    pub fn remember(&self, b: RECT, r: i32, c: u32) {
        self.shapes.borrow_mut().push((b, r, c));
    }
    // Keep existing message pixels and glyphs on screen between WM_PAINT events.
    // Only the background and corners need new samples. For scaled surfaces,
    // fall back to the full renderer so that text always stays at native DPI.
    #[cfg(test)]pub unsafe fn animate(&mut self,dc:HDC,g:Geo,kind:u8,t:f32)->bool{self.animate_area(dc,area(g),kind,t)}
    pub unsafe fn animate_area(&mut self,dc:HDC,a:RECT,kind:u8,t:f32)->bool{
        if !self.mask_valid.get()||self.x!=a.left||self.y!=a.top||self.dw!=a.right-a.left||self.dh!=a.bottom-a.top{return false}
        let saved=SaveDC(dc);if saved==0{return false}self.update_area(a,kind,t);IntersectClipRect(dc,a.left,a.top,a.right,a.bottom);
        for &(b,_,_) in self.shapes.get_mut().iter(){ExcludeClipRect(dc,b.left,b.top,b.right,b.bottom);}self.blit(dc);RestoreDC(dc,saved);
        let saved=SaveDC(dc);if saved==0{return true}IntersectClipRect(dc,a.left,a.top,a.right,a.bottom);
        let shapes=self.shapes.borrow();
        // A corner row is at most 96 device pixels (Pen::pill's bound).
        // Batch contiguous spans into one native DIB call, avoiding thousands
        // of SetPixelV calls per frame while retaining exact clipping/mixing.
        let mut tile=[0u32;96];
        let mut info:BITMAPINFO=std::mem::zeroed();info.bmiHeader.biSize=40;info.bmiHeader.biHeight=-1;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;
        for &(b,r,c) in shapes.iter(){
            if r==0{continue}
            debug_assert!(r<=96);
            for j in 0..r{
                let dy=2*(r-j)-1;
                for y in [b.top+j,b.bottom-1-j]{
                    if y<a.top||y>=a.bottom{continue}
                    for right in [false,true]{
                        let x0=if right{b.right-r}else{b.left};
                        let mut run=0usize;let mut start=0i32;
                        let mut flush=|start:i32,run:usize,tile:&[u32;96]|{
                            if run==0{return}
                            info.bmiHeader.biWidth=run as i32;
                            if StretchDIBits(dc,start,y,run as i32,1,0,0,run as i32,1,tile.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)<=0{
                                for (i,pixel) in tile[..run].iter().enumerate(){SetPixelV(dc,start+i as i32,y,pixel.swap_bytes()>>8);}
                            }
                        };
                        for col in 0..r{
                            let x=x0+col;
                            let i=if right{r-1-col}else{col};
                            let dx=2*(r-i)-1;let dd=dx*dx+dy*dy;
                            if dd<(2*r-1).pow(2)||x<a.left||x>=a.right||shapes.iter().any(|(other,_,_)|(other.left!=b.left||other.top!=b.top||other.right!=b.right||other.bottom!=b.bottom)&&x>=other.left&&x<other.right&&y>=other.top&&y<other.bottom){
                                flush(start,run,&tile);run=0;continue
                            }
                            let coverage=if dd>(2*r+1).pow(2){0.0}else{((2*r+1)as f32-(dd as f32).sqrt())*0.5};
                            let bg=self.color(x,y);let mix=|shift:u32|{let lo=((bg>>shift)&255)as f32;let hi=((c>>shift)&255)as f32;((lo+(hi-lo)*coverage+0.5)as u32)<<shift};
                            if run==0{start=x;}tile[run]=crate::visual_system::resolve(mix(16)|mix(8)|mix(0));run+=1;
                        }
                        flush(start,run,&tile);
                    }
                }
            }
        }
        RestoreDC(dc,saved);true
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

#[cfg(test)]
mod tests{
 use super::*;use crate::gdi::{Fonts,Pen};
 struct Canvas{dc:HDC,bmp:HBITMAP,old:HGDIOBJ,bits:*mut u32,w:i32,h:i32}
 impl Canvas{unsafe fn new(screen:HDC,w:i32,h:i32)->Self{let dc=CreateCompatibleDC(screen);let mut bi:BITMAPINFO=std::mem::zeroed();bi.bmiHeader.biSize=size_of::<BITMAPINFOHEADER>()as u32;bi.bmiHeader.biWidth=w;bi.bmiHeader.biHeight=-h;bi.bmiHeader.biPlanes=1;bi.bmiHeader.biBitCount=32;let mut bits=std::ptr::null_mut();let bmp=CreateDIBSection(screen,&bi,DIB_RGB_COLORS,&mut bits,std::ptr::null_mut(),0);assert!(!dc.is_null()&&!bmp.is_null()&&!bits.is_null());let old=SelectObject(dc,bmp);Self{dc,bmp,old,bits:bits.cast(),w,h}}
 unsafe fn pixels(&self)->Vec<u32>{GdiFlush();std::slice::from_raw_parts(self.bits,(self.w*self.h)as usize).iter().map(|p|p&0x00ff_ffff).collect()}}
 impl Drop for Canvas{fn drop(&mut self){unsafe{SelectObject(self.dc,self.old);DeleteObject(self.bmp);DeleteDC(self.dc);}}}
 #[test]fn scaled_wallpaper_direct_frame_matches_forced_full_reference(){unsafe{
  let screen=GetDC(std::ptr::null_mut());assert!(!screen.is_null());
  for (w,h,dpi) in [(900,580,96),(1800,1050,144),(2300,1300,192)]{
   let a=Canvas::new(screen,w,h);let b=Canvas::new(screen,w,h);let geo=Geo::from_pixels(w,h,dpi);let region=RECT{left:0,top:0,right:w,bottom:h};let fonts=Fonts::new(dpi);let mut first=Frame::default();let mut reference=Frame::default();
   let draw=|dc:HDC,frame:&Frame|{frame.paint(dc);let p=Pen{dc,g:geo,fonts:&fonts,underlay:Some(frame)};p.pill(30,40,220,95,14,0x363636,0x141414);p.pill(290,180,260,95,14,0x505050,0x141414);};
   first.update_area(region,1,0.);draw(a.dc,&first);let old=a.pixels();
   assert!(first.animate_area(a.dc,region,1,1.2));reference.update_area(region,1,1.2);draw(b.dc,&reference);
   let direct=a.pixels();let full=b.pixels();let changed=old.iter().zip(&direct).filter(|(a,b)|a!=b).count();assert!(changed>100);
   let differences=direct.iter().zip(&full).filter(|(a,b)|a!=b).count();assert_eq!(differences,0,"scaled direct vs forced-full at {w}x{h}, DPI {dpi}; first difference {:?}",direct.iter().zip(&full).position(|(a,b)|a!=b));
  }
  ReleaseDC(std::ptr::null_mut(),screen);
 }}
}
