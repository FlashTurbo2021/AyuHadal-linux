//! Small GDI drawing helpers. Logical coordinates use 96 units per inch.
use std::ptr::null_mut;
use windows_sys::{
    core::w,
    Win32::{Foundation::*, Graphics::Gdi::*},
};

pub const BODY: usize = 0;
pub const NAME: usize = 1;
pub const SUB: usize = 2;
pub const SMALL: usize = 3;
pub const TITLE: usize = 4;
pub const BOLD: usize = 5;
pub const ICON: usize = 6;
pub const TINY_ICON: usize = 7;
const SMALL_TIGHT:usize=8;
fn small_face(h:i32,percent:u16)->usize{let logical=((13*i32::from(percent)+50)/100).max(12);if h*4>=logical*5{SMALL}else{SMALL_TIGHT}}

pub(crate) const TEXT_FONTS: [&[u8]; 2] = [
    include_bytes!("../fonts/GoogleSans-Regular.ttf"),
    include_bytes!("../fonts/GoogleSans-SemiBold.ttf"),
];

// These resources are private to the UI process. GDI automatically releases
// their copies at process exit. The stdio MCP server never calls this code.
pub fn text_face() -> *const u16 {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let loaded = READY.get_or_init(|| {
        let mut regular = false;
        for (i, font) in TEXT_FONTS.iter().enumerate() {
            let mut count = 0u32;
            let handle = unsafe {
                AddFontMemResourceEx(
                    font.as_ptr().cast(),
                    font.len() as u32,
                    std::ptr::null(),
                    &raw mut count,
                )
            };
            if i == 0 {
                regular = !handle.is_null() && count > 0;
            }
        }
        regular
    });
    if *loaded {
        w!("Hadal Google Sans")
    } else {
        w!("Google Sans")
    }
}

pub fn rgb(hex: u32) -> COLORREF {
    crate::visual_system::resolve(hex).swap_bytes() >> 8
}
pub fn scale(n: i32, dpi: i32) -> i32 {
    crate::composer_geometry::scale(n,dpi)
}

pub struct Fonts(pub [HFONT; 9]);
impl Fonts {
    pub unsafe fn new(dpi: i32) -> Self {
        crate::ui_bench::gdi_font_set();
        let spec = [
            (16, 400),
            (16, 600),
            (14, 400),
            (13, 400),
            (23, 600),
            (14, 600),
            (18, 400),
            (14, 400),
            (12,400),
        ];
        Self(std::array::from_fn(|i| {
            let (h, weight) = spec[i];
            CreateFontW(
                -scale(if i<ICON||i==SMALL_TIGHT{((h*crate::visual_system::text_scale()as i32+50)/100).max(12)}else{h},dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                if (ICON..=TINY_ICON).contains(&i) {
                    w!("Segoe MDL2 Assets")
                } else {
                    text_face()
                },
            )
        }))
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for &f in &self.0 {
            unsafe {
                DeleteObject(f);
            }
        }
    }
}

#[derive(Copy, Clone)]
pub struct Geo {
    pub extra: i32,
    pub counter: i32,
    pub channel_width: i32,
    pub w: i32,
    pub h: i32,
    pub side: i32,
    pub dpi: i32,
}
impl Geo {
    pub fn from_pixels(px: i32, py: i32, dpi: i32) -> Self {
        let w = (px * 96 + dpi / 2) / dpi;
        let h = (py * 96 + dpi / 2) / dpi;
        Self {
            w,
            h,
            extra: 0,
            counter: 0,
            channel_width: 0,
            side: crate::visual_data::sidebar(w,0),
            dpi,
        }
    }
    pub fn s(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    pub fn unit(&self, n: i32) -> i32 {
        ((n as i64 * 96 + (if n>=0 {self.dpi/2}else{-self.dpi/2}) as i64) / self.dpi as i64) as i32
    }
    // Largest logical origin whose rounded device coordinate is not after
    // this pixel: an exact inverse for half-open drawn rectangles.
    pub fn hit_unit(&self,n:i32)->i32{
        crate::composer_geometry::hit_unit(n,self.dpi)
    }
    pub fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.s(x),
            top: self.s(y),
            right: self.s(x + w),
            bottom: self.s(y + h),
        }
    }
    pub fn search(&self) -> RECT {
        let [x,y,w,h] = crate::sidebar_layout::search_field(*self);
        self.rect(x,y,w,h)
    }
    pub fn axis(&self)->(i32,i32){crate::composer_geometry::axis(self.w,self.side,self.channel_width)}
    pub fn composer(&self)->crate::composer_geometry::Composer{
        let (left,right)=self.axis();
        crate::composer_geometry::Composer::new(right,self.h,left,self.extra)
            .with_counter(self.counter)
            .at_scale(crate::visual_system::text_scale())
    }
    pub fn editor(&self) -> RECT {
        let [x,y,w,h]=self.composer().editor;
        self.rect(x,y,w,h)
    }
}

pub unsafe fn owner_popup(owner:windows_sys::Win32::Foundation::HWND,width:i32,height:i32)->RECT{
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut anchor:RECT=std::mem::zeroed();GetWindowRect(owner,&mut anchor);
    let mut mi:MONITORINFO=std::mem::zeroed();mi.cbSize=std::mem::size_of::<MONITORINFO>()as u32;
    let work=if GetMonitorInfoW(MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST),&mut mi)!=0{mi.rcWork}else{anchor};
    let width=width.min(work.right-work.left).max(1);
    let height=height.min(work.bottom-work.top).max(1);
    let left=(anchor.left+(anchor.right-anchor.left-width)/2).clamp(work.left,(work.right-width).max(work.left));
    let top=(anchor.top+(anchor.bottom-anchor.top-height)/2).clamp(work.top,(work.bottom-height).max(work.top));
    RECT{left,top,right:left+width,bottom:top+height}
}
pub struct Pen<'a> {
    pub dc: HDC,
    pub g: Geo,
    pub fonts: &'a Fonts,
    pub underlay: Option<&'a crate::motion::Frame>,
}
/// A fitting, single-script label needs no paragraph or ellipsis layout.
/// Leave shaping, bidi, combining marks and truncation to DrawTextW.
unsafe fn fitting_label(dc: HDC, area: &RECT, words: &[u16], align: u32, icon: bool) -> bool {
    if !matches!(align, DT_LEFT | DT_RIGHT | DT_CENTER) || GetTextAlign(dc) != 0 {
        return false;
    }
    let simple = if icon {
        matches!(words, [0xe000..=0xf8ff])
    } else {
        words.iter().all(|&c| matches!(c, 0x20..=0x7e | 0xb7 | 0x401 | 0x410..=0x44f | 0x451 | 0x2013 | 0x2014 | 0x2026))
    };
    if !simple || words.is_empty() {
        return false;
    }
    let mut size: SIZE = std::mem::zeroed();
    if GetTextExtentPoint32W(dc, words.as_ptr(), words.len() as i32, &mut size) == 0 {
        return false;
    }
    let spare = area.right - area.left - size.cx;
    if spare < 0 || size.cy <= 0 {
        return false;
    }
    let x = area.left + match align {
        DT_CENTER => spare / 2,
        DT_RIGHT => spare,
        _ => 0,
    };
    let y = area.top + (area.bottom - area.top - size.cy) / 2;
    ExtTextOutW(dc, x, y, ETO_CLIPPED, area, words.as_ptr(), words.len() as u32, std::ptr::null()) != 0
}

const LABEL_UNITS: usize = 96;

// UTF-16 never takes more code units than the UTF-8 byte count. Only long
// strings need a grapheme walk to keep the last displayed cluster intact.
fn label_units(text: &str, buf: &mut [u16; LABEL_UNITS]) -> usize {
    let mut len = 0;
    if text.len() <= buf.len() {
        for unit in text.encode_utf16() { buf[len] = unit; len += 1; }
    } else {
        for g in unicode_segmentation::UnicodeSegmentation::graphemes(text, true) {
            if len + g.encode_utf16().count() > buf.len() { break }
            for unit in g.encode_utf16() { buf[len] = unit; len += 1; }
        }
    }
    len
}

unsafe fn extent(dc: HDC, units: &[u16]) -> i32 {
    let mut size: SIZE = std::mem::zeroed();
    if !units.is_empty() && GetTextExtentPoint32W(dc,units.as_ptr(),units.len() as i32,&mut size) != 0 {
        size.cx.max(0)
    } else { 0 }
}

fn sprite_candidate(text: &str, font: usize) -> bool {
    font < ICON && !crate::visual_system::high_contrast()
        && text.chars().any(|c| c as u32 >= 0x2000 || matches!(c,'©'|'®'))
        && !text.chars().any(|c| matches!(c as u32,0x0590..=0x08ff|0xfb1d..=0xfdff|0xfe70..=0xfeff))
}

/// Measure and draw the identical mix of native glyph runs and transparent
/// emoji sprites. Each item occupies at least one of the 96 UTF-16 slots.
#[inline(never)]
unsafe fn sprite_label(dc: HDC, rect: RECT, text: &str, align: Option<u32>) -> Option<i32> {
    use unicode_segmentation::UnicodeSegmentation;
    #[derive(Copy, Clone, Default)]
    struct Run { start: u8, end: u8, width: i32, asset: Option<crate::emoji_art::Asset> }
    let mut runs = [Run::default(); LABEL_UNITS];
    let mut buf = [0u16; LABEL_UNITS];
    let mut ends = [false; LABEL_UNITS+1];
    let (mut count, mut len, mut start) = (0,0,0);
    let mut shortened = false;
    for cluster in text.graphemes(true) {
        let n = cluster.encode_utf16().count();
        if len+n > buf.len() { shortened = true; break }
        let asset = if cluster.as_bytes()[0] >= 0xe2 || cluster.starts_with(['©','®']) || cluster.contains('\u{20e3}') {
            crate::emoji_art::lookup(cluster)
        } else { None };
        if let Some(asset) = asset {
            if len > start {
                runs[count] = Run { start:start as u8,end:len as u8,width:extent(dc,&buf[start..len]),asset:None };
                count += 1;
            }
            runs[count].asset = Some(asset);
            count += 1;
            len += n;
            start = len;
        } else {
            if cluster.contains(['\n','\r']) { buf[len] = 32; len += 1; }
            else { for unit in cluster.encode_utf16() { buf[len] = unit; len += 1; } }
            ends[len] = true;
        }
    }
    if count == 0 { return None }
    if len > start {
        runs[count] = Run { start:start as u8,end:len as u8,width:extent(dc,&buf[start..len]),asset:None };
        count += 1;
    }
    let mut tm: TEXTMETRICW = std::mem::zeroed();
    if GetTextMetricsW(dc,&mut tm) == 0 { return None }
    let side = (tm.tmHeight-tm.tmInternalLeading).max(10).min(rect.bottom-rect.top);
    if side <= 0 { return None }
    let mut total = 0;
    for piece in &mut runs[..count] {
        if piece.asset.is_some() { piece.width = side+1; }
        total += piece.width;
    }
    let Some(align) = align else { return Some(total) };
    let available = rect.right-rect.left;
    if available <= 0 || RectVisible(dc,&rect) == 0 { return Some(total) }
    let truncated = shortened || total > available;
    let dots = ['…' as u16];
    let ellipsis = if truncated { extent(dc, &dots) } else { 0 };
    let budget = (available-ellipsis).max(0);
    let mut used = 0;
    for (i,piece) in runs[..count].iter_mut().enumerate() {
        if used+piece.width > budget {
            count = i;
            if piece.asset.is_none() && budget > used {
                let start = usize::from(piece.start);
                let mut fit = 0;
                let mut size: SIZE = std::mem::zeroed();
                GetTextExtentExPointW(dc,buf[start..].as_ptr(),i32::from(piece.end-piece.start),
                    budget-used,&mut fit,null_mut(),&mut size);
                let mut end = start+fit.max(0) as usize;
                while end > start && !ends[end] { end-=1; }
                if end > start {
                    piece.end = end as u8;
                    piece.width = extent(dc,&buf[start..end]);
                    used += piece.width;
                    count += 1;
                }
            }
            break
        }
        used += piece.width;
    }
    if ellipsis <= available-used { used += ellipsis; }
    let mut x = rect.left + if align&DT_CENTER!=0 { (available-used)/2 }
        else if align&DT_RIGHT!=0 { available-used } else { 0 };
    let saved = SaveDC(dc);
    if saved == 0 { return None }
    IntersectClipRect(dc,rect.left,rect.top,rect.right,rect.bottom);
    let draw = |x: i32, width: i32, label: &[u16]| {
        DrawTextW(dc,label.as_ptr(),label.len()as i32,&mut RECT{left:x,right:x+width+2,..rect},
            DT_SINGLELINE|DT_VCENTER|DT_NOPREFIX|DT_NOCLIP);
    };
    for piece in &runs[..count] {
        if let Some(asset) = piece.asset {
            let r = RECT { left:x,right:x+piece.width,..rect };
            let _ = crate::emoji_art::draw(dc,r,asset,side,None);
        } else { draw(x,piece.width,&buf[piece.start as usize..piece.end as usize]); }
        x += piece.width;
    }
    if truncated && x+ellipsis <= rect.right { draw(x,ellipsis,&dots); }
    RestoreDC(dc,saved);
    Some(total)
}
fn bounded_radius(b: RECT, r: i32) -> i32 {
    r.min((b.right-b.left)/2).min((b.bottom-b.top)/2).clamp(0,96)
}

/// Shared by native buttons and the canvas. All coordinates here are pixels.
pub(crate) unsafe fn rounded(dc: HDC, b: RECT, radius: i32, c: u32, bg: u32) {
    draw_rounded(dc, b, bounded_radius(b, radius), c, bg, None, None);
}

pub(crate) unsafe fn focused_button(dc: HDC, b: RECT, c: u32, edge: u32, width: i32) {
    let r = bounded_radius(b, (b.bottom - b.top) / 2);
    draw_rounded(dc, b, r, c, crate::visual_system::tone::BASE, None, Some((edge, width)));
}

pub(crate) unsafe fn outlined_field(dc: HDC, b: RECT, radius: i32, edge: u32, width: i32) {
    use crate::visual_system::tone;
    outlined(dc, b, radius, tone::FIELD, tone::BASE, edge, width);
}

pub(crate) unsafe fn outlined(dc: HDC, b: RECT, radius: i32, fill: u32, bg: u32, edge: u32, width: i32) {
    let border = (width > 0).then_some((edge,width));
    draw_rounded(dc, b, bounded_radius(b, radius), fill, bg, None, border);
}

unsafe fn draw_rounded(dc: HDC, b: RECT, r: i32, c: u32, bg: u32, frame: Option<&crate::motion::Frame>, outline: Option<(u32,i32)>) {
    use crate::visual_system::{high_contrast, resolve, tone};
    if b.right <= b.left || b.bottom <= b.top || RectVisible(dc, &b) == 0 { return }
    let fill = resolve(c);
    let back = resolve(bg);
    SetDCBrushColor(dc, fill.swap_bytes() >> 8);
    let brush = GetStockObject(DC_BRUSH);
    if high_contrast() {
        FillRect(dc, &b, brush);
        if fill == back && (c != bg || outline.is_some()) {
            SetDCBrushColor(dc, rgb(if fill == resolve(tone::INK) { tone::BASE } else { tone::INK }));
            FrameRect(dc, &b, brush);
            if outline.is_some() || matches!(c, tone::PICKED | tone::DANGER_CONTAINER | 0x303030 | 0x343434) {
                FrameRect(dc, &RECT{left:b.left+1,top:b.top+1,right:b.right-1,bottom:b.bottom-1}, brush);
            }
        }
        return
    }
    if r == 0 || (frame.is_none() && outline.is_none() && fill == back) {
        FillRect(dc, &b, brush);
        return
    }
    if b.right - b.left > r * 2 {
        FillRect(dc, &RECT { left:b.left+r, right:b.right-r, ..b }, brush);
    }
    if b.bottom - b.top > r * 2 {
        FillRect(dc, &RECT { top:b.top+r, bottom:b.bottom-r, ..b }, brush);
    }
    let (edge, width) = if let Some((edge, width)) = outline {
        let w = width.clamp(1, r);
        SetDCBrushColor(dc, rgb(edge));
        for strip in [
            RECT { left:b.left+r, right:b.right-r, bottom:b.top+w, ..b },
            RECT { left:b.left+r, right:b.right-r, top:b.bottom-w, ..b },
            RECT { top:b.top+r, bottom:b.bottom-r, right:b.left+w, ..b },
            RECT { top:b.top+r, bottom:b.bottom-r, left:b.right-w, ..b },
        ] {
            FillRect(dc, &strip, brush);
        }
        (resolve(edge), w)
    } else { (fill, 0) };
    // Keep common buttons and bubbles within a 4 KiB scratch tile.
    if r <= 32 {
        draw_corners::<1024>(dc, b, r, fill, back, frame, edge, width);
    } else {
        draw_corners::<9216>(dc, b, r, fill, back, frame, edge, width);
    }
}

#[inline(never)]
unsafe fn draw_corners<const N: usize>(dc: HDC, b: RECT, r: i32, fill: u32, back: u32, frame: Option<&crate::motion::Frame>, edge: u32, width: i32) {
    let mut tile = [0u32; N];
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = r;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let inner = (2*r-1).pow(2);
    let outer = (2*r+1).pow(2);
    let solid = (2*(r-width)-1).pow(2);
    let blend = |fg: u32, bg: u32, radius: i32, d: i32| {
        // Resolve endpoints before blending. In light mode intermediate
        // shades are not themselves semantic keys.
        let a = ((2*radius+1) as f32 - (d as f32).sqrt()) * 0.5;
        let mix = |shift: u32| {
            let lo = ((bg >> shift) & 255) as f32;
            let hi = ((fg >> shift) & 255) as f32;
            ((lo + (hi-lo)*a + 0.5) as u32) << shift
        };
        mix(16) | mix(8) | mix(0)
    };
    for (x0, right) in [(b.left, false), (b.right-r, true)] {
        if right && frame.is_none() {
            for row in tile[..(r*r) as usize].chunks_exact_mut(r as usize) { row.reverse(); }
        }
        for (y0, bottom) in [(b.top, false), (b.bottom-r, true)] {
            // A bottom-up DIB is the vertical mirror of the same top-down tile.
            // Animated wallpaper instead samples the actual four backgrounds.
            if frame.is_some() || !right && !bottom {
                for j in 0..r {
                    let dy = 2*(r-j)-1;
                    let y = if bottom { y0+r-j-1 } else { y0+j };
                    for i in 0..r {
                        let dx = 2*(if right { i+1 } else { r-i })-1;
                        let d = dx*dx + dy*dy;
                        let pixel = if d < solid { fill } else if d < inner {
                            if d > (2*(r-width)+1).pow(2) { edge } else { blend(fill,edge,r-width,d) }
                        } else {
                            let bg = frame.map_or(back, |f| f.color(x0+i, y));
                            if d > outer { bg } else { blend(edge,bg,r,d) }
                        };
                        tile[(j*r+i) as usize] = pixel;
                    }
                }
            }
            info.bmiHeader.biHeight = if bottom { r } else { -r };
            crate::ui_bench::gdi_corner_tile();
            StretchDIBits(dc, x0, y0, r, r, 0, 0, r, r, tile.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
        }
    }
}

impl Pen<'_> {
    pub unsafe fn fill(&self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        crate::ui_bench::gdi_fill();
        let color=if crate::visual_system::high_contrast()&&(w==1||h==1){0xffffff}else{c};
        SetDCBrushColor(self.dc, rgb(color));
        FillRect(self.dc, &self.g.rect(x, y, w, h), GetStockObject(DC_BRUSH));
    }
    pub unsafe fn pill(&self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32, bg: u32) {
        let _measure=crate::ui_bench::measure(crate::ui_bench::Phase::Corner);crate::ui_bench::gdi_pill();
        let b = self.g.rect(x, y, w, h);
        let r = bounded_radius(b, self.g.s(r));
        if let Some(frame) = self.underlay {
            frame.remember(b, r, c);
        }
        draw_rounded(self.dc, b, r, c, bg, self.underlay, None);
    }
    /// Measure the actual native face for a compact label. Stack-only, bounded
    /// exactly like text(), so sidebar topics never guess from character count.
    pub unsafe fn label_width(&self,txt:&str,font:usize,h:i32)->i32{
        let actual=if font==SMALL{small_face(h,crate::visual_system::text_scale())}else{font};
        let old=SelectObject(self.dc,self.fonts.0[actual]);
        let measured = if sprite_candidate(txt,font) {
            sprite_label(self.dc,self.g.rect(0,0,1,h),txt,None)
        } else { None };
        let pixels = measured.unwrap_or_else(|| {
            let mut buf=[0u16;LABEL_UNITS];
            let len=label_units(txt,&mut buf);
            extent(self.dc,&buf[..len])
        });
        SelectObject(self.dc,old);
        ((pixels as i64*96+self.g.dpi as i64-1)/self.g.dpi.max(1)as i64)as i32
    }
    pub unsafe fn text(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        txt: &str,
        font: usize,
        c: u32,
        align: u32,
    ) {
        if w < 1 || h < 1 || txt.is_empty() {
            return;
        }
        let actual=if font==SMALL{small_face(h,crate::visual_system::text_scale())}else{font};
        SelectObject(self.dc, self.fonts.0[actual]);
        SetTextColor(self.dc, rgb(c));
        let mut r = self.g.rect(x,y,w,h);
        if RectVisible(self.dc, &r) == 0 { return; }
        if sprite_candidate(txt,font) && sprite_label(self.dc,r,txt,Some(align)).is_some(){return}
        let mut buf = [0u16; LABEL_UNITS];
        let n = label_units(txt,&mut buf);
        if fitting_label(self.dc, &r, &buf[..n], align, matches!(font, ICON | TINY_ICON)) { return; }
        DrawTextW(
            self.dc,
            buf.as_ptr(),
            n as i32,
            &mut r,
            DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | align,
        );
    }
}

/// Retain animation/file interests outside the exact native update region.
pub(crate) fn dirty_intersects(dc:HDC,area:RECT,target:RECT)->bool{
 let r=RECT{left:area.left.max(target.left),top:area.top.max(target.top),right:area.right.min(target.right),bottom:area.bottom.min(target.bottom)};
 r.left<r.right&&r.top<r.bottom&&(dc.is_null()||unsafe{RectVisible(dc,&r)!=0})
}
/// Preserve disjoint dirty regions when drawing into the scratch DC. BeginPaint
/// has a native system region and may additionally have an application clip;
/// the bounding rcPaint alone is not enough to decide which panels changed.
unsafe fn mirror_clip(target:HDC,mem:HDC,area:RECT){
    let sys=CreateRectRgn(0,0,0,0);let clip=CreateRectRgn(0,0,0,0);if sys.is_null()||clip.is_null(){if !sys.is_null(){DeleteObject(sys);}if !clip.is_null(){DeleteObject(clip);}return}
    let mut origin:POINT=std::mem::zeroed();let has_sys=GetRandomRgn(target,sys,4)==1&&GetDCOrgEx(target,&mut origin)!=0; // SYSRGN, screen coordinates
    let has_clip=GetClipRgn(target,clip)==1; // device coordinates
    if has_sys || has_clip {
        // GetClipRgn returns device coordinates. A nested buffered drawing
        // context (for example a menu preview) can have a shifted viewport.
        let mut start = POINT { x:area.left, y:area.top };
        LPtoDP(target, &mut start, 1);
        let region = if has_sys {
            OffsetRgn(sys, -origin.x, -origin.y);
            if has_clip { CombineRgn(sys,sys,clip,RGN_AND); }
            sys
        } else { clip };
        OffsetRgn(region, -start.x, -start.y);
        ExtSelectClipRgn(mem, region, RGN_AND);
    }
    DeleteObject(sys);DeleteObject(clip);
}
/// Reused main-window scratch raster, initialized from destination for every
/// dirty paint and bounded to 32MiB. Native clip is still authoritative.
#[derive(Default)]pub struct BackBuffer{dc:HDC,bitmap:HBITMAP,original:HGDIOBJ,width:i32,height:i32,device:[i32;3]}
impl Drop for BackBuffer{fn drop(&mut self){unsafe{self.release()}}}
impl BackBuffer{
 pub unsafe fn release(&mut self){if !self.dc.is_null()&&!self.original.is_null(){SelectObject(self.dc,self.original);}if !self.bitmap.is_null(){DeleteObject(self.bitmap);}if !self.dc.is_null(){DeleteDC(self.dc);}self.dc=null_mut();self.bitmap=null_mut();self.original=null_mut();self.width=0;self.height=0;self.device=[0;3];}
 unsafe fn fit(&mut self,target:HDC,w:i32,h:i32)->bool{
 let device=[GetDeviceCaps(target,TECHNOLOGY as i32),GetDeviceCaps(target,BITSPIXEL as i32),GetDeviceCaps(target,PLANES as i32)];
 if self.device!=device{self.release()}if !self.bitmap.is_null()&&self.width>=w&&self.height>=h{return true}
 let round=|n:i32|n.saturating_add(127)/128*128;let(width,height)=(round(w.max(self.width)),round(h.max(self.height)));
 if width>4096||height>4096||i64::from(width)*i64::from(height)>8_388_608{self.release();return false}
 if self.dc.is_null(){self.dc=CreateCompatibleDC(target);if self.dc.is_null(){return false}}
 let bitmap=CreateCompatibleBitmap(target,width,height);if bitmap.is_null(){return false}let old=SelectObject(self.dc,bitmap);
 if old.is_null()||old as isize == -1{DeleteObject(bitmap);return false}if self.original.is_null(){self.original=old}else{DeleteObject(old);}
 self.bitmap=bitmap;self.width=width;self.height=height;self.device=device;crate::ui_bench::backing_alloc();true
 }
 pub unsafe fn paint(&mut self,target:HDC,area:RECT,draw:impl FnOnce(HDC)){
 let(w,h)=(area.right-area.left,area.bottom-area.top);if w<1||h<1||target.is_null(){return}
 if !self.fit(target,w,h){paint_buffered(target,area,draw);return}
 let mem=self.dc;let saved=SaveDC(mem);if saved==0{paint_buffered(target,area,draw);return}
 if BitBlt(mem,0,0,w,h,target,area.left,area.top,SRCCOPY)==0{RestoreDC(mem,saved);paint_buffered(target,area,draw);return}
 SetViewportOrgEx(mem,-area.left,-area.top,null_mut());IntersectClipRect(mem,area.left,area.top,area.right,area.bottom);mirror_clip(target,mem,area);SelectObject(mem,GetStockObject(DC_BRUSH));SelectObject(mem,GetStockObject(NULL_PEN));SetBkMode(mem,TRANSPARENT as i32);
 draw(mem);BitBlt(target,area.left,area.top,w,h,mem,area.left,area.top,SRCCOPY);RestoreDC(mem,saved);
 }
}
pub unsafe fn paint_buffered(target:HDC,area:RECT,draw:impl FnOnce(HDC)){
 let(w,h)=(area.right-area.left,area.bottom-area.top);if w<1||h<1||target.is_null(){return}
 let mem=CreateCompatibleDC(target);let bitmap=CreateCompatibleBitmap(target,w,h);let mut use_buffer=!mem.is_null()&&!bitmap.is_null();let mut old=null_mut();
 if use_buffer{old=SelectObject(mem,bitmap);use_buffer=!old.is_null()&&old as isize != -1&&BitBlt(mem,0,0,w,h,target,area.left,area.top,SRCCOPY)!=0;if use_buffer{SetViewportOrgEx(mem,-area.left,-area.top,null_mut());}}
 let dc=if use_buffer{mem}else{target};let saved=SaveDC(dc);IntersectClipRect(dc,area.left,area.top,area.right,area.bottom);if use_buffer{mirror_clip(target,mem,area);}SelectObject(dc,GetStockObject(DC_BRUSH));SelectObject(dc,GetStockObject(NULL_PEN));SetBkMode(dc,TRANSPARENT as i32);draw(dc);
 if use_buffer{BitBlt(target,area.left,area.top,w,h,dc,area.left,area.top,SRCCOPY);}RestoreDC(dc,saved);
 if !mem.is_null(){if !old.is_null()&&old as isize != -1{SelectObject(mem,old);}DeleteDC(mem);}if !bitmap.is_null(){DeleteObject(bitmap);}
}
/// Composite a whole local-history message (text, bubble and thumbnail) at
/// exactly 50% constant opacity against the already painted chat background.
/// No server state or hit targets are created by this draw path.
pub const ARCHIVE_ALPHA:u8=128;
pub unsafe fn paint_faded(target:HDC,area:RECT,draw:impl FnOnce(HDC))->bool{
    let (w,h)=(area.right-area.left,area.bottom-area.top);if w<=0||h<=0||w>4096||h>4096||target.is_null()||RectVisible(target,&area)==0{return false}
    let mem=CreateCompatibleDC(target);if mem.is_null(){return false}let bmp=CreateCompatibleBitmap(target,w,h);if bmp.is_null(){DeleteDC(mem);return false}
    let old=SelectObject(mem,bmp);if old.is_null(){DeleteObject(bmp);DeleteDC(mem);return false}
    SetViewportOrgEx(mem,-area.left,-area.top,null_mut());let copied=BitBlt(mem,area.left,area.top,w,h,target,area.left,area.top,SRCCOPY)!=0;
    if copied{SelectObject(mem,GetStockObject(NULL_PEN));SetBkMode(mem,TRANSPARENT as i32);IntersectClipRect(mem,area.left,area.top,area.right,area.bottom);draw(mem);}
    let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:ARCHIVE_ALPHA,AlphaFormat:0};let result=copied&&GdiAlphaBlend(target,area.left,area.top,w,h,mem,area.left,area.top,w,h,blend)!=0;
    SelectObject(mem,old);DeleteObject(bmp);DeleteDC(mem);result
}

#[cfg(test)]mod retained_buffer_tests{use super::*;
#[test]
fn nested_buffer_applies_target_viewport_to_device_clip_once() {
    unsafe {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen,160,100);
        let old = SelectObject(dc,bmp);
        let area = RECT {left:0,top:0,right:100,bottom:60};
        SetViewportOrgEx(dc,16,16,null_mut());
        let clip = CreateRectRgn(16,16,96,64);
        SelectClipRgn(dc,clip);
        paint_buffered(dc, area, |mem| {
            assert_ne!(PtVisible(mem,1,1),0);
            assert_ne!(PtVisible(mem,79,47),0);
            assert_eq!(PtVisible(mem,80,48),0);
        });
        SelectClipRgn(dc,null_mut());
        DeleteObject(clip);
        SelectObject(dc,old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(null_mut(),screen);
    }
}
#[test]fn reused_back_buffer_preserves_uncovered_dirty_pixels_and_native_clip(){unsafe{
 let screen=GetDC(null_mut());assert!(!screen.is_null());let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,160,100);let old=SelectObject(dc,bmp);let area=RECT{left:0,top:0,right:160,bottom:100};let dirty=RECT{left:30,top:20,right:120,bottom:80};
 let fill=|dc:HDC,r:&RECT,c:u32|{SetDCBrushColor(dc,rgb(c));FillRect(dc,r,GetStockObject(DC_BRUSH));};fill(dc,&area,0x202020);let mut buffer=BackBuffer::default();buffer.paint(dc,area,|mem|fill(mem,&area,0x336699));let handle=buffer.bitmap;assert!(!handle.is_null());
 fill(dc,&dirty,0x884422);let changed=RECT{left:30,top:20,right:50,bottom:80};let saved=SaveDC(dc);IntersectClipRect(dc,30,35,120,80);buffer.paint(dc,dirty,|mem|fill(mem,&changed,0x22bb77));RestoreDC(dc,saved);GdiFlush();
 assert_eq!(buffer.bitmap,handle);assert_eq!(GetPixel(dc,40,25),rgb(0x884422));assert_eq!(GetPixel(dc,40,45),rgb(0x22bb77));assert_eq!(GetPixel(dc,80,50),rgb(0x884422));assert_eq!(GetPixel(dc,5,5),rgb(0x336699));buffer.release();SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);ReleaseDC(null_mut(),screen);
}}}

#[cfg(test)]mod header_geometry_tests{use super::*;#[test]fn rail_search_and_chat_lane_have_separate_widths(){for dpi in [96,120,144,192]{for w in [710,1100,1920]{let g=Geo::from_pixels(w*dpi/96,725*dpi/96,dpi);let r=g.search();assert!(r.left>=g.s(crate::sidebar_layout::RAIL));assert!(r.right<=g.s(crate::sidebar_layout::search_clear(g)[0]));assert!(g.side>=240&&g.w-g.side>=360);}}}}

#[test]fn secondary_typography_respects_tight_and_normal_boxes(){for percent in [90,100,110,125,130]{assert_eq!(small_face(26,percent),SMALL);assert_eq!(small_face(14,percent),SMALL_TIGHT);}let theme=crate::view::theme();
 for bg in [theme.base,theme.bubble,theme.own,theme.picked,theme.field]{for fg in [theme.secondary,theme.soft]{
  assert!(crate::visual_data::contrast(bg,fg)>=4.5);
  assert!(crate::visual_data::contrast(0xffffff-bg,0xffffff-fg)>=4.5);
 }}
}
#[test]fn secondary_fonts_scale_on_a_real_gdi_dc(){unsafe{
    let old=crate::visual_system::text_scale();let dc=CreateCompatibleDC(null_mut());assert!(!dc.is_null());
    let mut last=0;
    for percent in [90,110,130]{
        crate::visual_system::set_text_scale(percent);let fonts=Fonts::new(96);
        let before=SelectObject(dc,fonts.0[SMALL]);let mut normal:TEXTMETRICW=std::mem::zeroed();assert_ne!(GetTextMetricsW(dc,&mut normal),0);
        SelectObject(dc,fonts.0[SMALL_TIGHT]);let mut tight:TEXTMETRICW=std::mem::zeroed();assert_ne!(GetTextMetricsW(dc,&mut tight),0);
        assert!(normal.tmHeight>=tight.tmHeight&&normal.tmHeight>=last&&normal.tmHeight<=26);last=normal.tmHeight;
        SelectObject(dc,before);
    }
    for dpi in [120,144]{let fonts=Fonts::new(dpi);let before=SelectObject(dc,fonts.0[SMALL]);let mut tm:TEXTMETRICW=std::mem::zeroed();assert_ne!(GetTextMetricsW(dc,&mut tm),0);assert!(tm.tmHeight<=scale(26,dpi));SelectObject(dc,before);}
    DeleteDC(dc);crate::visual_system::set_text_scale(old);
}}

#[test]
fn native_labels_keep_whole_clusters_and_measure_sprite_advances() {
    let mut buf = [0; LABEL_UNITS];
    let text = format!("{}{}", "a".repeat(LABEL_UNITS - 1), "👩‍💻");
    assert_eq!(label_units(&text, &mut buf), LABEL_UNITS - 1);
    let text = format!("{}{}", "я".repeat(LABEL_UNITS - 1), "е\u{301}");
    assert_eq!(label_units(&text, &mut buf), LABEL_UNITS - 1);
    let previous = crate::visual_system::text_scale();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        for dpi in [96,120,144,192] {
            for percent in [90,100,130] {
                crate::visual_system::set_text_scale(percent);
                let fonts = Fonts::new(dpi);
                let g = Geo::from_pixels(800,600,dpi);
                let p = Pen { dc, g, fonts:&fonts, underlay:None };
                let before = SelectObject(dc,fonts.0[SUB]);
                let mut tm: TEXTMETRICW = std::mem::zeroed();
                GetTextMetricsW(dc,&mut tm);
                let side = (tm.tmHeight-tm.tmInternalLeading).max(10).min(g.s(22));
                let pixels = extent(dc,&['A' as u16]) + side+1 + extent(dc,&['B' as u16]);
                assert_eq!(p.label_width("A🔥B",SUB,22),(pixels*96+dpi-1)/dpi);
                SelectObject(dc,before);
            }
        }
        DeleteDC(dc);
    }
    crate::visual_system::set_text_scale(previous);
}

#[test]fn scratch_dc_preserves_disjoint_native_clip(){unsafe{let screen=GetDC(null_mut());let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,160,100);let old=SelectObject(dc,bmp);let area=RECT{left:10,top:10,right:150,bottom:90};let a=CreateRectRgn(10,10,40,90);let b=CreateRectRgn(40,10,150,30);let region=CreateRectRgn(0,0,0,0);CombineRgn(region,a,b,RGN_OR);SelectClipRgn(dc,region);assert!(dirty_intersects(dc,area,RECT{left:15,top:40,right:30,bottom:60}));assert!(!dirty_intersects(dc,area,RECT{left:70,top:40,right:100,bottom:60}));assert!(dirty_intersects(dc,area,RECT{left:70,top:15,right:100,bottom:25}));let mut buffer=BackBuffer::default();buffer.paint(dc,area,|mem|{assert_ne!(RectVisible(mem,&RECT{left:15,top:40,right:30,bottom:60}),0);assert_ne!(RectVisible(mem,&RECT{left:70,top:15,right:100,bottom:25}),0);assert_eq!(RectVisible(mem,&RECT{left:70,top:40,right:100,bottom:60}),0);});buffer.release();SelectClipRgn(dc,null_mut());for r in [a,b,region]{DeleteObject(r);}SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);ReleaseDC(null_mut(),screen);}}
