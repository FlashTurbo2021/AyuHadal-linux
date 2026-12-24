//! Pixel-sized particle cover. This never receives or samples hidden text;
//! it paints only the visible geometry from the masked rich-layout.
use crate::{gdi,App};
use std::{cell::RefCell,sync::OnceLock,time::Instant};
use windows_sys::Win32::{Foundation::RECT,Graphics::Gdi::*,UI::WindowsAndMessaging::*};

pub const TIMER:usize=crate::timer_ids::SPOILER;
const INTERVAL:u32=90;
#[derive(Clone,Copy)]
pub struct Cover{
    pub rect:RECT,
    pub origin:[i32;2],
    pub seed:u64,
    pub bg:u32,
    pub ink:u32,
    pub dpi:i32,
}
thread_local!{static PIXELS:RefCell<Vec<u32>>=const{RefCell::new(Vec::new())};}
pub fn phase(animated:bool)->u32{
    static START:OnceLock<Instant>=OnceLock::new();
    if animated{(START.get_or_init(Instant::now).elapsed().as_millis()/u128::from(INTERVAL))as u32}else{0}
}
unsafe fn fill(dc:HDC,r:&RECT,color:u32){
    SetDCBrushColor(dc,gdi::rgb(color));FillRect(dc,r,GetStockObject(DC_BRUSH));
}
pub unsafe fn paint(dc:HDC,cover:&Cover,phase:u32){
    let r=cover.rect;
    let (w,h)=(r.right-r.left,r.bottom-r.top);
    if w<1||h<1||RectVisible(dc,&r)==0{return}
    if crate::visual_system::high_contrast(){fill(dc,&r,0xffffff);return}
    let base=crate::spoiler_data::mix(cover.bg,cover.ink,20);
    let Some(count)=(w as usize).checked_mul(h as usize).filter(|n|*n<=2_000_000)else{fill(dc,&r,base);return};
    PIXELS.with(|buf|{
        let mut pixels=buf.borrow_mut();
        pixels.resize(count,base);
        let cell=gdi::scale(3,cover.dpi).max(3);
        let grain=gdi::scale(1,cover.dpi).clamp(1,2);
        crate::spoiler_data::raster(&mut pixels,w,h,r.left-cover.origin[0],r.top-cover.origin[1],cell,grain,cover.seed,cover.bg,cover.ink,phase);
        if !crate::visual_system::wallpaper_allowed(){for color in pixels.iter_mut(){*color=crate::visual_system::resolve(*color);}}
        let mut info:BITMAPINFO=std::mem::zeroed();
        info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;
        info.bmiHeader.biWidth=w;info.bmiHeader.biHeight=-h;
        info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
        if StretchDIBits(dc,r.left,r.top,w,h,0,0,w,h,pixels.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY)<=0{fill(dc,&r,base);}
    })
}
impl App{
    fn text_effects_visible(&self)->bool{
        !self.locked.get()&&self.active.get()&&!self.busy.get()&&!self.panel.open()&&!self.contact_is_open()&&!self.picker_open()
            &&self.ui.borrow().zoom.is_none()
            &&unsafe{IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0}
    }
    pub unsafe fn sync_text_effects(&self){
        let enabled=self.text_effects_visible();
        let mut ui=self.ui.borrow_mut();
        let particles=enabled&&crate::visual_system::motion_enabled(self.preferences.get().effective_motion())&&!ui.spoiler_covers.is_empty();
        let dates=enabled&&ui.date_hits.iter().any(|h|h.date.style==crate::date_data::Style::Relative);
        let interval=if particles{INTERVAL}else if dates{1000}else{0};
        if ui.text_effects_interval!=interval{
            KillTimer(self.hwnd,TIMER);
            ui.text_effects_interval=0;
            if interval!=0&&SetTimer(self.hwnd,TIMER,interval,None)!=0{ui.text_effects_interval=interval;}
        }else if interval==0{
            // The interaction state may have been reset while a timer existed.
            KillTimer(self.hwnd,TIMER);
        }
    }
    pub unsafe fn text_effects_tick(&self){
        self.sync_text_effects();
        if !self.text_effects_visible()||GetUpdateRect(self.hwnd,std::ptr::null_mut(),0)!=0{return}
        let ui=self.ui.borrow();
        if ui.date_hits.iter().any(crate::date_ui::Hit::changed){
            drop(ui);
            if self.scroll.get()>0{
                if let Some(chat)=self.model.borrow().selected(){chat.anchor.set(chat.visible.get());}
            }
            InvalidateRect(self.hwnd,&crate::motion::area(self.geo.get()),0);
            return
        }
        if !crate::visual_system::motion_enabled(self.preferences.get().effective_motion())||ui.spoiler_covers.is_empty(){return}
        let dc=GetDC(self.hwnd);
        if dc.is_null(){return}
        let t=phase(true);
        // No layout/reflow or complete-window repaint: only visible covers.
        for cover in &ui.spoiler_covers{paint(dc,cover,t);}
        ReleaseDC(self.hwnd,dc);
    }
}
