//! One logical profile writer. Small generation-ordered privacy fence lane
//! cannot be blocked behind large attachment or archive DPAPI transactions.
use crate::{profiles,interaction::Upload,config,resume_data};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Mutex,Condvar,mpsc},thread};
type Result<T=()> = std::result::Result<T,String>;
type Ack=mpsc::SyncSender<Result>;
pub struct Main{pub packet:Value,pub holds:BTreeMap<String,Upload>}
pub struct Aux{pub archive:crate::dev_archive::ArchiveSnapshot,pub file_tools:Value}
impl Aux{fn packet(self)->Value{json!({"dev_archive":self.archive.packet(),"file_tools":self.file_tools})}}
#[derive(Default)]struct Job{main:Option<Main>,aux:Option<(u64,Aux)>,bot:Option<(u64,Value)>,generation:u64,acks:Vec<Ack>,#[cfg(test)] pause:Option<(mpsc::SyncSender<()>,mpsc::Receiver<()>)>}
#[derive(Default)]struct Queue{job:Option<Job>,stop:bool,error:Option<String>,generation:u64}
enum Fence{Stop,Mark{generation:u64,aux:bool,bot:bool,ack:Ack},Complete{generation:u64,aux:Option<u64>,bot:Option<u64>,ack:Ack}}
pub struct Writer{shared:Arc<(Mutex<Queue>,Condvar)>,thread:Option<thread::JoinHandle<()>>,fence:Option<mpsc::Sender<Fence>>,fence_thread:Option<thread::JoinHandle<()>>}
#[derive(Clone)]pub struct Handle{shared:Arc<(Mutex<Queue>,Condvar)>,fence:mpsc::Sender<Fence>}
impl Writer{
 pub fn new(p:profiles::Profile,me:i64)->Result<Self>{
  let shared=Arc::new((Mutex::new(Queue::default()),Condvar::new()));
  let (fence,rx)=mpsc::channel();let fp=p.clone();let fence_thread=thread::Builder::new().name("Hadal privacy fence".into()).spawn(move||run_fence(fp,me,rx)).map_err(|e|e.to_string())?;
  let own=shared.clone();let tx=fence.clone();let thread=match thread::Builder::new().name("Hadal profile checkpoint".into()).spawn(move||run(p,me,own,tx)){Ok(t)=>t,Err(e)=>{drop(fence);let _=fence_thread.join();return Err(e.to_string())}};
  Ok(Self{shared,thread:Some(thread),fence:Some(fence),fence_thread:Some(fence_thread)})
 }
 pub fn handle(&self)->Handle{Handle{shared:self.shared.clone(),fence:self.fence.as_ref().expect("active writer").clone()}}
 pub fn error(&self)->Option<String>{self.handle().error()}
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
 fn commit_impl(&self,main:Option<Main>,aux:Option<Aux>,bot:Option<Value>,critical:bool,wait:bool,deadline:Option<std::time::Instant>)->Result{
  fn acknowledged(rx:mpsc::Receiver<Result>,deadline:Option<std::time::Instant>)->Result{
   if let Some(end)=deadline{rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())).map_err(|e|format!("Checkpoint acknowledgement: {e}"))?}
   else{rx.recv().map_err(|e|format!("Checkpoint acknowledgement: {e}"))?}
  }
  let (f_tx,f_rx)=mpsc::sync_channel(1);let (a_tx,a_rx)=mpsc::sync_channel(1);
  {let(lock,cv)=&*self.shared;let mut q=lock.lock().map_err(|_|"Очередь сохранения недоступна")?;if q.stop{return Err("Очередь остановлена".into())}
   let generation=q.generation.checked_add(1).ok_or("Исчерпан счётчик сохранения")?;q.generation=generation;
   if critical{if aux.is_none()&&bot.is_none(){return Err("Нет данных для отзыва".into())}self.fence.send(Fence::Mark{generation,aux:aux.is_some(),bot:bot.is_some(),ack:f_tx}).map_err(|_|"Очередь отзыва недоступна")?;}
   let j=q.job.get_or_insert_with(Job::default);j.generation=generation;if let Some(main)=main{j.main=Some(main)}if let Some(aux)=aux{j.aux=Some((generation,aux))}if let Some(bot)=bot{j.bot=Some((generation,bot))}if wait{j.acks.push(a_tx)}cv.notify_one();
  }
  if critical{acknowledged(f_rx,deadline)?;}
  if wait{acknowledged(a_rx,deadline)?;}
  Ok(())
 }
 pub fn error(&self)->Option<String>{self.shared.0.lock().ok().and_then(|q|q.error.clone())}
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
 loop{
  let mut j={let(lock,cv)=&*shared;let mut q=match lock.lock(){Ok(q)=>q,Err(_)=>return};while q.job.is_none()&&!q.stop{q=match cv.wait(q){Ok(q)=>q,Err(_)=>return}}let Some(j)=q.job.take()else{return};j};
  #[cfg(test)] if let Some((entered,release))=j.pause.take(){let _=entered.send(());let _=release.recv();}
  let mut result:Result=Ok(());let mut a=None;let mut b=None;
  if let Some((g,v))=j.aux.take(){match profiles::resume_aux(&p,me,Some(&v.packet())){Ok(_)=>a=Some(g),Err(e)=>result=Err(e.to_string())}}
  if let Some((g,v))=j.bot.take(){match profiles::bot_history(&p,me,Some(&v)){Ok(_)=>b=Some(g),Err(e)=>result=Err(e.to_string())}}
  let(ack,rx)=mpsc::sync_channel(1);let complete=fence.send(Fence::Complete{generation:j.generation,aux:a,bot:b,ack}).map_err(|_|"Очередь отзыва недоступна".to_owned()).and_then(|_|rx.recv().map_err(|_|"Не подтверждена очистка защищённых локальных данных".to_owned())?);if let Err(e)=complete{result=Err(e)}
  if let Some(mut main)=j.main.take(){if b.is_some(){if let Some(o)=main.packet.as_object_mut(){o.remove("bot");}}if let Err(e)=persist_main(&p,me,main,&mut cache){result=Err(e)}}
  if let Ok(mut q)=shared.0.lock(){q.error=result.as_ref().err().cloned();}
  for ack in j.acks{let _=ack.send(result.clone());}
 }
}
fn persist_main(p:&profiles::Profile,me:i64,mut main:Main,cache:&mut BTreeMap<String,String>)->Result{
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
 profiles::resume(p,me,Some(&main.packet))?;profiles::draft_blob_gc(p,me,&live);cache.retain(|path,id|main.holds.contains_key(path)&&live.contains(id));config::clear_value(&mut main.packet);Ok(())
}
#[cfg(test)]
pub fn test_writer_commit(p:&profiles::Profile){
 let me=98765432;let writer=Writer::new(p.clone(),me).unwrap();let handle=writer.handle();let archive=crate::dev_archive::State::default();
 let aux=||Aux{archive:archive.snapshot_packet(),file_tools:json!({"cache":[]})};let main=|packet|Main{packet,holds:BTreeMap::new()};
 handle.commit(Some(main(json!({"drafts":[{"files":[{"snapshot":"414243","snapshot_name":"synthetic.bin"}]}],"marker":"old"}))),Some(aux()),None,false,true).unwrap();
 let stored=profiles::resume(p,me,None).unwrap();let id=stored["drafts"][0]["files"][0]["snapshot_blob"].as_str().unwrap().to_owned();assert_eq!(profiles::draft_blob_get(p,me,&id).unwrap(),b"ABC");
 for i in 0..20{handle.commit(Some(main(json!({"marker":i}))),None,None,false,false).unwrap();}
 handle.commit(Some(main(json!({"marker":"last"}))),Some(aux()),None,false,true).unwrap();assert_eq!(profiles::resume(p,me,None).unwrap()["marker"],"last");assert!(profiles::draft_blob_get(p,me,&id).is_err());
 let broken=main(json!({"drafts":[{"files":[{"volatile_temp":"missing"}]}]}));assert!(handle.commit(Some(broken),Some(aux()),None,true,true).is_err());assert_eq!(profiles::resume(p,me,None).unwrap()["marker"],"last");assert_eq!(profiles::resume_fence(p,me,None).unwrap()["pending"],false);
 // A real mark must be durable before the deliberately halted old bulk
 // job is allowed to write; final newer snapshot clears the exact generation.
 let(entered,entered_rx)=mpsc::sync_channel(1);let(release,release_rx)=mpsc::sync_channel(1);
 {let(lock,cv)=&*writer.shared;let mut q=lock.lock().unwrap();let generation=q.generation;q.job=Some(Job{aux:Some((generation,Aux{archive:archive.snapshot_packet(),file_tools:json!({"cache":["old"]})})),generation,pause:Some((entered,release_rx)),..Default::default()});cv.notify_one();}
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
