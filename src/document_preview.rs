//! Literal local text preview and explicit native Shell actions. No engine,
//! script evaluator, HTML parser, network path, or implicit launch.
use super::*;
use crate::transfer_data;
use std::{cell::Cell,io::Read,path::Path,ptr::{null,null_mut},os::windows::fs::{OpenOptionsExt,MetadataExt},fs};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ},System::LibraryLoader::GetModuleHandleW,UI::{Controls::{EM_SCROLLCARET,EM_GETSEL},HiDpi::GetDpiForWindow,Input::KeyboardAndMouse::SetFocus,Shell::{SHOpenWithDialog,OPENASINFO,OAIF_EXEC,SetWindowSubclass,DefSubclassProc,RemoveWindowSubclass},WindowsAndMessaging::*}};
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
const STYLE:u32=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32;
const SEARCH:i32=101;const BODY:i32=102;const NEXT:i32=103;const COPY:i32=104;const INFO:i32=105;
struct Dialog<'a>{owner:HWND,title:&'a str,text:&'a str,guard:&'a dyn Fn()->bool,font:Cell<HFONT>,next:Cell<u32>}
unsafe fn ctl(hwnd:HWND,class:*const u16,id:i32,text:&str,style:u32,x:i32,y:i32,w:i32,h:i32)->HWND{
 let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v:i32|v*dpi/96;
 let h=CreateWindowExW(if id==SEARCH||id==BODY{WS_EX_CLIENTEDGE}else{0},class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,s(x),s(y),s(w),s(h),hwnd,id as HMENU,GetModuleHandleW(null()),null());if !h.is_null(){SendMessageW(h,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);}h
}
unsafe extern "system" fn body_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,data:usize)->isize{
 let Some(d)=(data as *const Dialog).as_ref()else{return DefSubclassProc(hwnd,msg,wp,lp)};
 if msg==WM_NCDESTROY{RemoveWindowSubclass(hwnd,Some(body_proc),id);return DefSubclassProc(hwnd,msg,wp,lp)}
 if matches!(msg,WM_COPY|WM_CUT|WM_CONTEXTMENU|WM_KEYDOWN|WM_CHAR)&&!(d.guard)(){return 0}
 DefSubclassProc(hwnd,msg,wp,lp)
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
 if msg==WM_INITDIALOG{SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);}
 let Some(d)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Dialog).as_ref()else{return 0};
 match msg{
  WM_INITDIALOG=>{
   if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);return 1}
   SetWindowTextW(hwnd,accounts::wide(d.title).as_ptr());let dpi=GetDpiForWindow(hwnd).max(96)as i32;let s=|v:i32|v*dpi/96;let mut r:RECT=std::mem::zeroed();GetWindowRect(d.owner,&mut r);SetWindowPos(hwnd,null_mut(),r.left+(r.right-r.left-s(760))/2,r.top+(r.bottom-r.top-s(530))/2,s(760),s(530),SWP_NOZORDER);
   ctl(hwnd,w!("STATIC"),0,"Поиск (точное совпадение):",0,12,10,230,20);ctl(hwnd,w!("EDIT"),SEARCH,"",WS_TABSTOP|ES_AUTOHSCROLL as u32,12,34,474,27);ctl(hwnd,w!("BUTTON"),NEXT,"Найти следующее",WS_TABSTOP|BS_PUSHBUTTON as u32,492,34,150,27);
   ctl(hwnd,w!("STATIC"),INFO,"Только текст · без исполнения",0,12,65,710,21);
   let body=ctl(hwnd,w!("EDIT"),BODY,"",WS_TABSTOP|WS_VSCROLL|WS_HSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|ES_AUTOVSCROLL as u32|ES_AUTOHSCROLL as u32|ES_NOHIDESEL as u32,12,88,714,350);
   let font=CreateFontW(-s(16),0,0,0,FW_NORMAL as i32,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,DEFAULT_QUALITY as u32,FIXED_PITCH as u32|FF_MODERN as u32,w!("Consolas"));d.font.set(font);if !font.is_null(){SendMessageW(body,WM_SETFONT,font as usize,1);}
   if SetWindowSubclass(body,Some(body_proc),1,d as *const Dialog as usize)==0{EndDialog(hwnd,-1);return 1}SendMessageW(body,EM_SETLIMITTEXT,(transfer_data::MAX_PREVIEW*2+8)as usize,0);SetWindowTextW(body,accounts::wide(d.text).as_ptr());
   ctl(hwnd,w!("BUTTON"),COPY,"Копировать выделенное",WS_TABSTOP|BS_PUSHBUTTON as u32,12,446,230,31);ctl(hwnd,w!("BUTTON"),IDCANCEL,"Закрыть",WS_TABSTOP|BS_PUSHBUTTON as u32,620,446,106,31);
   SetTimer(hwnd,1,200,None);SetFocus(GetDlgItem(hwnd,SEARCH));0
  }
  WM_TIMER=>{if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);}1}
  WM_COMMAND=>{if !(d.guard)(){EndDialog(hwnd,IDCANCEL as isize);return 1}
   let id=(wp&0xffff)as i32;let body=GetDlgItem(hwnd,BODY);match id{
    SEARCH=>d.next.set(0),
    NEXT=>{let q=get_text(GetDlgItem(hwnd,SEARCH));if let Some((a,b))=transfer_data::find_utf16(d.text,&q,d.next.get()){SendMessageW(body,EM_SETSEL,a as usize,b as isize);SendMessageW(body,EM_SCROLLCARET,0,0);SetFocus(body);d.next.set(b);SetWindowTextW(GetDlgItem(hwnd,INFO),w!("Совпадение найдено"));}else{SetWindowTextW(GetDlgItem(hwnd,INFO),w!("Совпадений нет"));}},
    COPY=>{let(mut a,mut b)=(0u32,0u32);SendMessageW(body,EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);if b>a{let units=d.text.encode_utf16().collect::<Vec<_>>();if let Some(slice)=units.get(a as usize..b as usize){if let Ok(s)=String::from_utf16(slice){if let Err(e)=file_ui::clipboard(hwnd,&s){MessageBoxW(hwnd,accounts::wide(&e).as_ptr(),w!("Hadal"),MB_OK|MB_ICONWARNING);}}}}},
    IDCANCEL=>{EndDialog(hwnd,IDCANCEL as isize);},_=>{}}1}
  WM_CLOSE=>{EndDialog(hwnd,IDCANCEL as isize);1}
  WM_DESTROY=>{KillTimer(hwnd,1);1}
  WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);0}
  _=>0
 }
}
unsafe fn show(owner:HWND,name:&str,text:&str,guard:&dyn Fn()->bool)->bool{let d=Dialog{owner,title:name,text,guard,font:Cell::new(null_mut()),next:Cell::new(0)};let template=[STYLE,0,0,0,0,0];let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,Some(proc),(&d as *const Dialog)as isize);if !d.font.get().is_null(){DeleteObject(d.font.get());}result!=-1}
impl App{
 fn doc_guard(&self,msg:&dialogs::Message,scope:&(String,i64),revision:u64)->bool{self.transfers_scope().as_ref()==Some(scope)&&self.file_tools_allowed(msg.chat_id)&&self.transfer_revision(msg.chat_id,msg.id)==revision&&!msg.protected&&!msg.restricted&&msg.archive_safe&&!msg.local_deleted}
 pub unsafe fn preview_document(&self,msg:&dialogs::Message,a:&media::Attachment,path:&str){
  let Some(scope)=self.transfers_scope()else{return};let revision=self.transfer_revision(msg.chat_id,msg.id);
  if !self.doc_guard(msg,&scope,revision)||!transfer_data::text_extension(&a.name)||a.spoiler{return}
  let result=(||{let local=Local::open(path)?;if local.file.metadata().map_err(|_|"Файл недоступен.")?.len()>transfer_data::MAX_PREVIEW as u64{return Err("Документ превышает лимит предпросмотра 2 МиБ.".into())}
   let mut bytes=Vec::new();(&local.file).take(transfer_data::MAX_PREVIEW as u64+1).read_to_end(&mut bytes).map_err(|_|"Не удалось прочитать документ.")?;let text=match transfer_data::decode(&bytes){Ok(text)=>text,Err(e)=>{
    if bytes.starts_with(&[0xff,0xfe])||bytes.starts_with(&[0xfe,0xff])||bytes.starts_with(&[0xef,0xbb,0xbf]){return Err(e.into())}
    let alt=transfer_data::decode_1251(&bytes).map_err(|_|e.to_owned())?;
    if !self.doc_guard(msg,&scope,revision){return Err("Доступ изменился.".into())}
    if !self.approve("Выбор кодировки","Файл не является корректным Unicode. Показать как Windows-1251? Это только буквальный текст, не выполнение.","Windows-1251"){return Err("Кодировка не выбрана.".into())}
    alt
   }};Ok::<_,String>((local,text))})();
  match result{Ok((_local,text))=>{let guard=||self.doc_guard(msg,&scope,revision);self.busy.set(true);let ok=show(self.hwnd,&format!("{} · текст",a.name),&text,&guard);self.busy.set(self.locked.get());if !ok&&guard(){self.alert("Не удалось открыть нативное окно предпросмотра.");}},
   Err(e)=>{if !self.doc_guard(msg,&scope,revision){return}if self.approve("Предпросмотр невозможен",&format!("{e}\r\nОткрыть файл выбранной программой?"),"Выбрать программу"){if self.doc_guard(msg,&scope,revision){self.external_transfer_file(msg,path,true);}}}}
 }
 pub unsafe fn external_transfer_file(&self,msg:&dialogs::Message,path:&str,open:bool){
  let Some(scope)=self.transfers_scope()else{return};let revision=self.transfer_revision(msg.chat_id,msg.id);if !self.doc_guard(msg,&scope,revision){return}
  let local=match Local::open(path){Ok(f)=>f,Err(e)=>{self.alert(&e);return}};
  let mut magic=[0u8;8];let n=(&local.file).read(&mut magic).unwrap_or(0);let executable=magic[..n].starts_with(b"MZ")||magic[..n].starts_with(b"\x7fELF")||magic[..n].starts_with(b"#!");
  if open&&(transfer_data::risky_extension(path)||executable)&&!self.approve("Исполняемый или неизвестный тип",&format!("Путь: {path}\r\nВыбранная внешняя программа может выполнить код. Продолжить только если доверяешь файлу."),"Выбрать программу"){return}
  if !self.doc_guard(msg,&scope,revision){return}
  let wide=accounts::wide(path);self.busy.set(true);
  let hr=if open{SHOpenWithDialog(self.hwnd,&OPENASINFO{pcszFile:wide.as_ptr(),pcszClass:null(),oaifInFlags:OAIF_EXEC})}else{let pidl=ILCreateFromPathW(wide.as_ptr());if pidl.is_null(){-1}else{let h=SHOpenFolderAndSelectItems(pidl,0,null(),0);ILFree(pidl);h}};
  self.busy.set(self.locked.get());drop(local);if hr<0&&hr as u32!=0x800704c7{self.alert(&format!("Windows не смогла выполнить действие. Код 0x{:08X}.",hr as u32));}
 }
}


#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn native_preview_source_is_local_regular_and_locked(){
  let root=std::env::temp_dir().join(format!("hadal-doc-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();let path=root.join("test.md");fs::write(&path,b"**literal**\nscript").unwrap();
  let f=Local::open(path.to_str().unwrap()).unwrap();let mut bytes=Vec::new();(&f.file).read_to_end(&mut bytes).unwrap();assert_eq!(transfer_data::decode(&bytes).unwrap(),"**literal**\r\nscript");assert!(fs::write(&path,b"changed").is_err());assert!(Local::open(root.to_str().unwrap()).is_err());drop(f);fs::remove_dir_all(root).unwrap();
 }
}
