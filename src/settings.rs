//! Settings share the main window, but never the chat's edit controls or hit map.
use super::*;
use crate::profiles::{Profile, Settings};
mod layout;
mod sections;
mod navigation;
mod search;
pub(crate) use search::SettingQuery;
mod palettes;
mod wallpapers;
mod chat;
mod privacy;
mod notification_chats;
mod notice_dialog;
mod quiet;
#[cfg(test)]
pub(crate) unsafe fn test_window_snapshot(h: HWND, name: &str) {
    notice_dialog::snapshot(h, name);
}
#[cfg(test)]
mod tests;
use layout::{area, Layout, START};
pub const ACCOUNTS:usize=1;
pub const LOOK:usize=2;
const MESSAGES:usize=3;
pub const ASTRA:usize=4;
const ABOUT:usize=5;
pub const NOTICES:usize=6;
const PRIVACY:usize=7;
const STORAGE:usize=8;
// 9 is the settings back button. Existing section IDs are also used by
// keyboard shortcuts and by search links in the main command palette.
const SYSTEM:usize=10;
const RECORD_DEVICES:usize=785;
pub(crate) const SECTION_ORDER:[usize;9]=[ACCOUNTS,MESSAGES,NOTICES,LOOK,PRIVACY,STORAGE,SYSTEM,ASTRA,ABOUT];
pub(crate) fn section(id:usize)->(&'static str,&'static str){
    match id{
        ACCOUNTS=>("\u{e77b}","Аккаунты"),
        MESSAGES=>("\u{e8bd}","Сообщения"),
        NOTICES=>("\u{ea8f}","Уведомления"),
        LOOK=>("\u{e790}","Оформление"),
        PRIVACY=>("\u{e72e}","Приватность"),
        STORAGE=>("\u{e896}","Данные и память"),
        SYSTEM=>("\u{e7f4}","Система"),
        ASTRA=>("\u{ea80}","Астра и MCP"),
        ABOUT=>("\u{e946}","О приложении"),
        _=>("",""),
    }
}
fn adjacent_section(tab:usize,delta:i32)->usize{let i=SECTION_ORDER.iter().position(|v|*v==tab).unwrap_or(0)as i32;SECTION_ORDER[(i+delta).rem_euclid(SECTION_ORDER.len()as i32)as usize]}
#[derive(Default)]
pub struct Panel {
    pub(crate) tab: Cell<usize>,
    hot: Cell<usize>,
    offset: Cell<usize>,
    offsets:RefCell<std::collections::BTreeMap<usize,usize>>,
    last_tab:Cell<usize>,
    scroll_drag:Cell<Option<i32>>,
    layout:RefCell<Layout>,
    notice_query:RefCell<notification_chats::Request>,
    list: RefCell<Vec<Profile>>,
    detail_tip:RefCell<DetailTip>,
    autostart:RefCell<Option<Result<crate::autostart::Mode,String>>>,
}
#[derive(Default)]struct DetailTip{hwnd:HWND,owner:HWND,active:bool,text:Vec<u16>}
impl Drop for DetailTip{fn drop(&mut self){unsafe{if !self.hwnd.is_null(){DestroyWindow(self.hwnd);}}}}
impl DetailTip{
 unsafe fn info(&mut self)->windows_sys::Win32::UI::Controls::TTTOOLINFOW{use windows_sys::Win32::UI::Controls::*;let mut t:TTTOOLINFOW=zeroed();t.cbSize=size_of::<TTTOOLINFOW>() as u32;t.uFlags=TTF_TRACK|TTF_ABSOLUTE;t.hwnd=self.owner;t.uId=1;t.lpszText=self.text.as_mut_ptr();t}
 unsafe fn hide(&mut self){use windows_sys::Win32::UI::Controls::*;if self.active&&!self.hwnd.is_null(){let mut t=self.info();SendMessageW(self.hwnd,TTM_TRACKACTIVATE,0,(&mut t as *mut TTTOOLINFOW)as isize);SendMessageW(self.hwnd,TTM_DELTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize);}self.active=false;self.text.clear();}
 unsafe fn show(&mut self,owner:HWND,text:&str,point:POINT,dpi:i32){use windows_sys::Win32::UI::Controls::*;if self.active&&self.owner==owner&&self.text==accounts::wide(text){return}self.hide();if self.hwnd.is_null(){self.hwnd=CreateWindowExW(WS_EX_TOPMOST,w!("tooltips_class32"),null(),WS_POPUP|TTS_ALWAYSTIP|TTS_NOPREFIX,0,0,0,0,owner,null_mut(),GetModuleHandleW(null()),null());self.owner=owner;crate::visual_system::native_theme(self.hwnd);}
 if self.hwnd.is_null(){return}self.text=accounts::wide(text);let mut t=self.info();if SendMessageW(self.hwnd,TTM_ADDTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize)==0{return}
 self.active=true;SendMessageW(self.hwnd,TTM_SETMAXTIPWIDTH,0,scale(420,dpi)as isize);SendMessageW(self.hwnd,TTM_TRACKPOSITION,0,((point.x as u16 as usize)|((point.y as u16 as usize)<<16))as isize);SendMessageW(self.hwnd,TTM_TRACKACTIVATE,1,(&mut t as *mut TTTOOLINFOW)as isize);
 }
}
#[derive(PartialEq,Eq)]
struct Item {
    id: usize,
    icon: &'static str,
    label: String,
    detail: String,
    checked: Option<bool>,
    section:bool,
}
fn row(id: usize, icon: &'static str, label: &str, detail: &str) -> Item {
    Item {
        id,
        icon,
        label: label.to_owned(),
        detail: detail.to_owned(),
        checked: None,section:false,
    }
}
fn settings_max(g:Geo,content:i32)->i32{(content-(g.h-START-10).max(0)).max(0)}
fn settings_thumb(g:Geo,max:i32,offset:i32)->(i32,i32){
    let h=(g.h-START-10).max(1);if max<=0{return(START,h)}
    let size=(i64::from(h)*i64::from(h)/(i64::from(h)+i64::from(max)))as i32;let size=size.clamp(24.min(h),h);
    (START+((i64::from(h-size)*i64::from(offset.clamp(0,max))+i64::from(max)/2)/i64::from(max))as i32,size)
}
fn settings_drag_offset(g:Geo,max:i32,y:i32,grab:i32)->i32{let (_,size)=settings_thumb(g,max,0);let travel=(g.h-START-10-size).max(0);if travel==0{return 0}
    let pos=(y-grab-START).clamp(0,travel);((i64::from(pos)*i64::from(max)+i64::from(travel)/2)/i64::from(travel))as i32
}
impl Panel {
    pub fn open(&self) -> bool {
        self.tab.get() != 0
    }
    pub fn hot(&self) -> usize {
        self.hot.get()
    }
    pub fn last_tab(&self)->usize{let tab=self.last_tab.get();if SECTION_ORDER.contains(&tab){tab}else{LOOK}}
    pub fn reset(&self) {
        unsafe{self.detail_tip.borrow_mut().hide();}
        let tab=self.tab.get();if tab!=0{self.last_tab.set(tab);self.offsets.borrow_mut().insert(tab,self.offset.get());}
        self.scroll_drag.set(None);
        self.tab.set(0);
        self.hot.set(0);
        appearance::release_stills();
        self.layout.take();
        self.list.borrow_mut().clear();
    }
}
impl App {
    pub(crate) unsafe fn settings_jump(&self,tab:usize,id:usize){
        self.show_settings(tab);
        if self.panel.tab.get()!=tab{return}
        if id==tab{self.settings_endpoint(false);return}
        let wallpaper=if tab==LOOK{appearance::wallpaper(id)}else{None};
        let id=if wallpaper.is_some(){appearance::GALLERY}else{id};
        let page=self.settings_layout(true);
        if let Some([_,top,_,h])=page.target(id){
            let g=self.geo.get();
            let extent=g.h-START-10;
            let mut offset=top-(extent-h).max(0)/4;
            if matches!(id,810..=817){
                if let Some((_,[_,title,_,_]))=page.rows().take_while(|(_,r)|r[1]<top).filter(|(r,_)|r.section).last(){
                    if top+h-title<=extent{offset=offset.min(title);}
                }
            }
            self.panel.offset.set(offset.clamp(0,settings_max(g,page.height))as usize);
            self.panel.hot.set(id);
            drop(page);
            self.redraw();
            if let Some(kind)=wallpaper{self.pick_wallpaper(kind);}
            if self.panel.tab.get()==tab&&!self.locked.get(){accessibility::focus_setting(self,id);}
        }
    }
    pub unsafe fn panel_next(&self, n: i32) {
        self.show_settings(adjacent_section(self.panel.tab.get(),n));
    }
    pub unsafe fn show_settings(&self, tab: usize) {
        self.settings_tip_hide();
        if self.busy.get() || !SECTION_ORDER.contains(&tab) {
            return;
        }
        if tab == ACCOUNTS {
            match profiles::list() {
                Ok(list) => {
                    self.panel.list.replace(list);
                }
                Err(e) => {
                    self.alert(&e);
                    return;
                }
            }
        }
        if tab==SYSTEM{self.panel.autostart.replace(Some(std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p))));}
        if self.contact_is_open(){self.contact_close();}
        self.picker_close();
        let previous=self.panel.tab.get();if previous!=0{self.panel.offsets.borrow_mut().insert(previous,self.panel.offset.get());}
        if previous==LOOK && tab!=LOOK {appearance::release_stills();}
        self.panel.tab.set(tab);self.panel.last_tab.set(tab);
        self.panel.layout.take();
        self.panel.hot.set(0);
        self.panel.offset.set(self.panel.offsets.borrow().get(&tab).copied().unwrap_or(0));
        self.discard_context();
        ShowWindow(self.search, SW_HIDE);
        self.refresh_ui();
        SetFocus(self.hwnd);
    }
    pub unsafe fn close_settings(&self) {
        self.settings_scroll_release();self.panel.reset();
        self.sync_search_visibility();
        self.refresh_ui();
        if self.show_editor() {
            SetFocus(self.editor);
        }
        self.viewed();
    }
    pub fn settings_hit(&self,x:i32,y:i32)->usize{
        let g=self.geo.get();
        if let Some((id,_))=layout::header(g,self.call_control_visible()).find(|(_,r)|crate::composer_geometry::contains(*r,x,y)) {return id}
        let (_,left,w)=area(g);
        if !(left..left+w).contains(&x)||y<START||y>=g.h-10{return 0}
        let page=self.settings_layout(false);
        page.hit(x-left,y-START+page.offset(self))
    }
    fn settings_scroll_max(&self)->i32{
        settings_max(self.geo.get(),self.settings_layout(false).height)
    }
    unsafe fn settings_scroll_to(&self,offset:usize){
        if self.panel.offset.replace(offset)==offset{return}
        self.settings_tip_hide();
        let g=self.geo.get();
        let (_,x,w)=area(g);
        let hot=self.panel.hot.replace(0);
        if let Some((_,[x,y,w,h]))=layout::header(g,self.call_control_visible()).find(|(id,_)|*id==hot){
            InvalidateRect(self.hwnd,&g.rect(x,y,w,h),0);
        }
        InvalidateRect(self.hwnd,&g.rect(x,START,w+16,g.h-START),0);
    }
    pub unsafe fn settings_scroll(&self,delta:i32){
        let next=self.panel.offset.get() as i32-delta.signum()*56;
        self.settings_scroll_to(next.clamp(0,self.settings_scroll_max())as usize);
    }
    pub(crate) unsafe fn settings_page(&self,delta:i32){
        let step=(self.geo.get().h-START-30).max(56);
        let next=self.panel.offset.get()as i32-delta.signum()*step;
        self.settings_scroll_to(next.clamp(0,self.settings_scroll_max())as usize);
        self.focus_visible_setting(delta>0);
    }
    pub(crate) fn settings_scroll_hit(&self,x:i32,y:i32)->bool{
        if !self.panel.open(){return false}
        let g=self.geo.get();
        let (_,left,w)=area(g);
        (left+w+4..(left+w+22).min(g.w)).contains(&x)&&(START..g.h-10).contains(&y)&&self.settings_scroll_max()>0
    }
    pub(crate) unsafe fn settings_scroll_press(&self,x:i32,y:i32)->bool{
        if self.busy.get()||!self.settings_scroll_hit(x,y){return false}
        let g=self.geo.get();let max=self.settings_scroll_max();
        let (top,h)=settings_thumb(g,max,self.panel.offset.get()as i32);let grab=if (top..top+h).contains(&y){y-top}else{h/2};
        self.panel.scroll_drag.set(Some(grab));SetCapture(self.hwnd);self.settings_scroll_move(y);true
    }
    pub(crate) unsafe fn settings_scroll_move(&self,y:i32)->bool{let Some(grab)=self.panel.scroll_drag.get()else{return false};if !self.panel.open(){self.settings_scroll_release();return false}
        let g=self.geo.get();let max=self.settings_scroll_max();let offset=settings_drag_offset(g,max,y,grab)as usize;
        self.settings_scroll_to(offset);true
    }
    pub(crate) unsafe fn settings_scroll_release(&self)->bool{if self.panel.scroll_drag.replace(None).is_some(){if GetCapture()==self.hwnd{ReleaseCapture();}true}else{false}}
    pub(crate) unsafe fn picker_tip_at(&self,text:&str,x:i32,y:i32){let g=self.geo.get();let mut pt=POINT{x:g.s(x+4),y:g.s(y+18)};ClientToScreen(self.hwnd,&mut pt);self.panel.detail_tip.borrow_mut().show(self.hwnd,text,pt,g.dpi);}
    pub(crate) unsafe fn settings_tip_hide(&self){self.panel.detail_tip.borrow_mut().hide();}
    pub(crate) unsafe fn settings_focus_detail(&self,id:usize){
        self.settings_tip_hide();
        if !self.panel.open()||self.locked.get(){return}
        let g=self.geo.get();
        if let Some((_,[x,y,w,h]))=layout::header(g,self.call_control_visible()).find(|(target,_)|*target==id) {
            let text=match id {
                layout::PICK_SECTION=>"Все разделы настроек",
                777 if !self.settings_find_available()=>"Поиск по всем настройкам",
                777 if w<184=>"Поиск по всем настройкам · Ctrl+F",
                9 if area(g).0==0=>"Закрыть настройки",
                _=>return,
            };
            self.show_sidebar_detail([x,y+h],text);
            return
        }
        let s=self.preferences.get();
        let explanation=appearance::explanation(id,s);
        if explanation.is_empty()&&!matches!(id,410|810..=817){return}
        let page=self.settings_layout(false);
        let Some((item,[x,y,_,h]))=page.visible(g,page.offset(self)).find(|(item,_)|item.id==id)else{return};
        let text=match id{
            410=>format!("{} · {}\r\nФайлы и незавершённые правки остаются на этом устройстве",item.label,item.detail),
            810..=817=>format!("{} · {}",item.label,item.detail),
            _=>format!("{} · {}\r\n{explanation}",item.label,item.detail),
        };
        drop(page);
        self.show_sidebar_detail([x+56,y+h],&text);
    }
    unsafe fn sidebar_title_tip(&self,x:i32,y:i32){
        let Some((point,text))=crate::sidebar_layout::detail(self,x,y,None) else{self.settings_tip_hide();return};
        self.show_sidebar_detail(point,&text);
        let mut event:TRACKMOUSEEVENT=zeroed();event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;
        event.dwFlags=TME_LEAVE;event.hwndTrack=self.hwnd;TrackMouseEvent(&mut event);
    }
    pub(crate) unsafe fn sidebar_focus_detail(&self,key:&str,[x,y,w,h]:[i32;4]){
        self.settings_tip_hide();
        if let Some((point,text))=crate::sidebar_layout::detail(self,x+w/2,y+h/2,Some(key)){
            self.show_sidebar_detail(point,&text);
        }
    }
    unsafe fn show_sidebar_detail(&self,[x,y]:[i32;2],text:&str){
        let g=self.geo.get();let mut point=POINT{x:g.s(x),y:g.s(y)};
        ClientToScreen(self.hwnd,&mut point);
        self.panel.detail_tip.borrow_mut().show(self.hwnd,text,point,g.dpi);
    }
    pub unsafe fn pointer(&self, x: i32, y: i32) {
        if !self.panel.open(){self.sidebar_title_tip(x,y);return}
        let hit = self.settings_hit(x,y);
        let previous=self.panel.hot.replace(hit);
        if previous != hit {
            self.settings_focus_detail(hit);
            let mut event:TRACKMOUSEEVENT=zeroed();
            event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;
            event.dwFlags=TME_LEAVE;
            event.hwndTrack=self.hwnd;
            TrackMouseEvent(&mut event);
            let g=self.geo.get();
            let invalid=|[x,y,w,h]:[i32;4]|{InvalidateRect(self.hwnd,&g.rect(x,y,w,h),0);};
            for (id,rect) in layout::header(g,self.call_control_visible()){
                if id==previous||id==hit {invalid(rect);}
            }
            if previous>9 || hit>9 {
                let page=self.settings_layout(false);
                for (r,rect) in page.visible(g,page.offset(self)) {
                    if r.id==previous||r.id==hit {invalid(rect);}
                }
            }
        }
    }
    pub unsafe fn settings_click(&self, id: usize) {
        self.settings_tip_hide();
        if self.locked.get()||self.busy.get(){return}
        if !self.settings_privacy_permits(id){return}
        match id {
            id if SECTION_ORDER.contains(&id)=>self.show_settings(id),
            RECORD_DEVICES=>self.record_devices_open(),
            465 => self.show_settings(NOTICES),
            777=> self.settings_palette(),
            layout::PICK_SECTION=>self.settings_section_menu(),
            810..=817=>self.chat_settings_action(id),
            477=>self.retry_profile_load(),
            609=>self.retry_mcp_state(),
            781=>self.workspace_sets_menu(),
            782=>self.portable_backup_menu(),
            783=>self.offline_queue_menu(),
            784=>self.scenario_presets_menu(),
            468|469=>{use crate::autostart::Mode;match std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p).and_then(|on|crate::autostart::set(&p,if id==468{if on==Mode::Off{Mode::Tray}else{Mode::Off}}else if on==Mode::Tray{Mode::Window}else{Mode::Tray}))){Ok(())=>{self.panel.autostart.replace(Some(std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p))));self.redraw();},Err(e)=>self.alert(&e)}},
            466=>self.notice_diagnostics(),
            473=>self.notice_test(),
            474=>self.notice_diag_export(),
            467=>{self.close_settings();self.open_server_settings();},
            9 => self.close_settings(),
            120=>{self.close_settings();self.call_log_open();},
            119=>{self.close_settings();self.own_bot_info();},
            506=> self.update_action(),
            509=>match file_ui::clipboard(self.hwnd,include_str!(concat!(env!("OUT_DIR"),"/hadal-notices.txt"))){Ok(())=>self.alert("Уведомления и ссылки этой сборки скопированы."),Err(e)=>self.alert(&e)},
            508=>if !self.locked.get()&&crate::ui_bench::live_status()!=1{self.close_settings();crate::ui_bench::live_start();},
            510=>crate::ui_bench::live_export(self),
            511=>crate::startup_timing::export(self),
            507=>if let Err(e)=file_ui::clipboard(self.hwnd,env!("HADAL_BUILD")){self.alert(&e);},
            455=>self.shortcut_settings(),
            456=>self.prefs_export(),
            457=>self.prefs_import(),
            450=>{self.close_settings();self.offline_inbox();},
            451=>{self.close_settings();self.save_rules();},
            452=>{self.close_settings();self.local_file_stats();},
            454=>{self.close_settings();self.transfer_manager();},
            101 | 102 | 107 | 108 | 504 => {
                self.close_settings();
                self.account_action((id % 100) as u8);
            }
            109 => {self.close_settings(); self.open_own_profile();}
            110 => {let g=self.geo.get();let anchor=self.accessible_settings().into_iter().find(|row|row.0==110).map(|row|(row.2[0]+row.2[2]/2,row.2[1]+row.2[3])).unwrap_or((crate::sidebar_layout::RAIL,g.h-80));self.close_settings(); self.proxy_settings_at(anchor.0,anchor.1);}
            111 => {self.close_settings(); self.device_settings();}
            116 => {self.close_settings(); self.call_devices();}
            113 => {self.close_settings(); self.open_server_settings();}
            114 => {self.close_settings(); self.security_settings();}
            115 => {self.close_settings(); self.secret_chats();}
            1000.. => {
                let profile = self.panel.list.borrow().get(id - 1000).cloned();
                self.close_settings();
                if let Some(p) = profile {
                    if self.profile() != Some(p.clone()) || !self.model.borrow().ready {
                        self.connect(p);
                    } else { self.open_own_profile(); }
                }
            }
            palettes::PALETTE | palettes::ACCENT => self.pick_colors(id),
            appearance::GALLERY=>self.pick_wallpaper(self.preferences.get().wallpaper),
            appearance::MOVEMENT if self.preferences.get().wallpaper==0=>self.pick_wallpaper(0),
            430..=434 | 436 | appearance::INTENSITY | appearance::SPEED => self.settings_select_value(id),
            300..=316 | appearance::MOVEMENT | 435 | 448 | 460 | 401 | 402 | 405 | 416 | 417 | 478 | 479 | 780 => {
                let mut s = self.preferences.get();
                match id {
                    303 => s.motion = !s.motion,
                    appearance::MOVEMENT=>s.wallpaper_animated=!s.wallpaper_animated,
                    448=>s.emoji_sound=!s.emoji_sound,
                    460=>s.compact_density=!s.compact_density,
                    435=>s.build_quiet=!s.build_quiet,
                    405 => s.ctrl_enter = !s.ctrl_enter,
                    478 => s.hide_typing = !s.hide_typing,
                    479 => s.confirm_send_text = !s.confirm_send_text,
                    780=>s.quick_reply_mouse=!s.quick_reply_mouse,
                    416=>s.minimize_to_tray=!s.minimize_to_tray,417=>s.close_to_tray=!s.close_to_tray,
                    401 => s.avatars = !s.avatars,
                    402 => s.thumbnails = !s.thumbnails,
                    _ => {
                        let Some(kind) = appearance::wallpaper(id) else { return };
                        s.wallpaper = kind;
                        s.wallpaper_light=true;
                    }
                }
                if s==self.preferences.get(){return}
                if let Err(e) = profiles::save_settings(s) {
                    self.alert(&e);
                    return;
                }
                if appearance::wallpaper(id).is_some()||id==appearance::MOVEMENT {
                    self.apply_wallpaper(s);
                }else{self.apply_settings(s);}

            }
            404 => {
                let enabled = !self.resume.borrow().ghost;
                self.configure_read(None, Some(enabled));
            }
            475 => self.background_toggle(),
            480 => { self.close_settings(); self.dev_settings(); }
            406 | 407 | 418 | 419 | 420 | 421 | 422 | 459 | 470 | 471 | 472 | 476 => self.notice_pref(id, None),
            424=>self.chat_tabs_menu(),
            408 => self.lock_configure(),
            409 => {self.close_settings();self.lock_app();},
            410 => self.toggle_draft_sync(),
            414=>self.autoload_settings(),
            415=>self.live_location_stop(),
            403 => {
                self.files.borrow_mut().pictures.clear();
                self.alert(
                    "Кэш изображений в памяти очищен. Файлы на диске и сообщения сохранены.",
                );
            }
            501 => self.show_settings(ACCOUNTS),
            505 => self.shortcut_help(),
            605=>self.work_journal(),606=>self.work_settings(),607=>self.work_prune_routes(),608=>{self.close_settings();self.work_help_result();},
            601..=604 | 700..=731 => self.astra_action(id - 600),
            _ => {}
        }
    }
    pub unsafe fn apply_settings(&self, s: Settings) {
        self.panel.layout.take();
        let previous=self.preferences.replace(s);self.apply_scenario_retry(s.resource_profile);
        if previous.compact_density!=s.compact_density{
            if self.scroll.get()>0{
                let anchor=self.nav_scroll_anchor().or_else(||self.model.borrow().selected().and_then(|c|c.visible.get()));
                if let Some(c)=self.model.borrow().selected(){if anchor.is_some(){c.anchor.set(anchor);}}
            }
        }
        crate::visual_system::set_compact_density(s.compact_density);
        crate::visual_system::set_text_scale(s.text_scale);
        if previous.text_scale!=s.text_scale{self.update_fonts();crate::rich_layout::release_text_rasters();}
        self.audio_reconcile();
        crate::visual_system::set_colors(s.palette,s.accent);
        crate::visual_system::refresh(s.theme);
        if previous.theme != s.theme || previous.text_scale != s.text_scale || previous.palette!=s.palette || previous.accent!=s.accent {
            self.refresh_call_style();
        }
        self.titlebar();
        self.apply_editor_format();
        if previous.sidebar_width!=s.sidebar_width||previous.text_scale!=s.text_scale{self.relayout();}else{self.visual_sync_axis();}
        InvalidateRect(self.editor,null(),1);
        InvalidateRect(self.search,null(),1);
        self.tray_sync();if s.build_quiet{self.files.borrow_mut().hide_targets();}self.autoload_enforce();
        self.model.borrow_mut().wallpaper = s.wallpaper;
        self.frame.borrow_mut().release();
        self.sync_motion();
        self.redraw();
    }
}
pub fn gear(_g: Geo, x: i32, y: i32) -> bool {
    crate::composer_geometry::contains(crate::sidebar_layout::settings(),x,y)
}
pub unsafe fn draw(p:&Pen,a:&App){
    layout::draw(p,a);
}

impl App {
    pub(crate) fn accessible_settings(&self)->Vec<(usize,String,[i32;4],bool)>{
        let g=self.geo.get();
        let tab=self.panel.tab.get();
        if tab==0{return vec![]}
        let mut out=Vec::new();
        for (id,rect) in layout::header(g,self.call_control_visible()) {
            let label=match id {
                9=>"Закрыть настройки".into(),
                777 if self.settings_find_available()=>"Поиск по всем настройкам · Ctrl+F".into(),
                777=>"Поиск по всем настройкам".into(),
                layout::PICK_SECTION=>format!("Все разделы настроек · {}",section(tab).1),
                _=>section(id).1.into(),
            };
            out.push((id,label,rect,tab==id));
        }
        let page=self.settings_layout(true);
        for (item,rect) in page.visible(g,page.offset(self)) {
            let selected=item.checked.unwrap_or(false);
            let mut label=if item.detail.is_empty(){item.label.clone()}else{format!("{} · {}",item.label,item.detail)};
            if let Some(on)=item.checked {label.push_str(if on {" · включено"} else {" · выключено"});}
            out.push((item.id,label,rect,selected));
        }
        out
    }

    /// Use the same native, keyboard-accessible checked menu as the editor.
    /// No choice is written when the menu closes or the owner has changed.
    unsafe fn settings_choice(&self,id:usize,options:Vec<popup::EditorRow>)->usize{
        if self.locked.get()||self.busy.get()||!self.panel.open(){return 0}
        let Some((_,_,[x,y,w,h],_))=self.accessible_settings().into_iter().find(|r|r.0==id)else{return 0};
        let tab=self.panel.tab.get();
        let g=self.geo.get();
        self.busy.set(true);
        let anchor=if id==layout::PICK_SECTION{x}else{x+(w-280).max(0)};
        let choice=popup::editor(self,&options,&[],g.s(anchor),g.s(y+h));
        self.busy.set(self.locked.get());
        if self.locked.get()||self.panel.tab.get()!=tab {0}else{choice}
    }
    unsafe fn settings_section_menu(&self) {
        let options=SECTION_ORDER.into_iter().map(|id|popup::EditorRow{
            id,label:section(id).1.into(),enabled:true,checked:id==self.panel.tab.get()
        }).collect();
        let choice=self.settings_choice(layout::PICK_SECTION,options);
        if choice!=0&&choice!=self.panel.tab.get(){self.show_settings(choice);}
    }
    unsafe fn settings_select_value(&self,id:usize){
        let s=self.preferences.get();
        let values=appearance::options(s,id,self.geo.get().w);
        let options=values.iter().enumerate().map(|(i,&n)|popup::EditorRow{
            id:i+1,label:appearance::label(id,n),enabled:true,checked:n==appearance::value(s,id)
        }).collect();
        let choice=self.settings_choice(id,options);
        if self.preferences.get()!=s{return}
        if let Some(next)=appearance::pick(s,id,&values,choice){
            if let Err(e)=profiles::save_settings(next){self.alert(&e);return}
            if matches!(id,appearance::INTENSITY|appearance::SPEED) {
                self.apply_wallpaper(next);
                return
            }
            self.apply_settings(next);
            // A text scale change can reflow the whole page. Keep the chosen
            // control visible instead of retaining a stale pixel offset.
            if id==appearance::SCALE {
                let page=self.settings_layout(true);
                if let Some([_,top,_,h])=page.target(id){
                    let g=self.geo.get();
                    let view=(g.h-START-10).max(0);
                    let offset=page.offset(self).min(top).max(top+h-view);
                    self.panel.offset.set(offset.clamp(0,settings_max(g,page.height))as usize);
                }
            }
        }
    }
}
