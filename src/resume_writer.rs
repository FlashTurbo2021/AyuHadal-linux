//! One logical profile writer. Small generation-ordered privacy fence lane
//! cannot be blocked behind large attachment or archive DPAPI transactions.
use crate::{profiles,interaction::Upload,config,resume_data};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Mutex,Condvar,mpsc},thread};
type Result<T=()> = std::result::Result<T,String>;
type Ack=mpsc::SyncSender<Result>;
pub struct Main{pub packet:Value,pub holds:BTreeMap<String,Upload>}
pub struct Aux{pub archive:crate::dev_archive::ArchiveSnapshot,pub file_tools:crate::file_tools_data::Snapshot}
// Only one bounded plaintext buffer is materialized; reserve in small chunks
// to avoid doubling a large archive's capacity. On error and after DPAPI,
// wipe all initialized plaintext before freeing it.
#[cfg(test)]#[derive(Default)]struct EncodedAux(Vec<u8>);
#[cfg(test)]impl Drop for EncodedAux{fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
#[cfg(test)]impl std::io::Write for EncodedAux{
 fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{
    let next=self.0.len().checked_add(bytes.len()).filter(|n|*n<=profiles::AUX_MAX_BYTES).ok_or_else(||std::io::Error::other("Auxiliary data exceeds its size limit"))?;
    if next>self.0.capacity(){let step=if next<1024*1024{64*1024}else{1024*1024};let target=next.div_ceil(step).saturating_mul(step).min(profiles::AUX_MAX_BYTES);self.0.try_reserve_exact(target-self.0.len()).map_err(std::io::Error::other)?;}
    self.0.extend_from_slice(bytes);Ok(bytes.len())
 }
 fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
impl Aux{
 fn persist(self,p:&profiles::Profile,me:i64,cache:&mut crate::dev_archive::PageCache)->Result {
     use profiles::aux_pages::{self,Kind};
     aux_pages::write(p,me,|pages|{
         self.archive.write_pages(pages,cache)?;
         let mut files=self.file_tools.packet();
         // Read receipts and freshness timestamps never rewrite chat text,
         // saved destinations, recent uploads or the transfer history.
         let mut headers=vec![files["last_sync"].take()];
         let mut chats=files["cache"].take();
         let result=(||{
             pages.json(Kind::Files,&files)?;
             for chat in chats.as_array_mut().ok_or("Недоступен список чатов")? {
                 let mut rows=chat[4].take();
                 let saved=pages.json(Kind::Chat,&rows);
                 config::clear_value(&mut rows);
                 saved?;
                 headers.push(chat.take());
             }
             pages.push(Kind::ChatHeaders,None,|buf|serde_json::to_writer(buf,&headers).map_err(std::io::Error::other)).map(|_|())
         })();
         headers.iter_mut().for_each(config::clear_value);
         config::clear_value(&mut files);
         config::clear_value(&mut chats);
         result
     })
 }
 #[cfg(test)]
 fn write_packet(self,mut out:impl std::io::Write)->std::io::Result<()>{
     let mut file_tools=self.file_tools.packet();
     let result=(||->std::io::Result<()>{out.write_all(b"{\"dev_archive\":")?;self.archive.write_packet(&mut out)?;out.write_all(b",\"file_tools\":")?;serde_json::to_writer(&mut out,&file_tools).map_err(std::io::Error::other)?;out.write_all(b"}")})();
     config::clear_value(&mut file_tools);result
 }
 #[cfg(test)]fn encode(self)->Result<EncodedAux>{let mut out=EncodedAux::default();self.write_packet(&mut out).map_err(|e|e.to_string())?;Ok(out)}
}
#[derive(Default)]struct Job{main:Option<Main>,aux:Option<(u64,Aux)>,bot:Option<(u64,Value)>,generation:u64,acks:Vec<Ack>,#[cfg(test)] pause:Option<(mpsc::SyncSender<()>,mpsc::Receiver<()>)>}
const RETRY_DELAY:std::time::Duration=std::time::Duration::from_secs(30);
#[derive(Default)]
struct Section {
    error:Option<String>,
    retry_at:Option<std::time::Instant>,
    writing:bool,
}
impl Section {
    fn finish(&mut self, result:Result, now:std::time::Instant) {
        self.writing=false;
        self.error=result.err();
        self.retry_at=self.error.as_ref().map(|_|now+RETRY_DELAY);
    }
    fn retry(&self, now:std::time::Instant, durable:bool, queued:bool)->bool {
        self.error.is_some() && (durable || !self.writing && !queued && self.retry_at.is_none_or(|at|now>=at))
    }
}
#[derive(Default)]struct Queue{
    job:Option<Job>,stop:bool,generation:u64,
    main_error:Option<String>,fence_error:Option<String>,aux:Section,bot:Section,
    #[cfg(test)] writes:[u32;2],
}
impl Queue {
    fn retry_sections(&self,now:std::time::Instant,durable:bool)->(bool,bool) {
        let next=self.job.as_ref();
        (self.aux.retry(now,durable,next.is_some_and(|j|j.aux.is_some())),
         self.bot.retry(now,durable,next.is_some_and(|j|j.bot.is_some())))
    }
    fn error(&self)->Option<&String> {
        self.main_error.as_ref().or(self.aux.error.as_ref()).or(self.bot.error.as_ref()).or(self.fence_error.as_ref())
    }
    // A full checkpoint must surface older, still unsaved sections. A standalone
    // cache write cannot clear a draft error or be rolled back because of one.
    fn finish(&mut self,main:Option<Result>,aux:Option<Result>,bot:Option<Result>,fence:Result,now:std::time::Instant)->Result {
        let (wrote_aux,wrote_bot)=(aux.is_some(),bot.is_some());
        if let Some(result)=aux { self.aux.finish(result,now); }
        if let Some(result)=bot { self.bot.finish(result,now); }
        self.fence_error=fence.err();
        if let Some(result)=main {
            self.main_error=result.err();
            return self.error().map_or(Ok(()),|e|Err(e.clone()));
        }
        if wrote_aux { if let Some(e)=&self.aux.error { return Err(e.clone()); } }
        if wrote_bot { if let Some(e)=&self.bot.error { return Err(e.clone()); } }
        self.fence_error.as_ref().map_or(Ok(()),|e|Err(e.clone()))
    }
}
enum Fence{Stop,Mark{generation:u64,aux:bool,bot:bool,ack:Ack},Complete{generation:u64,aux:Option<u64>,bot:Option<u64>,ack:Ack}}
pub struct Writer{shared:Arc<(Mutex<Queue>,Condvar)>,thread:Option<thread::JoinHandle<()>>,fence:Option<mpsc::Sender<Fence>>,fence_thread:Option<thread::JoinHandle<()>>}
#[derive(Clone)]pub struct Handle{shared:Arc<(Mutex<Queue>,Condvar)>,fence:mpsc::Sender<Fence>}
/// Pollable acknowledgement. Fence durability and bulk durability are two
/// independent milestones; a background critical mutation only needs the
/// former before exposing its sanitized in-memory state.
pub struct Ticket{fence:Option<mpsc::Receiver<Result>>,bulk:Option<mpsc::Receiver<Result>>}
impl Ticket{
 pub fn take_bulk(&mut self) -> Option<Self> {
     self.bulk.take().map(|bulk| Self { fence: None, bulk: Some(bulk) })
 }
 pub fn poll(&mut self)->Option<Result>{
  for slot in [&mut self.fence,&mut self.bulk]{if let Some(rx)=slot.as_ref(){match rx.try_recv(){Ok(r)=>{*slot=None;if r.is_err(){return Some(r)}},Err(mpsc::TryRecvError::Empty)=>return None,Err(mpsc::TryRecvError::Disconnected)=>return Some(Err("Поток сохранения завершился без подтверждения.".into()))}}}Some(Ok(()))
 }
 fn wait(mut self,deadline:Option<std::time::Instant>)->Result{
  for rx in [self.fence.take(),self.bulk.take()].into_iter().flatten(){let r=if let Some(end)=deadline{rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())).map_err(|e|format!("Checkpoint acknowledgement: {e}"))?}else{rx.recv().map_err(|e|format!("Checkpoint acknowledgement: {e}"))?};r?}Ok(())
 }
}
/// Actual profile departure runs these joins outside the HWND thread. The
/// next TDLib session is serialized after this exact retired writer.
pub struct Retired{bulk:Option<thread::JoinHandle<()>>,fence:Option<mpsc::Sender<Fence>>,fence_thread:Option<thread::JoinHandle<()>>}
impl Retired{pub fn finish(mut self){if let Some(t)=self.bulk.take(){let _=t.join();}if let Some(f)=self.fence.take(){let _=f.send(Fence::Stop);}if let Some(t)=self.fence_thread.take(){let _=t.join();}}}
impl Writer{
 pub fn new(p:profiles::Profile,me:i64)->Result<Self>{
  let shared=Arc::new((Mutex::new(Queue::default()),Condvar::new()));
  let (fence,rx)=mpsc::channel();let fp=p.clone();let fence_thread=thread::Builder::new().name("Hadal privacy fence".into()).spawn(move||run_fence(fp,me,rx)).map_err(|e|e.to_string())?;
  let own=shared.clone();let tx=fence.clone();let thread=match thread::Builder::new().name("Hadal profile checkpoint".into()).spawn(move||run(p,me,own,tx)){Ok(t)=>t,Err(e)=>{drop(fence);let _=fence_thread.join();return Err(e.to_string())}};
  Ok(Self{shared,thread:Some(thread),fence:Some(fence),fence_thread:Some(fence_thread)})
 }
 pub fn handle(&self)->Handle{Handle{shared:self.shared.clone(),fence:self.fence.as_ref().expect("active writer").clone()}}
 pub fn error(&self)->Option<String>{self.handle().error()}
 pub fn retry_sections(&self,durable:bool)->(bool,bool){
    self.shared.0.lock().map(|q|q.retry_sections(std::time::Instant::now(),durable)).unwrap_or_default()
 }
 pub fn retry_now(&self){
    if let Ok(mut q)=self.shared.0.lock(){q.aux.retry_at=None;q.bot.retry_at=None;}
 }
 pub fn retire(mut self)->Retired{let(lock,cv)=&*self.shared;if let Ok(mut q)=lock.lock(){q.stop=true;cv.notify_one();}Retired{bulk:self.thread.take(),fence:self.fence.take(),fence_thread:self.fence_thread.take()}}

 /// On confirmed OS session end only, let the worker finish any accepted
 /// transaction without joining a blocked disk or privacy-fence thread.
 pub fn detach(mut self){
  let(lock,cv)=&*self.shared;if let Ok(mut q)=lock.lock(){q.stop=true;cv.notify_one();}
  self.thread.take();self.fence_thread.take();self.fence.take();
 }
}
impl Handle{
 pub fn commit(&self,main:Option<Main>,aux:Option<Aux>,bot:Option<Value>,critical:bool,wait:bool)->Result{
  self.commit_impl(main,aux,bot,critical,wait,None)
 }
 pub fn commit_until(&self,main:Option<Main>,aux:Option<Aux>,bot:Option<Value>,critical:bool,deadline:std::time::Instant)->Result{
  self.commit_impl(main,aux,bot,critical,true,Some(deadline))
 }
 fn commit_impl(&self,main:Option<Main>,aux:Option<Aux>,bot:Option<Value>,critical:bool,wait:bool,deadline:Option<std::time::Instant>)->Result{self.begin(main,aux,bot,critical,wait)?.wait(deadline)}
 pub fn begin(&self,main:Option<Main>,aux:Option<Aux>,bot:Option<Value>,critical:bool,wait:bool)->Result<Ticket>{
  let (f_tx,f_rx)=mpsc::sync_channel(1);let (a_tx,a_rx)=mpsc::sync_channel(1);
  {let(lock,cv)=&*self.shared;let mut q=lock.lock().map_err(|_|"Очередь сохранения недоступна")?;if q.stop{return Err("Очередь остановлена".into())}
   let generation=q.generation.checked_add(1).ok_or("Исчерпан счётчик сохранения")?;q.generation=generation;
   if critical{if aux.is_none()&&bot.is_none(){return Err("Нет данных для отзыва".into())}self.fence.send(Fence::Mark{generation,aux:aux.is_some(),bot:bot.is_some(),ack:f_tx}).map_err(|_|"Очередь отзыва недоступна")?;}
   let j=q.job.get_or_insert_with(Job::default);j.generation=generation;if let Some(main)=main{j.main=Some(main)}if let Some(aux)=aux{j.aux=Some((generation,aux))}if let Some(bot)=bot{j.bot=Some((generation,bot))}if wait{j.acks.push(a_tx)}cv.notify_one();
  }
  Ok(Ticket{fence:critical.then_some(f_rx),bulk:wait.then_some(a_rx)})
 }
 pub fn error(&self)->Option<String>{self.shared.0.lock().ok().and_then(|q|q.error().cloned())}
}
impl Drop for Writer{fn drop(&mut self){let(lock,cv)=&*self.shared;if let Ok(mut q)=lock.lock(){q.stop=true;cv.notify_one();}if let Some(t)=self.thread.take(){let _=t.join();}if let Some(f)=self.fence.take(){let _=f.send(Fence::Stop);}if let Some(t)=self.fence_thread.take(){let _=t.join();}}}
fn run_fence(p:profiles::Profile,me:i64,rx:mpsc::Receiver<Fence>){
 let old=profiles::resume_fence(&p,me,None);let mut ledger=resume_data::FenceLedger::restore(old.as_ref().ok(),p.bot);
 while let Ok(m)=rx.recv(){match m{
  Fence::Stop=>return,
  Fence::Mark{generation,aux,bot,ack}=>{ledger.mark(generation,aux,bot);let r=profiles::resume_fence(&p,me,Some(&json!({"pending":true,"aux":ledger.aux.is_some(),"bot":ledger.bot.is_some(),"generation":generation}))).map(|_|()).map_err(|e|e.to_string());let _=ack.send(r);}
  Fence::Complete{generation,aux,bot,ack}=>{ledger.complete(aux,bot);let r=if ledger.can_clear(){profiles::resume_fence(&p,me,Some(&json!({"pending":false,"generation":generation}))).map(|_|ledger.cleared()).map_err(|e|e.to_string())}else if ledger.outstanding_at(generation){Err("Не подтверждена очистка защищённых локальных данных".into())}else{Ok(())};let _=ack.send(r);}
 }}
}
fn run(p:profiles::Profile,me:i64,shared:Arc<(Mutex<Queue>,Condvar)>,fence:mpsc::Sender<Fence>){
 let mut cache=BTreeMap::new();
 let mut pages=crate::dev_archive::PageCache::default();
 let mut resume_stamp=profiles::ResumeStamp::default();
 loop{
  let mut j={let(lock,cv)=&*shared;let mut q=match lock.lock(){Ok(q)=>q,Err(_)=>return};while q.job.is_none()&&!q.stop{q=match cv.wait(q){Ok(q)=>q,Err(_)=>return}}let Some(j)=q.job.take()else{return};
    q.aux.writing=j.aux.is_some();q.bot.writing=j.bot.is_some();j};
  #[cfg(test)] if let Some((entered,release))=j.pause.take(){let _=entered.send(());let _=release.recv();}
  let mut a=None;let mut b=None;
  #[cfg(test)]
  if let Ok(mut q) = shared.0.lock() {
      q.writes[0] += u32::from(j.main.is_some());
      q.writes[1] += u32::from(j.aux.is_some());
  }
  let aux=j.aux.take().map(|(g,v)|{
    let result=v.persist(&p,me,&mut pages);
    if result.is_ok(){a=Some(g)}
    result
  });
  let bot=j.bot.take().map(|(g,v)|profiles::bot_history(&p,me,Some(&v)).map(|_|b=Some(g)).map_err(|e|e.to_string()));
  let(ack,rx)=mpsc::sync_channel(1);let complete=fence.send(Fence::Complete{generation:j.generation,aux:a,bot:b,ack}).map_err(|_|"Очередь отзыва недоступна".to_owned()).and_then(|_|rx.recv().map_err(|_|"Не подтверждена очистка защищённых локальных данных".to_owned())?);
  let main=j.main.take().map(|mut main|{
    if b.is_some(){if let Some(o)=main.packet.as_object_mut(){o.remove("bot");}}
    persist_main(&p,me,main,&mut cache,&mut resume_stamp)
  });
  let result=match shared.0.lock(){
    Ok(mut q)=>q.finish(main,aux,bot,complete,std::time::Instant::now()),
    Err(_)=>Err("Очередь сохранения недоступна".into())
  };
  for ack in j.acks{let _=ack.send(result.clone());}
 }
}
fn persist_main(p:&profiles::Profile,me:i64,mut main:Main,cache:&mut BTreeMap<String,String>,stamp:&mut profiles::ResumeStamp)->Result{
 let mut live=BTreeSet::new();let mut budget=0u64;
 fn visit(p:&profiles::Profile,me:i64,v:&mut Value,holds:&BTreeMap<String,Upload>,cache:&mut BTreeMap<String,String>,live:&mut BTreeSet<String>,budget:&mut u64)->Result{
  if let Some(path)=v["volatile_temp"].as_str().map(str::to_owned){
   let _held=holds.get(&path).ok_or("Временный файл больше не удерживается")?;let len=std::fs::metadata(&path).map_err(|e|e.to_string())?.len();if len==0||len>resume_data::MAX_TEMP_BYTES{return Err("Временное вложение превышает предел".into())}
   let id=if let Some(id)=cache.get(&path){id.clone()}else{let mut bytes=std::fs::read(&path).map_err(|e|e.to_string())?;if bytes.len()as u64!=len{return Err("Временное вложение изменилось".into())}let id=profiles::draft_blob_put(p,me,&bytes);for x in &mut bytes{unsafe{std::ptr::write_volatile(x,0)}}let id=id?;cache.insert(path.clone(),id.clone());id};
   v["snapshot_blob"]=json!(id);v["snapshot_size"]=json!(len);v["path"]=json!("");v.as_object_mut().unwrap().remove("volatile_temp");
  }
  if let Some(hex)=v["snapshot"].as_str().or_else(||v["png"].as_str()).map(str::to_owned){
   if hex.len()%2!=0||hex.len()/2>resume_data::MAX_TEMP_BYTES as usize{return Ok(())}
   let Some(mut bytes)=hex.as_bytes().chunks_exact(2).map(|b|u8::from_str_radix(std::str::from_utf8(b).ok()?,16).ok()).collect::<Option<Vec<_>>>()else{return Ok(())};
   let id=profiles::draft_blob_put(p,me,&bytes);let len=bytes.len();for x in &mut bytes{unsafe{std::ptr::write_volatile(x,0)}}let id=id?;
   v["snapshot_blob"]=json!(id);v["snapshot_size"]=json!(len);if v["snapshot_name"].is_null(){v["snapshot_name"]=json!("Hadal.png")}v["path"]=json!("");if let Some(o)=v.as_object_mut(){o.remove("snapshot");o.remove("png");}
  }
  if let Some(id)=v["snapshot_blob"].as_str(){if !crate::mcp_scope::token(id){return Err("Неизвестный снимок".into())}if live.insert(id.to_owned()){*budget=budget.saturating_add(v["snapshot_size"].as_u64().unwrap_or(resume_data::MAX_TEMP_BYTES));if *budget>resume_data::MAX_PROFILE_TEMP_BYTES{return Err("Предел временных вложений профиля превышен".into())}}return Ok(())}
  if let Some(o)=v.as_object_mut(){for x in o.values_mut(){visit(p,me,x,holds,cache,live,budget)?}}else if let Some(a)=v.as_array_mut(){for x in a{visit(p,me,x,holds,cache,live,budget)?}}
  Ok(())
 }
 visit(p,me,&mut main.packet,&main.holds,cache,&mut live,&mut budget)?;
 let saved=stamp.save(p,me,&main.packet);
 config::clear_value(&mut main.packet);
 if saved?{profiles::draft_blob_gc(p,me,&live);}
 cache.retain(|path,id|main.holds.contains_key(path)&&live.contains(id));Ok(())
}
#[cfg(test)]
pub fn test_writer_commit(p:&profiles::Profile){
 let me=98765432;let writer=Writer::new(p.clone(),me).unwrap();let handle=writer.handle();let archive=crate::dev_archive::State::default();
 let aux=||Aux{archive:archive.snapshot_packet(),file_tools:crate::file_tools_data::Snapshot::new(&Default::default(),vec![])};let main=|packet|Main{packet,holds:BTreeMap::new()};
 handle.commit(Some(main(json!({"drafts":[{"files":[{"snapshot":"414243","snapshot_name":"synthetic.bin"}]}],"marker":"old"}))),Some(aux()),None,false,true).unwrap();
 let stored=profiles::resume(p,me,None).unwrap();let id=stored["drafts"][0]["files"][0]["snapshot_blob"].as_str().unwrap().to_owned();assert_eq!(profiles::draft_blob_get(p,me,&id).unwrap(),b"ABC");
 for i in 0..20{handle.commit(Some(main(json!({"marker":i}))),None,None,false,false).unwrap();}
 handle.commit(Some(main(json!({"marker":"last"}))),Some(aux()),None,false,true).unwrap();assert_eq!(profiles::resume(p,me,None).unwrap()["marker"],"last");assert!(profiles::draft_blob_get(p,me,&id).is_err());
 let broken=main(json!({"drafts":[{"files":[{"volatile_temp":"missing"}]}]}));assert!(handle.commit(Some(broken),Some(aux()),None,true,true).is_err());assert_eq!(profiles::resume(p,me,None).unwrap()["marker"],"last");assert_eq!(profiles::resume_fence(p,me,None).unwrap()["pending"],false);
 // A real mark must be durable before the deliberately halted old bulk
 // job is allowed to write; final newer snapshot clears the exact generation.
 let(entered,entered_rx)=mpsc::sync_channel(1);let(release,release_rx)=mpsc::sync_channel(1);
 {let(lock,cv)=&*writer.shared;let mut q=lock.lock().unwrap();let generation=q.generation;q.job=Some(Job{aux:Some((generation,Aux{archive:archive.snapshot_packet(),file_tools:{let mut state=crate::file_tools_data::State::default();state.observe(1,"fixture",0,crate::file_tools_data::Row{id:1,text:"old".into(),..Default::default()},1000);crate::file_tools_data::Snapshot::new(&state,vec![])}})),generation,pause:Some((entered,release_rx)),..Default::default()});cv.notify_one();}
 entered_rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();let(done,done_rx)=mpsc::sync_channel(1);let h=handle.clone();let a=aux();let t=thread::spawn(move||{let _=done.send(h.commit(None,Some(a),None,true,false));});
 // Deadline must not join the deliberately paused bulk worker; the
 // accepted job remains queued and a later durable transaction fences it.
 let started=std::time::Instant::now();
 let timeout=handle.commit_until(Some(main(json!({"marker":"bounded"}))),None,None,false,started+std::time::Duration::from_millis(50));
 let elapsed=started.elapsed();
 let mark=done_rx.recv_timeout(std::time::Duration::from_secs(20));let pending=profiles::resume_fence(p,me,None).map(|v|v["pending"]==true);let _=release.send(());t.join().unwrap();mark.expect("critical ack blocked by bulk").unwrap();assert!(pending.unwrap());
 assert!(timeout.is_err());assert!(elapsed<std::time::Duration::from_secs(2));
 handle.commit(None,Some(aux()),None,false,true).unwrap();assert_eq!(profiles::resume_fence(p,me,None).unwrap()["pending"],false);assert_eq!(profiles::resume_aux(p,me,None).unwrap()["file_tools"]["cache"],json!([]));
}

#[cfg(test)]#[test]fn checkpoint_failure_survives_unrelated_success_until_retry(){
    let mut q=Queue::default();
    let now=std::time::Instant::now();
    let later=now+RETRY_DELAY;
    let failed=Err("aux".to_owned());
    assert_eq!(q.finish(None,Some(failed.clone()),None,Ok(()),now),failed);
    assert_eq!(q.finish(Some(Ok(())),None,None,Ok(()),now),failed);
    assert_eq!(q.retry_sections(now,false),(false,false));
    assert_eq!(q.retry_sections(now,true),(true,false));
    assert_eq!(q.retry_sections(later,false),(true,false));
    q.aux.writing=true;
    assert_eq!(q.retry_sections(later,false),(false,false));
    assert!(q.finish(None,Some(Ok(())),Some(Err("bot".into())),Err("pending".into()),later).is_err());
    assert_eq!(q.retry_sections(later,true),(false,true));
    assert!(q.finish(None,None,Some(Ok(())),Err("pending".into()),later).is_err());
    assert_eq!(q.retry_sections(later,true),(false,false));
    assert_eq!(q.error().map(String::as_str),Some("pending"));
    q.finish(Some(Ok(())),None,None,Ok(()),later).unwrap();
    assert!(q.error().is_none());
}

#[cfg(test)]#[test]fn ticket_requires_fence_then_bulk_in_order(){
 let (ft,fr)=mpsc::sync_channel(1);let (bt,br)=mpsc::sync_channel(1);let mut ticket=Ticket{fence:Some(fr),bulk:Some(br)};
 assert!(ticket.poll().is_none());bt.send(Ok(())).unwrap();assert!(ticket.poll().is_none());ft.send(Ok(())).unwrap();assert!(ticket.poll().unwrap().is_ok());
 let (tx,rx)=mpsc::sync_channel(1);tx.send(Err("blocked".into())).unwrap();let mut ticket=Ticket{fence:Some(rx),bulk:None};assert_eq!(ticket.poll(),Some(Err("blocked".into())));
}
#[cfg(test)]#[test]#[ignore="explicit isolated Windows storage only"]fn pollable_writer_and_retirement_isolated(){
 let dir=std::path::PathBuf::from(std::env::var_os("HADAL_TEST_DIR").expect("isolated test dir"));assert!(dir.is_absolute()&&!dir.exists());
 std::fs::create_dir(&dir).unwrap();std::env::set_var("LOCALAPPDATA",&dir);let profile=profiles::create("Synthetic writer",false).unwrap();let me=17;
 let writer=Writer::new(profile.clone(),me).unwrap();let handle=writer.handle();let aux=Aux{archive:crate::dev_archive::State::default().snapshot_packet(),file_tools:crate::file_tools_data::Snapshot::new(&Default::default(),vec![])};handle.commit(None,Some(aux),None,false,true).unwrap();let(entered,entered_rx)=mpsc::sync_channel(1);let(release,release_rx)=mpsc::sync_channel(1);
 {let(lock,cv)=&*writer.shared;let mut q=lock.lock().unwrap();q.job=Some(Job{pause:Some((entered,release_rx)),..Default::default()});cv.notify_one();}
 entered_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();let mut ticket=handle.begin(Some(Main{packet:json!({"marker":"synthetic"}),holds:BTreeMap::new()}),None,None,false,true).unwrap();assert!(ticket.poll().is_none());
 release.send(()).unwrap();ticket.wait(Some(std::time::Instant::now()+std::time::Duration::from_secs(10))).unwrap();let retired=writer.retire();std::thread::spawn(move||retired.finish()).join().unwrap();assert_eq!(profiles::resume(&profile,me,None).unwrap()["marker"],"synthetic");
}

#[cfg(test)]mod memory_aux_tests{
 use super::*;
 fn fixture(rows:usize,text_bytes:usize)->crate::dev_archive::State{
    let rows=(0..rows).map(|id|json!({"kind":"delete","chat":7,"id":id+1,"previous":format!("row-{id} {}","x".repeat(text_bytes)),"media":{"kind":"photo","preview":"AAAA", "width":24},"format":{"text":"example","entities":[]}})).collect::<Vec<_>>();
    crate::dev_archive::State::load_owned(json!({"scope":"all_ordinary","deleted":true,"edited":true,"rows":rows,"candidates":[{"chat":7,"id":99999,"order":1,"data":{"previous":"before","format":{"text":"before","entities":[]}}}]}))
 }
 fn files()->crate::file_tools_data::Snapshot{let mut s=crate::file_tools_data::State::default();s.observe(7,"Synthetic",1,crate::file_tools_data::Row{id:1,text:"example".into(),..Default::default()},1000);crate::file_tools_data::Snapshot::new(&s,vec![])}
 #[test]fn streamed_aux_matches_existing_json_and_roundtrips(){
    let a=fixture(12,512);let old=json!({"dev_archive":a.snapshot_packet().packet(),"file_tools":files().packet()});let encoded=Aux{archive:a.snapshot_packet(),file_tools:files()}.encode().unwrap();let decoded:Value=serde_json::from_slice(&encoded.0).unwrap();assert_eq!(decoded,old);let restored=crate::dev_archive::State::load_owned(decoded["dev_archive"].clone());assert_eq!(restored.packet(),a.packet());
    let malformed=crate::dev_archive::State::load_owned(json!({"scope":"all_ordinary","deleted":true,"rows":17,"candidates":[false,"bad"]}));assert!(malformed.packet()["rows"].as_array().unwrap().is_empty());assert!(malformed.packet()["candidates"].as_array().unwrap().is_empty());
 }
 fn stress(compact:bool){
    let archive=fixture(1024,30*1024);let base=crate::model::memory_test_snapshot();let t=std::time::Instant::now();
    let bytes=if compact{Aux{archive:archive.snapshot_packet(),file_tools:files()}.encode().unwrap()}else{let packet=json!({"dev_archive":archive.snapshot_packet().packet(),"file_tools":files().packet()});let bytes=serde_json::to_vec(&packet).unwrap();let held=crate::model::memory_test_snapshot();eprintln!("old packet alive: WS={} private={} peak_commit={}",held.0,held.1,held.2);std::thread::sleep(std::time::Duration::from_millis(100));std::hint::black_box(&packet);EncodedAux(bytes)};
    let end=crate::model::memory_test_snapshot();eprintln!("Archive aux compact={compact} encoded {}B capacity {}B; WS {}→{}B private {}→{}B peak commit {}B; {}ms",bytes.0.len(),bytes.0.capacity(),base.0,end.0,base.1,end.1,end.2,t.elapsed().as_millis());assert!(bytes.0.len()>30*1024*1024);std::hint::black_box((&archive,&bytes));std::thread::sleep(std::time::Duration::from_millis(150));
 }
 #[test]#[ignore="isolated memory benchmark"]fn archive_baseline(){stress(false);}
 #[test]#[ignore="isolated memory benchmark"]fn archive_streamed(){stress(true);}
}

#[cfg(test)]
#[path="check/writer.rs"]
mod writer_bench;

#[cfg(test)]
#[path="check/disk.rs"]
mod disk;
