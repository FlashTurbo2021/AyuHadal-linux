//! Literal local text preview and explicit native Shell actions. No engine,
//! script evaluator, HTML parser, network path, or implicit launch.
use super::*;
use crate::transfer_data;
use std::{cell::Cell,io::Read,path::Path,ptr::{null,null_mut},os::windows::fs::{OpenOptionsExt,MetadataExt},fs};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ},System::LibraryLoader::GetModuleHandleW,UI::{Controls::{EM_SCROLLCARET,EM_GETSEL},HiDpi::GetDpiForWindow,Input::KeyboardAndMouse::{SetFocus,GetKeyState,VK_CONTROL,VK_C,VK_INSERT,VK_X},Shell::{SetWindowSubclass,DefSubclassProc,RemoveWindowSubclass},WindowsAndMessaging::*}};
#[link(name="shell32")]extern "system"{
 fn ILCreateFromPathW(path:*const u16)->*mut std::ffi::c_void;
 fn ILFree(p:*const std::ffi::c_void);
 fn SHOpenFolderAndSelectItems(p:*const std::ffi::c_void,count:u32,items:*const *const std::ffi::c_void,flags:u32)->i32;
}
struct Local{file:fs::File,_dirs:Vec<fs::File>}
impl Local{
 fn open(path:&str)->Result<Self,String>{
  if !file_tools::local(path){return Err("Нужен существующий локальный файл.".into())}
  let p=Path::new(path);let dirs=update_winfile::lock_dirs(p.parent().ok_or("Нет папки файла.")?)?;
  let file=fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|_|"Файл отсутствует или недоступен.")?;
  let m=file.metadata().map_err(|_|"Не удалось проверить файл.")?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err("Ссылки и специальные файлы не открываются.".into())}
  Ok(Self{file,_dirs:dirs})
 }
}
const STYLE:u32=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|WS_THICKFRAME|DS_MODALFRAME as u32;
const SEARCH:i32=101;const BODY:i32=102;const NEXT:i32=103;const COPY:i32=104;const INFO:i32=105;const LABEL:i32=106;
struct Dialog<'a>{owner:HWND,title:&'a str,text:&'a str,guard:&'a dyn Fn()->bool,allow_copy:bool,font:Cell<HFONT>,ui_font:Cell<HFONT>,bg:Cell<HBRUSH>,field:Cell<HBRUSH>,next:Cell<u32>}
unsafe fn ctl(hwnd:HWND,class:*const u16,id:i32,text:&str,style:u32,x:i32,y:i32,w:i32,h:i32)->HWND{
 let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v:i32|v*dpi/96;
 let h=CreateWindowExW(if id==SEARCH||id==BODY{WS_EX_CLIENTEDGE}else{0},class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,s(x),s(y),s(w),s(h),hwnd,id as HMENU,GetModuleHandleW(null()),null());if !h.is_null(){SendMessageW(h,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);crate::visual_system::native_theme(h);}h
}
/// Layout in physical pixels, deriving every control from the current client
/// area. The footer remains inside the work area even on a small HiDPI monitor.
fn geometry(w:i32,h:i32,dpi:i32,allow_copy:bool)->Vec<(i32,[i32;4])>{
 let s=|v|crate::gdi::scale(v,dpi);let gap=s(8).min((w/12).max(1));let row=s(28).min((h/6).max(1));let label=s(18).min((h/8).max(1));let inner=(w-2*gap).max(1);let btn=(s(145)).min(inner/2).max(1);let search_w=(inner-btn-gap).max(1);let y1=gap+label;let y2=y1+row+gap/2;let top=y2+label+gap/2;let foot=(h-gap-row).max(top+1);let close=s(104).min(inner/2).max(1);
 let mut rows=vec![(LABEL,[gap,gap,inner,label]),(SEARCH,[gap,y1,search_w,row]),(NEXT,[w-gap-btn,y1,btn,row]),(INFO,[gap,y2,inner,label]),(BODY,[gap,top,inner,(foot-gap/2-top).max(1)]),(IDCANCEL,[w-gap-close,foot,close,row])];
 if allow_copy{rows.push((COPY,[gap,foot,(inner-close-gap).clamp(1,s(220).max(1)),row]));}rows
}
unsafe fn relayout(hwnd:HWND,d:&Dialog){let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);let dpi=GetDpiForWindow(hwnd).max(96)as i32;for(id,[x,y,w,h])in geometry(r.right,r.bottom,dpi,d.allow_copy){let item=GetDlgItem(hwnd,id);if !item.is_null(){MoveWindow(item,x,y,w,h,1);}}}
unsafe fn fonts(hwnd:HWND,d:&Dialog){let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v|crate::gdi::scale(v,dpi);let font=|size,face|CreateFontW(-s(size),0,0,0,FW_NORMAL as i32,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,DEFAULT_QUALITY as u32,0,face);
 let ui=font(14,crate::gdi::text_face());let body=font(16,w!("Consolas"));
 if !ui.is_null(){for id in [LABEL,SEARCH,NEXT,INFO,COPY,IDCANCEL]{let h=GetDlgItem(hwnd,id);if !h.is_null(){SendMessageW(h,WM_SETFONT,ui as usize,1);}}let old=d.ui_font.replace(ui);if !old.is_null(){DeleteObject(old);}}
 if !body.is_null(){SendMessageW(GetDlgItem(hwnd,BODY),WM_SETFONT,body as usize,1);let old=d.font.replace(body);if !old.is_null(){DeleteObject(old);}}
}
unsafe fn theme(hwnd:HWND,d:&Dialog){let t=view::theme();for (cell,color) in [(&d.bg,t.base),(&d.field,t.field)]{let b=CreateSolidBrush(crate::gdi::rgb(color));if !b.is_null(){let old=cell.replace(b);if !old.is_null(){DeleteObject(old);}}}for id in [SEARCH,BODY,NEXT,COPY,IDCANCEL]{crate::visual_system::native_theme(GetDlgItem(hwnd,id));}}
unsafe fn work_rect(r:RECT)->RECT{let mut monitor:MONITORINFO=std::mem::zeroed();monitor.cbSize=size_of::<MONITORINFO>() as u32;if GetMonitorInfoW(MonitorFromRect(&r,MONITOR_DEFAULTTONEAREST),&mut monitor)==0{return r}let work=monitor.rcWork;let w=(r.right-r.left).min(work.right-work.left).max(1);let h=(r.bottom-r.top).min(work.bottom-work.top).max(1);let x=r.left.clamp(work.left,(work.right-w).max(work.left));let y=r.top.clamp(work.top,(work.bottom-h).max(work.top));RECT{left:x,top:y,right:x+w,bottom:y+h}}
unsafe extern "system" fn body_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,data:usize)->isize{
 let Some(d)=(data as *const Dialog).as_ref()else{return DefSubclassProc(hwnd,msg,wp,lp)};
 if msg==WM_NCDESTROY{RemoveWindowSubclass(hwnd,Some(body_proc),id);return DefSubclassProc(hwnd,msg,wp,lp)}
 if matches!(msg,WM_COPY|WM_CUT|WM_CONTEXTMENU|WM_KEYDOWN|WM_CHAR)&&!(d.guard)(){return 0}
 if !d.allow_copy&&(matches!(msg,WM_COPY|WM_CUT|WM_CONTEXTMENU)||(msg==WM_KEYDOWN&&GetKeyState(VK_CONTROL as i32)<0&&matches!(wp as u16,VK_C|VK_INSERT|VK_X))){return 0}
 DefSubclassProc(hwnd,msg,wp,lp)
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
 if msg==WM_INITDIALOG{SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);}
 let Some(d)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Dialog).as_ref()else{return 0};
 match msg{
  WM_INITDIALOG=>{
   if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);return 1}
   if !d.allow_copy{let mut affinity=0;if SetWindowDisplayAffinity(hwnd,WDA_EXCLUDEFROMCAPTURE)==0||GetWindowDisplayAffinity(hwnd,&mut affinity)==0||affinity!=WDA_EXCLUDEFROMCAPTURE{EndDialog(hwnd,-1);return 1}}
   SetWindowTextW(hwnd,accounts::wide(d.title).as_ptr());let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v:i32|crate::gdi::scale(v,dpi);let r=crate::gdi::owner_popup(d.owner,s(760),s(530));SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER);
   ctl(hwnd,w!("STATIC"),LABEL,"Поиск (точное совпадение):",0,12,10,230,20);ctl(hwnd,w!("EDIT"),SEARCH,"",WS_TABSTOP|ES_AUTOHSCROLL as u32,12,34,474,27);ctl(hwnd,w!("BUTTON"),NEXT,"Найти следующее",WS_TABSTOP|BS_PUSHBUTTON as u32,492,34,150,27);
   ctl(hwnd,w!("STATIC"),INFO,"Только текст · без исполнения",0,12,65,710,21);
   let body=ctl(hwnd,w!("EDIT"),BODY,"",WS_TABSTOP|WS_VSCROLL|WS_HSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32|ES_AUTOHSCROLL as u32|ES_NOHIDESEL as u32,12,88,714,350);
   if SetWindowSubclass(body,Some(body_proc),1,d as *const Dialog as usize)==0{EndDialog(hwnd,-1);return 1}SendMessageW(body,EM_SETLIMITTEXT,(transfer_data::MAX_PREVIEW*2+8)as usize,0);SetWindowTextW(body,accounts::wide(d.text).as_ptr());
   if d.allow_copy{ctl(hwnd,w!("BUTTON"),COPY,"Копировать выделенное",WS_TABSTOP|BS_PUSHBUTTON as u32,12,446,230,31);}ctl(hwnd,w!("BUTTON"),IDCANCEL,"Закрыть",WS_TABSTOP|BS_PUSHBUTTON as u32,620,446,106,31);
   fonts(hwnd,d);theme(hwnd,d);crate::visual_system::dialog_theme(hwnd);relayout(hwnd,d);SetTimer(hwnd,1,200,None);SetFocus(GetDlgItem(hwnd,SEARCH));0
  }
  WM_SIZE=>{if !GetDlgItem(hwnd,BODY).is_null(){relayout(hwnd,d);}1}
  WM_DPICHANGED=>{if let Some(r)=(lp as *const RECT).as_ref(){let r=work_rect(*r);SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);}fonts(hwnd,d);relayout(hwnd,d);1}
  WM_GETMINMAXINFO=>{let dpi=GetDpiForWindow(hwnd).max(96)as i32;let mut monitor:MONITORINFO=std::mem::zeroed();monitor.cbSize=size_of::<MONITORINFO>()as u32;let (w,h)=if GetMonitorInfoW(MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST),&mut monitor)!=0{(monitor.rcWork.right-monitor.rcWork.left,monitor.rcWork.bottom-monitor.rcWork.top)}else{(i32::MAX,i32::MAX)};if let Some(p)=(lp as *mut MINMAXINFO).as_mut(){p.ptMinTrackSize.x=crate::gdi::scale(340,dpi).min(w).max(1);p.ptMinTrackSize.y=crate::gdi::scale(260,dpi).min(h).max(1);}1}
  WM_CTLCOLORDLG=>d.bg.get() as isize,
  WM_CTLCOLOREDIT|WM_CTLCOLORSTATIC=>{let t=view::theme();let field=matches!(GetDlgCtrlID(lp as HWND),SEARCH|BODY);SetTextColor(wp as HDC,crate::gdi::rgb(t.ink));SetBkColor(wp as HDC,crate::gdi::rgb(if field{t.field}else{t.base}));if field{d.field.get()as isize}else{d.bg.get()as isize}},
  WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{crate::visual_system::refresh_current();theme(hwnd,d);RedrawWindow(hwnd,null(),null_mut(),RDW_INVALIDATE|RDW_ERASE|RDW_ALLCHILDREN);1}
  WM_TIMER=>{if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);}1}
  WM_COMMAND=>{if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);return 1}
   let id=(wp&0xffff)as i32;let body=GetDlgItem(hwnd,BODY);match id{
    SEARCH=>d.next.set(0),
    NEXT=>{let q=get_text(GetDlgItem(hwnd,SEARCH));if let Some((a,b))=transfer_data::find_utf16(d.text,&q,d.next.get()){SendMessageW(body,EM_SETSEL,a as usize,b as isize);SendMessageW(body,EM_SCROLLCARET,0,0);SetFocus(body);d.next.set(b);SetWindowTextW(GetDlgItem(hwnd,INFO),w!("Совпадение найдено"));}else{SetWindowTextW(GetDlgItem(hwnd,INFO),w!("Совпадений нет"));}},
    COPY if d.allow_copy=>{let(mut a,mut b)=(0u32,0u32);SendMessageW(body,EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);if b>a{let units=d.text.encode_utf16().collect::<Vec<_>>();if let Some(slice)=units.get(a as usize..b as usize){if let Ok(s)=String::from_utf16(slice){if let Err(e)=file_ui::clipboard(hwnd,&s){modal::notice(hwnd,"Hadal",&e);}}}}},
    IDCANCEL=>{EndDialog(hwnd,IDCANCEL as isize);},_=>{}}1}
  WM_CLOSE=>{EndDialog(hwnd,IDCANCEL as isize);1}
  WM_DESTROY=>{KillTimer(hwnd,1);1}
  WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);0}
  _=>0
 }
}
unsafe fn show(owner:HWND,name:&str,text:&str,guard:&dyn Fn()->bool,allow_copy:bool)->bool{let d=Dialog{owner,title:name,text,guard,allow_copy,font:Cell::new(null_mut()),ui_font:Cell::new(null_mut()),bg:Cell::new(null_mut()),field:Cell::new(null_mut()),next:Cell::new(0)};let template=[STYLE,0,0,0,0,0];let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,Some(proc),(&d as *const Dialog)as isize);for object in [d.font.get(),d.ui_font.get(),d.bg.get(),d.field.get()]{if !object.is_null(){DeleteObject(object);}}result!=-1}
pub(crate) unsafe fn show_reader_document(owner:HWND,name:&str,path:&str,guard:&dyn Fn()->bool,allow_copy:bool)->Result<(),String>{if !guard(){return Err("Доступ изменился.".into())}let local=Local::open(path)?;let mut bytes=Vec::new();(&local.file).take(transfer_data::MAX_PREVIEW as u64+1).read_to_end(&mut bytes).map_err(|_|"Не удалось прочитать документ.")?;let text=match transfer_data::decode(&bytes){Ok(text)=>text,Err(e)=>{if bytes.starts_with(&[0xff,0xfe])||bytes.starts_with(&[0xfe,0xff])||bytes.starts_with(&[0xef,0xbb,0xbf]){return Err(e.into())}let alt=transfer_data::decode_1251(&bytes).map_err(|_|e.to_owned())?;if !guard()||!modal::confirm(owner,"Выбор кодировки","Показать файл как Windows-1251? Только буквальный текст.","Windows-1251")||!guard(){return Err("Просмотр отменён.".into())}alt}};if !guard(){return Err("Доступ изменился.".into())}if !show(owner,name,&text,guard,allow_copy){return Err("Не удалось открыть текстовый просмотр.".into())}Ok(())}

struct HandlerGuard<'a>{valid:&'a dyn Fn()->bool}
unsafe extern "system" fn handler_tick(hwnd:HWND,msg:i32,_:usize,_:isize,data:isize)->i32{
 if msg==windows_sys::Win32::UI::Controls::TDN_TIMER{let guard=&*(data as *const HandlerGuard);if !(guard.valid)(){PostMessageW(hwnd,WM_CLOSE,0,0);}}0
}
unsafe fn choose_handler(owner:HWND,names:&[(usize,String)],valid:&dyn Fn()->bool)->usize{
 use windows_sys::Win32::UI::Controls::*;
 if !valid(){return 0}let labels=names.iter().map(|(_,n)|accounts::wide(n)).collect::<Vec<_>>();let buttons=labels.iter().enumerate().map(|(i,text)|TASKDIALOG_BUTTON{nButtonID:100+i as i32,pszButtonText:text.as_ptr()}).collect::<Vec<_>>();
 let guard=HandlerGuard{valid};let mut cfg:TASKDIALOGCONFIG=zeroed();cfg.cbSize=std::mem::size_of::<TASKDIALOGCONFIG>()as u32;cfg.hwndParent=owner;cfg.dwFlags=TDF_ALLOW_DIALOG_CANCELLATION|TDF_CALLBACK_TIMER|TDF_USE_COMMAND_LINKS;cfg.dwCommonButtons=TDCBF_CANCEL_BUTTON;cfg.pszWindowTitle=w!("Hadal · Открыть с помощью");cfg.pszMainInstruction=w!("Выбрать программу");cfg.pszContent=w!("Выбор не открывает файл; потребуется отдельное подтверждение.");cfg.cButtons=buttons.len()as u32;cfg.pButtons=buttons.as_ptr();cfg.pfCallback=Some(handler_tick);cfg.lpCallbackData=&guard as *const HandlerGuard as isize;
 let mut answer=0;if TaskDialogIndirect(&cfg,&mut answer,null_mut(),null_mut())<0||!valid(){return 0}answer.checked_sub(100).and_then(|i|names.get(i as usize)).map_or(0,|(id,_)|*id)
}

impl App{
 fn doc_guard(&self,msg:&dialogs::Message,scope:&(String,i64),revision:u64)->bool{if self.model.try_borrow().is_err()||self.resume.try_borrow().is_err()||self.files.try_borrow().is_err(){return false}self.transfers_scope().as_ref()==Some(scope)&&self.file_tools_allowed(msg.chat_id)&&self.transfer_revision(msg.chat_id,msg.id)==revision&&!msg.protected&&!msg.restricted&&msg.archive_safe&&!msg.local_deleted}
 pub unsafe fn preview_document(&self,msg:&dialogs::Message,a:&media::Attachment,path:&str)->bool{
  let Some(scope)=self.transfers_scope()else{return false};let revision=self.transfer_revision(msg.chat_id,msg.id);
  if !self.doc_guard(msg,&scope,revision)||!transfer_data::text_extension(&a.name)||a.spoiler{return false}
  let result=(||{let local=Local::open(path)?;if local.file.metadata().map_err(|_|"Файл недоступен.")?.len()>transfer_data::MAX_PREVIEW as u64{return Err("Документ превышает лимит предпросмотра 2 МиБ.".into())}
   let mut bytes=Vec::new();(&local.file).take(transfer_data::MAX_PREVIEW as u64+1).read_to_end(&mut bytes).map_err(|_|"Не удалось прочитать документ.")?;let text=match transfer_data::decode(&bytes){Ok(text)=>text,Err(e)=>{
    if bytes.starts_with(&[0xff,0xfe])||bytes.starts_with(&[0xfe,0xff])||bytes.starts_with(&[0xef,0xbb,0xbf]){return Err(e.into())}
    let alt=transfer_data::decode_1251(&bytes).map_err(|_|e.to_owned())?;
    if !self.doc_guard(msg,&scope,revision){return Err("Доступ изменился.".into())}
    if !self.approve("Выбор кодировки","Файл не является корректным Unicode. Показать как Windows-1251? Это только буквальный текст, не выполнение.","Windows-1251"){return Err("Кодировка не выбрана.".into())}
    alt
   }};Ok::<_,String>((local,text))})();
  match result{Ok((_local,text))=>{let guard=||self.doc_guard(msg,&scope,revision);self.busy.set(true);let ok=show(self.hwnd,&format!("{} · текст",a.name),&text,&guard,true);self.busy.set(self.locked.get());if !ok&&guard(){self.alert("Не удалось открыть нативное окно предпросмотра.");}ok && guard()},
   Err(e)=>{if !self.doc_guard(msg,&scope,revision){return false}if self.approve("Предпросмотр невозможен",&format!("{e}\r\nОткрыть файл выбранной программой?"),"Выбрать программу"){if self.doc_guard(msg,&scope,revision){self.external_transfer_file(msg,path,true);}}false}}
 }
 pub unsafe fn external_transfer_file(&self,msg:&dialogs::Message,path:&str,open:bool){
  let Some(scope)=self.transfers_scope()else{return};let revision=self.transfer_revision(msg.chat_id,msg.id);if !self.doc_guard(msg,&scope,revision){return}
  let local=match Local::open(path){Ok(f)=>f,Err(e)=>{self.alert(&e);return}};
  let mut magic=[0u8;8];let n=(&local.file).read(&mut magic).unwrap_or(0);let executable=magic[..n].starts_with(b"MZ")||magic[..n].starts_with(b"\x7fELF")||magic[..n].starts_with(b"#!");
  if open&&(transfer_data::risky_extension(path)||executable)&&!self.approve("Исполняемый или неизвестный тип",&format!("Путь: {path}\r\nВыбранная внешняя программа может выполнить код. Продолжить только если доверяешь файлу."),"Выбрать программу"){return}
  if !self.doc_guard(msg,&scope,revision){return}
  if open{
    use windows::{core::PCWSTR,Win32::{UI::Shell::{SHAssocEnumHandlers,ASSOC_FILTER_NONE,IAssocHandler,SHCreateItemFromParsingName,IShellItem,BHID_DataObject},System::Com::{CoTaskMemFree,IDataObject}}};
    let mut handlers:Vec<(IAssocHandler,String)>=vec![];if let Some(ext)=Path::new(path).extension().and_then(|e|e.to_str()).filter(|e|!e.is_empty()&&e.len()<=24&&e.bytes().all(|b|b.is_ascii_alphanumeric())){let e=accounts::wide(&format!(".{ext}"));if let Ok(list)=SHAssocEnumHandlers(PCWSTR(e.as_ptr()),ASSOC_FILTER_NONE){for _ in 0..32{let mut row=[None];let mut fetched=0;if list.Next(&mut row,Some(&mut fetched)).is_err()||fetched!=1{break}let Some(h)=row[0].take()else{continue};if let Ok(p)=h.GetUIName(){let name=p.to_string().unwrap_or_default();CoTaskMemFree(Some(p.0.cast()));if !name.is_empty(){handlers.push((h,notice_data::safe_text(&name,100)));}}}}}
    let mut items=handlers.iter().enumerate().map(|(i,(_,n))|(3000+i,n.clone())).collect::<Vec<_>>();items.push((1,"Выбрать другую программу (.exe)".into()));self.busy.set(true);let choice=choose_handler(self.hwnd,&items,&||self.doc_guard(msg,&scope,revision));self.busy.set(self.locked.get());if !self.doc_guard(msg,&scope,revision){return}
    if choice==1{self.busy.set(true);let result=file_ui::pick_program(self.hwnd,&||self.doc_guard(msg,&scope,revision));self.busy.set(self.locked.get());let Ok(Some(v))=result else{return};if !self.doc_guard(msg,&scope,revision){return}let Some(exe)=crate::tgs::codec::lock_local(Path::new(&v),u64::MAX)else{return};if !exe.path.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("exe")){self.alert("Выбери программу .exe");return}if self.approve("Открыть внешней программой?",&format!("{} · {path}",exe.path.display()),"Открыть")&&self.doc_guard(msg,&scope,revision){if let Err(e)=std::process::Command::new(&exe.path).arg(path).spawn(){self.alert(&e.to_string());}}}
    else if let Some((handler,name))=choice.checked_sub(3000).and_then(|i|handlers.get(i)){if self.approve("Открыть внешней программой?",&format!("{name} · {path}"),"Открыть")&&self.doc_guard(msg,&scope,revision){let wide=accounts::wide(path);let result=(||->windows::core::Result<()>{let item:IShellItem=SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()),None)?;let data:IDataObject=item.BindToHandler(None,&BHID_DataObject)?;if self.doc_guard(msg,&scope,revision){handler.Invoke(&data)?;}Ok(())})();if let Err(e)=result{self.alert(&e.to_string());}}}
    drop(local);return
  }
  let wide=accounts::wide(path);self.busy.set(true);let pidl=ILCreateFromPathW(wide.as_ptr());let hr=if pidl.is_null(){-1}else{let h=SHOpenFolderAndSelectItems(pidl,0,null(),0);ILFree(pidl);h};self.busy.set(self.locked.get());drop(local);if hr<0&&hr as u32!=0x800704c7{self.alert(&format!("Windows: 0x{:08X}",hr as u32));}
 }
}


#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn adaptive_preview_controls_fit_work_area(){for dpi in [96,120,144,192]{for (w,h) in [(640,460),(800,600),(420,300),(1440,900)]{for copy in [true,false]{let rows=geometry(w,h,dpi,copy);for (id,[x,y,ww,hh]) in rows{assert!(x>=0&&y>=0&&ww>0&&hh>0&&x+ww<=w&&y+hh<=h,"{id} at {dpi} {w}×{h}");}}}}}
 #[test]fn native_preview_source_is_local_regular_and_locked(){
  let root=std::env::temp_dir().join(format!("hadal-doc-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();let path=root.join("test.md");fs::write(&path,b"**literal**\nscript").unwrap();
  let f=Local::open(path.to_str().unwrap()).unwrap();let mut bytes=Vec::new();(&f.file).read_to_end(&mut bytes).unwrap();assert_eq!(transfer_data::decode(&bytes).unwrap(),"**literal**\r\nscript");assert!(fs::write(&path,b"changed").is_err());assert!(Local::open(root.to_str().unwrap()).is_err());drop(f);fs::remove_dir_all(root).unwrap();
 }
}
