//! Small 3D emoji artwork overlays. One reusable top-down alpha DIB per UI
//! thread; rendering touches only readonly embedded bytes, never disk or network.
use std::{cell::RefCell, ptr::{null_mut}};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
pub use crate::emoji_art_data::{lookup,Asset};
use crate::emoji_art_data::MAX_SIDE;

struct Scratch {
    dc:HDC,
    bitmap:HBITMAP,
    original:HGDIOBJ,
    pixels:*mut u32,
    cached:Option<(Asset,usize)>,
}
impl Scratch {
    unsafe fn new(target:HDC)->Option<Self>{
        let dc=CreateCompatibleDC(target);
        if dc.is_null(){return None}
        let mut info:BITMAPINFO=std::mem::zeroed();
        info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth=MAX_SIDE as i32;
        info.bmiHeader.biHeight=-(MAX_SIDE as i32);
        info.bmiHeader.biPlanes=1;
        info.bmiHeader.biBitCount=32;
        info.bmiHeader.biCompression=BI_RGB;
        let mut bits=null_mut();
        let bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
        if bitmap.is_null() || bits.is_null() {
            if !bitmap.is_null(){DeleteObject(bitmap);}
            DeleteDC(dc);return None
        }
        let original=SelectObject(dc,bitmap);
        if original.is_null(){DeleteObject(bitmap);DeleteDC(dc);return None}
        Some(Self{dc,bitmap,original,pixels:bits.cast(),cached:None})
    }
    unsafe fn load(&mut self,asset:Asset)->Option<usize>{
        if let Some((old,size))=self.cached{
            if asset==old{return Some(size)}
        }
        self.cached=None;
        let out=std::slice::from_raw_parts_mut(self.pixels,MAX_SIDE*MAX_SIDE);
        let size=asset.decode(out,MAX_SIDE)?;
        self.cached=Some((asset,size));
        Some(size)
    }
}
impl Drop for Scratch {
    fn drop(&mut self){unsafe{
        SelectObject(self.dc,self.original);DeleteObject(self.bitmap);DeleteDC(self.dc);
    }}
}
thread_local!{static SCRATCH:RefCell<Option<Scratch>>=const{RefCell::new(None)};}

// If replacing a font glyph in message text, cover its original hit rectangle
// in the real bubble color (same invariant as DWrite's own opaque backing).
// Picker/reaction cells pass no clear region; art remains transparent.
pub unsafe fn draw(dc:HDC,rect:RECT,asset:Asset,side:i32,bg:Option<u32>)->bool{
    let w=rect.right-rect.left;let h=rect.bottom-rect.top;
    if w<1||h<1||RectVisible(dc,&rect)==0{return false}
    let side=side.min(w).min(h).max(1);
    SCRATCH.with(|slot| {
        let Ok(mut slot)=slot.try_borrow_mut() else{return false};
        if slot.is_none(){*slot=Scratch::new(dc);}
        let Some(s)=slot.as_mut() else{return false};
        let Some(n)=s.load(asset) else{return false};
        if let Some(bg)=bg{
            SetDCBrushColor(dc,crate::gdi::rgb(bg));
            FillRect(dc,&rect,GetStockObject(DC_BRUSH));
        }
        let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        GdiAlphaBlend(dc,rect.left+(w-side)/2,rect.top+(h-side)/2,side,side,s.dc,0,0,n as i32,n as i32,blend)!=0
    })
}
