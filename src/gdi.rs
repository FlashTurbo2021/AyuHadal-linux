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

// These resources are private to the UI process. GDI automatically releases
// their copies at process exit. The stdio MCP server never calls this code.
pub fn text_face() -> *const u16 {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let loaded = READY.get_or_init(|| {
        let files: [&[u8]; 2] = [
            include_bytes!("../fonts/GoogleSans-Regular.ttf"),
            include_bytes!("../fonts/GoogleSans-SemiBold.ttf"),
        ];
        let mut regular = false;
        for (i, font) in files.iter().enumerate() {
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
        self.rect(crate::sidebar_layout::RAIL+42,20,(self.side-crate::sidebar_layout::RAIL-98).max(24),22)
    }
    pub fn axis(&self)->(i32,i32){crate::composer_geometry::axis(self.w,self.side,self.channel_width)}
    pub fn composer(&self)->crate::composer_geometry::Composer{
        let (left,right)=self.axis();
        crate::composer_geometry::Composer::new(right,self.h,left,self.extra)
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
// These calls match Win32 drawing arguments, with x, y, width and height in DIPs.
#[allow(clippy::too_many_arguments)]
/// One-line labels (sidebar previews, replies, titles) use the same atlas as
/// history and picker. Text runs retain the selected native font and the
/// sprites are transparent; the UI's actual background is never overwritten.
unsafe fn sprite_label(dc:HDC,rect:RECT,text:&str,align:u32)->bool{
    use unicode_segmentation::UnicodeSegmentation;
    if crate::visual_system::high_contrast(){return false}
    if !text.chars().any(|c|c as u32>=0x2000||matches!(c,'©'|'®'))||text.chars().any(|c|matches!(c as u32,0x0590..=0x08ff|0xfb1d..=0xfdff|0xfe70..=0xfeff)){return false}
    let mut normal=String::new();let mut runs:Vec<(String,Option<crate::emoji_art::Asset>)>=Vec::new();let mut units=0;let mut shortened=false;
    for g in text.graphemes(true){let n=g.encode_utf16().count();if units+n>96{shortened=true;break}units+=n;
        if let Some(asset)=crate::emoji_art::lookup(g){if !normal.is_empty(){runs.push((std::mem::take(&mut normal),None));}runs.push((String::new(),Some(asset)));}
        else if g.contains(['\r','\n']){normal.push(' ');}else{normal.push_str(g);}
    }
    if !normal.is_empty(){runs.push((normal,None));}if !runs.iter().any(|(_,a)|a.is_some()){return false}
    if RectVisible(dc,&rect)==0{return true}let avail=rect.right-rect.left;if avail<=0{return true}
    let mut tm:TEXTMETRICW=std::mem::zeroed();if GetTextMetricsW(dc,&mut tm)==0{return false}
    let side=(tm.tmHeight-tm.tmInternalLeading).max(10).min(rect.bottom-rect.top);if side<=0{return false}
    let measure=|s:&str|->i32{let v:Vec<u16>=s.encode_utf16().collect();let mut size:SIZE=std::mem::zeroed();if v.is_empty(){return 0}if GetTextExtentPoint32W(dc,v.as_ptr(),v.len()as i32,&mut size)!=0{size.cx.max(0)}else{0}};
    let total:i32=runs.iter().map(|(s,a)|if a.is_some(){side+1}else{measure(s)}).sum();
    let trunc=shortened||total>avail;let ellipsis=measure("…");let budget=if trunc{(avail-ellipsis).max(0)}else{avail};let mut used=0;let mut pieces=Vec::new();
    for (s,a) in runs{let width=if a.is_some(){side+1}else{measure(&s)};if used+width<=budget{used+=width;pieces.push((s,a,width));continue}
        if a.is_none(){let mut prefix=String::new();for g in s.graphemes(true){let old=prefix.len();prefix.push_str(g);if used+measure(&prefix)>budget{prefix.truncate(old);break}}if !prefix.is_empty(){let w=measure(&prefix);pieces.push((prefix,None,w));used+=w;}}
        break
    }
    if trunc&&ellipsis<=avail-used{pieces.push(("…".into(),None,ellipsis));used+=ellipsis;}
    let mut x=rect.left+if align&DT_CENTER!=0{(avail-used)/2}else if align&DT_RIGHT!=0{avail-used}else{0};
    let saved=SaveDC(dc);if saved==0{return false}IntersectClipRect(dc,rect.left,rect.top,rect.right,rect.bottom);
    for (s,a,w) in pieces{let r=RECT{left:x,top:rect.top,right:x+w,bottom:rect.bottom};if let Some(asset)=a{let _=crate::emoji_art::draw(dc,r,asset,side,None);}else{let v:Vec<u16>=s.encode_utf16().collect();DrawTextW(dc,v.as_ptr(),v.len()as i32,&mut RECT{right:r.right+2,..r},DT_SINGLELINE|DT_VCENTER|DT_NOPREFIX|DT_NOCLIP);}x+=w;}
    RestoreDC(dc,saved);true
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
        let r = self
            .g
            .s(r)
            .min((b.right - b.left) / 2)
            .min((b.bottom - b.top) / 2)
            .clamp(0, 96);
        if let Some(frame) = self.underlay {
            frame.remember(b, r, c);
        }
        if RectVisible(self.dc, &b) == 0 {
            return;
        }
        SetDCBrushColor(self.dc, rgb(c));
        let brush = GetStockObject(DC_BRUSH);
        if crate::visual_system::high_contrast(){
            FillRect(self.dc,&b,brush);
            if crate::visual_system::resolve(c)==crate::visual_system::resolve(bg)&&c!=bg{
                SetDCBrushColor(self.dc,rgb(0xffffff));
                FrameRect(self.dc,&b,brush);
                if c==0x303030||c==0x343434{
                    FrameRect(self.dc,&RECT{left:b.left+1,top:b.top+1,right:b.right-1,bottom:b.bottom-1},brush);
                }
            }
            return
        }
        FillRect(
            self.dc,
            &RECT {
                left: b.left + r,
                right: b.right - r,
                ..b
            },
            brush,
        );
        FillRect(
            self.dc,
            &RECT {
                top: b.top + r,
                bottom: b.bottom - r,
                ..b
            },
            brush,
        );
        if r == 0 {
            return;
        }
        // Rasterize one antialiased corner and reuse its pixels for all four.
        // Only a small tile lives on the stack, even on a large monitor.
        let mut tile = [0u32; 96 * 96];
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = r;
        info.bmiHeader.biHeight = -r;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let remap=!crate::visual_system::wallpaper_allowed();
        let corners = [
            (b.left, b.top, false, false),
            (b.right - r, b.top, true, false),
            (b.left, b.bottom - r, false, true),
            (b.right - r, b.bottom - r, true, true),
        ];
        for (x0, y0, flip_x, flip_y) in corners {
            for j in 0..r {
                for i in 0..r {
                    let dy = 2 * if flip_y { j + 1 } else { r - j } - 1;
                    let dx = 2 * if flip_x { i + 1 } else { r - i } - 1;
                    let d = dx * dx + dy * dy;
                    let px = if d < (2 * r - 1).pow(2) {
                        c
                    } else {
                        let bg = self.underlay.map_or(bg, |f| f.color(x0 + i, y0 + j));
                        if d > (2 * r + 1).pow(2) {
                            bg
                        } else {
                            let alpha = ((2 * r + 1) as f32 - (d as f32).sqrt()) * 0.5;
                            let mix = |shift: u32| {
                                let lo = (bg >> shift) & 255;
                                let hi = (c >> shift) & 255;
                                ((lo as f32 + (hi as f32 - lo as f32) * alpha + 0.5) as u32)
                                    << shift
                            };
                            mix(16) | mix(8) | mix(0)
                        }
                    };
                    tile[(j * r + i) as usize] = if remap{crate::visual_system::resolve(px)}else{px};
                }
            }
            crate::ui_bench::gdi_corner_tile();
            StretchDIBits(
                self.dc,
                x0,
                y0,
                r,
                r,
                0,
                0,
                r,
                r,
                tile.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    /// Measure the actual native face for a compact label. Stack-only, bounded
    /// exactly like text(), so sidebar topics never guess from character count.
    pub unsafe fn label_width(&self,txt:&str,font:usize,h:i32)->i32{
        let mut buf=[0u16;96];let mut len=0;
        for cluster in unicode_segmentation::UnicodeSegmentation::graphemes(txt,true){
            let n=cluster.encode_utf16().count();if len+n>buf.len(){break}
            for c in cluster.encode_utf16(){buf[len]=c;len+=1}
        }
        let actual=if font==SMALL{small_face(h,crate::visual_system::text_scale())}else{font};
        let old=SelectObject(self.dc,self.fonts.0[actual]);let mut size:SIZE=std::mem::zeroed();
        let ok=if len>0{GetTextExtentPoint32W(self.dc,buf.as_ptr(),len as i32,&mut size)}else{0};
        SelectObject(self.dc,old);
        if ok!=0{((size.cx.max(0)as i64*96+self.g.dpi as i64-1)/self.g.dpi.max(1)as i64)as i32}else{0}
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
        let mut buf = [0u16; 96];
        let mut n = 0;
        for cluster in unicode_segmentation::UnicodeSegmentation::graphemes(txt,true){
            let units=cluster.encode_utf16().count();
            if n+units>buf.len(){break}
            for v in cluster.encode_utf16(){buf[n]=v;n+=1}
        }
        let actual=if font==SMALL{small_face(h,crate::visual_system::text_scale())}else{font};
        SelectObject(self.dc, self.fonts.0[actual]);
        SetTextColor(self.dc, rgb(c));
        if font<ICON&&sprite_label(self.dc,self.g.rect(x,y,w,h),txt,align){return}
        DrawTextW(
            self.dc,
            buf.as_ptr(),
            n as i32,
            &mut self.g.rect(x, y, w, h),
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
    if has_sys{OffsetRgn(sys,-origin.x,-origin.y);if has_clip{CombineRgn(sys,sys,clip,RGN_AND);}OffsetRgn(sys,-area.left,-area.top);ExtSelectClipRgn(mem,sys,RGN_AND);}
    else if has_clip{OffsetRgn(clip,-area.left,-area.top);ExtSelectClipRgn(mem,clip,RGN_AND);}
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
#[test]fn reused_back_buffer_preserves_uncovered_dirty_pixels_and_native_clip(){unsafe{
 let screen=GetDC(null_mut());assert!(!screen.is_null());let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,160,100);let old=SelectObject(dc,bmp);let area=RECT{left:0,top:0,right:160,bottom:100};let dirty=RECT{left:30,top:20,right:120,bottom:80};
 let fill=|dc:HDC,r:&RECT,c:u32|{SetDCBrushColor(dc,rgb(c));FillRect(dc,r,GetStockObject(DC_BRUSH));};fill(dc,&area,0x202020);let mut buffer=BackBuffer::default();buffer.paint(dc,area,|mem|fill(mem,&area,0x336699));let handle=buffer.bitmap;assert!(!handle.is_null());
 fill(dc,&dirty,0x884422);let changed=RECT{left:30,top:20,right:50,bottom:80};let saved=SaveDC(dc);IntersectClipRect(dc,30,35,120,80);buffer.paint(dc,dirty,|mem|fill(mem,&changed,0x22bb77));RestoreDC(dc,saved);GdiFlush();
 assert_eq!(buffer.bitmap,handle);assert_eq!(GetPixel(dc,40,25),rgb(0x884422));assert_eq!(GetPixel(dc,40,45),rgb(0x22bb77));assert_eq!(GetPixel(dc,80,50),rgb(0x884422));assert_eq!(GetPixel(dc,5,5),rgb(0x336699));buffer.release();SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);ReleaseDC(null_mut(),screen);
}}}

#[cfg(test)]mod header_geometry_tests{use super::*;#[test]fn rail_search_and_chat_lane_have_separate_widths(){for dpi in [96,120,144,192]{for w in [710,1100,1920]{let g=Geo::from_pixels(w*dpi/96,725*dpi/96,dpi);let r=g.search();assert!(r.left>=g.s(crate::sidebar_layout::RAIL));assert!(r.right<=g.s(g.side-55));assert!(g.side>=240&&g.w-g.side>=360);}}}}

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

#[test]fn scratch_dc_preserves_disjoint_native_clip(){unsafe{let screen=GetDC(null_mut());let dc=CreateCompatibleDC(screen);let bmp=CreateCompatibleBitmap(screen,160,100);let old=SelectObject(dc,bmp);let area=RECT{left:10,top:10,right:150,bottom:90};let a=CreateRectRgn(10,10,40,90);let b=CreateRectRgn(40,10,150,30);let region=CreateRectRgn(0,0,0,0);CombineRgn(region,a,b,RGN_OR);SelectClipRgn(dc,region);assert!(dirty_intersects(dc,area,RECT{left:15,top:40,right:30,bottom:60}));assert!(!dirty_intersects(dc,area,RECT{left:70,top:40,right:100,bottom:60}));assert!(dirty_intersects(dc,area,RECT{left:70,top:15,right:100,bottom:25}));let mut buffer=BackBuffer::default();buffer.paint(dc,area,|mem|{assert_ne!(RectVisible(mem,&RECT{left:15,top:40,right:30,bottom:60}),0);assert_ne!(RectVisible(mem,&RECT{left:70,top:15,right:100,bottom:25}),0);assert_eq!(RectVisible(mem,&RECT{left:70,top:40,right:100,bottom:60}),0);});buffer.release();SelectClipRgn(dc,null_mut());for r in [a,b,region]{DeleteObject(r);}SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);ReleaseDC(null_mut(),screen);}}
