//! Native live manager over the existing TDLib/manual/ready/verifying/copy state.
//! The dialog only renders snapshots; cancel/retry routes remain in transfers.rs.
use super::*;
use crate::{transfer_data::{Row,Phase},transfers::ManagerAction};
use std::{cell::{Cell,RefCell},ptr::{null,null_mut}};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::{GetStockObject,DEFAULT_GUI_FONT},System::LibraryLoader::GetModuleHandleW,UI::{HiDpi::GetDpiForWindow,Input::KeyboardAndMouse::{EnableWindow,IsWindowEnabled,SetFocus},WindowsAndMessaging::*}};
const SEARCH:i32=101;const LIST:i32=102;const DETAIL:i32=103;const CANCEL_JOB:i32=104;const RETRY:i32=105;const FOLDER:i32=106;const OPEN:i32=107;const PREVIEW:i32=108;const CLEAR:i32=109;
const STYLE:u32=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32;
enum Choice{Action(Row,ManagerAction),Clear}
struct Dialog<'a>{app:&'a App,scope:(String,i64),rows:RefCell<Vec<Row>>,choice:RefCell<Option<Choice>>,building:Cell<bool>}
pub(crate) fn date(ts:i64)->String{live::day(ts).map(|(y,m,d)|format!("{d:02}.{m:02}.{y} {}",live::time(ts))).unwrap_or_default()}
unsafe fn control(hwnd:HWND,class:*const u16,text:&str,id:i32,style:u32,x:i32,y:i32,w:i32,h:i32)->HWND{
 let d=GetDpiForWindow(hwnd).max(96) as i32;let s=|v:i32|v*d/96;
 let handle=CreateWindowExW(if id==SEARCH||id==LIST{WS_EX_CLIENTEDGE}else{0},class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,s(x),s(y),s(w),s(h),hwnd,id as HMENU,GetModuleHandleW(null()),null());
 if !handle.is_null(){SendMessageW(handle,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);}handle
}
unsafe fn selected(d:&Dialog,hwnd:HWND)->Option<Row>{let at=SendMessageW(GetDlgItem(hwnd,LIST),LB_GETCURSEL,0,0);if at<0{return None}d.rows.borrow().get(at as usize).cloned()}
unsafe fn details(d:&Dialog,hwnd:HWND){
 let row=selected(d,hwnd);let label=row.as_ref().map(|r|format!("{} · {} · {}\r\n{} · {} из {} Б{}",r.name,r.title,date(r.date),r.phase.label(),r.bytes,r.total,if r.path.is_empty(){String::new()}else{format!(" · {}",r.path)})).unwrap_or_else(||"Нет задач по этому запросу.".into());SetWindowTextW(GetDlgItem(hwnd,DETAIL),accounts::wide(&label).as_ptr());
 let active=row.as_ref().is_some_and(|r|matches!(r.phase,Phase::Queued|Phase::Download|Phase::Verify|Phase::Save));
 let retry=row.as_ref().is_some_and(|r|r.phase.terminal());
 let done=row.as_ref().is_some_and(|r|r.phase==Phase::Done);
 EnableWindow(GetDlgItem(hwnd,CANCEL_JOB),active as i32);EnableWindow(GetDlgItem(hwnd,RETRY),retry as i32);EnableWindow(GetDlgItem(hwnd,FOLDER),done as i32);EnableWindow(GetDlgItem(hwnd,OPEN),done as i32);EnableWindow(GetDlgItem(hwnd,PREVIEW),(done&&row.as_ref().is_some_and(|r|crate::transfer_data::text_extension(&r.name)))as i32);
}
unsafe fn refresh(d:&Dialog,hwnd:HWND){
 if d.building.get(){return}
 let sending=d.app.book.borrow().upload_pending_count();
 let title=if sending>0{format!("Менеджер передач · {sending} отправляются в чате")}else{"Менеджер передач · Hadal".into()};
 SetWindowTextW(hwnd,accounts::wide(&title).as_ptr());
 let query=get_text(GetDlgItem(hwnd,SEARCH));let rows=d.app.transfer_rows().into_iter().filter(|r|r.found(&query,&date(r.date))).collect::<Vec<_>>();
 if rows==*d.rows.borrow(){return}
 let old=selected(d,hwnd).map(|r|r.key);let list=GetDlgItem(hwnd,LIST);let top=SendMessageW(list,LB_GETTOPINDEX,0,0);d.building.set(true);SendMessageW(list,WM_SETREDRAW,0,0);SendMessageW(list,LB_RESETCONTENT,0,0);
 for r in &rows{let label=format!("{} · {} · {} · {} · {} / {} Б",r.name,r.title,date(r.date),r.phase.label(),r.bytes,r.total);SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&label).as_ptr()as isize);}
 let idx=old.and_then(|key|rows.iter().position(|r|r.key==key)).unwrap_or(0);if !rows.is_empty(){SendMessageW(list,LB_SETCURSEL,idx,0);SendMessageW(list,LB_SETTOPINDEX,top.max(0)as usize,0);}
 *d.rows.borrow_mut()=rows;SendMessageW(list,WM_SETREDRAW,1,0);InvalidateRect(list,null(),1);d.building.set(false);details(d,hwnd);
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
 if msg==WM_INITDIALOG{SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);}
 let Some(d)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Dialog).as_ref()else{return 0};
 match msg{
  WM_INITDIALOG=>{
   d.building.set(true);SetWindowTextW(hwnd,w!("Менеджер передач · Hadal"));
   let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v:i32|v*dpi/96;let mut rect:RECT=std::mem::zeroed();GetWindowRect(d.app.hwnd,&mut rect);SetWindowPos(hwnd,null_mut(),rect.left+(rect.right-rect.left-s(760))/2,rect.top+(rect.bottom-rect.top-s(500))/2,s(760),s(500),SWP_NOZORDER);
   control(hwnd,w!("STATIC"),"Имя, чат, дата (дд.мм.гггг), состояние:",0,0,12,10,710,22);
   control(hwnd,w!("EDIT"),"",SEARCH,WS_TABSTOP|ES_AUTOHSCROLL as u32,12,34,710,28);
   let list=control(hwnd,w!("LISTBOX"),"",LIST,WS_TABSTOP|WS_VSCROLL|WS_HSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32,12,70,710,244);SendMessageW(list,LB_SETHORIZONTALEXTENT,s(2100)as usize,0);
   control(hwnd,w!("STATIC"),"",DETAIL,0,12,320,710,44);
   for (id,title,x,w) in [(CANCEL_JOB,"Отменить",12,104),(RETRY,"Повторить",122,104),(FOLDER,"Папка",232,84),(OPEN,"Открыть с помощью…",322,170),(PREVIEW,"Текст",498,90),(CLEAR,"Очистить историю",594,128)]{control(hwnd,w!("BUTTON"),title,id,WS_TABSTOP|BS_PUSHBUTTON as u32,x,368,w,32);}
   control(hwnd,w!("STATIC"),"Закрытие панели не останавливает передачи. При смене профиля текущие задания не переносятся; результат может остаться неизвестным.",0,0,12,404,600,46);
   control(hwnd,w!("BUTTON"),"Закрыть",IDCANCEL,WS_TABSTOP|BS_PUSHBUTTON as u32,620,408,102,32);
   crate::visual_system::dialog_theme(hwnd);d.building.set(false);refresh(d,hwnd);details(d,hwnd);SetTimer(hwnd,1,350,None);SetFocus(GetDlgItem(hwnd,SEARCH));0
  }
  WM_TIMER=>{if d.app.transfers_scope().as_ref()!=Some(&d.scope){EndDialog(hwnd,IDCANCEL as isize);}else{d.app.transfer_maintenance();refresh(d,hwnd);}1}
  WM_COMMAND=>{let id=(wp&0xffff)as i32;if d.building.get(){return 1}if d.app.transfers_scope().as_ref()!=Some(&d.scope){EndDialog(hwnd,IDCANCEL as isize);return 1}
   match id{SEARCH=>refresh(d,hwnd),LIST=>details(d,hwnd),CANCEL_JOB=>{if let Some(r)=selected(d,hwnd){d.app.manager_cancel(&r);refresh(d,hwnd);}},CLEAR=>{*d.choice.borrow_mut()=Some(Choice::Clear);EndDialog(hwnd,IDOK as isize);},
    RETRY|FOLDER|OPEN|PREVIEW=>{if let Some(r)=selected(d,hwnd){let action=match id{RETRY=>ManagerAction::Retry,FOLDER=>ManagerAction::Folder,OPEN=>ManagerAction::Open,_=>ManagerAction::Preview};*d.choice.borrow_mut()=Some(Choice::Action(r,action));EndDialog(hwnd,IDOK as isize);}},
    IDCANCEL=>{EndDialog(hwnd,IDCANCEL as isize);},_=>{}}1}
  WM_CLOSE=>{EndDialog(hwnd,IDCANCEL as isize);1}
  WM_DESTROY=>{KillTimer(hwnd,1);1}
  WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);0}
  _=>0
 }
}
impl App{
 pub(crate) fn transfer_header(&self,m:&Model)->Option<(String,String,[i32;4])>{
    let g=self.geo.get();if g.w-g.side<405||self.locked.get()||!m.ready||m.demo||m.bot||m.stream||m.me<=0{return None}
    let r=self.resume.try_borrow().ok()?;if !r.loaded||r.aux_blocked{return None}
    let now=date_ui::now();
    let errors=r.file_tools.data.transfer_history.iter().filter(|row|row.phase==Phase::Error&&r.dev_archive.policy.allowed(row.chat)&&now>=row.date&&now.saturating_sub(row.date)<=600).count();drop(r);
    let active=self.transfer_pending_count()+self.book.try_borrow().ok()?.upload_pending_count();
    if active+errors==0{return None}
    Some((format!("Передачи: {active} активных, {errors} недавних ошибок"),if errors>0{"!".into()}else if active>99{"99+".into()}else{active.to_string()},[self.header_action_x(m,155),18,34,38]))
 }
 pub(crate) unsafe fn transfer_header_click(&self,x:i32,y:i32)->bool{
    if self.panel.open()||self.picker_open()||self.contact_is_open(){return false}
    let hit=self.model.try_borrow().ok().and_then(|m|self.transfer_header(&m)).is_some_and(|(_,_,r)|crate::composer_geometry::contains(r,x,y));
    if hit{self.transfer_manager();}hit
 }
 pub unsafe fn transfer_manager(&self){
  let Some(scope)=self.transfers_scope()else{self.alert("Менеджер передач доступен в авторизованном обычном профиле.");return};
  loop{
   if self.transfers_scope().as_ref()!=Some(&scope){return}
   let d=Dialog{app:self,scope:scope.clone(),rows:RefCell::new(Vec::new()),choice:RefCell::new(None),building:Cell::new(false)};
   let template=[STYLE,0,0,0,0,0];self.busy.set(true);
   let rv=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),self.hwnd,Some(proc),(&d as *const Dialog)as isize);
   if IsWindow(self.hwnd)!=0&&IsWindowEnabled(self.hwnd)==0{EnableWindow(self.hwnd,1);}
   self.busy.set(self.locked.get());if self.transfers_scope().as_ref()!=Some(&scope){return}
   match d.choice.into_inner(){Some(Choice::Action(r,a))=>{self.manager_request(r,a);return},Some(Choice::Clear)=>{if self.approve("Очистить историю передач","Удалить только локальный список завершённых передач этого профиля? Загруженные файлы, кэш и переписка не изменятся.","Очистить"){if self.transfers_scope().as_ref()==Some(&scope){self.manager_clear_history();}}},None=>{if rv==-1{self.alert("Не удалось открыть менеджер передач.");}return}}
  }
 }
}
