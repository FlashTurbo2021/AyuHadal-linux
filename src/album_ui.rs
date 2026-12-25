//! Attachment order and actual per-item TDLib captions. The dialog edits a
//! private copy; saved changes apply only to the same live composer scope.
use super::*;
use crate::interaction::Upload;
use serde_json::{json,Value};
use std::{cell::{Cell,RefCell},ptr::{null,null_mut}};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,UI::{Controls::{MakeDragList,LBItemFromPt,DrawInsert,DRAGLISTMSGSTRING,DRAGLISTINFO,DL_BEGINDRAG,DL_DRAGGING,DL_DROPPED,DL_CANCELDRAG,DL_MOVECURSOR,DL_STOPCURSOR,DRAWITEMSTRUCT},HiDpi::GetDpiForWindow,Input::KeyboardAndMouse::{EnableWindow,IsWindowEnabled,SetFocus},WindowsAndMessaging::*}};
// Only the documented formattedText fields are accepted from the draft.
fn format(text:&str,source:&Value)->Value{
 let adjusted=crate::rich::adjust(source,text);
 json!({"@type":"formattedText","text":text,"entities":adjusted["entities"].as_array().cloned().unwrap_or_default()})
}
pub(crate) fn restore_caption(v:&Value)->Option<Option<Value>>{
 if v.is_null(){return Some(None)}
 let text=v["text"].as_str()?;let units=text.encode_utf16().count();
 if units>crate::text_data::EDITOR_LIMIT||text.contains('\0'){return None}
 let mut bounds=vec![0];let mut at=0;for c in text.chars(){at+=c.len_utf16();bounds.push(at);}
 let entities=v["entities"].as_array()?;if entities.len()>4096{return None}
 for e in entities{let start=usize::try_from(e["offset"].as_i64()?).ok()?;let len=usize::try_from(e["length"].as_i64()?).ok()?;let end=start.checked_add(len)?;if len==0||end>units||bounds.binary_search(&start).is_err()||bounds.binary_search(&end).is_err()||!e["type"]["@type"].is_string(){return None}}
 Some((!text.is_empty()).then(||json!({"@type":"formattedText","text":text,"entities":entities})))
}
pub(crate) fn captions(files:&[Upload],body:&str,source:&Value,limit:usize)->Result<Vec<Value>,String>{
 let mut out=Vec::with_capacity(files.len());
 for (i,f) in files.iter().enumerate(){
  let fmt=if let Some(v)=&f.caption{if i==0&&!body.trim().is_empty(){return Err("У первого вложения уже есть отдельная подпись. Открой «Порядок и подписи», перенеси или очисти текст в поле сообщения.".into())}restore_caption(v).ok_or("Повреждённая подпись вложения.")?.unwrap_or_else(||format("",&Value::Null))}else if i==0{format(body,source)}else{format("",&Value::Null)};
  let text=crate::text_data::source_text(&fmt);if !text.is_empty()&&!f.actual_kind().caption(){return Err(format!("Вложение {} не поддерживает подписи.",i+1))}if text.encode_utf16().count()>limit{return Err(format!("Подпись вложения {} превышает лимит Telegram ({limit}).",i+1))}out.push(fmt);
 }
 Ok(out)
}
fn move_row<T>(rows:&mut Vec<T>,from:usize,to:usize)->bool{if from>=rows.len()||to>=rows.len()||from==to{return false}let item=rows.remove(from);rows.insert(to,item);true}
const LIST:i32=101;const DETAIL:i32=102;const PREVIEW:i32=103;const UP:i32=104;const DOWN:i32=105;const CAPTION:i32=106;const CLEAR:i32=107;const SAVE:i32=IDOK;
const SS_OWNERDRAW:u32=0x000D; // Win32 STATIC owner-draw style (winuser.h).
const STYLE:u32=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|WS_THICKFRAME|DS_MODALFRAME as u32;
#[derive(Clone,PartialEq,Eq)]struct Scope{profile:profiles::Profile,chat:i64,topic:i32,target:Value}
impl App{
 fn album_scope(&self)->Option<Scope>{if self.locked.get(){return None}let profile=self.profile()?;let m=self.model.borrow();if !m.ready||m.demo||m.stream||m.selected()?.private{return None}Some(Scope{profile,chat:m.current_id()?,topic:m.selected()?.forum.active,target:m.selected()?.forum.target()})}
 pub unsafe fn album_editor(&self){
  let Some(scope)=self.album_scope()else{self.alert("Предпросмотр вложений недоступен в этом режиме.");return};
  if self.attachment_pending()||self.resume.borrow().missing_count()>0{self.alert("Дождись подготовки или восстанови все вложения перед изменением порядка.");return}
  let originals=self.ui.borrow().uploads.clone();if originals.is_empty(){return}let body=get_text(self.editor);let original_format=self.ui.borrow().format.clone();let mut rows=originals.clone();
  // When entering the preview, bind any existing main caption to its actual
  // first item, preserving rich entities. Cancel leaves the editor unchanged.
  let consume=!body.trim().is_empty()&&rows[0].caption.is_none()&&rows[0].actual_kind().caption()&&body.encode_utf16().count()<=self.text_limits().caption;
  if consume{rows[0].caption=Some(format(&body,&original_format));}
  let d=Dialog{app:self,scope:scope.clone(),originals:&originals,body:&body,original_format:&original_format,consume,rows:RefCell::new(rows),drag:Cell::new(None),drag_msg:Cell::new(0),rebuilding:Cell::new(false),pictures:RefCell::new(Default::default()),base:Cell::new(null_mut()),field:Cell::new(null_mut())};
  let template=[STYLE,0,0,0,0,0];let old=self.busy.replace(true);
  let rv=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),self.hwnd,Some(proc),(&d as *const Dialog)as isize);
  self.busy.set(old||self.locked.get());if rv!=SAVE as isize||!d.valid(){if rv==-1{self.alert("Не удалось открыть список вложений.")}return}
  let rows=d.rows.into_inner();if rows.iter().any(|f|!self.model.borrow().can_media(f.actual_kind())){self.alert("Права на отправку изменились.");return}
  if consume{
   self.update_input(&accounts::wide(""));
   // Reply and routing markers still belong to the composer, not the item.
   let mut ui=self.ui.borrow_mut();let mut fmt=ui.format.clone();if let Some(o)=fmt.as_object_mut(){o.remove("text");o.remove("entities");}ui.format=fmt;
  }
  self.ui.borrow_mut().uploads=rows;self.refresh_ui();if let Err(e)=self.checkpoint_later(){self.alert(&format!("Не удалось сохранить черновик на диск: {e}"));}if self.active.get(){SetFocus(self.editor);}
 }
}
struct Dialog<'a>{app:&'a App,scope:Scope,originals:&'a[Upload],body:&'a str,original_format:&'a Value,consume:bool,rows:RefCell<Vec<Upload>>,drag:Cell<Option<usize>>,drag_msg:Cell<u32>,rebuilding:Cell<bool>,pictures:RefCell<crate::pictures::Cache>,base:Cell<HBRUSH>,field:Cell<HBRUSH>}
impl Dialog<'_>{
 unsafe fn valid(&self)->bool{!self.app.attachment_pending()&&self.app.resume.borrow().missing_count()==0&&self.app.album_scope().as_ref()==Some(&self.scope)&&get_text(self.app.editor)==self.body&&{let ui=self.app.ui.borrow();ui.edit.is_none()&&ui.format==*self.original_format&&ui.uploads.len()==self.originals.len()&&ui.uploads.iter().zip(self.originals).all(|(a,b)|a.same_configuration(b))}}
}
unsafe fn control(h:HWND,class:*const u16,text:&str,id:i32,style:u32)->HWND{let child=CreateWindowExW(if id==LIST{WS_EX_CLIENTEDGE}else{0},class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,0,0,0,0,h,id as HMENU,GetModuleHandleW(null()),null());if !child.is_null(){SendMessageW(child,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);crate::visual_system::native_theme(child);}child}
unsafe fn selection(h:HWND)->Option<usize>{usize::try_from(SendMessageW(GetDlgItem(h,LIST),LB_GETCURSEL,0,0)).ok()}
unsafe fn layout(h:HWND){let mut r:RECT=std::mem::zeroed();GetClientRect(h,&mut r);let dpi=GetDpiForWindow(h).max(96) as i32;let s=|v:i32|crate::gdi::scale(v,dpi);let gap=s(10);let w=(r.right-gap*2).max(1);let height=r.bottom.max(1);let preview=(w/3).clamp(s(110),s(180)).min(w/2);let left=(w-preview-gap).max(1);let top=s(34);let bottom=s(106);let button=((w-s(12))/4).max(1);let pane=(height-top-bottom).max(s(40));
 for(id,x,y,ww,hh)in [(110,gap,gap,w,s(24)),(LIST,gap,top,left,pane),(PREVIEW,gap+left+gap,top,preview,pane.min(preview)),(DETAIL,gap,top+pane+s(4),w,s(32)),(UP,gap,height-s(64),button,s(27)),(DOWN,gap+button+s(4),height-s(64),button,s(27)),(CAPTION,gap+2*(button+s(4)),height-s(64),button,s(27)),(CLEAR,gap+3*(button+s(4)),height-s(64),button,s(27)),(SAVE,(r.right-gap-s(202)).max(gap),height-s(32),s(96),s(27)),(IDCANCEL,(r.right-gap-s(100)).max(gap),height-s(32),s(100),s(27))]{MoveWindow(GetDlgItem(h,id),x,y,ww,hh,1);}
}
unsafe fn detail(d:&Dialog,h:HWND){let i=selection(h);let rows=d.rows.borrow();let f=i.and_then(|i|rows.get(i));let label=f.map(|f|{let caption=f.caption.as_ref().map(crate::text_data::source_text).unwrap_or_default();let text=crate::preview_privacy::redact(d.scope.chat,0,caption,&f.caption.as_ref().map(|c|crate::rich_semantics::masked(caption,c)).unwrap_or_default());format!("{} · {}{}",f.name,f.actual_kind().label(),if text.trim().is_empty(){String::new()}else{format!(" · {}",text.lines().next().unwrap_or_default().chars().take(100).collect::<String>())})}).unwrap_or_default();SetWindowTextW(GetDlgItem(h,DETAIL),accounts::wide(&label).as_ptr());
 for (id,on) in [(UP,i.is_some_and(|i|i>0)),(DOWN,i.is_some_and(|i|i+1<rows.len())),(CAPTION,f.is_some_and(|f|f.actual_kind().caption())),(CLEAR,f.is_some_and(|f|f.caption.is_some()))]{EnableWindow(GetDlgItem(h,id),on as i32);}InvalidateRect(GetDlgItem(h,PREVIEW),null(),1);
}
unsafe fn refresh(d:&Dialog,h:HWND,selected:usize){d.rebuilding.set(true);let list=GetDlgItem(h,LIST);SendMessageW(list,WM_SETREDRAW,0,0);SendMessageW(list,LB_RESETCONTENT,0,0);for (i,f) in d.rows.borrow().iter().enumerate(){let line=format!("{:02}. {}{}{}",i+1,f.name,if f.caption.is_some(){" · подпись"}else{""},if f.spoiler{" · спойлер"}else{""});SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&line).as_ptr()as isize);}SendMessageW(list,LB_SETCURSEL,selected,0);SendMessageW(list,WM_SETREDRAW,1,0);InvalidateRect(list,null(),1);d.rebuilding.set(false);detail(d,h);}
unsafe fn proc_inner(d:&Dialog,h:HWND,msg:u32,wp:usize,lp:isize)->isize{
 if msg==d.drag_msg.get()&&msg!=0{let Some(info)=(lp as *const DRAGLISTINFO).as_ref()else{return 0};if !d.valid()||info.hWnd!=GetDlgItem(h,LIST){return 0}let list=info.hWnd;let at=usize::try_from(LBItemFromPt(list,info.ptCursor,1)).ok().filter(|i|*i<d.rows.borrow().len());let result=match info.uNotification{DL_BEGINDRAG=>{d.drag.set(at);at.is_some() as isize},DL_DRAGGING=>{DrawInsert(h,list,at.map_or(-1,|i|i as i32));if at.is_some(){DL_MOVECURSOR as isize}else{DL_STOPCURSOR as isize}},DL_DROPPED=>{DrawInsert(h,list,-1);if let (Some(from),Some(to))=(d.drag.take(),at){if move_row(&mut d.rows.borrow_mut(),from,to){refresh(d,h,to);}}0},DL_CANCELDRAG=>{DrawInsert(h,list,-1);d.drag.set(None);0},_=>0};SetWindowLongPtrW(h,DWLP_MSGRESULT as i32,result);return 1}
 match msg{
  WM_INITDIALOG=>{
   SetWindowTextW(h,w!("Порядок и подписи вложений · Hadal"));let dpi=GetDpiForWindow(h).max(96)as i32;let rect=crate::gdi::owner_popup(d.app.hwnd,crate::gdi::scale(650,dpi),crate::gdi::scale(454,dpi));SetWindowPos(h,null_mut(),rect.left,rect.top,rect.right-rect.left,rect.bottom-rect.top,SWP_NOZORDER);
   let t=view::theme();d.base.set(CreateSolidBrush(crate::gdi::rgb(t.base)));d.field.set(CreateSolidBrush(crate::gdi::rgb(t.field)));
   control(h,w!("STATIC"),if d.consume{"Перетаскивай элементы; основная подпись уже привязана к первому файлу."}else{"Перетаскивай элементы или используй кнопки. Подпись принадлежит файлу."},110,0);
   let list=control(h,w!("LISTBOX"),"",LIST,WS_TABSTOP|WS_VSCROLL|WS_HSCROLL|LBS_NOTIFY as u32|LBS_NOINTEGRALHEIGHT as u32);SendMessageW(list,LB_SETHORIZONTALEXTENT,crate::gdi::scale(1000,dpi)as usize,0);d.drag_msg.set(RegisterWindowMessageW(DRAGLISTMSGSTRING));let _=MakeDragList(list);
   control(h,w!("STATIC"),"",PREVIEW,SS_OWNERDRAW as u32);control(h,w!("STATIC"),"",DETAIL,0);
   for (id,text) in [(UP,"Выше ↑"),(DOWN,"Ниже ↓"),(CAPTION,"Подпись…"),(CLEAR,"Без подписи"),(SAVE,"Сохранить"),(IDCANCEL,"Отмена")]{control(h,w!("BUTTON"),text,id,WS_TABSTOP|BS_PUSHBUTTON as u32);}
   layout(h);crate::visual_system::dialog_theme(h);refresh(d,h,0);SetTimer(h,1,250,None);SetFocus(list);0
  }
  WM_SIZE=>{if !GetDlgItem(h,LIST).is_null(){layout(h);}1}
  WM_DPICHANGED=>{if let Some(r)=(lp as *const RECT).as_ref(){SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);}layout(h);1}
  WM_GETMINMAXINFO=>{let dpi=GetDpiForWindow(h).max(96)as i32;if let Some(p)=(lp as *mut MINMAXINFO).as_mut(){p.ptMinTrackSize.x=crate::gdi::scale(490,dpi);p.ptMinTrackSize.y=crate::gdi::scale(330,dpi);}1}
  WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{crate::visual_system::refresh_current();let t=view::theme();for (cell,color) in [(&d.base,t.base),(&d.field,t.field)]{let old=cell.replace(CreateSolidBrush(crate::gdi::rgb(color)));if !old.is_null(){DeleteObject(old);}}RedrawWindow(h,null(),null_mut(),RDW_INVALIDATE|RDW_ERASE|RDW_ALLCHILDREN);1}
  WM_TIMER=>{if !d.valid(){EndDialog(h,IDCANCEL as isize);}1}
  WM_COMMAND=>{if d.rebuilding.get(){return 1}if !d.valid(){EndDialog(h,IDCANCEL as isize);return 1}let id=(wp&0xffff)as i32;match id{
   LIST=>detail(d,h),UP|DOWN=>{if let Some(i)=selection(h){let to=if id==UP{i.saturating_sub(1)}else{i+1};if move_row(&mut d.rows.borrow_mut(),i,to){refresh(d,h,to)}}},
   CAPTION=>{if let Some(i)=selection(h){let old=d.rows.borrow().get(i).cloned();if let Some(f)=old.filter(|f|f.actual_kind().caption()){let previous=f.caption.as_ref().map(crate::text_data::source_text).unwrap_or_default();let hint=format!("Подпись для {}. Лимит Telegram: {} единиц UTF-16.",f.name,d.app.text_limits().caption);if let Some(text)=modal::guarded_multiline(h,"Подпись вложения",&hint,previous,d.app.text_limits().caption,&||d.valid()){if d.valid()&&text.encode_utf16().count()<=d.app.text_limits().caption{d.rows.borrow_mut()[i].caption=(!text.is_empty()).then(||format(&text,f.caption.as_ref().unwrap_or(&Value::Null)));refresh(d,h,i);}}}}},
   CLEAR=>{if let Some(i)=selection(h){if let Some(f)=d.rows.borrow_mut().get_mut(i){f.caption=None;}refresh(d,h,i);}},SAVE=>{let body=if d.consume{""}else{d.body};match captions(&d.rows.borrow(),body,d.original_format,d.app.text_limits().caption){Ok(_)=>{EndDialog(h,SAVE as isize);},Err(e)=>{modal::confirm(h,"Проверь подписи",&e,"Понятно");}}},IDCANCEL=>{EndDialog(h,IDCANCEL as isize);},_=>{}}1}
  WM_DRAWITEM=>{let Some(item)=(lp as *const DRAWITEMSTRUCT).as_ref()else{return 0};if item.CtlID!=PREVIEW as u32{return 0}FillRect(item.hDC,&item.rcItem,d.field.get());if !d.valid(){return 1}let rows=d.rows.borrow();let f=selection(h).and_then(|i|rows.get(i));let painted=f.is_some_and(|f|!f.spoiler&&f.actual_kind()==crate::media_input::Kind::Photo&&f.recent_lock.as_ref().is_some_and(|g|g.matches_path(&f.path)&&d.pictures.borrow_mut().paint_locked(h,item.hDC,&f.path,item.rcItem,crate::pictures::Shape::Image(0),g)));
   if !painted{let label=f.map_or("Нет вложения",|f|if f.spoiler{"Спойлер"}else{f.actual_kind().label()});let text=accounts::wide(label);let t=view::theme();SetBkMode(item.hDC,TRANSPARENT as i32);SetTextColor(item.hDC,crate::gdi::rgb(t.ink));let mut r=item.rcItem;DrawTextW(item.hDC,text.as_ptr(),-1,&mut r,DT_CENTER|DT_VCENTER|DT_SINGLELINE|DT_NOPREFIX);}1}
  crate::pictures::READY=>{d.pictures.borrow_mut().drain();InvalidateRect(GetDlgItem(h,PREVIEW),null(),1);1}
  WM_CTLCOLORDLG=>d.base.get() as isize,WM_CTLCOLORLISTBOX|WM_CTLCOLORSTATIC=>{let t=view::theme();let list=msg==WM_CTLCOLORLISTBOX;SetTextColor(wp as HDC,crate::gdi::rgb(t.ink));SetBkColor(wp as HDC,crate::gdi::rgb(if list{t.field}else{t.base}));if list{d.field.get() as isize}else{d.base.get()as isize}},
  WM_CLOSE=>{EndDialog(h,IDCANCEL as isize);1},WM_DESTROY=>{KillTimer(h,1);for b in [d.base.replace(null_mut()),d.field.replace(null_mut())]{if !b.is_null(){DeleteObject(b);}}1},WM_NCDESTROY=>{SetWindowLongPtrW(h,GWLP_USERDATA,0);0},_=>0
 }
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);}let Some(d)=(GetWindowLongPtrW(h,GWLP_USERDATA)as *const Dialog).as_ref()else{return 0};proc_inner(d,h,msg,wp,lp)}
#[cfg(test)]mod tests{use super::*;#[test]fn caption_scope_and_order(){let mut rows=vec!["a","b","c"];assert!(move_row(&mut rows,2,0));assert_eq!(rows,vec!["c","a","b"]);assert!(!move_row(&mut rows,9,0));let v=format("abc",&json!({"text":"abc","entities":[{"offset":0,"length":3,"type":{"@type":"textEntityTypeBold"}}],"reply_quote":{"secret":1}}));assert_eq!(v["entities"].as_array().unwrap().len(),1);assert!(v["reply_quote"].is_null());assert_eq!(restore_caption(&v),Some(Some(v.clone())));assert!(restore_caption(&json!({"text":"abc","entities":[{"offset":0,"length":4,"type":{"@type":"textEntityTypeBold"}}]})).is_none());}}
