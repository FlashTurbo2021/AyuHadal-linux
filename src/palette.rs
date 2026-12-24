//! Local-only native command palette. Entries carry typed actions, never shell
//! commands or message text. Selection is checked against the current account.
use super::*;
use crate::nav_data::{View,Key};
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
const EDIT:i32=201;
const LIST:i32=202;
#[derive(Clone)] enum Action { Chat(i64), View(View), Route(String,View), Folder(i32), Settings(usize), Own, Download, Attach, Latest, Unread, Leave, Back, Forward }
struct Entry{title:String,detail:String,action:Action}
struct Dialog<'a>{app:&'a App,profile:&'a str,items:&'a [Entry],query:&'a str,visible:RefCell<Vec<usize>>,selected:Cell<Option<usize>>,font:HFONT}
impl Dialog<'_>{
    unsafe fn filter(&self,h:HWND){let list=GetDlgItem(h,LIST);if list.is_null(){return}let query=get_text(GetDlgItem(h,EDIT));let mut rows:Vec<_>=self.items.iter().enumerate().filter_map(|(i,e)|crate::nav_data::score(&e.title,&e.detail,&query).map(|s|(i,s))).collect();rows.sort_by_key(|(i,s)|(std::cmp::Reverse(*s),*i));rows.truncate(150);SendMessageW(list,LB_RESETCONTENT,0,0);let mut visible=vec![];for (i,_) in rows{let e=&self.items[i];let label=wide(&format!("{}  ·  {}",e.title,e.detail));if SendMessageW(list,LB_ADDSTRING,0,label.as_ptr()as isize)>=0{visible.push(i)}}if !visible.is_empty(){SendMessageW(list,LB_SETCURSEL,0,0);}EnableWindow(GetDlgItem(h,IDOK),i32::from(!visible.is_empty()));self.visible.replace(visible);}
    unsafe fn accept(&self,h:HWND){let i=SendMessageW(GetDlgItem(h,LIST),LB_GETCURSEL,0,0);if i>=0{if let Some(&entry)=self.visible.borrow().get(i as usize){self.selected.set(Some(entry));EndDialog(h,IDOK as isize);}}}
}
unsafe extern "system" fn edit_proc(h:HWND,msg:u32,wp:WPARAM,lp:LPARAM,_:usize,_:usize)->LRESULT{
    if msg==WM_GETDLGCODE&&matches!(wp as u16,VK_UP|VK_DOWN|VK_RETURN|VK_ESCAPE){return DLGC_WANTALLKEYS as isize}
    if msg==WM_KEYDOWN{let parent=GetParent(h);match wp as u16{VK_UP|VK_DOWN=>{let list=GetDlgItem(parent,LIST);let n=SendMessageW(list,LB_GETCOUNT,0,0);if n>0{let i=SendMessageW(list,LB_GETCURSEL,0,0);let i=(i+if wp as u16==VK_UP{-1}else{1}).clamp(0,n-1);SendMessageW(list,LB_SETCURSEL,i as usize,0);}return 0},VK_RETURN=>{PostMessageW(parent,WM_COMMAND,IDOK as usize,0);return 0},VK_ESCAPE=>{PostMessageW(parent,WM_COMMAND,IDCANCEL as usize,0);return 0},_=>{}}}
    if msg==WM_CHAR&&matches!(wp as u16,VK_RETURN|VK_ESCAPE){return 0}DefSubclassProc(h,msg,wp,lp)
}
unsafe extern "system" fn procedure(h:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->isize{
    if msg==WM_INITDIALOG{
        SetWindowLongPtrW(h,GWLP_USERDATA,lp);let d=&*(lp as *const Dialog);SetWindowTextW(h,w!("Палитра действий"));let dpi=GetDpiForWindow(h).max(96);let s=|v:i32|(v*i32::try_from(dpi).unwrap_or(96))/96;let child=|class,id,style,text,x,y,ww,hh|CreateWindowExW(if id==EDIT||id==LIST{WS_EX_CLIENTEDGE}else{0},class,text,WS_CHILD|WS_VISIBLE|style,s(x),s(y),s(ww),s(hh),h,id as HMENU,GetModuleHandleW(null()),null());
        let edit=child(w!("EDIT"),EDIT,WS_TABSTOP|ES_AUTOHSCROLL as u32,wide(d.query).as_ptr(),12,12,478,30);let list=child(w!("LISTBOX"),LIST,WS_TABSTOP|WS_VSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32,null(),12,50,478,252);
        let ok=child(w!("BUTTON"),IDOK,WS_TABSTOP|BS_DEFPUSHBUTTON as u32,w!("Открыть"),310,314,86,28);let cancel=child(w!("BUTTON"),IDCANCEL,WS_TABSTOP,w!("Отмена"),404,314,86,28);
        if [edit,list,ok,cancel].iter().any(|p|p.is_null()){EndDialog(h,-1);return 1}
        for c in [edit,list,ok,cancel]{SendMessageW(c,WM_SETFONT,d.font as usize,1);}
        SendMessageW(edit,EM_SETCUEBANNER,1,w!("Чат, действие, папка…")as isize);SendMessageW(edit,EM_SETLIMITTEXT,200,0);SetWindowSubclass(edit,Some(edit_proc),1,0);
        let mut r=RECT{left:0,top:0,right:s(502),bottom:s(354)};AdjustWindowRectExForDpi(&mut r,GetWindowLongPtrW(h,GWL_STYLE) as u32,0,GetWindowLongPtrW(h,GWL_EXSTYLE)as u32,dpi);let mut parent:RECT=zeroed();GetWindowRect(GetParent(h),&mut parent);let ww=r.right-r.left;let hh=r.bottom-r.top;SetWindowPos(h,null_mut(),(parent.left+parent.right-ww)/2,(parent.top+parent.bottom-hh)/2,ww,hh,SWP_NOZORDER|SWP_NOACTIVATE);if SetTimer(h,1,100,None)==0{EndDialog(h,-1);return 1}d.filter(h);SetFocus(edit);SendMessageW(edit,EM_SETSEL,0,-1);return 0
    }
    let p=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Dialog;if p.is_null(){return 0}let d=&*p;match msg{WM_TIMER if wp==1=>{if d.app.locked.get()||d.app.profile().as_ref().map(|p|p.id.as_str())!=Some(d.profile)||d.app.model.try_borrow().map_or(true,|m|m.stream||!m.ready){EndDialog(h,IDCANCEL as isize);}1},WM_COMMAND=>{let id=(wp&0xffff)as i32;let code=(wp>>16)as u32;match id{EDIT if code==EN_CHANGE=>d.filter(h),LIST if code==LBN_DBLCLK as u32=>d.accept(h),IDOK=>d.accept(h),IDCANCEL=>{EndDialog(h,IDCANCEL as isize);},_=>return 0}1},WM_CLOSE=>{EndDialog(h,IDCANCEL as isize);1},_=>0}
}
unsafe fn choose(app:&App,profile:&str,items:&[Entry],query:&str)->Option<usize>{let owner=app.hwnd;let d=Dialog{app,profile,items,query,visible:RefCell::default(),selected:Cell::default(),font:GetStockObject(DEFAULT_GUI_FONT)as HFONT};let template=[WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32,0,0,0,0,0];let _=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,Some(procedure),(&d as *const Dialog)as isize);d.selected.get()}
fn now()->i64{std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0,|v|v.as_secs().min(i64::MAX as u64)as i64)}
impl App{
    fn palette_route_valid(&self,handle:&str,v:View)->bool{let Some(profile)=self.profile()else{return false};let m=self.model.borrow();let Some(&idx)=m.ids.get(&v.key.chat)else{return false};if m.stream||m.chats[idx].private||!m.ready{return false}let state=self.mcp_scope.borrow();let t=now();state.profile==profile.id&&state.store.as_ref().is_some_and(|s|t>=s.clock&&s.grants.iter().any(|r|r.handle==handle&&r.chat==v.key.chat&&r.topic==v.key.topic&&t<r.until))}
    pub unsafe fn command_palette(&self,query:&str){if self.busy.get()||self.locked.get()||self.picker_open(){return}let Some(profile)=self.profile()else{return};let m=self.model.borrow();if !m.ready||m.stream||m.selected().is_some_and(|c|c.private){return}let mut items=vec![];let mut add=|title:&str,detail:&str,action:Action|items.push(Entry{title:title.into(),detail:detail.into(),action});
        for (tab,title) in [(1,"Аккаунты"),(2,"Оформление"),(3,"Данные и чтение"),(4,"Астра и MCP"),(5,"О приложении")]{add(title,"Настройки",Action::Settings(tab));}add("Мой профиль","Telegram",Action::Own);
        if m.selected().is_some(){add("К последнему сообщению","История",Action::Latest);if m.selected().and_then(crate::navigation::unread_boundary).is_some_and(|(_,n)|n>0){add("К первому непрочитанному","История",Action::Unread);}if self.history_leave_position(&m).is_some(){add("К месту ухода","История",Action::Leave);}}
        if self.nav_can_back(){add("Назад","Переходы",Action::Back);}if self.nav_can_forward(){add("Вперёд","Переходы",Action::Forward);}
        for v in self.nav_recent_views(){if let Some(c)=m.ids.get(&v.key.chat).and_then(|&i|m.chats.get(i)).filter(|c|!c.private){let topic=if v.key.topic>0{c.forum.topics.iter().find(|t|t.id==v.key.topic).map_or("Тема",|t|t.name.as_str())}else{"Диалог"};add(&c.name,&format!("Недавний переход · {topic}"),Action::View(v));}}
        for c in m.chats.iter().filter(|c|!c.private){if let Some(d)=&c.real{if !crate::secret_data::is_secret(d.id){add(&c.name,"Диалог",Action::Chat(d.id));}}}
        if !m.bot{for (id,title) in m.folders.choices(){add(&title,"Папка",Action::Folder(id));}}let routes={let state=self.mcp_scope.borrow();let t=now();if state.profile==profile.id{state.store.as_ref().filter(|s|t>=s.clock).map(|s|s.grants.iter().filter(|r|t<r.until).map(|r|(r.handle.clone(),r.alias.clone(),View::latest(Key{chat:r.chat,topic:r.topic}))).collect::<Vec<_>>()).unwrap_or_default()}else{vec![]}};drop(m);
        for (handle,name,v) in routes{if self.palette_route_valid(&handle,v){add(&name,"Разрешённый маршрут MCP · открыть чат",Action::Route(handle,v));}}
        if self.has_palette_last_download(){add("Последний скачанный файл","Файлы и сообщение",Action::Download);}if self.recent_attachments_available(){add("Недавние вложения","Добавить в черновик",Action::Attach);}
        self.busy.set(true);let picked=choose(self,&profile.id,&items,query);self.busy.set(false);if self.locked.get()||self.profile().as_ref().map(|p|p.id.as_str())!=Some(profile.id.as_str())||self.model.borrow().stream{return}let Some(action)=picked.and_then(|i|items.get(i)).map(|e|e.action.clone())else{return};
        if self.panel.open(){self.close_settings();}if self.contact_is_open(){self.contact_close();}
        match action{Action::Chat(chat)=>{let valid=self.model.borrow().ids.get(&chat).is_some_and(|&i|!self.model.borrow().chats[i].private);if valid{self.jump(chat,0,true);}},Action::View(v)=>{self.nav_leave_current(true);self.nav_restore_view(v);},Action::Route(handle,v)=>{if self.palette_route_valid(&handle,v){self.nav_leave_current(true);self.nav_restore_view(v);}},Action::Folder(id)=>self.switch_folder(id),Action::Settings(tab)=>self.show_settings(tab),Action::Own=>self.open_own_profile(),Action::Download=>self.palette_last_download(),Action::Attach=>self.recent_attachments(),Action::Latest=>self.history_latest(true),Action::Unread=>self.history_first_unread(),Action::Leave=>self.history_leave(),Action::Back=>self.nav_step(false),Action::Forward=>self.nav_step(true)}
    }
}
