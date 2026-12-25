//! Explicit, account-local file conveniences and read-only inbox snapshots.
use super::*;
use serde_json::Value;
use crate::file_tools_data::{self as data,Recent,Row};
use std::{path::Path,os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},fs,io::Read,sync::{Arc,mpsc,atomic::{AtomicBool,Ordering}}};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW,FILE_FLAG_OPEN_REPARSE_POINT,FILE_ATTRIBUTE_REPARSE_POINT,FILE_SHARE_READ,GetFileInformationByHandle,BY_HANDLE_FILE_INFORMATION};
#[derive(Default)]
pub struct State {pub data:data::State,pub snapshots:Vec<(Recent,interaction::Upload)>,stats_request:Option<StatsRequest>,temp_scan:Option<TempScan>,captures:Vec<Capture>,repeat:Option<Repeat>,draft_check:Option<DraftCheck>}
struct DraftCheck{scope:(String,i64,i32),cancel:Arc<AtomicBool>,rx:mpsc::Receiver<Result<Vec<(String,[u8;32],Arc<LockedFile>)>,String>>}
impl Drop for DraftCheck{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
struct Capture{scope:(String,i64),cancel:Arc<AtomicBool>,rx:mpsc::Receiver<(Recent,Option<interaction::Upload>)>}
impl Drop for Capture{fn drop(&mut self){self.cancel.store(true,Ordering::Relaxed)}}
struct Repeat{scope:(String,i64),chat:i64,topic:i32,cancel:Arc<AtomicBool>,rx:mpsc::Receiver<Result<(Recent,Arc<LockedFile>,Option<interaction::Upload>),String>>}
impl Drop for Repeat{fn drop(&mut self){self.cancel.store(true,Ordering::Relaxed)}}
/// Hold the file and every ancestor without delete sharing; file itself has
/// no write sharing. The same ordinary path remains stable through Book ack.
pub struct LockedFile{path:String,file:fs::File,_dirs:Vec<fs::File>,digest:DigestFlight,failed:AtomicBool,size:u64,_temp_lease:Option<Arc<crate::paste::Temporary>>}
/// A completed digest is readable without a lock on the GUI thread. Only one
/// worker is allowed to perform a byte pass; a cancelled attempt publishes
/// nothing and a surviving consumer may retry. Waiters poll cancellation
/// without blocking the GUI or holding the file's positional-read state.
#[derive(Default)]
struct DigestFlight {
 value:std::sync::OnceLock<[u8;32]>,
 compute:std::sync::Mutex<()>,
}
impl DigestFlight {
 fn get_or_compute(&self,cancel:impl Fn()->bool,hash:impl FnOnce(&dyn Fn()->bool)->Result<[u8;32],String>)->Result<[u8;32],String>{
  loop {
   if cancel(){return Err("Digest cancelled".into())}
   if let Some(d)=self.value.get(){return Ok(*d)}
   match self.compute.try_lock(){
    Ok(_guard)=>{
     if cancel(){return Err("Digest cancelled".into())}
     if let Some(d)=self.value.get(){return Ok(*d)}
     let d=hash(&cancel)?;
     let _=self.value.set(d);
     return Ok(d)
    },
    Err(std::sync::TryLockError::WouldBlock)=>std::thread::sleep(std::time::Duration::from_millis(10)),
    Err(std::sync::TryLockError::Poisoned(_))=>return Err("Digest worker failed".into()),
   }
  }
 }
}
impl LockedFile{
 fn identity(file:&fs::File)->Option<(u32,u32,u32)>{let mut info:BY_HANDLE_FILE_INFORMATION=unsafe{std::mem::zeroed()};if unsafe{GetFileInformationByHandle(file.as_raw_handle().cast(),&mut info)}==0{return None}Some((info.dwVolumeSerialNumber,info.nFileIndexHigh,info.nFileIndexLow))}
 pub fn matches_path(&self,path:&str)->bool{if self.path!=path{return false}let Some(id)=Self::identity(&self.file)else{return false};Self::open(path).and_then(|other|Self::identity(&other.file))==Some(id)}
 pub fn open(path:&str)->Option<Self>{if !local(path){return None}let p=Path::new(path);let dirs=update_winfile::lock_dirs(p.parent()?).ok()?;
  let file=fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).ok()?;
  let m=file.metadata().ok()?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||m.len()==0{return None}
  Some(Self{path:path.into(),file,_dirs:dirs,digest:DigestFlight::default(),failed:AtomicBool::new(false),size:m.len(),_temp_lease:None})}
 pub fn capture_temp(path:&str,temp:Arc<crate::paste::Temporary>)->Result<Arc<Self>,String>{if Path::new(path)!=temp.0{return Err("Путь временного вложения изменился.".into())}let mut lock=Self::open(path).ok_or("Временное вложение недоступно.")?;lock._temp_lease=Some(temp);Ok(Arc::new(lock))}
 pub fn digest(&self)->Option<[u8;32]>{self.digest.value.get().copied()}
 pub fn failed(&self)->bool{self.failed.load(Ordering::Acquire)}
 pub fn len(&self)->u64{self.size}
 /// Read only the exact handle held since selection, never a reopened path.
 pub(crate) fn read_bounded(&self,max:u64,cancel:&AtomicBool)->Result<Vec<u8>,String>{
  use std::os::windows::fs::FileExt;
  if cancel.load(Ordering::Acquire){return Err("Очистка метаданных отменена.".into())}
  if self.size==0||self.size>max{return Err("Изображение слишком большое для очистки метаданных.".into())}
  let size=usize::try_from(self.size).map_err(|_|"Изображение слишком большое.")?;
  let mut out=vec![0u8;size];let mut at=0usize;
  while at<size{
   if cancel.load(Ordering::Acquire){return Err("Очистка метаданных отменена.".into())}
   let end=(at+64*1024).min(size);
   let count=self.file.seek_read(&mut out[at..end],at as u64).map_err(|_|"Не удалось прочитать изображение.")?;
   if count==0{return Err("Размер выбранного файла изменился.".into())}at+=count;
  }
  if self.file.metadata().ok().is_none_or(|m|m.len()!=self.size)||cancel.load(Ordering::Acquire){return Err("Файл изменился или операция отменена.".into())}
  Ok(out)
 }

 pub fn hash(&self,cancel:&AtomicBool)->Result<[u8;32],String>{self.hash_impl(||cancel.load(Ordering::Relaxed))}
 fn hash_impl(&self,cancel:impl Fn()->bool)->Result<[u8;32],String>{
  self.digest.get_or_compute(cancel,|cancel|{
  // Use positional reads: recent and ordinary draft hashing may share the
  // same locked handle. Never race their file cursor.
  struct Reader<'a,F>{file:&'a fs::File,cancel:F,at:u64}
  impl<F:Fn()->bool> Read for Reader<'_,F>{fn read(&mut self,buf:&mut[u8])->std::io::Result<usize>{
   use std::os::windows::fs::FileExt;
   if (self.cancel)(){return Err(std::io::Error::other("Отменено"))}
   let n=self.file.seek_read(buf,self.at)?;self.at+=n as u64;Ok(n)
  }}
  update_winfile::sha256(&mut Reader{file:&self.file,cancel,at:0})
  })
 }
 /// One bounded worker for selected ordinary files. A weak job never keeps a
 /// discarded draft alive, and checks ownership between every read.
 pub fn capture(path:&str,needs_digest:bool)->Result<Arc<Self>,String>{
  let guard=Arc::new(Self::open(path).ok_or("Файл недоступен, изменяется или путь небезопасен. Выбери обычный локальный файл.")?);
  if needs_digest{
   static JOBS:std::sync::OnceLock<Option<mpsc::SyncSender<std::sync::Weak<LockedFile>>>>=std::sync::OnceLock::new();
   let queue=JOBS.get_or_init(||{let(tx,rx)=mpsc::sync_channel::<std::sync::Weak<LockedFile>>(128);
    std::thread::Builder::new().name("hadal-attachment-digest".into()).spawn(move||{
     while let Ok(weak)=rx.recv(){if let Some(file)=weak.upgrade(){if file.hash_impl(||Arc::strong_count(&file)==1).is_err()&&Arc::strong_count(&file)>1{file.failed.store(true,Ordering::Release);}}}
    }).ok().map(|_|tx)
   }).as_ref().ok_or("Не удалось начать проверку вложений.")?;
   queue.try_send(Arc::downgrade(&guard)).map_err(|_|"Очередь проверки вложений заполнена. Повтори действие.")?;
  }Ok(guard)
 }
}

struct StatsRequest{nonce:u64,scope:(String,i64),started:std::time::Instant,body:String,result:Option<Option<data::Storage>>,cleanup:bool}
struct TempScan{scope:(String,i64),cancel:Arc<AtomicBool>,rx:mpsc::Receiver<String>}
impl Drop for TempScan{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
fn temp_pid(name:&str)->Option<u32>{
 let raw=name.strip_prefix("Hadal-")?;
 let raw=raw.strip_prefix("WebView-").or_else(||raw.strip_prefix("record-")).or_else(||raw.strip_prefix("article-")).or_else(||raw.strip_prefix("playback-")).unwrap_or(raw);
 let (pid,stamp)=raw.split_once('-')?;
 let pid=pid.parse::<u32>().ok()?;let stamp=stamp.parse::<u128>().ok()?;
 (pid!=0&&stamp>0).then_some(pid)
}
fn old_empty_temps(cancel:&AtomicBool)->String{
 use std::time::{Duration,SystemTime};
 use windows_sys::Win32::{System::Threading::{OpenProcess,PROCESS_QUERY_LIMITED_INFORMATION},Foundation::{CloseHandle,GetLastError,ERROR_INVALID_PARAMETER}};
 let root=std::env::temp_dir();
 let Ok(_root_locks)=update_winfile::lock_dirs(&root)else{return "Temporary directory could not be checked.".into()};
 let Ok(entries)=fs::read_dir(&root)else{return "Temporary directory could not be read.".into()};
 let (mut empty,mut orphaned,mut retained,mut skipped)=(0,0,0,0);
 for entry in entries.take(4096){
  if cancel.load(Ordering::Acquire){break}
  let Ok(entry)=entry else{continue};
  let Some(pid)=entry.file_name().to_str().and_then(temp_pid)else{continue};
  if pid==std::process::id(){continue}
  let Ok(meta)=fs::symlink_metadata(entry.path())else{continue};
  if !meta.is_dir()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||!meta.modified().ok().and_then(|m|SystemTime::now().duration_since(m).ok()).is_some_and(|age|age>=Duration::from_secs(7*86400)){continue}
  // An inaccessible process or reused PID is not evidence of an orphan.
  let dead=unsafe{let h=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);if h.is_null(){GetLastError()==ERROR_INVALID_PARAMETER}else{CloseHandle(h);false}};
  if !dead{continue}
  let path=entry.path();let Ok(locks)=update_winfile::lock_dirs(&path)else{skipped+=1;continue};
  let known_empty=fs::read_dir(&path).ok().is_some_and(|mut d|d.next().is_none());
  drop(locks);
  if known_empty{
   // RemoveDirectory never traverses a reparse point; no recursive operation.
   if fs::remove_dir(&path).is_ok(){empty+=1}else{skipped+=1}
  }else if crate::paste::owned::cleanup(&path,None){orphaned+=1;}else{retained+=1;}
 }
 format!("Пустые временные папки старше 7 дней удалены: {empty}.\nПодтверждённые осиротевшие копии нативного просмотра удалены: {orphaned}.\nОстальные непустые папки сохранены: {retained} (могут содержать единственную копию черновика или записи).\nНе удалось безопасно проверить/удалить: {skipped}.\nПроверено не более 4096 элементов TEMP.")
}
static STATS_NONCE:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
pub fn local(path:&str)->bool{
 let p=if path.len()==3&&path.as_bytes()[0].is_ascii_alphabetic()&&path.as_bytes()[1]==b':'&&matches!(path.as_bytes()[2],b'\\'|b'/'){path.to_owned()}else{let Some(p)=pictures::local_name(path)else{return false};p};
 let root=accounts::wide(&p[..3]);matches!(unsafe{GetDriveTypeW(root.as_ptr())},2|3|6)
}
pub fn fingerprint(path:&str)->Option<(u64,u64)>{
 if !local(path){return None}
 let p=Path::new(path);let _dirs=update_winfile::lock_dirs(p.parent()?).ok()?;
 let f=fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).ok()?;
 let m=f.metadata().ok()?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return None}
 Some((m.len(),m.last_write_time()))
}
fn directory(path:&str)->bool{local(path)&&update_winfile::lock_dirs(Path::new(path)).is_ok()}
fn stamp(t:i64)->String{if t<=0{return "—".into()}live::day(t).map(|(y,m,d)|format!("{d:02}.{m:02}.{y} {}",live::time(t))).unwrap_or_else(||"—".into())}
impl App{
 fn attachment_scope(&self)->Option<(String,i64,i32)>{
  if self.locked.get()||!self.show_editor(){return None}
  let chat=self.model.borrow().current_id()?;let profile=self.profile().map(|p|p.id).unwrap_or_else(||"demo".into());
  Some((profile,chat,self.current_topic()))
 }
 pub unsafe fn verify_restored_attachments(&self){
  let Some(scope)=self.attachment_scope()else{return};
  if self.resume.borrow().file_tools.draft_check.is_some(){self.alert("Проверка вложений уже выполняется.");return}
  let selected={let ui=self.ui.borrow();ui.uploads.iter().filter(|f|f.recent_lock.is_none()).map(|f|(f.path.clone(),f.recent_digest)).collect::<Vec<_>>()};
  if selected.is_empty(){return}
  if selected.iter().any(|(_,d)|d.is_none()){self.alert("В одном из старых вложений нет SHA-256. Удали его из черновика и выбери файл заново явно.");return}
  let (tx,rx)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let stop=cancel.clone();
  if std::thread::Builder::new().name("hadal-draft-verify".into()).spawn(move||{
   let result=(||{let mut checked=Vec::new();for(path,digest) in selected{
    let expected=digest.ok_or("Не сохранён SHA-256")?;let lock=Arc::new(LockedFile::open(&path).ok_or("Файл недоступен или изменён.")?);
    if lock.hash(&stop)?!=expected{return Err("Содержимое вложения изменилось. Удали его из черновика и выбери заново.".into())}
    checked.push((path,expected,lock));
   }Ok(checked)})();let _=tx.send(result);
  }).is_err(){self.alert("Не удалось начать проверку.");return}
  self.resume.borrow_mut().file_tools.draft_check=Some(DraftCheck{scope,cancel,rx});
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_RECENT,200,None)==0{self.resume.borrow_mut().file_tools.draft_check=None;self.alert("Не удалось запустить проверку.");return}
  self.redraw();
 }
 unsafe fn draft_check_tick(&self){
  let scope=self.attachment_scope();let result={
   let mut r=self.resume.borrow_mut();let f=&mut r.file_tools;
   if f.draft_check.as_ref().is_some_and(|q|scope.as_ref()!=Some(&q.scope)){f.draft_check=None;}
   let value=f.draft_check.as_ref().and_then(|q|match q.rx.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Проверка прервана.".into()))});
   if value.is_some(){f.draft_check=None;}
   value
  };
  if let Some(result)=result{match result{
   Ok(checked)=>{let mut ui=self.ui.borrow_mut();
    if checked.iter().all(|(p,d,_)|ui.uploads.iter().any(|f|f.path==*p&&f.recent_digest==Some(*d)&&f.recent_lock.is_none())){
     for (p,d,guard) in checked{for f in ui.uploads.iter_mut().filter(|f|f.path==p&&f.recent_digest==Some(d)&&f.recent_lock.is_none()){f.recent_lock=Some(guard.clone());}}
    }drop(ui);self.refresh_ui();
   },Err(e)=>self.alert(&e)
  }}
 }
 fn file_scope(&self)->Option<(String,i64)>{
  let m=self.model.borrow();if self.locked.get()||!m.ready||m.demo||m.bot||m.stream||m.me==0||!self.resume.borrow().loaded||self.resume.borrow().aux_blocked{return None}Some((self.profile()?.id,m.me))
 }
 pub fn file_tools_allowed(&self,chat:i64)->bool{self.file_scope().is_some()&&self.resume.borrow().dev_archive.policy.allowed(chat)}
 fn offline_allowed(&self,chat:i64)->bool{
  if self.file_scope().is_none(){return false}let m=self.model.borrow();let r=self.resume.borrow();!r.dev_archive.policy.denied(chat)&&(!m.connected||r.dev_archive.policy.allowed(chat))
 }
 fn offline_body_allowed(&self,chat:i64)->bool{
  if !self.offline_allowed(chat){return false}let m=self.model.borrow();let r=self.resume.borrow();if m.connected{return r.dev_archive.policy.allowed(chat)}let d=&r.file_tools.data;d.permissive_offline||d.chats.get(&chat).is_some_and(|c|data::fresh_access(c.access_at,date_ui::now()))
 }
 pub unsafe fn remember_attachments(&self,uploads:&[interaction::Upload]){
  let Some(scope)=self.file_scope()else{return};let Some(chat)=self.model.borrow().current_id()else{return};if !self.file_tools_allowed(chat){return}
  if self.resume.borrow().file_tools.captures.len()>=4{return}
  let now=date_ui::now();let mut selected=Vec::new();
  // Capture the actual ordinary file handle at explicit selection, before
  // leaving the UI path; hashing itself takes place only in the worker.
  for f in uploads.iter().take(24){if let Some(lock)=f.recent_lock.clone(){let Ok(m)=lock.file.metadata()else{continue};
   if f.temp.is_some()&&m.len()>32*1024*1024{continue}
   selected.push((Recent{path:f.path.clone(),name:f.name.clone(),size:m.len(),stamp:m.last_write_time(),at:now,digest:None},lock,f.temp.as_ref().map(|_|f.clone())));
  }}
  if selected.is_empty(){return}
  let (tx,rx)=mpsc::sync_channel(24);let cancel=Arc::new(AtomicBool::new(false));let stop=cancel.clone();
  if std::thread::Builder::new().name("hadal-recent-sha256".into()).spawn(move||{
   for (mut r,lock,temp) in selected{if stop.load(Ordering::Relaxed){break}
    let digest=lock.hash_impl(||stop.load(Ordering::Relaxed)&&Arc::strong_count(&lock)==1);drop(lock);if let Ok(digest)=digest{r.digest=Some(digest);if tx.send((r,temp)).is_err(){break}}
   }
  }).is_err(){return}
  self.resume.borrow_mut().file_tools.captures.push(Capture{scope,cancel,rx});
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_RECENT,200,None)==0{self.resume.borrow_mut().file_tools.captures.clear();}
 }
 pub fn recent_attachments_available(&self)->bool{
  let Some(chat)=self.model.borrow().current_id()else{return false};if !self.file_tools_allowed(chat){return false}let r=self.resume.borrow();!r.file_tools.data.recent.is_empty()||!r.file_tools.snapshots.is_empty()||!r.file_tools.captures.is_empty()||self.ui.borrow().uploads.iter().any(|u|u.recent_digest.is_some()&&u.recent_lock.is_none())
 }
 pub unsafe fn recent_attachments(&self){
  let Some(scope)=self.file_scope()else{return};let chat=self.model.borrow().current_id();let topic=self.current_topic();
  if !self.show_editor()||!chat.is_some_and(|c|self.file_tools_allowed(c))||self.ui.borrow().edit.is_some()||self.ui.borrow().recording.is_some(){self.alert("Повторное вложение доступно в обычном поле ввода.");return}
  if self.resume.borrow().file_tools.repeat.is_some(){self.alert("Идёт проверка выбранного повторного вложения.");return}
  let mut items={let mut r=self.resume.borrow_mut();r.file_tools.data.prune(date_ui::now());r.file_tools.snapshots.retain(|(a,_)|a.at>=date_ui::now()-7*86400);let mut v=r.file_tools.snapshots.iter().map(|(a,b)|(a.clone(),Some(b.clone()))).collect::<Vec<_>>();v.extend(r.file_tools.data.recent.iter().cloned().map(|a|(a,None)));v};
  // Recovered drafts retain their expected digest but not a process-local
  // file lock. Offer explicit revalidation in place, not a silent send.
  for u in self.ui.borrow().uploads.iter().filter(|u|u.recent_digest.is_some()&&u.recent_lock.is_none()){
   let Some((size,stamp))=fingerprint(&u.path)else{continue};
   items.insert(0,(Recent{path:u.path.clone(),name:format!("Проверить восстановленное: {}",u.name),size,stamp,at:date_ui::now(),digest:u.recent_digest},Some(u.clone())));
  }
  if items.is_empty(){let idle=self.resume.borrow().file_tools.captures.is_empty();self.alert(if idle{"Нет недавно выбранных вложений этого профиля."}else{"Идёт вычисление SHA-256 выбранных файлов. Открой список после проверки."});return}
  let menu=items.iter().enumerate().map(|(i,(r,_))|(i+1,format!("{} · {} Б · {}",r.name,r.size,stamp(r.at)))).collect::<Vec<_>>();
  self.busy.set(true);let n=popup::show(self.hwnd,&menu,80,100);self.busy.set(self.locked.get());
  if n==0||Some(scope.clone())!=self.file_scope()||chat!=self.model.borrow().current_id()||topic!=self.current_topic()||!self.show_editor()||!chat.is_some_and(|c|self.file_tools_allowed(c)){return}
  let Some((r,snapshot))=items.get(n-1).cloned()else{return};let Some(expected)=r.digest else{self.alert("Для файла нет проверенного SHA-256. Выбери актуальный файл вручную.");return};
  let recovered=snapshot.as_ref().is_some_and(|u|u.recent_digest.is_some()&&u.recent_lock.is_none());
  if !recovered&&self.ui.borrow().uploads.len()>=paste::MAX_FILES{self.alert("Достигнут предел вложений.");return}
  let (tx,rx)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let stop=cancel.clone();
  if std::thread::Builder::new().name("hadal-repeat-sha256".into()).spawn(move||{
   let result=(||{let lock=LockedFile::open(&r.path).ok_or("Файл удалён, используется или недоступен.")?;
    if lock.file.metadata().ok().map(|m|m.len())!=Some(r.size)||lock.hash(&stop)?!=expected{return Err("Содержимое файла изменилось. Выбери его заново вручную.".into())}
    Ok((r,Arc::new(lock),snapshot))})();let _=tx.send(result);
  }).is_err(){self.alert("Не удалось запустить проверку файла.");return}
  self.resume.borrow_mut().file_tools.repeat=Some(Repeat{scope,chat:chat.unwrap(),topic,cancel,rx});
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_RECENT,200,None)==0{self.resume.borrow_mut().file_tools.repeat=None;self.alert("Не удалось запустить проверку файла.");}
 }
 pub unsafe fn local_recent_tick(&self){
  if !self.busy.get(){self.draft_check_tick();}
  let scope=self.file_scope();let mut captured=Vec::new();
  {let mut r=self.resume.borrow_mut();let f=&mut r.file_tools;
   f.captures.retain(|job|{if scope.as_ref()!=Some(&job.scope){return false}
    loop{match job.rx.try_recv(){Ok(v)=>captured.push(v),Err(mpsc::TryRecvError::Empty)=>return true,Err(mpsc::TryRecvError::Disconnected)=>return false}}
   });
   for (r,temp) in captured{if let Some(temp)=temp{f.snapshots.insert(0,(r,temp));f.snapshots.truncate(3);}else{f.data.remember(r);}}
  }
  let current=self.model.borrow().current_id();let topic=self.current_topic();
  let mut r=self.resume.borrow_mut();let f=&mut r.file_tools;
  if f.repeat.as_ref().is_some_and(|q|scope.as_ref()!=Some(&q.scope)||current!=Some(q.chat)||topic!=q.topic){f.repeat=None;}
  let result=if !self.busy.get(){f.repeat.as_ref().and_then(|q|match q.rx.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Проверка файла не завершена.".into()))})}else{None};
  if result.is_some(){f.repeat=None}
  let hashing=self.ui.borrow().uploads.iter().any(|u|u.temp.is_none()&&u.recent_lock.as_ref().is_some_and(|g|g.digest().is_none()&&!g.failed()));
  if f.repeat.is_none()&&f.captures.is_empty()&&f.draft_check.is_none()&&!hashing{KillTimer(self.hwnd,crate::timer_ids::LOCAL_RECENT);}
  drop(r);self.redraw();
  if let Some(result)=result{if !self.show_editor()||!current.is_some_and(|c|self.file_tools_allowed(c))||self.ui.borrow().edit.is_some()||self.ui.borrow().recording.is_some(){return}
   match result.and_then(|(r,lock,temp)|{
    let checked=self.prepare_upload(r.path.clone(),temp.as_ref().and_then(|f|f.temp.clone()))?;
    let recovered=temp.as_ref().filter(|u|u.recent_digest.is_some()&&u.recent_lock.is_none());
    let mut u=recovered.cloned().unwrap_or(checked);u.recent_digest=r.digest;u.recent_lock=Some(lock);Ok((u,recovered.is_some()))
   }){
    Ok((u,recovered))=>{
     if !recovered{if let Err(e)=self.check_temp_budget(std::slice::from_ref(&u)){self.alert(&e);return}}
     let mut ui=self.ui.borrow_mut();if recovered{let Some(i)=ui.uploads.iter().position(|old|old.path==u.path&&old.recent_digest==u.recent_digest&&old.recent_lock.is_none())else{return};if !self.model.borrow().can_media(ui.uploads[i].actual_kind()){drop(ui);self.alert("Права на вложение изменились.");return}ui.uploads[i].recent_lock=u.recent_lock;}
     else{if ui.uploads.len()>=paste::MAX_FILES{drop(ui);self.alert("Достигнут предел вложений.");return}ui.uploads.push(u);}drop(ui);self.refresh_ui();SetFocus(self.editor);
    },Err(e)=>self.alert(&e)
   }
  }
 }
 pub fn file_tools_event(&self,v:&Value){
  let tag=v["@type"].as_str().unwrap_or("");if !matches!(tag,"chat"|"updateNewChat"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateBasicGroup"|"updateSupergroup"|"basicGroup"|"supergroup"|"updateDeleteMessages"|"updateMessageEdited"|"updateMessageContent"|"updateChatReadInbox"|"message"|"messages"|"updateNewMessage"|"updateMessageSendSucceeded"|"updateChatLastMessage"){return}
  let enabled=self.file_scope().is_some();let mut updated=false;
  let chat=live::number(&v["chat_id"]);let now=date_ui::now();
  let connected=self.model.borrow().connected;
  let mut resume=self.resume.borrow_mut();let r=&mut *resume;
  let p=&r.dev_archive.policy;let d=&mut r.file_tools.data;
  let before=(d.chats.len(),d.chats.values().map(|c|c.rows.len()).sum::<usize>(),d.last_download);
  if d.chats.keys().any(|id|p.denied(*id)){d.chats.retain(|id,_|!p.denied(*id));}if d.last_download.is_some_and(|(id,_)|p.denied(id)){d.last_download=None;}
  if matches!(tag,"updateDeleteMessages"){for id in v["message_ids"].as_array().into_iter().flatten(){d.remove(chat,live::number(id));}if d.last_download.is_some_and(|(c,id)|c==chat&&v["message_ids"].as_array().is_some_and(|a|a.iter().any(|x|live::number(x)==id))){d.last_download=None;}}
  if matches!(tag,"updateMessageEdited"|"updateMessageContent"){let id=live::number(&v["message_id"]);d.remove(chat,id);if d.last_download==Some((chat,id)){d.last_download=None;}}
  if tag=="updateChatReadInbox"{let read=live::number(&v["last_read_inbox_message_id"]);if d.chats.get(&chat).is_some_and(|c|c.read!=read){if let Some(c)=d.chats.get_mut(&chat){updated=true;c.read=read;}}}
  let mut raw=Vec::new();match tag{
   "message"=>raw.push(v),"messages"=>raw.extend(v["messages"].as_array().into_iter().flatten().take(100)),
   "updateNewMessage"|"updateMessageSendSucceeded"=>raw.push(&v["message"]),
   "updateNewChat"=>raw.push(&v["chat"]["last_message"]),
   "chat"|"updateChatLastMessage"=>raw.push(&v["last_message"]),_=>{}
  }
  let raw_chat=if tag=="chat"{Some(v)}else if tag=="updateNewChat"{Some(&v["chat"])}else{None};
  if connected&&enabled{if let Some(c)=raw_chat{let id=live::number(&c["id"]);if p.allowed(id)&&d.chats.contains_key(&id){d.verify_access(id,now);updated=true;}}}
  let m=self.model.borrow();let mut revoked=before!=(d.chats.len(),d.chats.values().map(|c|c.rows.len()).sum::<usize>(),d.last_download);
  for v in raw{let (chat,id)=archive_data::key(v);if p.denied(chat)||!archive_data::message_allowed(v){revoked|=d.chats.get(&chat).is_some_and(|c|c.rows.iter().any(|r|r.id==id));d.remove(chat,id);if d.last_download==Some((chat,id)){d.last_download=None;revoked=true;}continue}
   if !enabled||!connected||!p.allowed(chat){continue}
   let typ=v["content"]["@type"].as_str().unwrap_or("");let label=match typ{"messageText"=>"","messagePhoto"=>"Фото","messageVideo"=>"Видео","messageDocument"=>"Документ","messageAudio"=>"Аудио","messageAnimation"=>"Анимация","messageVoiceNote"=>"Голосовое","messageVideoNote"=>"Видеосообщение",_=>{d.remove(chat,id);continue}};
   let Some(msg)=dialogs::message(v)else{continue};let meta=m.ids.get(&chat).and_then(|&i|m.chats.get(i)).map(|c|(c.name.as_str(),c.boundary)).or_else(||raw_chat.filter(|c|live::number(&c["id"])==chat).and_then(|c|Some((c["title"].as_str()?,live::number(&c["last_read_inbox_message_id"])))));let Some((title,boundary))=meta else{continue};
   let mut t=rich::preview_message(&msg);if !label.is_empty(){let caption=&v["content"]["caption"];t=format!("{label} (только текст)\n{}",rich_semantics::masked(caption["text"].as_str().unwrap_or(""),caption));if rich::preview_sensitive(&msg){t=format!("{label} (содержание скрыто)");}}
   if !t.is_empty(){d.observe(chat,title,boundary,Row{id,date:msg.date,out:msg.out,text:t},now);updated=true;}
  }
  // Persist known restrictions/deletions immediately, without collecting or
  // synchronizing the draft or any other UI state.
  r.aux_critical|=revoked;r.aux_dirty|=updated||revoked;
  drop(m);drop(resume);
 }
 pub unsafe fn offline_inbox(&self){
  let scope=self.file_scope();if scope.is_none(){self.alert("Локальный inbox доступен только в авторизованном обычном профиле.");return}
  let (mut chats,last)={let mut r=self.resume.borrow_mut();r.file_tools.data.prune(date_ui::now());(r.file_tools.data.chats.clone(),r.file_tools.data.last_sync)};
  // Draft-only chats also appear, but only if their ordinary policy is known.
  let drafts=self.resume.borrow().offline_drafts();
  let m=self.model.borrow();for &(id,_) in drafts.keys(){if let Some(c)=m.ids.get(&id).and_then(|&i|m.chats.get(i)){chats.entry(id).or_insert_with(||data::Chat{title:c.name.clone(),..Default::default()});}}if let Some(id)=m.current_id(){if self.resume.borrow().dev_archive.policy.allowed(id){if let Some(c)=m.selected(){chats.entry(id).or_insert_with(||data::Chat{title:c.name.clone(),..Default::default()});}}}let online=m.connected;drop(m);
  chats.retain(|id,_|self.offline_allowed(*id));
  let heading=format!("{} · последнее получение: {}. Только ранее сохранённые данные, без обновления и отметки прочтения.",if online{"Сеть доступна"}else{"Сеть недоступна / ожидание"},stamp(last));
  if chats.is_empty(){self.alert(&format!("{heading}\nЛокальных доступных сообщений пока нет."));return}
  let list=chats.into_iter().collect::<Vec<_>>();let permissive=self.resume.borrow().file_tools.data.permissive_offline;let mut menu=vec![(1,heading.clone()),(9999,format!("{} Строгий доступ офлайн (24 ч)",if permissive{"○"}else{"✓"}))];
  menu.extend(list.iter().enumerate().map(|(i,(_,c))|(i+2,format!("{} · {} сообщ. · право: {}",c.title,c.rows.len(),if c.access_at>0{stamp(c.access_at)}else{"неизвестно".into()}))));
  self.busy.set(true);let n=popup::show(self.hwnd,&menu,80,100);self.busy.set(self.locked.get());if n<2||scope!=self.file_scope(){return}if n==9999{if permissive||self.approve("Снять строгий режим?","Без сети невозможно проверить отзыв доступа. Разрешить просмотр просроченных обычных локальных снимков?","Разрешить"){self.resume.borrow_mut().file_tools.data.permissive_offline=!permissive;if let Err(e)=self.persist_aux_durable(){self.resume.borrow_mut().file_tools.data.permissive_offline=permissive;self.alert(&e);}}return}
  let Some((id,c))=list.get(n-2)else{return};if !self.offline_allowed(*id){return}
  let original=self.resume.borrow().file_tools.data.chats.get(id).cloned();if original.as_ref().is_some_and(|current|current!=c)||original.is_none()&&!c.rows.is_empty(){self.alert("Локальные данные изменились. Открой inbox ещё раз.");return}
  let body_allowed=self.offline_body_allowed(*id);let mut body=format!("{heading}\nДанные чата: {}\nПраво подтверждалось: {}\n{}\n\n",stamp(c.observed),if c.access_at>0{stamp(c.access_at)}else{"неизвестно".into()},if online{"Текущий доступ проверен"}else if body_allowed{"Только ранее подтверждённый доступ; сервер сейчас не проверен"}else{"Строгий режим: содержимое скрыто (нет действующей проверки)."});
  if body_allowed{
  for r in &c.rows{body.push_str(&format!("{} · {}\n{}\n\n",stamp(r.date),if r.out{"исходящее"}else if r.id<=c.read{"прочитано ранее"}else{"прочтение не подтверждено"},r.text));}
  for (&(chat,topic),draft) in &drafts{if chat==*id&&!(self.model.borrow().current_id()==Some(chat)&&self.current_topic()==topic){body.push_str(&format!("Черновик (тема {topic})\n{draft}\n\n"));}}
  if self.model.borrow().current_id()==Some(*id)&&self.file_tools_allowed(*id){let text=data::short(&rich_semantics::masked(&get_text(self.editor),&self.ui.borrow().format),16384);let n=self.ui.borrow().uploads.len();if !text.is_empty()||n>0{body.push_str(&format!("Текущий черновик\n{text}\nВложений: {n}\n"));}}
  }
  let expected=original;
  let guard=||scope==self.file_scope()&&self.offline_allowed(*id)&&self.offline_body_allowed(*id)==body_allowed&&self.model.borrow().connected==online&&self.resume.borrow().file_tools.data.chats.get(id).cloned()==expected;
  self.busy.set(true);modal::rich_preview(self.hwnd,&format!("Локальный inbox — {}",c.title),&body,&serde_json::Value::Null,None,None,&guard);self.busy.set(self.locked.get());
 }
 pub fn save_directory(&self,chat:i64,name:&str)->Option<String>{
  if !self.file_tools_allowed(chat){return None}self.resume.borrow().file_tools.data.propose(chat,name).filter(|p|directory(p)).map(str::to_owned)
 }
 pub unsafe fn save_rules(&self){
  let scope=self.file_scope();if scope.is_none(){self.alert("Настройки папок доступны в авторизованном обычном профиле.");return}let chat=self.model.borrow().current_id().filter(|&c|self.file_tools_allowed(c));
  let mut keys=data::KINDS.iter().map(|(k,l)|(k.to_string(),l.to_string())).collect::<Vec<_>>();if let Some(chat)=chat{keys.insert(0,(format!("chat:{chat}"),"Текущий чат (приоритет)".into()));}
  let items={let r=self.resume.borrow();keys.iter().enumerate().map(|(i,(k,l))|(i+1,format!("{l}: {}",r.file_tools.data.rules.get(k).map(String::as_str).unwrap_or("по умолчанию")))).collect::<Vec<_>>()};
  self.busy.set(true);let n=popup::show(self.hwnd,&items,80,100);self.busy.set(self.locked.get());if n==0||scope!=self.file_scope(){return}
  let Some((key,label))=keys.get(n-1)else{return};
  self.busy.set(true);let choice=popup::show(self.hwnd,&[(1,"Указать папку…".into()),(2,"Сбросить правило".into())],80,100);self.busy.set(self.locked.get());if scope!=self.file_scope(){return}
  let path=match choice{1=>{self.busy.set(true);let result=file_ui::folder(self.hwnd,label);self.busy.set(self.locked.get());let s=match result{Ok(Some(s))=>s,Ok(None)=>return,Err(e)=>{self.alert(&e);return}};if !directory(&s){self.alert("Выбери существующую локальную папку без ссылок.");return}Some(s)},2=>None,_=>return};
  if scope!=self.file_scope()||key.starts_with("chat:")&&!chat.is_some_and(|c|self.model.borrow().current_id()==Some(c)&&self.file_tools_allowed(c)){return}let mut r=self.resume.borrow_mut();if let Some(p)=path{r.file_tools.data.rules.insert(key.clone(),p);}else{r.file_tools.data.rules.remove(key);}drop(r);if let Err(e)=self.checkpoint(){self.alert(&e);}else{self.alert("Правило сохранено. Папка будет только предложена в окне сохранения.");}
 }
 pub fn count_send(&self,chat:i64,upload:bool){if self.file_tools_allowed(chat){let mut r=self.resume.borrow_mut();let s=&mut r.file_tools.data.stats;s.sends=s.sends.saturating_add(1);if upload{s.uploads=s.uploads.saturating_add(1);}}}
 pub fn count_download(&self,msg:&dialogs::Message,path:&str){if self.file_tools_allowed(msg.chat_id)&&msg.archive_safe&&!msg.protected&&!msg.restricted&&fingerprint(path).is_some(){let mut r=self.resume.borrow_mut();let d=&mut r.file_tools.data;d.stats.downloads=d.stats.downloads.saturating_add(1);d.last_download=Some((msg.chat_id,msg.id));}}
 pub fn count_export(&self,chat:i64){if self.file_tools_allowed(chat){let mut r=self.resume.borrow_mut();r.file_tools.data.stats.exports=r.file_tools.data.stats.exports.saturating_add(1);}}
 pub fn has_palette_last_download(&self)->bool{
  let last=self.resume.borrow().file_tools.data.last_download;last.is_some_and(|(chat,_)|self.file_tools_allowed(chat)&&self.model.borrow().connected)
 }
 pub unsafe fn palette_last_download(&self){
  if !self.has_palette_last_download(){self.alert("Нет доступной подтверждённой загрузки этого профиля.");return}
  let last=self.resume.borrow().file_tools.data.last_download;if let Some((chat,id))=last{if !self.send(serde_json::json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"last_download","chat":chat,"message":id}})){self.alert("Не удалось проверить доступ к сообщению.");}}
 }
 pub unsafe fn last_download_event(&self,v:&Value)->bool{
  if v["@extra"]["op"]!="last_download"{return false}
  let chat=live::number(&v["@extra"]["chat"]);let id=live::number(&v["@extra"]["message"]);
  let valid=self.has_palette_last_download()&&self.resume.borrow().file_tools.data.last_download==Some((chat,id))&&archive_data::key(v)==(chat,id)&&archive_data::message_allowed(v)&&dialogs::message(v).and_then(|m|m.attachment).is_some_and(|a|{
    let files=self.files.borrow();!files.secret_excluded(a.file.id)&&fingerprint(&files.latest(&a.file).path).is_some()
  });
  if valid{self.jump(chat,id,true);}else{self.alert("Сообщение или локальный файл больше недоступны.");}true
 }
 pub unsafe fn local_file_stats(&self){
  let Some(scope)=self.file_scope()else{self.alert("Локальная статистика доступна в авторизованном обычном профиле.");return};if self.resume.borrow().file_tools.stats_request.is_some()||self.resume.borrow().file_tools.temp_scan.is_some(){self.alert("Операция с кэшем уже выполняется.");return}
  let menu=vec![(1,"Статистика профиля".to_owned()),(2,"Ограничить кэш обычных чатов".to_owned()),(3,"Проверить осиротевшие временные папки".to_owned())];
  self.busy.set(true);let choice=popup::show(self.hwnd,&menu,80,100);self.busy.set(self.locked.get());
  if self.file_scope().as_ref()!=Some(&scope){return}
  match choice{2=>{self.local_cache_cleanup(scope);return},3=>{self.local_temp_scan(scope);return},1=>{},_=>return}
  let stats=self.resume.borrow().file_tools.data.stats.clone();
  let mut bytes=0u64;let mut seen=std::collections::HashSet::new();
  if let Some(root)=self.profile().and_then(|p|profiles::directories(&p).ok()).map(|x|x.1){
   let m=self.model.borrow();let r=self.resume.borrow();let f=self.files.borrow();
   for c in &m.chats{if !c.real.as_ref().is_some_and(|c|r.dev_archive.policy.allowed(c.id)){continue}
    for row in &c.recent{let msg=&row.data;if !msg.archive_safe||msg.protected||msg.restricted{continue}if let Some(a)=&msg.attachment{for file in std::iter::once(&a.file).chain(a.thumb.iter()){
     let file=f.latest(file);if seen.len()>=512||f.secret_excluded(file.id)||!Path::new(&file.path).starts_with(&root)||!seen.insert(file.path.clone()){continue}
     if let Some((n,_))=fingerprint(&file.path){bytes=bytes.saturating_add(n);}
    }}}
   }
  }
  let body=format!("Только собственная активность этого профиля (с начала учёта):\nПодтверждённые отправки: {}\nИз них вложения: {}\nЯвные завершённые загрузки: {}\nСохранено файлов: {}\nИзвестный доступный кэш: {} Б (до 512 локальных файлов из загруженных обычных сообщений).\nБез внешней телеметрии.",stats.sends,stats.uploads,stats.downloads,stats.exports,bytes);
  let nonce=STATS_NONCE.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
  self.resume.borrow_mut().file_tools.stats_request=Some(StatsRequest{nonce,scope,started:std::time::Instant::now(),body,result:None,cleanup:false});
  let ok=self.send(serde_json::json!({"@type":"getStorageStatisticsFast","@extra":{"op":"local_storage_stats","nonce":nonce}}));
  if !ok{if let Some(req)=self.resume.borrow_mut().file_tools.stats_request.as_mut(){req.result=Some(None);}}
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_STATS,200,None)==0{
   self.resume.borrow_mut().file_tools.stats_request=None;self.alert("Не удалось запустить получение локальной статистики.");return
  }
 }
 fn cleanup_chats(&self)->Vec<i64>{
  if self.file_scope().is_none()||self.book.borrow().pending()>0||!self.ui.borrow().uploads.is_empty()||self.has_saved_attachment_drafts()||self.gallery.file.get()!=0||!self.files.borrow().cleanup_idle(){return vec![]}
  let m=self.model.borrow();let r=self.resume.borrow();
  if m.chats.iter().any(|c|!c.failed_uploads.is_empty()||c.topic_drafts.values().any(|d|!d.failed_uploads.is_empty())){return vec![]}
  // Never send an empty chat_ids array: TDLib treats it as every chat.
  m.chats.iter().filter_map(|c|{
   let d=c.real.as_ref()?;
   (!c.private&&!c.blocked&&!crate::secret_data::is_secret(d.id)&&r.dev_archive.policy.allowed(d.id)&&!c.recent.iter().any(|row|row.data.protected||row.data.restricted)&&c.failed_uploads.is_empty()&&c.topic_drafts.values().all(|d|d.failed_uploads.is_empty())).then_some(d.id)
  }).take(128).collect()
 }
 unsafe fn local_cache_cleanup(&self,scope:(String,i64)){
  let chats=self.cleanup_chats();if chats.is_empty(){self.alert("Нет безопасно доступных обычных чатов или есть активная передача. Очистка не начата.");return}
  let current=self.resume.borrow().file_tools.data.cache_target_mib;
  let menu=[256,1024,4096].into_iter().enumerate().map(|(i,m)|(i+1,format!("{m} МиБ{}",if m==current{" (сохранённый предел)"}else{""}))).collect::<Vec<_>>();
  self.busy.set(true);let n=popup::show(self.hwnd,&menu,90,120);self.busy.set(self.locked.get());
  let Some(&target)=[256u32,1024,4096].get(n.wrapping_sub(1))else{return};
  if self.file_scope().as_ref()!=Some(&scope)||self.cleanup_chats()!=chats{return}
  if !self.approve("Очистить локальный кэш TDLib?",&format!("Отобрано обычных чатов: {}. Цель: {target} МиБ. Будут рассмотрены только старые фото, видео, анимации и миниатюры; недавно созданные файлы защищены семь дней. Повторная загрузка может быть недоступна офлайн или после удаления сообщения. Чаты, база авторизации, документы, голосовые и секретные файлы не удаляются. Начать?",chats.len()),"Очистить"){return}
  if self.file_scope().as_ref()!=Some(&scope)||self.cleanup_chats()!=chats{return}
  {let mut r=self.resume.borrow_mut();r.file_tools.data.cache_target_mib=target;r.aux_dirty=true;}
  if let Err(e)=self.persist_aux_durable(){self.alert(&e);return}
  if self.file_scope().as_ref()!=Some(&scope)||self.cleanup_chats()!=chats{return}
  let nonce=STATS_NONCE.fetch_add(1,Ordering::Relaxed);
  let Some(request)=data::cleanup_request(&chats,target,nonce)else{return};
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_STATS,200,None)==0{self.alert("Не удалось запустить контроль очистки.");return}
  self.resume.borrow_mut().file_tools.stats_request=Some(StatsRequest{nonce,scope,started:std::time::Instant::now(),body:format!("Цель: {target} МиБ в отобранных обычных чатах. Автоматическое удаление не включено."),result:None,cleanup:true});
  if !self.send(request){if let Some(r)=self.resume.borrow_mut().file_tools.stats_request.as_mut(){r.result=Some(None);}}
 }
 unsafe fn local_temp_scan(&self,scope:(String,i64)){
  if !self.approve("Проверить TEMP?","Будут удалены только пустые папки Hadal и подтверждённые временные копии нативного просмотра старше семи дней с отсутствующим процессом. Черновики, записи и неизвестные файлы сохраняются. Проверить?","Проверить"){return}
  if self.file_scope().as_ref()!=Some(&scope){return}
  let(tx,rx)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let stop=cancel.clone();
  if SetTimer(self.hwnd,crate::timer_ids::LOCAL_STATS,200,None)==0{return}
  if std::thread::Builder::new().name("hadal-temp-audit".into()).spawn(move||{let _=tx.send(old_empty_temps(&stop));}).is_err(){KillTimer(self.hwnd,crate::timer_ids::LOCAL_STATS);return}
  self.resume.borrow_mut().file_tools.temp_scan=Some(TempScan{scope,cancel,rx});
 }
 pub fn local_stats_event(&self,v:&Value)->bool{
  let cleanup=v["@extra"]["op"]=="local_cache_cleanup";
  if !cleanup&&v["@extra"]["op"]!="local_storage_stats"{return false}
  let scope=self.file_scope();let mut r=self.resume.borrow_mut();
  if let Some(q)=r.file_tools.stats_request.as_mut(){if scope.as_ref()==Some(&q.scope)&&v["@extra"]["nonce"].as_u64()==Some(q.nonce)&&q.cleanup==cleanup&&q.started.elapsed()<std::time::Duration::from_secs(if cleanup{120}else{10}){q.result=Some(if cleanup{data::deleted_storage(v)}else{data::storage(v)});}}
  true
 }
 pub unsafe fn local_stats_tick(&self){
  let scope=self.file_scope();
  if self.resume.borrow().file_tools.temp_scan.is_some(){
   let result={
    let mut r=self.resume.borrow_mut();let scan=&mut r.file_tools.temp_scan;
    if !scan.as_ref().is_some_and(|s|scope.as_ref()==Some(&s.scope)){*scan=None;KillTimer(self.hwnd,crate::timer_ids::LOCAL_STATS);return}
    if self.busy.get(){return}
    let result=match scan.as_ref().unwrap().rx.try_recv(){Ok(body)=>Some(body),Err(mpsc::TryRecvError::Disconnected)=>Some("Проверка TEMP не завершилась.".into()),Err(mpsc::TryRecvError::Empty)=>None};
    if result.is_some(){*scan=None;}result
   };
   if let Some(body)=result{KillTimer(self.hwnd,crate::timer_ids::LOCAL_STATS);self.alert(&body);}
   return
  }
  let req={
   let mut r=self.resume.borrow_mut();let req=&mut r.file_tools.stats_request;
   if !req.as_ref().is_some_and(|q|scope.as_ref()==Some(&q.scope)){*req=None;KillTimer(self.hwnd,crate::timer_ids::LOCAL_STATS);return}
   if self.busy.get(){return}
   if !req.as_ref().is_some_and(|q|q.result.is_some()||q.started.elapsed()>=std::time::Duration::from_secs(if q.cleanup{120}else{10})){return}
   req.take().unwrap()
  };
  KillTimer(self.hwnd,crate::timer_ids::LOCAL_STATS);
  if req.cleanup {
   let total=if let Some(Some(t))=req.result{format!("TDLib подтвердил удаление: {} байт, {} файлов.",t.files_size,t.file_count)}else{"TDLib не подтвердил результат. Освобождённый размер неизвестен; автоматический повтор не выполнялся.".to_owned()};
   self.alert(&format!("{}\n{total}",req.body));return
  }
  let total=if let Some(Some(t))=req.result{format!("\nФайловый кэш TDLib профиля: ≈ {} Б · ≈ {} файлов (оценка TDLib, без неизвестных типов файлов).\nБаза TDLib: {} Б.",t.files_size,t.file_count,t.database_size)}else{"\nОбщий размер кэша TDLib: неизвестно — локальная статистика не получена.".into()};
  let body=format!("{}{total}",req.body);let guard=||self.file_scope().as_ref()==Some(&req.scope);
  self.busy.set(true);modal::rich_preview(self.hwnd,"Локальная статистика",&body,&Value::Null,None,None,&guard);self.busy.set(self.locked.get());
 }
}


#[cfg(test)]
mod identity_tests{
 use super::*;
 #[test]fn known_temp_directory_names_only(){
  assert_eq!(temp_pid("Hadal-42-123456"),Some(42));
  assert_eq!(temp_pid("Hadal-record-42-123456"),Some(42));
  assert_eq!(temp_pid("Hadal-WebView-42-123456"),Some(42));
  assert_eq!(temp_pid("Hadal-42-123456-extra"),None);
  assert_eq!(temp_pid("Hadal-0-123456"),None);
  assert_eq!(temp_pid("unrelated-42-123456"),None);
 }
 #[test]fn concurrent_digest_consumers_perform_only_one_pass(){
  use std::sync::{Barrier,atomic::AtomicUsize};
  let flight=Arc::new(DigestFlight::default());let calls=Arc::new(AtomicUsize::new(0));
  let start=Arc::new(Barrier::new(3));
  let mut threads=Vec::new();
  for _ in 0..2 {
   let f=flight.clone();let c=calls.clone();let b=start.clone();
   threads.push(std::thread::spawn(move||{b.wait();f.get_or_compute(||false,|_|{
    c.fetch_add(1,Ordering::SeqCst);std::thread::sleep(std::time::Duration::from_millis(80));Ok([7;32])
   }).unwrap()}));
  }
  start.wait();for t in threads{assert_eq!(t.join().unwrap(),[7;32]);}
  assert_eq!(calls.load(Ordering::SeqCst),1);
 }
 #[test]fn cancelled_digest_does_not_poison_surviving_consumer(){
  let flight=DigestFlight::default();
  assert!(flight.get_or_compute(||false,|_|Err("interrupted read".into())).is_err());
  assert!(flight.value.get().is_none());
  assert_eq!(flight.get_or_compute(||false,|_|Ok([9;32])).unwrap(),[9;32]);
 }
 #[test]fn repeat_hash_detects_identical_size_and_timestamp_changes_and_holds_file(){
  let root=std::env::temp_dir().join(format!("hadal-repeat-hash-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
  fs::create_dir(&root).unwrap();let path=root.join("file.bin");let name=path.to_str().unwrap();
  fs::write(&path,b"AAAA").unwrap();let original=fs::metadata(&path).unwrap().modified().unwrap();
  let lock=LockedFile::open(name).unwrap();let first=lock.hash(&AtomicBool::new(false)).unwrap();
  assert!(lock.matches_path(name));assert!(fs::write(&path,b"BBBB").is_err());assert!(fs::rename(&path,root.join("moved.bin")).is_err());
  drop(lock);fs::write(&path,b"BBBB").unwrap();fs::OpenOptions::new().write(true).open(&path).unwrap().set_times(fs::FileTimes::new().set_modified(original)).unwrap();
  let lock=LockedFile::open(name).unwrap();assert_ne!(lock.hash(&AtomicBool::new(false)).unwrap(),first);drop(lock);fs::remove_dir_all(root).unwrap();
 }
}
