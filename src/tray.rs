//! Native Explorer notification-area integration. The hidden main HWND keeps
//! the normal TDLib event loop alive; exiting is always a distinct action.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::Shell::*;
pub const CALLBACK:u32=WM_APP+193;
pub const TIMER:usize=crate::timer_ids::TRAY;
const ICON_ID:u32=1;
#[derive(Default)]pub struct State{
    pub(crate) unread:Cell<Option<u32>>,registered:Cell<bool>,version4:Cell<bool>,taskbar_created:Cell<u32>,hidden:Cell<bool>,exit_once:Cell<bool>,
    badge_icon:Cell<isize>,badge:Cell<bool>,last_count:Cell<Option<u32>>,
}
fn wide_into(dst:&mut [u16],s:&str){dst.fill(0);let cap=dst.len().saturating_sub(1);let mut len=0;for c in s.chars(){let mut b=[0;2];let v=c.encode_utf16(&mut b);if len+v.len()>cap{break}dst[len..len+v.len()].copy_from_slice(v);len+=v.len();}}
unsafe fn default_icon()->HICON{let instance=GetModuleHandleW(null());let icon=LoadImageW(instance,1usize as _,IMAGE_ICON,0,0,LR_SHARED|LR_DEFAULTSIZE)as HICON;if icon.is_null(){LoadIconW(null_mut(),IDI_APPLICATION)}else{icon}}
/// A small real HICON with an unread dot; the precise server unread-unmuted
/// count is in the tooltip. The bitmap is never sourced from private messages.
unsafe fn badge_icon()->HICON{
    let icon=default_icon();if icon.is_null(){return null_mut()};let mut info:BITMAPINFO=zeroed();info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;info.bmiHeader.biWidth=32;info.bmiHeader.biHeight=-32;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
    let mut bits=std::ptr::null_mut();let bitmap=CreateDIBSection(null_mut(),&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);if bitmap.is_null()||bits.is_null(){if !bitmap.is_null(){DeleteObject(bitmap);}return null_mut()}
    let dc=CreateCompatibleDC(null_mut());if dc.is_null(){DeleteObject(bitmap);return null_mut()}
    let old=SelectObject(dc,bitmap);let pixels=std::slice::from_raw_parts_mut(bits as *mut u32,32*32);pixels.fill(0);let drawn=DrawIconEx(dc,0,0,icon,32,32,0,null_mut(),DI_NORMAL)!=0;GdiFlush();
    let result=if drawn{for y in 0..32i32{for x in 0..32i32{let dx=x-24;let dy=y-24;let d=dx*dx+dy*dy;let i=(y*32+x)as usize;if d<=49{pixels[i]=0xff202020;}if d<=32{pixels[i]=0xffff4545;}}}let mask_bits=[0u8;128];let mask=CreateBitmap(32,32,1,1,mask_bits.as_ptr().cast());if mask.is_null(){null_mut()}else{let ii=ICONINFO{fIcon:1,xHotspot:0,yHotspot:0,hbmMask:mask,hbmColor:bitmap};let h=CreateIconIndirect(&ii);DeleteObject(mask);h}}else{null_mut()};SelectObject(dc,old);DeleteDC(dc);DeleteObject(bitmap);result
}
impl App{
    fn tray_enabled(&self)->bool{let p=self.preferences.get();p.minimize_to_tray||p.close_to_tray}
    fn tray_unread(&self)->Option<u32>{let m=self.model.borrow();if self.locked.get()||self.banner.session_locked.get()||m.stream||!m.ready||m.demo||m.bot{return None}self.banner.tray.unread.get()}
    unsafe fn tray_icon_data(&self,full:bool)->NOTIFYICONDATAW{
        let mut data:NOTIFYICONDATAW=zeroed();data.cbSize=std::mem::size_of::<NOTIFYICONDATAW>()as u32;data.hWnd=self.hwnd;data.uID=ICON_ID;
        if full{
            data.uFlags=NIF_MESSAGE|NIF_ICON|NIF_TIP|NIF_SHOWTIP;data.uCallbackMessage=CALLBACK;
            let count=self.tray_unread();let badge=count.is_some_and(|v|v>0);let state=&self.banner.tray;
            if badge&&state.badge_icon.get()==0{state.badge_icon.set(badge_icon()as isize);}
            data.hIcon=if badge&&state.badge_icon.get()!=0{state.badge_icon.get()as HICON}else{default_icon()};
            let title=if let Some(n)=count{if n>0{format!("Hadal · непрочитанных: {n}")}else{"Hadal".to_owned()}}else{"Hadal".into()};wide_into(&mut data.szTip,&title);
        }
        data
    }
    unsafe fn tray_register(&self)->bool{
        let state=&self.banner.tray;if state.taskbar_created.get()==0{state.taskbar_created.set(RegisterWindowMessageW(w!("TaskbarCreated")));}
        let mut data=self.tray_icon_data(true);if data.hIcon.is_null()||Shell_NotifyIconW(NIM_ADD,&data)==0{return false}
        data.Anonymous.uVersion=NOTIFYICON_VERSION_4;let v4=Shell_NotifyIconW(NIM_SETVERSION,&data)!=0;state.version4.set(v4);state.registered.set(true);let count=self.tray_unread();state.last_count.set(count);state.badge.set(count.is_some_and(|n|n>0));true
    }
    unsafe fn tray_unregister(&self){let state=&self.banner.tray;if state.registered.replace(false){let _=Shell_NotifyIconW(NIM_DELETE,&self.tray_icon_data(false));}let icon=state.badge_icon.replace(0);if icon!=0{DestroyIcon(icon as HICON);}state.last_count.set(None);state.badge.set(false);}
    pub unsafe fn tray_sync(&self){
        if !self.tray_enabled(){if self.banner.tray.hidden.get(){self.tray_restore();}self.tray_unregister();KillTimer(self.hwnd,TIMER);return}
        SetTimer(self.hwnd,TIMER,10000,None);if !self.banner.tray.registered.get()&&!self.tray_register(){if self.banner.tray.hidden.get(){self.tray_restore();}return}self.tray_refresh(false);
    }
    pub unsafe fn tray_refresh(&self,force:bool){
        let state=&self.banner.tray;if !state.registered.get(){return}
        let count=self.tray_unread();if !force&&count==state.last_count.get(){return}
        let data=self.tray_icon_data(true);if Shell_NotifyIconW(NIM_MODIFY,&data)==0{state.registered.set(false);if !self.tray_register()&&state.hidden.get(){self.tray_restore();}}else{state.last_count.set(count);state.badge.set(count.is_some_and(|n|n>0));}
    }
    pub unsafe fn tray_tick(&self){if self.tray_enabled(){if !self.banner.tray.registered.get(){if !self.tray_register()&&self.banner.tray.hidden.get(){self.tray_restore();}}else{self.tray_refresh(true);}}}
    pub unsafe fn tray_taskbar_message(&self,msg:u32)->bool{let taskbar=self.banner.tray.taskbar_created.get();if taskbar==0||taskbar!=msg{return false}self.banner.tray.registered.set(false);if self.tray_enabled()&&!self.tray_register()&&self.banner.tray.hidden.get(){self.tray_restore();}true}
    pub unsafe fn tray_restore(&self){
        self.banner.tray.hidden.set(false);if IsIconic(self.hwnd)!=0{ShowWindow(self.hwnd,SW_RESTORE);}else if IsWindowVisible(self.hwnd)==0{ShowWindow(self.hwnd,SW_SHOW);}
        ShowOwnedPopups(self.hwnd,1);SetForegroundWindow(self.hwnd);self.sync_motion();self.redraw();
    }
    unsafe fn tray_hide(&self)->bool{
        if !self.tray_enabled(){return false}if !self.banner.tray.registered.get()&&!self.tray_register(){return false}
        self.hide_gallery();self.secret_lock_close();self.picker_close();self.notice_hide_quiet();self.banner.tray.hidden.set(true);self.active.set(false);ShowOwnedPopups(self.hwnd,0);ShowWindow(self.hwnd,SW_HIDE);self.sync_motion();true
    }
    /// If Explorer is unavailable, normal minimize/close is retained instead
    /// of making an inaccessible hidden process.
    pub unsafe fn tray_close(&self)->bool{!self.banner.tray.exit_once.get()&&self.preferences.get().close_to_tray&&self.tray_hide()}
    pub unsafe fn tray_minimize(&self)->bool{self.preferences.get().minimize_to_tray&&self.tray_hide()}
    pub unsafe fn tray_exit(&self){self.tray_restore();if self.busy.get(){return}self.banner.tray.exit_once.set(true);SendMessageW(self.hwnd,WM_CLOSE,0,0);self.banner.tray.exit_once.set(false);}
    pub unsafe fn tray_stop(&self){KillTimer(self.hwnd,TIMER);self.tray_unregister();}
    pub unsafe fn tray_update_notice(&self,text:&str){if !self.banner.tray.registered.get()||self.banner.session_locked.get()||self.locked.get(){return}let mut data=self.tray_icon_data(false);data.uFlags=NIF_INFO;wide_into(&mut data.szInfoTitle,"Hadal · обновление");wide_into(&mut data.szInfo,&crate::notice_data::safe_text(text,200));data.dwInfoFlags=NIIF_INFO|NIIF_NOSOUND|NIIF_RESPECT_QUIET_TIME;let _=Shell_NotifyIconW(NIM_MODIFY,&data);}
    pub unsafe fn tray_callback(&self,w:usize,l:isize){
        let version4=self.banner.tray.version4.get();let event=if version4{(l as u32)&0xffff}else{l as u32};let icon=if version4{(l as u32)>>16}else{w as u32};if icon!=ICON_ID{return}
        match event{
            NIN_SELECT|NIN_BALLOONUSERCLICK|WM_LBUTTONDBLCLK=>self.tray_restore(),
            WM_LBUTTONUP if !version4=>self.tray_restore(),
            WM_CONTEXTMENU|WM_RBUTTONUP=>{
                // v4 sends WM_CONTEXTMENU (including keyboard activation).
                if version4&&event==WM_RBUTTONUP{return}
                let mut pt:POINT=zeroed();if version4{pt.x=w as i16 as i32;pt.y=(w>>16)as i16 as i32;}if !version4||pt.x==-1&&pt.y==-1{GetCursorPos(&mut pt);}
                let menu=CreatePopupMenu();if menu.is_null(){return}AppendMenuW(menu,MF_STRING,1,w!("Открыть Hadal"));AppendMenuW(menu,MF_SEPARATOR,0,null());AppendMenuW(menu,MF_STRING,2,w!("Выход"));SetMenuDefaultItem(menu,1,0);SetForegroundWindow(self.hwnd);
                let choice=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY|TPM_RIGHTBUTTON,pt.x,pt.y,0,self.hwnd,null());DestroyMenu(menu);PostMessageW(self.hwnd,WM_NULL,0,0);match choice{1=>self.tray_restore(),2=>self.tray_exit(),_=>{}}
            },
            // NIN_KEYSELECT (NIN_SELECT + 1): keyboard accessibility.
            1025=>self.tray_restore(),_=>{}
        }
    }
}
