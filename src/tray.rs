//! Native Explorer notification-area integration. The hidden main HWND keeps
//! the normal TDLib event loop alive; exiting is always a distinct action.
use super::*;
use std::{cell::Cell,time::{Duration,Instant}};
use crate::tray_policy::{self,Close,Event};
use crate::notice_data::GroupCount;
use windows_sys::Win32::UI::Shell::*;
pub const CALLBACK:u32=WM_APP+193;
pub const TIMER:usize=crate::timer_ids::TRAY;
const ICON_ID:u32=1;
#[derive(Default)]pub struct State{
    autostart_hidden:Cell<bool>,pub(crate) unread:Cell<Option<u32>>,pub(crate) notice_enabled:Cell<bool>,registered:Cell<bool>,version4:Cell<bool>,taskbar_created:Cell<u32>,hidden:Cell<bool>,exit_once:Cell<bool>,
    badge_icons:Cell<[isize;4]>,last_count:Cell<Option<u32>>,last_group:Cell<Option<GroupCount>>,last_background:Cell<u32>,menu_open:Cell<bool>,last_menu:Cell<Option<Instant>>,fallback_notified:Cell<bool>,
}
fn wide_into(dst:&mut [u16],s:&str){dst.fill(0);let cap=dst.len().saturating_sub(1);let mut len=0;for c in s.chars(){let mut b=[0;2];let v=c.encode_utf16(&mut b);if len+v.len()>cap{break}dst[len..len+v.len()].copy_from_slice(v);len+=v.len();}}
unsafe fn default_icon()->HICON{let instance=GetModuleHandleW(null());let icon=LoadImageW(instance,1usize as _,IMAGE_ICON,0,0,LR_SHARED|LR_DEFAULTSIZE)as HICON;if icon.is_null(){LoadIconW(null_mut(),IDI_APPLICATION)}else{icon}}
/// A small real HICON with an unread dot; the precise server unread-unmuted
/// count is in the tooltip. The bitmap is never sourced from private messages.
unsafe fn badge_icon(style:u8)->HICON{
    let icon=default_icon();if icon.is_null(){return null_mut()};let mut info:BITMAPINFO=zeroed();info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;info.bmiHeader.biWidth=32;info.bmiHeader.biHeight=-32;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
    let mut bits=std::ptr::null_mut();let bitmap=CreateDIBSection(null_mut(),&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);if bitmap.is_null()||bits.is_null(){if !bitmap.is_null(){DeleteObject(bitmap);}return null_mut()}
    let dc=CreateCompatibleDC(null_mut());if dc.is_null(){DeleteObject(bitmap);return null_mut()}
    let old=SelectObject(dc,bitmap);let pixels=std::slice::from_raw_parts_mut(bits as *mut u32,32*32);pixels.fill(0);let drawn=DrawIconEx(dc,0,0,icon,32,32,0,null_mut(),DI_NORMAL)!=0;GdiFlush();
    let result=if drawn{for y in 0..32i32{for x in 0..32i32{let i=(y*32+x)as usize;let dot=|cx:i32|{let dx=x-cx;let dy=y-24;dx*dx+dy*dy};if style&1!=0{let d=dot(24);if d<=49{pixels[i]=0xff202020;}if d<=32{pixels[i]=0xffff4545;}}if style&2!=0{let d=dot(if style&1!=0{8}else{24});if d<=49{pixels[i]=0xff202020;}if d<=32{pixels[i]=0xff45a8f8;}}}}let mask_bits=[0u8;128];let mask=CreateBitmap(32,32,1,1,mask_bits.as_ptr().cast());if mask.is_null(){null_mut()}else{let ii=ICONINFO{fIcon:1,xHotspot:0,yHotspot:0,hbmMask:mask,hbmColor:bitmap};let h=CreateIconIndirect(&ii);DeleteObject(mask);h}}else{null_mut()};SelectObject(dc,old);DeleteDC(dc);DeleteObject(bitmap);result
}
impl App{
    fn tray_enabled(&self)->bool{let p=self.preferences.get();self.banner.tray.autostart_hidden.get()||p.minimize_to_tray||p.close_to_tray||self.banner.tray.notice_enabled.get()||self.background.borrow().running()}
    fn tray_unread(&self)->Option<u32>{let m=self.model.try_borrow().ok()?;if self.locked.get()||self.banner.session_locked.get()||m.stream||!m.ready||m.demo||m.bot{return None}self.banner.tray.unread.get()}
    unsafe fn tray_icon_data(&self,full:bool)->NOTIFYICONDATAW{
        let mut data:NOTIFYICONDATAW=zeroed();data.cbSize=std::mem::size_of::<NOTIFYICONDATAW>()as u32;data.hWnd=self.hwnd;data.uID=ICON_ID;
        if full{
            data.uFlags=NIF_MESSAGE|NIF_ICON|NIF_TIP|NIF_SHOWTIP;data.uCallbackMessage=CALLBACK;
            let count=self.tray_unread();let group=self.notice_group_count();let state=&self.banner.tray;
            let other=self.background_count();let style=u8::from(count.is_some_and(|n|n>0))|if group.is_some_and(|g|g.events>0)||other>0{2}else{0};
            let mut icons=state.badge_icons.get();if style!=0&&icons[style as usize]==0{icons[style as usize]=badge_icon(style)as isize;state.badge_icons.set(icons);}
            data.hIcon=if style!=0&&icons[style as usize]!=0{icons[style as usize]as HICON}else{default_icon()};
            let mut title="Hadal".to_owned();if let Some(n)=count{if n>0||group.is_some(){title.push_str(&format!(" · всего непрочитанных: {n}"));}}
            if let Some(g)=group{title.push_str(&format!(" · новые группы: {} ({} событий)",g.groups,g.events));}if other>0{title.push_str(&format!(" · другие аккаунты: {other}"));}wide_into(&mut data.szTip,&title);
        }
        data
    }
    unsafe fn tray_register(&self)->bool{
        let state=&self.banner.tray;if state.taskbar_created.get()==0{state.taskbar_created.set(RegisterWindowMessageW(w!("TaskbarCreated")));}
        let mut data=self.tray_icon_data(true);if data.hIcon.is_null(){return false}
        // NIM_ADD can fail if a previous TaskbarCreated/retry raced an icon
        // that is already registered for our exact HWND+ID. Confirm it with
        // NIM_MODIFY rather than assuming a failed ADD means no shell icon.
        if Shell_NotifyIconW(NIM_ADD,&data)==0&&Shell_NotifyIconW(NIM_MODIFY,&data)==0{return false}
        data.Anonymous.uVersion=NOTIFYICON_VERSION_4;let v4=Shell_NotifyIconW(NIM_SETVERSION,&data)!=0;state.version4.set(v4);state.registered.set(true);state.fallback_notified.set(false);state.last_count.set(self.tray_unread());state.last_group.set(self.notice_group_count());state.last_background.set(self.background_count());true
    }
    /// Verify the shell icon immediately before hiding. Explorer can restart
    /// between the last timer tick and the user's WM_CLOSE; a cached boolean
    /// must never be the sole reason to make the HWND inaccessible.
    unsafe fn tray_ensure(&self)->bool{let state=&self.banner.tray;if state.registered.get(){let data=self.tray_icon_data(true);if !data.hIcon.is_null()&&Shell_NotifyIconW(NIM_MODIFY,&data)!=0{state.last_count.set(self.tray_unread());state.last_group.set(self.notice_group_count());state.last_background.set(self.background_count());return true}state.registered.set(false);}self.tray_register()}
    unsafe fn tray_unregister(&self){let state=&self.banner.tray;if state.registered.replace(false){let _=Shell_NotifyIconW(NIM_DELETE,&self.tray_icon_data(false));}for icon in state.badge_icons.replace([0;4]){if icon!=0{DestroyIcon(icon as HICON);}}state.last_count.set(None);state.last_group.set(None);state.last_background.set(0);}
    pub unsafe fn tray_sync(&self){
        if !self.tray_enabled(){if self.banner.tray.hidden.get(){self.tray_restore();}self.tray_unregister();KillTimer(self.hwnd,TIMER);return}
        SetTimer(self.hwnd,TIMER,10000,None);if !self.banner.tray.registered.get()&&!self.tray_register(){if self.banner.tray.hidden.get(){self.tray_restore();}return}self.tray_refresh(false);
    }
    pub unsafe fn tray_refresh(&self,force:bool){
        let state=&self.banner.tray;if !state.registered.get(){return}
        let count=self.tray_unread();let group=self.notice_group_count();let other=self.background_count();if !force&&count==state.last_count.get()&&group==state.last_group.get()&&other==state.last_background.get(){return}
        let data=self.tray_icon_data(true);if Shell_NotifyIconW(NIM_MODIFY,&data)==0{state.registered.set(false);if !self.tray_register()&&state.hidden.get(){self.tray_restore();}}else{state.last_count.set(count);state.last_group.set(group);state.last_background.set(other);}
    }
    pub unsafe fn tray_tick(&self){if self.tray_enabled(){if !self.banner.tray.registered.get(){if !self.tray_register()&&self.banner.tray.hidden.get(){self.tray_restore();}}else{self.tray_refresh(true);}}}
    pub unsafe fn tray_taskbar_message(&self,msg:u32)->bool{let taskbar=self.banner.tray.taskbar_created.get();if taskbar==0||taskbar!=msg{return false}self.banner.tray.registered.set(false);if self.tray_enabled()&&!self.tray_register()&&self.banner.tray.hidden.get(){self.tray_restore();}true}
    pub unsafe fn tray_restore(&self){
        let was_hidden=self.banner.tray.hidden.replace(false);
        if IsIconic(self.hwnd)!=0{ShowWindow(self.hwnd,SW_RESTORE);}else if IsWindowVisible(self.hwnd)==0{ShowWindow(self.hwnd,SW_SHOW);}
        if IsWindowVisible(self.hwnd)==0{ShowWindow(self.hwnd,SW_RESTORE);}
        if was_hidden{ShowOwnedPopups(self.hwnd,1);}
        if SetForegroundWindow(self.hwnd)==0{let flash=FLASHWINFO{cbSize:std::mem::size_of::<FLASHWINFO>()as u32,hwnd:self.hwnd,dwFlags:FLASHW_TRAY,uCount:2,dwTimeout:0};FlashWindowEx(&flash);}
        self.sync_motion();self.redraw();
    }
    pub(crate) unsafe fn tray_autostart_hide(&self)->bool{self.banner.tray.autostart_hidden.set(true);self.tray_sync();if self.tray_hide(){true}else{self.banner.tray.autostart_hidden.set(false);self.tray_sync();false}}
    pub(crate) unsafe fn tray_build_hide(&self)->bool{self.tray_hide()}
    unsafe fn tray_hide(&self)->bool{
        if !self.tray_enabled()||!self.tray_ensure(){return false}
        if self.banner.tray.hidden.get()&&IsWindowVisible(self.hwnd)==0{return true}
        self.hide_gallery();self.secret_lock_close();self.picker_close();self.notice_hide_quiet();self.banner.tray.hidden.set(true);self.active.set(false);ShowOwnedPopups(self.hwnd,0);ShowWindow(self.hwnd,SW_HIDE);self.sync_motion();
        if IsWindowVisible(self.hwnd)!=0{self.banner.tray.hidden.set(false);ShowOwnedPopups(self.hwnd,1);return false}true
    }
    /// A configured X is a hide request, never an implicit process exit.
    /// If Explorer cannot confirm its real icon, preserve a normal visible
    /// taskbar entry instead. Exit remains available through the opt-out or
    /// the explicit tray menu after Explorer recovers.
    pub unsafe fn tray_close(&self)->bool{
        let enabled=self.preferences.get().close_to_tray;let explicit=self.banner.tray.exit_once.get();
        if tray_policy::close_action(enabled,explicit,false)==Close::Exit{return false}
        let hidden=self.tray_hide();match tray_policy::close_action(enabled,explicit,hidden){Close::Hide=>true,Close::Minimize=>{
            if !self.banner.tray.fallback_notified.replace(true)&&!self.locked.get(){self.alert("Область уведомлений Windows сейчас недоступна. Hadal не закрыт и останется на панели задач. Для полного выхода отключи «Закрывать в трей» в настройках или дождись появления значка.");}
            self.banner.tray.hidden.set(false);if IsWindowVisible(self.hwnd)==0{ShowWindow(self.hwnd,SW_SHOW);}ShowWindow(self.hwnd,SW_MINIMIZE);true
        },Close::Exit=>false}
    }
    pub unsafe fn tray_minimize(&self)->bool{self.preferences.get().minimize_to_tray&&self.tray_hide()}
    pub unsafe fn tray_exit(&self){
        self.tray_restore();
        // A locked app's busy flag is intentional, not an outstanding modal.
        // Its ordinary locked WM_CLOSE checkpoint branch must remain usable.
        if self.busy.get()&&!self.locked.get(){let popup=GetLastActivePopup(self.hwnd);if !popup.is_null()&&popup!=self.hwnd{SetForegroundWindow(popup);}self.tray_balloon("Hadal · Выход","Заверши текущую операцию и выбери «Выход» ещё раз.");return}
        self.banner.tray.exit_once.set(true);SendMessageW(self.hwnd,WM_CLOSE,0,0);self.banner.tray.exit_once.set(false);
    }
    pub unsafe fn tray_stop(&self){KillTimer(self.hwnd,TIMER);self.tray_unregister();}
    unsafe fn tray_balloon(&self,title:&str,text:&str){if !self.banner.tray.registered.get()||self.banner.session_locked.get()||self.locked.get(){return}let mut data=self.tray_icon_data(false);data.uFlags=NIF_INFO;wide_into(&mut data.szInfoTitle,title);wide_into(&mut data.szInfo,&crate::notice_data::safe_text(text,200));data.dwInfoFlags=NIIF_INFO|NIIF_NOSOUND|NIIF_RESPECT_QUIET_TIME;let _=Shell_NotifyIconW(NIM_MODIFY,&data);}
    pub(crate) unsafe fn tray_test_notice(&self){if self.tray_ensure(){self.tray_balloon("Hadal · тест уведомлений","Локальный проверочный сигнал. Telegram не затронут.");}else{self.alert("Значок Windows недоступен.");}}
    pub(crate) unsafe fn background_balloon(&self,title:&str,_body:&str){self.tray_balloon(title,"Новое событие в другом аккаунте. Выбери профиль в меню значка.");}
    pub unsafe fn tray_update_notice(&self,text:&str){self.tray_balloon("Hadal · обновление",text);}
    pub unsafe fn tray_callback(&self,w:usize,l:isize){
        let state=&self.banner.tray;let negotiated=state.version4.get();let expected=tray_policy::callback(negotiated,w,l,ICON_ID);
        // SETVERSION may race an Explorer restart. Try the other documented
        // callback shape only if the negotiated shape did not match our icon.
        let (version4,event)=if expected==Event::Ignore{(!negotiated,tray_policy::callback(!negotiated,w,l,ICON_ID))}else{(negotiated,expected)};
        match event{
            Event::Ignore=>{},Event::Restore=>self.tray_restore(),Event::Menu=>{
                // Some Explorer versions deliver both RMBUP and WM_CONTEXTMENU.
                // Accept either (including keyboard), but keep just one menu
                // even if both messages arrive during its native modal loop.
                if state.menu_open.get()||state.last_menu.get().is_some_and(|t|t.elapsed()<Duration::from_millis(250)){return}
                let mut pt:POINT=zeroed();if version4{pt.x=w as i16 as i32;pt.y=(w>>16)as i16 as i32;}if !version4||pt.x==-1&&pt.y==-1{GetCursorPos(&mut pt);}
                let menu=CreatePopupMenu();if menu.is_null(){return}state.menu_open.set(true);AppendMenuW(menu,MF_STRING,1,w!("Открыть Hadal"));if self.notice_actions_available(){AppendMenuW(menu,MF_STRING,4,w!("Действия с уведомлениями…"));}if self.notice_group_count().is_some_and(|g|g.events>0){AppendMenuW(menu,MF_STRING,3,w!("Очистить индикатор уведомлений"));}let backgrounds=self.background_rows();for (i,(p,status)) in backgrounds.iter().enumerate(){AppendMenuW(menu,MF_STRING,100+i,accounts::wide(&format!("{} · {}",p.name,status)).as_ptr());}AppendMenuW(menu,MF_SEPARATOR,0,null());AppendMenuW(menu,MF_STRING,2,w!("Выход"));SetMenuDefaultItem(menu,1,0);SetForegroundWindow(self.hwnd);
                let choice=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_NONOTIFY|TPM_RIGHTBUTTON,pt.x,pt.y,0,self.hwnd,null());DestroyMenu(menu);PostMessageW(self.hwnd,WM_NULL,0,0);state.menu_open.set(false);state.last_menu.set(Some(Instant::now()));let _=Shell_NotifyIconW(NIM_SETFOCUS,&self.tray_icon_data(false));match choice{1=>self.tray_restore(),2=>self.tray_exit(),3=>self.clear_notice_indicator(),4=>self.notice_action_menu(),n if n>=100=>{if let Some((p,_))=backgrounds.get((n-100) as usize){if self.background_rows().iter().any(|(actual,_)|actual==p)&&!self.busy.get(){self.tray_restore();self.connect(p.clone());}}},_=>{}}
            }
        }
    }
    /// Optional real-shell regression, called through the production HWND
    /// procedure by the existing Win32 smoke test on an interactive desktop.
    #[cfg(test)] pub unsafe fn test_tray_roundtrip(&self){
        self.preferences.set(profiles::Settings{close_to_tray:true,minimize_to_tray:false,..self.preferences.get()});
        self.tray_sync();assert!(self.banner.tray.registered.get(),"HADAL_TEST_TRAY requires a running Windows Explorer notification area");
        ShowWindow(self.hwnd,SW_SHOWNORMAL);assert_ne!(IsWindowVisible(self.hwnd),0);
        SendMessageW(self.hwnd,WM_CLOSE,0,0);assert_ne!(IsWindow(self.hwnd),0);assert_eq!(IsWindowVisible(self.hwnd),0);assert!(self.banner.tray.hidden.get());
        let (w,l)=if self.banner.tray.version4.get(){(0,((ICON_ID<<16)|WM_LBUTTONUP)as isize)}else{(ICON_ID as usize,WM_LBUTTONUP as isize)};
        SendMessageW(self.hwnd,CALLBACK,w,l);assert_ne!(IsWindowVisible(self.hwnd),0);assert!(!self.banner.tray.hidden.get());
        SendMessageW(self.hwnd,WM_CLOSE,0,0);assert_ne!(IsWindow(self.hwnd),0);assert_eq!(IsWindowVisible(self.hwnd),0);
        // Same action as the native menu's Exit choice. It must not hide a
        // third time and the real WM_DESTROY removes the icon.
        self.tray_exit();assert_eq!(IsWindow(self.hwnd),0);assert!(!self.banner.tray.registered.get());
    }
}
