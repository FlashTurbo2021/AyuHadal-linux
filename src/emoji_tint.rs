//! A paint-scoped custom emoji tint. Original cached premultiplied BGRA
//! surfaces are never modified; the short-lived tint retains source alpha.
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::*;
thread_local!{static TINT:Cell<Option<u32>>=const{Cell::new(None)};}
pub fn scope<T>(color:Option<u32>,draw:impl FnOnce()->T)->T{struct Reset(Option<u32>);impl Drop for Reset{fn drop(&mut self){TINT.with(|v|v.set(self.0));}}let _r=Reset(TINT.with(|v|v.replace(color)));draw()}
pub struct Painted(pub HBITMAP,bool);
impl Drop for Painted{fn drop(&mut self){if self.1{unsafe{DeleteObject(self.0);}}}}
pub fn recolor(bytes:&mut[u8],rgb:u32){for p in bytes.chunks_exact_mut(4){let a=p[3]as u32;p[0]=((rgb&255)*a/255)as u8;p[1]=(((rgb>>8)&255)*a/255)as u8;p[2]=(((rgb>>16)&255)*a/255)as u8;}}
pub unsafe fn bitmap(source:HBITMAP,w:u32,h:u32)->Option<Painted>{
 let Some(color)=TINT.with(Cell::get)else{return Some(Painted(source,false))};if w==0||h==0||w>2048||h>2048{return None}
 let mut dib:DIBSECTION=std::mem::zeroed();if GetObjectW(source,std::mem::size_of::<DIBSECTION>()as i32,(&mut dib as *mut DIBSECTION).cast())==0||dib.dsBm.bmBits.is_null()||dib.dsBm.bmBitsPixel!=32||dib.dsBm.bmWidthBytes!=w as i32*4{return None}
 let mut info:BITMAPINFO=std::mem::zeroed();info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;info.bmiHeader.biWidth=w as i32;info.bmiHeader.biHeight=-(h as i32);info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
 let mut ptr=std::ptr::null_mut();let bmp=CreateDIBSection(std::ptr::null_mut(),&info,DIB_RGB_COLORS,&mut ptr,std::ptr::null_mut(),0);if bmp.is_null(){return None}let result=Painted(bmp,true);if ptr.is_null(){return None}
 let len=w as usize*h as usize*4;std::ptr::copy_nonoverlapping(dib.dsBm.bmBits.cast::<u8>(),ptr.cast(),len);recolor(std::slice::from_raw_parts_mut(ptr.cast::<u8>(),len),crate::visual_system::resolve(color));Some(result)
}
#[cfg(test)]mod tests{use super::*;#[test]fn tint_preserves_alpha(){let mut p=[9,10,11,128,2,3,4,0];recolor(&mut p,0x00ff80);assert_eq!(p,[64,128,0,128,0,0,0,0]);}}
