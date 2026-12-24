//! Explicit selection export, invoked only from a selected-message menu.
//! No automatic download: ZIP includes complete, locally available, permitted
//! attachments; no hidden paths are serialized in the manifest.
use super::*;
use crate::local_extras_data::{self as data,Zip};
use serde_json::{json,Value};
use std::{fs,io::{Read,Write},path::Path,os::windows::{fs::{OpenOptionsExt,MetadataExt},io::AsRawHandle},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}}};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ,FILE_FLAG_OPEN_REPARSE_POINT,FILE_ATTRIBUTE_REPARSE_POINT,SetFileInformationByHandle,FileRenameInfo,FILE_RENAME_INFO,FileDispositionInfo,FILE_DISPOSITION_INFO,DELETE};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Format{Json,Text,Zip}
impl Format{fn suffix(self)->&'static str{match self{Self::Json=>"json",Self::Text=>"txt",Self::Zip=>"zip"}}}
#[derive(Clone,Debug)]pub struct Plan{pub profile:String,pub me:i64,pub dest:String,pub format:Format,pub group:Option<(bool,i64)>,pub title:String,pub prepared:Option<Arc<Prepared>>}
#[derive(Clone,Debug)]pub struct Row{pub value:Value,pub media:Option<media::Attachment>}
impl Row{
 pub fn from_raw(raw:&Value,msg:&dialogs::Message)->Option<Self>{if !data::export_eligible(raw,msg.chat_id,msg.id)||msg.protected||msg.restricted||msg.local_deleted{return None}let text=interaction::copy_text(msg).unwrap_or_else(||crate::rich::preview_message(msg));let sender=if msg.sender_is_user{"user"}else if msg.sender_is_chat{"chat"}else{"unknown"};let media=msg.attachment.clone();let attachment=media.as_ref().map(|a|if a.spoiler{json!({"kind":a.kind,"included":false,"status":"hidden_spoiler"})}else{json!({"name":a.name,"kind":a.kind,"size":a.file.size,"file_id":a.file.id,"included":false,"status":"metadata_only"})});let value=json!({"id":msg.id,"chat_id":msg.chat_id,"timestamp_unix":msg.date,"sender":{"type":sender,"id":msg.sender},"outgoing":msg.out,"content_type":raw["content"]["@type"],"text":text,"attachment":attachment});Some(Self{value,media})}
}
impl App{
 pub fn selection_export_allowed(&self,chat:i64)->bool{let m=self.model.borrow();self.local_extras_allowed(&m,chat)&&m.current_id()==Some(chat)&&!self.busy.get()}
 pub fn export_plan_current(&self,plan:&Plan,chat:i64,ids:&[i64])->bool{!self.busy.get()&&self.export_scope_current(plan,chat,ids)}
 fn export_scope_current(&self,plan:&Plan,chat:i64,ids:&[i64])->bool{let Ok(m)=self.model.try_borrow()else{return false};if !self.local_extras_allowed(&m,chat)||m.current_id()!=Some(chat)||!self.session.try_borrow().is_ok_and(|s|s.as_ref().is_some_and(|p|p.profile.id==plan.profile))||m.me!=plan.me{return false}drop(m);self.ui.try_borrow().is_ok_and(|ui|ui.selected.len()==ids.len()&&ids.iter().all(|id|ui.selected.contains(id)))}
 pub unsafe fn export_selected(&self,ids:&[i64],chat:i64,x:i32,y:i32){let Some(ids)=crate::history_logic::sorted_ids(ids)else{return};if !self.selection_export_allowed(chat){return}let Some(p)=self.profile()else{return};let me=self.model.borrow().me;let topic=self.current_topic();let g=self.geo.get();self.busy.set(true);let v=popup::show(self.hwnd,&[(1,"JSON · данные сообщений".into()),(2,"Текст · сообщения".into()),(3,"ZIP · JSON, текст и загруженные вложения".into())],g.s(x),g.s(y));self.busy.set(self.locked.get());let format=match v{1=>Format::Json,2=>Format::Text,3=>Format::Zip,_=>return};if self.locked.get()||self.current_topic()!=topic{return}
    if !self.approve("Экспорт выбранных сообщений",&format!("Экспортировать {} явно выбранных сообщений?\n\nТолько обычное доступное содержимое. ZIP включает уже загруженные разрешённые файлы; недоступные отмечаются в manifest. Экспорт создаёт незашифрованный файл по выбранному пути. Существующий файл не перезаписывается.",ids.len()),"Выбрать файл"){return}
    self.busy.set(true);let dest=file_ui::destination(self.hwnd,&format!("Hadal-export-{}.{}",crate::date_ui::now(),format.suffix()));self.busy.set(self.locked.get());let dest=match dest{Ok(Some(v))=>v,Ok(None)=>return,Err(e)=>{self.alert(&e);return}};let plan=Plan{profile:p.id,me,dest,format,group:None,title:String::new(),prepared:None};if self.current_topic()!=topic||!self.export_plan_current(&plan,chat,&ids){return}if !crate::file_tools::local(&plan.dest)||Path::new(&plan.dest).extension().and_then(|p|p.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case(format.suffix())){self.alert("Укажите локальный файл с выбранным расширением.");return}self.request_batch(&ids,crate::selection::Purpose::Export(plan));}
 pub unsafe fn finish_export(&self,plan:&Plan,chat:i64,ids:&[i64],topic:i32,rows:Vec<Row>){
    if !self.export_plan_current(plan,chat,ids){return}
    if let Some(prepared)=&plan.prepared{
        if !prepared.matches(plan,chat,topic,&rows){self.alert("Выбранные сообщения изменились. Экспорт отменён.");return}
        match prepared.publish(&plan.dest){Ok(())=>{self.count_export(chat);self.alert(&format!("Экспорт сохранён. Сообщений: {}. Вложений не включено: {}.",rows.len(),prepared.skipped));},Err(e)=>self.alert(&format!("Экспорт не создан: {e}"))}return;
    }
    let mut next=plan.clone();let work=plan.clone();
    let prepared=crate::tgs::codec::progress_named(self,"Hadal · Экспорт выборки","Подготавливаю выбранные сообщения и файлы…",&||self.model.try_borrow().is_ok_and(|m|m.selected().is_some_and(|c|c.forum.active==topic))&&self.export_scope_current(plan,chat,ids),move|cancel|prepare_export(&work,chat,topic,rows,cancel));
    let prepared=match prepared{Ok(v)=>v,Err(e)=>{if !self.locked.get()&&!e.contains("отменена")&&!e.contains("отменён"){self.alert(&format!("Экспорт не создан: {e}"))}return}};
    if self.current_topic()!=topic||!self.export_plan_current(&next,chat,ids){return}
    // The worker may have taken time. Refresh the same server rows and
    // properties again, then chat and membership; compare the snapshot before
    // publication. Any mismatch drops the prepared file.
    next.prepared=Some(Arc::new(prepared));self.request_batch(ids,crate::selection::Purpose::Export(next));
 }
}
struct LockedAttachment{file:fs::File,_dirs:Vec<fs::File>,len:u64}
fn open_attachment(a:&media::Attachment)->Result<LockedAttachment,String>{
 if a.spoiler||a.file.path.is_empty()||a.file.size<=0||a.file.downloaded<a.file.size{return Err("unavailable_or_hidden".into())}
 if !crate::file_tools::local(&a.file.path){return Err("unsafe_path".into())}
 let path=Path::new(&a.file.path);let parent=path.parent().ok_or("unsafe_path")?;let dirs=crate::update_winfile::lock_dirs(parent).map_err(|_|"unsafe_path")?;
 let file=fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|_|"unavailable")?;
 let m=file.metadata().map_err(|_|"unavailable")?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||m.len()!=a.file.size as u64{return Err("file_changed".into())}Ok(LockedAttachment{file,_dirs:dirs,len:m.len()})
}
struct CancelReader<'a>{file:&'a mut fs::File,cancel:&'a AtomicBool}
impl Read for CancelReader<'_>{fn read(&mut self,b:&mut[u8])->std::io::Result<usize>{if self.cancel.load(Ordering::Acquire){return Err(std::io::Error::other("Экспорт отменён"))}self.file.read(b)}}
#[derive(Debug)]struct Stage{file:fs::File,_dirs:Vec<fs::File>,published:bool}
impl Drop for Stage{fn drop(&mut self){if !self.published{let d=FILE_DISPOSITION_INFO{DeleteFile:1};unsafe{SetFileInformationByHandle(self.file.as_raw_handle().cast(),FileDispositionInfo,(&d as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32);}}}}
impl Stage{
 fn mark_delete(&self,delete:bool)->Result<(),String>{let d=FILE_DISPOSITION_INFO{DeleteFile:u8::from(delete)};if unsafe{SetFileInformationByHandle(self.file.as_raw_handle().cast(),FileDispositionInfo,(&d as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32)}==0{return Err(format!("Не удалось установить безопасное удаление: {}",std::io::Error::last_os_error()))}Ok(())}
 fn publish(&mut self,dest:&str)->Result<(),String>{let name:Vec<u16>=dest.encode_utf16().collect();let base=std::mem::offset_of!(FILE_RENAME_INFO,FileName);let len=base+name.len()*2;let len=len.max(std::mem::size_of::<FILE_RENAME_INFO>());let mut buffer=vec![0u64;len.div_ceil(8)];let p=buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();self.mark_delete(false)?;unsafe{(*p).Anonymous.ReplaceIfExists=0;(*p).RootDirectory=null_mut();(*p).FileNameLength=(name.len()*2)as u32;std::ptr::copy_nonoverlapping(name.as_ptr(),std::ptr::addr_of_mut!((*p).FileName).cast::<u16>(),name.len());if SetFileInformationByHandle(self.file.as_raw_handle().cast(),FileRenameInfo,p.cast(),len as u32)==0{let err=std::io::Error::last_os_error();let _=self.mark_delete(true);return Err(format!("Не удалось опубликовать файл: {err}"))}}self.published=true;Ok(())}
}
#[derive(Debug)]pub struct Prepared{stage:Mutex<Option<Stage>>,expected:Vec<Value>,chat:i64,topic:i32,title:String,group:Option<(bool,i64)>,skipped:usize}
impl Prepared{
 fn matches(&self,plan:&Plan,chat:i64,topic:i32,rows:&[Row])->bool{self.chat==chat&&self.topic==topic&&self.title==plan.title&&self.group==plan.group&&self.expected.iter().eq(rows.iter().map(|r|&r.value))}
 fn publish(&self,dest:&str)->Result<(),String>{let mut stage=self.stage.lock().map_err(|_|"Подготовленный файл недоступен")?.take().ok_or("Файл уже опубликован")?;stage.publish(dest)}
}
fn packet(plan:&Plan,chat:i64,topic:i32,rows:&[Row])->Value{json!({"version":1,"source":{"chat_id":chat,"title":plan.title,"topic_id":topic},"exported_unix":crate::date_ui::now(),"messages":rows.iter().map(|r|&r.value).collect::<Vec<_>>()})}
fn text(v:&Value)->String{let mut s=format!("Hadal · Telegram\nИсточник: {} · чат {} · тема {}\nЭкспорт (Unix UTC): {}\n\n",v["source"]["title"].as_str().unwrap_or_default(),v["source"]["chat_id"],v["source"]["topic_id"],v["exported_unix"]);for r in v["messages"].as_array().into_iter().flatten(){use std::fmt::Write as _;let _=writeln!(s,"Сообщение {} · Unix UTC {} · {} {}\n{}",r["id"],r["timestamp_unix"],r["sender"]["type"].as_str().unwrap_or_default(),r["sender"]["id"],r["text"].as_str().unwrap_or_default());if r["attachment"].is_object(){let _=writeln!(s,"Вложение: {} · {} · {}",r["attachment"]["name"].as_str().unwrap_or_default(),r["attachment"]["status"].as_str().unwrap_or_default(),r["attachment"]["entry"].as_str().unwrap_or_default());}s.push('\n');}s}
fn prepare_export(plan:&Plan,chat:i64,topic:i32,mut rows:Vec<Row>,cancel:&AtomicBool)->Result<Prepared,String>{
 use std::io::BufWriter;
 let expected=rows.iter().map(|r|r.value.clone()).collect();
 let dest=Path::new(&plan.dest);let parent=dest.parent().ok_or("Не указан каталог")?;let dirs=crate::update_winfile::lock_dirs(parent)?;
 if dest.try_exists().map_err(|e|e.to_string())?{return Err("Файл уже существует; выберите новое имя.".into())}
 let stage_path=parent.join(format!(".hadal-export-{}.partial",profiles::mcp_nonce().map_err(|e|e.to_string())?));
 let file=fs::OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_READ|GENERIC_WRITE|DELETE).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&stage_path).map_err(|e|e.to_string())?;
 let mut stage=Stage{file,_dirs:dirs,published:false};stage.mark_delete(true)?;let mut skipped=0;
 if plan.format==Format::Zip{
  let mut zip=Zip::new(BufWriter::new(&mut stage.file));for row in &mut rows{if cancel.load(Ordering::Acquire){return Err("Экспорт отменён".into())}if let Some(a)=&row.media{let status=match open_attachment(a){Ok(mut media)=>{let id=live::number(&row.value["id"]);let name=data::zip_name(id,&a.name);zip.add_reader(&name,media.len,&mut CancelReader{file:&mut media.file,cancel}).map_err(|e|e.to_string())?;row.value["attachment"]["included"]=json!(true);row.value["attachment"]["entry"]=json!(name);"included".to_owned()},Err(reason)=>{skipped+=1;reason}};row.value["attachment"]["status"]=json!(status);}}
  let manifest=packet(plan,chat,topic,&rows);let bytes=serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;zip.add("messages.json",&bytes).map_err(|e|e.to_string())?;zip.add("messages.txt",text(&manifest).as_bytes()).map_err(|e|e.to_string())?;zip.finish().map_err(|e|e.to_string())?.flush().map_err(|e|e.to_string())?;
 }else{skipped=rows.iter().filter(|r|r.media.is_some()).count();let manifest=packet(plan,chat,topic,&rows);let bytes=if plan.format==Format::Json{serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?}else{text(&manifest).into_bytes()};stage.file.write_all(&bytes).map_err(|e|e.to_string())?;}
 if cancel.load(Ordering::Acquire){return Err("Экспорт отменён".into())}
 stage.file.flush().and_then(|_|stage.file.sync_all()).map_err(|e|e.to_string())?;
 Ok(Prepared{stage:Mutex::new(Some(stage)),expected,chat,topic,title:plan.title.clone(),group:plan.group,skipped})
}

#[cfg(test)]mod tests{
 use super::*;
 fn raw(id:i64)->Value{json!({"@type":"message","id":id,"chat_id":7,"date":1234567890,"sender_id":{"@type":"messageSenderUser","user_id":42},"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"synthetic sample","entities":[]}}})}
 fn plan(path:&Path,format:Format)->Plan{Plan{profile:"synthetic".into(),me:8,dest:path.to_string_lossy().into_owned(),format,group:None,title:"Synthetic".into(),prepared:None}}
 #[test]fn prepare_then_publish_and_drop_on_cancel_windows(){let dir=std::env::temp_dir().join(format!("Hadal-selection-test-{}",profiles::mcp_nonce().unwrap()));fs::create_dir(&dir).unwrap();let raw=raw(9);let msg=dialogs::message(&raw).unwrap();let row=Row::from_raw(&raw,&msg).unwrap();let cancel=AtomicBool::new(false);
  for format in [Format::Json,Format::Text,Format::Zip]{let path=dir.join(format!("saved.{}",format.suffix()));let p=plan(&path,format);let prepared=prepare_export(&p,7,0,vec![row.clone()],&cancel).unwrap();assert!(!path.exists());assert!(prepared.matches(&p,7,0,&[row.clone()]));let mut changed=row.clone();changed.value["text"]=json!("changed");assert!(!prepared.matches(&p,7,0,&[changed]));prepared.publish(&p.dest).unwrap();let bytes=fs::read(&path).unwrap();if format==Format::Zip{assert_eq!(&bytes[..4],b"PK\x03\x04")}else{assert!(String::from_utf8_lossy(&bytes).contains("synthetic sample"));}assert!(prepared.publish(&p.dest).is_err());fs::remove_file(path).unwrap();}
  let p=plan(&dir.join("cancelled.zip"),Format::Zip);let prepared=prepare_export(&p,7,0,vec![row],&cancel).unwrap();drop(prepared);assert_eq!(fs::read_dir(&dir).unwrap().count(),0);
  fs::remove_dir(dir).unwrap();
 }
 #[test]fn export_projection_does_not_copy_protected_or_spoiler(){let mut r=raw(9);r["content"]["text"]["text"]=json!("visible secret");r["content"]["text"]["entities"]=json!([{"offset":8,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]);let m=dialogs::message(&r).unwrap();let out=Row::from_raw(&r,&m).unwrap();assert!(!out.value["text"].as_str().unwrap().contains("secret"));r["can_be_saved"]=json!(false);assert!(Row::from_raw(&r,&dialogs::message(&r).unwrap()).is_none());}
}
