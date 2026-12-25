use super::*;
use crate::{
    interaction::{Edit, Upload},
    live::number,
};
use serde_json::{json, Value};
use std::collections::{HashMap,BTreeMap};
pub use crate::resume_data::{MAX_TEMP_BYTES,MAX_PROFILE_TEMP_BYTES};
#[path = "bot_cache.rs"]
mod bot_cache;
pub use bot_cache::cutoff;
#[path="resume_wait.rs"]mod wait_ui;

#[derive(Default)]
pub struct Resume {
    pub draft_sync: crate::draft_sync::State,
    pub dev_archive: crate::dev_archive::State,
    pub file_tools: crate::file_tools::State,
    drafts: HashMap<(i64, i32), Value>,
    pub recover: Vec<Value>,
    pub bot: bot_cache::BotCache,
    bot_loaded: bool,
    bot_read_failed: bool,
    pub delete_bot_on_logout: bool,
    pub bot_restore_pending: std::collections::VecDeque<i64>,
    pub bot_revoked: bool,
    pub loaded: bool,
    session_load:Option<SessionLoadJob>,
    pub load_failed:bool,
    pub aux_critical:bool,
    pub aux_dirty:bool,
    aux_write_gate:crate::resume_data::AuxWriteGate,
    pub aux_blocked:bool,
    startup_reconcile_pending:bool,
    aux_fence_pending:Option<PendingFence>,
    aux_retry_at:Option<std::time::Instant>,
    aux_warning:Option<String>,
    aux_warned:bool,
    writer:Option<crate::resume_writer::Writer>,
    bot_legacy:Option<Value>,
    temp_holds:BTreeMap<String,Upload>,
    missing:Vec<(usize,Value)>,
    restore_job:Option<RestoreJob>,
    pub work_points:Vec<crate::resume_data::WorkPoint>,
    pub(crate) unique_scope_refs:std::collections::BTreeSet<i32>,
    pub(crate) unique_scope_refs_ready:bool,

    pub notices: crate::notice::Prefs,
    pub tabs:crate::chat_tabs_data::Tabs,
    pub tab_pending:Option<(u64,crate::chat_tabs_data::Key)>,
    pub tab_metadata:Vec<(crate::chat_tabs_data::Key,bool)>,
    pub tab_probe:Option<(u64,crate::chat_tabs_data::Key,bool,std::time::Instant)>,
    pub ghost: bool,
    pub overrides: HashMap<i64, bool>,
}
static RESTORE_ACTIVE:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
struct RestoreLease;impl Drop for RestoreLease{fn drop(&mut self){RESTORE_ACTIVE.store(false,std::sync::atomic::Ordering::Release);}}
struct RestoreJob{scope:(String,i64,i64,i32,Value),mode:RestoreMode,rx:std::sync::mpsc::Receiver<Vec<(usize,Value,Option<Upload>)>>}
enum RestoreMode{Missing,Recover(Value)}
// Disk/DPAPI/JSON parsing and heavy auxiliary indexes are prepared on a
// cancellable profile job. Only this bounded packet is applied by the HWND.
pub(crate) const SESSION_RESTORE_READY:u32=WM_APP+207;
static SESSION_READS:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
struct PendingFence{ticket:crate::resume_writer::Ticket,bot:bool}
struct SessionReadPermit;
impl SessionReadPermit{fn acquire()->Option<Self>{SESSION_READS.fetch_update(std::sync::atomic::Ordering::AcqRel,std::sync::atomic::Ordering::Acquire,|n|(n<2).then_some(n+1)).ok()?;Some(Self)}}
impl Drop for SessionReadPermit{fn drop(&mut self){SESSION_READS.fetch_sub(1,std::sync::atomic::Ordering::AcqRel);}}
struct SessionLoadJob{profile:profiles::Profile,me:i64,status:String,retry:bool,attempt:Option<crate::startup_timing::Ticket>,cancel:std::sync::Arc<std::sync::atomic::AtomicBool>,rx:std::sync::mpsc::Receiver<SessionRead>}
impl Drop for SessionLoadJob{fn drop(&mut self){self.cancel.store(true,std::sync::atomic::Ordering::Release);}}
struct SessionRead{durations:[Option<std::time::Duration>;5],prepared:Result<PreparedResume,String>}
struct PreparedResume{
 data:Value,archive:crate::dev_archive::State,files:crate::file_tools_data::State,fail_closed:bool,aux_needs_write:bool,
 drafts:HashMap<(i64,i32),Value>,recover:Vec<Value>,draft_sync:crate::draft_sync::State,scopes:crate::group_data::ScopeStore,
 bot:Option<Result<Option<Value>,String>>,mcp:crate::mcp_state::Session,unique_refs:Option<std::collections::BTreeSet<i32>>,
}
fn read_session(p:&profiles::Profile,me:i64,cancel:&std::sync::atomic::AtomicBool)->SessionRead{
 use std::time::{Instant,Duration};use std::sync::atomic::Ordering::Acquire;
 let mut durations:[Option<Duration>;5]=[None;5];
 let prepared=(||{
  let check=||if cancel.load(Acquire){Err("Загрузка отменена.".to_owned())}else{Ok(())};
  check()?;let at=Instant::now();let main=profiles::resume(p,me,None);durations[0]=Some(at.elapsed());let mut data=main?;if data.is_null(){data=json!({})}else if !data.is_object(){return Err("Сохранённое состояние повреждено.".into())}
  check()?;let at=Instant::now();let aux=profiles::resume_aux(p,me,None);durations[1]=Some(at.elapsed());if aux.as_ref().is_err_and(|e|e==profiles::AUX_VERSION_CONFLICT){return Err(profiles::AUX_VERSION_CONFLICT.into())}
  check()?;let at=Instant::now();let fence=profiles::resume_fence(p,me,None);durations[2]=Some(at.elapsed());
  let fail_closed=crate::resume_data::auxiliary_fail_closed(fence.as_ref().ok(),aux.as_ref().ok(),data["aux_separated"]==true);
  let aux_needs_write=fail_closed||!aux.as_ref().is_ok_and(Value::is_object)||data["aux_separated"]!=true;
  let mut aux=aux.ok().filter(Value::is_object).unwrap_or_else(||{let mut map=serde_json::Map::new();map.insert("dev_archive".into(),std::mem::take(&mut data["dev_archive"]));map.insert("file_tools".into(),std::mem::take(&mut data["file_tools"]));Value::Object(map)});
  let at=Instant::now();let bot=if p.bot&&!fail_closed{Some(profiles::bot_history(p,me,None))}else{None};if bot.is_some(){durations[3]=Some(at.elapsed());}
  check()?;let at=Instant::now();let archive=if fail_closed{crate::dev_archive::State::load_owned(json!({"scope":"all_ordinary","deleted":aux["dev_archive"]["deleted"],"edited":aux["dev_archive"]["edited"]}))}else{crate::dev_archive::State::load_owned(std::mem::take(&mut aux["dev_archive"]))};
  let mut files=crate::file_tools_data::State::load(&aux["file_tools"],date_ui::now());if fail_closed{files.chats.clear();files.last_download=None;files.transfer_history.clear();}config::clear_value(&mut aux);
  let draft_sync=crate::draft_sync::State::restore(&data["draft_sync"]);let scopes=crate::group_data::ScopeStore::load(&data["scopes"],&data["scope_watermark"]);
  // Move instead of cloning potentially large attachment manifests.
  let drafts=std::mem::take(&mut data["drafts"]).as_array_mut().map(std::mem::take).unwrap_or_default().into_iter().map(|d|(key(&d),d)).collect();
  let recover=std::mem::take(&mut data["recover"]).as_array_mut().map(std::mem::take).unwrap_or_default();
  if let Some(o)=data.as_object_mut(){for k in ["dev_archive","file_tools","draft_sync","scopes"]{if let Some(mut old)=o.remove(k){config::clear_value(&mut old);}}}
  check()?;let unique_refs=if p.bot{Some(Default::default())}else{profiles::unique_store(p,me,None).ok().and_then(|mut v|{let refs=crate::unique_data::Local::load(&v).map(|d|d.scope_keys());config::clear_value(&mut v);refs})};
  check()?;let mcp=crate::mcp_state::Session::load_readonly(p,me);check()?;durations[4]=Some(at.elapsed());
  Ok(PreparedResume{data,archive,files,fail_closed,aux_needs_write,drafts,recover,draft_sync,scopes,bot,mcp,unique_refs})
 })();SessionRead{durations,prepared}
}
fn key(v: &Value) -> (i64, i32) {
    (number(&v["chat"]), number(&v["topic"]) as i32)
}
pub fn pack(f: &Upload) -> Result<Value, String> {
    let digest=f.recent_digest.or_else(||f.recent_lock.as_ref().and_then(|g|g.digest()));
    if f.temp.is_none()&&f.recent_lock.is_some()&&digest.is_none(){return Err(if f.recent_lock.as_ref().is_some_and(|g|g.failed()){"SHA-256 вложения недоступен. Удали вложение и выбери его заново."}else{"Идёт SHA-256 вложения; дождись завершения проверки перед сменой чата или выходом."}.into())}
    let mut data = json!({"recent_digest":digest,"name":f.name,"path":f.path,"photo":f.photo,"can":f.can_photo,"kind":f.kind.key(),"info":f.info.json(),"spoiler":f.spoiler,"strip_metadata":f.strip_metadata,"conversion":f.conversion.map(|q|q.key()),"album_caption":f.caption});
    if let Some(t) = &f.temp {
        let len=std::fs::metadata(&t.0).map_err(|_|"Временное вложение недоступно")?.len();if len==0||len>MAX_TEMP_BYTES{return Err("Временное вложение слишком большое для черновика.".into())}
        data["volatile_temp"]=json!(f.path);
        data["snapshot_size"]=json!(len);
        data["snapshot_name"]=json!(t.0.file_name().unwrap_or_default().to_string_lossy());
    }
    Ok(data)
}
fn unpack(v:&Value,profile:Option<(&profiles::Profile,i64)>,holds:&BTreeMap<String,Upload>)->Option<Upload>{
    if let Some(path)=v["volatile_temp"].as_str(){let mut f=holds.get(path)?.clone();f.photo=v["photo"]==true;f.spoiler=v["spoiler"]==true;f.strip_metadata=v["strip_metadata"]==true;f.conversion=v["conversion"].as_str().and_then(crate::media_input::VideoQuality::parse);f.caption=crate::album_ui::restore_caption(&v["album_caption"])?;return Some(f)}
    let temp=if let Some(id)=v["snapshot_blob"].as_str(){let(p,me)=profile?;let mut bytes=profiles::draft_blob_get(p,me,id).ok()?;let result=paste::snapshot_named(&bytes,v["snapshot_name"].as_str().unwrap_or("Hadal.png"));for x in &mut bytes{unsafe{std::ptr::write_volatile(x,0)}}Some(result.ok()?)
    }else if let Some(s) = v["snapshot"].as_str().or_else(||v["png"].as_str()) {
        if s.len()>64*1024*1024||s.len()%2!=0{return None}
        let bytes = s
            .as_bytes()
            .chunks_exact(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(if let Some(name)=v["snapshot_name"].as_str(){paste::snapshot_named(&bytes,name).ok()?}
             else{paste::snapshot(&bytes,true).ok()?})
    } else {
        None
    };
    let path = if let Some(t) = &temp {
        t.0.to_str()?.to_owned()
    } else {
        v["path"].as_str()?.to_owned()
    };
    // A persisted inline snapshot contains its actual bytes (not a pointer to
    // someone else's file). Recreate and lock it; ordinary paths await explicit
    // SHA-256 revalidation. No file reads merely for restoring an external path.
    let digest=serde_json::from_value::<[u8;32]>(v["recent_digest"].clone()).ok();
    let recent_lock=if temp.is_some(){
        let guard=crate::file_tools::LockedFile::capture_temp(&path,temp.as_ref()?.clone()).ok()?;
        if let Some(expected)=digest{if guard.hash(&std::sync::atomic::AtomicBool::new(false)).ok()!=Some(expected){return None}}
        Some(guard)
    }else{None};
    Some(Upload {
        recent_lock,recent_digest:digest,
        path,
        temp,
        name: v["name"].as_str()?.into(),
        photo: v["photo"] == true,
        can_photo: v["can"] == true,
        kind:if v["kind"].is_null()&&v["can"]==true{crate::media_input::Kind::Photo}else{crate::media_input::Kind::parse(v["kind"].as_str().unwrap_or(""))},
        info:crate::media_input::Info::from_json(&v["info"]),
        spoiler:v["spoiler"]==true,
        strip_metadata:v["strip_metadata"]==true,
        conversion:v["conversion"].as_str().and_then(crate::media_input::VideoQuality::parse),
        caption:crate::album_ui::restore_caption(&v["album_caption"])?,
    })
}
impl Resume {
    /// Portable backup intentionally accepts only original local plain text.
    /// No message references, attachment paths, entity links or credentials.
    pub(crate) fn portable_draft_rows(&self)->Vec<(i64,i32,String)>{
        self.drafts.iter().filter_map(|(&(chat,topic),v)|{
            let text=v["text"].as_str()?;
            if !self.dev_archive.policy.allowed(chat)||topic<0||!crate::unique_data::text(chat,text)||!crate::unique_data::portable_safe(chat,0,text)||v["edit"].is_object()||!v["reply"].is_null()||!v["editing"].is_null()||v["files"].as_array().is_none_or(|a|!a.is_empty())||!crate::unique_data::portable_plain_format(&v["format"],text){return None}Some((chat,topic,text.to_owned()))
        }).take(256).collect()
    }
    pub(crate) fn portable_insert_draft(&mut self,chat:i64,topic:i32,text:&str)->bool{
        if self.drafts.contains_key(&(chat,topic))||self.drafts.len()>=1024||!self.dev_archive.policy.allowed(chat)||topic<0||!crate::unique_data::text(chat,text)||!crate::unique_data::portable_safe(chat,0,text){return false}
        self.drafts.insert((chat,topic),json!({"chat":chat,"topic":topic,"text":text,"files":[],"reply":null,"edit":null,"format":null,"editing":null,"split":false}));true
    }
    pub(crate) fn portable_rollback_drafts(&mut self,keys:&[(i64,i32)]){for key in keys{if let Some(mut value)=self.drafts.remove(key){crate::config::clear_value(&mut value);}}}
    pub fn sync_draft_supported(&self,k:(i64,i32))->bool{self.drafts.get(&k).is_none_or(|v|!v["format"]["reply_quote"].is_object()&&v["edit"].is_null()&&v["files"].as_array().is_none_or(Vec::is_empty))}
    pub(crate) fn scope_keys(&self,out:&mut std::collections::BTreeSet<i32>){
        out.extend(self.unique_scope_refs.iter().copied());
        out.extend(self.drafts.keys().map(|k|k.1).filter(|n|*n<0));
        out.extend(self.recover.iter().map(key).map(|k|k.1).filter(|n|*n<0));
        out.extend(self.tabs.rows.iter().map(|k|k.topic).filter(|n|*n<0));
        out.extend(self.work_points.iter().map(|w|w.view.key.topic).filter(|n|*n<0));
        if let Some((_,k))=self.tab_pending{if k.topic<0{out.insert(k.topic);}}
        if let Some((_,k,_,_))=self.tab_probe{if k.topic<0{out.insert(k.topic);}}
        out.extend(self.tab_metadata.iter().map(|(k,_)|k.topic).filter(|n|*n<0));
        if let Some(job)=self.restore_job.as_ref(){if job.scope.3<0{out.insert(job.scope.3);}}
    }
    pub fn missing_count(&self)->usize{self.missing.len()}
    pub fn restoring_files(&self)->bool{self.restore_job.is_some()}
    pub fn offline_drafts(&self)->HashMap<(i64,i32),String>{
        self.drafts.iter().filter(|((chat,_),v)|self.dev_archive.policy.allowed(*chat)&&v["edit"].is_null()).map(|(k,v)|(*k,format!("{}\nВложений: {}",crate::rich_semantics::masked(v["text"].as_str().unwrap_or(""),&v["format"]),v["files"].as_array().map_or(0,Vec::len)))).collect()
    }
    pub(crate) fn draft_excerpt(chat:i64,me:i64,text:&str,fmt:&Value,files:usize)->String{
        use unicode_segmentation::UnicodeSegmentation;
        if text.trim().is_empty(){return if files>0{format!("Черновик: вложений {files}")}else{"Черновик".into()}}
        if crate::preview_privacy::sensitive(chat,me,text){return "Черновик: код скрыт".into()}
        let display=if crate::rich_semantics::has_spoiler(fmt){crate::rich_semantics::masked(text,fmt)}else{text.to_owned()};
        let mut out=String::from("Черновик: ");let mut space=false;let mut clusters=0;
        for g in display.graphemes(true){if g.chars().all(|c|c.is_whitespace()||c.is_control()){space=true;continue}if clusters>=64{out.push('…');break}if space&&clusters>0{out.push(' ')}space=false;for ch in g.chars().filter(|c|!c.is_control()&&!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){out.push(ch);}clusters+=1;}
        if clusters==0{"Черновик".into()}else{out}
    }
    pub(crate) fn inactive_draft_excerpt(&self,chat:i64,me:i64,safe:bool)->Option<String>{
        // No topic text is exposed in a chat row that does not identify it.
        if let Some(v)=self.drafts.get(&(chat,0)).filter(|v|v["edit"].is_null()){
            let text=v["text"].as_str().unwrap_or_default();let files=v["files"].as_array().map_or(0,Vec::len);
            if !text.trim().is_empty()||files>0{return Some(if safe{Self::draft_excerpt(chat,me,text,&v["format"],files)}else{"Черновик".into()})}
        }
        self.contains_unsent(chat).then(||"Черновик".into())
    }
    pub fn contains_unsent(&self,chat:i64)->bool {self.contains_unsent_except(chat,None)}
    pub(crate) fn contains_unsent_except(&self,chat:i64,except:Option<i32>)->bool {
        self.drafts.iter().any(|(&(id,topic),v)| id==chat&&Some(topic)!=except&&v["edit"].is_null() &&
          (v["text"].as_str().is_some_and(|x|!x.trim().is_empty())||v["files"].as_array().is_some_and(|x|!x.is_empty())))
    }

    pub fn bot_event(&mut self, v: &Value) -> bool {
        let revoked = self.bot.event(v, cutoff());
        self.bot_revoked |= revoked;
        revoked
    }
    fn save_bot(&mut self, p: &profiles::Profile, me: i64) -> Result<(), String> {
        if !self.bot_loaded || !p.bot {
            return Ok(());
        }
        self.bot.prune(cutoff());
        if self.bot.dirty {
            profiles::bot_history(p, me, Some(&self.bot.snapshot()))?;
            self.bot.dirty = false;
        }
        Ok(())
    }
}
impl App {
    pub fn check_temp_budget(&self,added:&[Upload])->Result<(),String>{
        let mut paths=BTreeMap::new();let mut blobs=BTreeMap::new();
        fn get(v:&Value,paths:&mut BTreeMap<String,u64>,blobs:&mut BTreeMap<String,u64>){if let Some(p)=v["volatile_temp"].as_str(){paths.insert(p.to_owned(),v["snapshot_size"].as_u64().unwrap_or(MAX_TEMP_BYTES));}if let Some(p)=v["snapshot_blob"].as_str(){blobs.insert(p.to_owned(),v["snapshot_size"].as_u64().unwrap_or(MAX_TEMP_BYTES));}if let Some(o)=v.as_object(){for x in o.values(){get(x,paths,blobs)}}else if let Some(a)=v.as_array(){for x in a{get(x,paths,blobs)}}}
        {let r=self.resume.borrow();for v in r.drafts.values().chain(r.recover.iter()){get(v,&mut paths,&mut blobs)}}
        let pending=self.book.borrow().temp_holds();for (p,u) in pending{if u.temp.is_some(){paths.insert(p,u.recent_lock.as_ref().map(|g|g.len()).unwrap_or(MAX_TEMP_BYTES));}}
        {let m=self.model.borrow();for c in &m.chats{for f in c.failed_uploads.iter().chain(c.topic_drafts.values().flat_map(|d|d.failed_uploads.iter())){if f.file.temp.is_some(){paths.insert(f.file.path.clone(),f.file.recent_lock.as_ref().map(|g|g.len()).unwrap_or(MAX_TEMP_BYTES));}}}}
        for u in self.ui.borrow().uploads.iter().chain(added){if u.temp.is_some(){let len=std::fs::metadata(&u.path).map_err(|_|"Временное вложение недоступно")?.len();paths.insert(u.path.clone(),len);}}
        if !crate::resume_data::budget_allowed(paths.into_values().chain(blobs.into_values())){Err("Превышен предел временных вложений профиля (32 МиБ на файл, 512 МиБ всего).".into())}else{Ok(())}
    }
    pub unsafe fn stash(&self) -> Result<(), String> {self.stash_impl(true)}
    unsafe fn stash_impl(&self,sync:bool) -> Result<(), String> {
        if self.resume.borrow().load_failed{return Ok(())}
        let m = self.model.borrow();
        let Some(id) = m.current_id() else {
            return Ok(());
        };
        let topic = m.chats[m.active].forum.active;
        let ui = self.ui.borrow();
        let text = get_text(self.editor);
        let mut files = ui.uploads.iter().map(pack).collect::<Result<Vec<_>, _>>()?;
        let edit = ui
            .edit
            .as_ref()
            .map(|e| json!({"id":e.id,"draft":e.draft,"caption":e.caption,"pending":e.sending}));
        let mut r = self.resume.borrow_mut();
        for u in &ui.uploads{if u.temp.is_some(){r.temp_holds.insert(u.path.clone(),u.clone());}}
        for (i,v) in &r.missing{files.insert((*i).min(files.len()),v.clone());}
        if text.is_empty() && files.is_empty() && ui.reply.is_none() && edit.is_none() {
            r.drafts.remove(&(id, topic));
        } else {
            r.drafts.insert((id,topic),json!({"chat":id,"topic":topic,"text":text,"files":files,"reply":ui.reply,"edit":edit,"format":ui.format,"editing":ui.editing,"split":ui.split_files}));
        }
        drop(r);drop(ui);drop(m);
        if sync{self.queue_current_draft();}
        Ok(())
    }
    pub unsafe fn recall(&self) {
        let Some(id) = self.model.borrow().current_id() else {
            return;
        };
        let k = (id, self.current_topic());
        let data = self.resume.borrow().drafts.get(&k).cloned();
        self.resume.borrow_mut().missing.clear();
        if let Some(v) = data {
            let mut ui = self.ui.borrow_mut();
            ui.format = v["format"].clone();
            ui.editing = v["editing"].clone();
            ui.split_files = v["split"] == true;
            ui.reply = v["reply"].as_i64();
            let p=self.profile();let me=self.model.borrow().me;let mut missing=vec![];let mut restored=vec![];
            {let r=self.resume.borrow();for (pos,record) in v["files"].as_array().into_iter().flatten().enumerate(){match if record["snapshot_blob"].is_string()||record["snapshot"].is_string()||record["png"].is_string(){None}else{unpack(record,p.as_ref().map(|p|(p,me)),&r.temp_holds)}{Some(f)=>restored.push(f),None=>missing.push((pos,record.clone()))}}}
            ui.uploads=restored;self.resume.borrow_mut().missing=missing;
            let edit = &v["edit"];
            ui.edit = edit["id"].as_i64().map(|id| Edit {
                id,
                draft: edit["draft"].as_str().unwrap_or_default().into(),
                caption: edit["caption"] == true,
                sending: false,
            });
            drop(ui);
            self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));
            if self.resume.borrow().missing_count()>0{self.retry_missing_draft_files();}
            if edit["pending"] == true {
                self.alert("Изменение не подтверждено. Проверь сообщение перед сохранением.")
            }
        }
    }
    /// Apply a remote update only to the same inactive, plain-text draft;
    /// local files/ongoing edits are never replaced by a remote snapshot.
    pub unsafe fn store_inactive_synced_draft(&self,k:(i64,i32),old:&Value,new:&Value)->bool{
        let mut r=self.resume.borrow_mut();
        if let Some(v)=r.drafts.get(&k){
            if v["files"].as_array().is_some_and(|a|!a.is_empty())||!v["edit"].is_null()||v["format"]["reply_quote"].is_object(){return false}
            let text=v["text"].as_str().unwrap_or_default();let fmt=crate::rich::adjust(&v["format"],text);
            if crate::draft_data::normalize(text,&fmt,v["reply"].as_i64())!=*old{return false}
        }else if !crate::draft_data::is_empty(old){return false}
        if crate::draft_data::is_empty(new){r.drafts.remove(&k);}else{r.drafts.insert(k,json!({"chat":k.0,"topic":k.1,"text":new["text"],"files":[],"reply":new["reply"],"format":{"text":new["text"],"entities":new["entities"],"preview":new["preview"]},"edit":null}));}
        drop(r);let mut m=self.model.borrow_mut();if let Some(idx)=m.ids.get(&k.0).copied(){let c=&mut m.chats[idx];let text=new["text"].as_str().unwrap_or_default().to_owned();if c.forum.active==k.1{c.draft=text;}else if let Some(d)=c.topic_drafts.get_mut(&k.1){d.text=text;}}
        true
    }
    pub fn has_saved_attachment_drafts(&self)->bool{
        let r=self.resume.borrow();
        !r.temp_holds.is_empty()||r.drafts.values().any(|v|v["files"].as_array().is_some_and(|a|!a.is_empty()))||r.recover.iter().any(|v|!v["file"].is_null())
    }
    pub unsafe fn checkpoint(&self)->Result<(),String>{if self.saving_ui.get(){return Err("Сохранение уже выполняется.".into())}self.checkpoint_impl(true,None)}
    pub unsafe fn checkpoint_later(&self)->Result<(),String>{if self.saving_ui.get(){return Ok(())}self.checkpoint_impl(false,None)}
    /// No modal draft-sync overflow or unbounded disk acknowledgement during
    /// OS shutdown. A failed QUERYENDSESSION may still be cancelled normally.
    pub unsafe fn checkpoint_session_end(&self)->Result<(),String>{
        if self.session.try_borrow().is_err()||self.resume.try_borrow_mut().is_err()||self.model.try_borrow_mut().is_err()||self.ui.try_borrow_mut().is_err()||self.files.try_borrow_mut().is_err()||self.book.try_borrow_mut().is_err(){return Err("Checkpoint state busy".into())}
        self.checkpoint_impl(true,Some(std::time::Instant::now()+std::time::Duration::from_secs(2)))
    }
    pub unsafe fn finish_session_end(&self){
        // Keep cleanup bound to the old session and stop accepting new TDLib
        // commands without waiting for network or disk in the OS callback.
        self.reader_media_session_end();
        if let Ok(mut slot)=self.session.try_borrow_mut(){
            if let Some(session)=slot.take(){
                if let Ok(mut book)=self.book.try_borrow_mut(){let _=session.retire_with_uploads(std::mem::take(&mut *book));}
                else{let _=session.retire();}
            }
        }
        if let Ok(mut r)=self.resume.try_borrow_mut(){if let Some(writer)=r.writer.take(){writer.detach();}}
    }
    unsafe fn checkpoint_impl(&self,durable:bool,deadline:Option<std::time::Instant>) -> Result<(), String> {
        let Some(p) = self.profile() else {
            return Ok(());
        };
        if !self.resume.borrow().loaded {return if self.resume.borrow().load_failed{Err("Данные профиля не открыты".into())}else{Ok(())};}
        self.stash_impl(deadline.is_none())?;
        self.prune_scopes(None,false);
        let book = self.book.borrow().checkpoint()?;
        let pending_holds=self.book.borrow().temp_holds();
        let active_transfers=self.transfer_snapshot_rows();
        let mut r = self.resume.borrow_mut();
        {let r=&mut *r;let policy=&r.dev_archive.policy;r.work_points.retain(|p|!policy.denied(p.view.key.chat));}
        let mut holds=r.temp_holds.clone();holds.extend(pending_holds);
        let mut recover = r.recover.clone();
        recover.extend(book["rows"].as_array().into_iter().flatten().cloned());
        let m = self.model.borrow();
        for c in &m.chats {
            let Some(d) = &c.real else { continue };
            for (topic, texts, uploads) in
                std::iter::once((c.forum.active, &c.failed, &c.failed_uploads)).chain(
                    c.topic_drafts
                        .iter()
                        .map(|(&t, d)| (t, &d.failed, &d.failed_uploads)),
                )
            {
                for text in texts {
                    recover.push(json!({"chat":d.id,"topic":topic,"text":text,"failed":true}));
                }
                for f in uploads {
                    if f.file.temp.is_some(){holds.insert(f.file.path.clone(),f.file.clone());}
                    recover.push(json!({"chat":d.id,"topic":topic,"text":f.caption,"file":pack(&f.file)?,"reply":f.reply,"format":f.format,"failed":true}));
                }
            }
        }
        let bot=if p.bot&&r.bot_loaded&&(r.bot.dirty||r.bot_legacy.is_some()||r.writer.as_ref().is_some_and(|w|w.error().is_some())){r.bot.prune(cutoff());Some(r.bot.snapshot())}else{None};let had_bot=bot.is_some();
        let mut state = json!({"aux_separated":true,"notices":r.notices.value(),"ghost":r.ghost,"overrides":r.overrides,"drafts":r.drafts.values().collect::<Vec<_>>(),"recover":recover,"keys":book["keys"]});
        state["scopes"]=m.group_state.scopes.packet();state["scope_watermark"]=json!(m.group_state.scopes.watermark());
        state["folder_view"]=json!({"id":m.folders.active,"first":m.folders.restore_first.unwrap_or(m.first)});
        state["emoji_recents"]=json!(self.stickers.borrow().saved_recents(&format!("{}:{}",p.id,m.me)));
        state["picker_view"]=self.stickers.borrow().picker_view_packet();
        state["draft_sync"]=r.draft_sync.packet();

        state["nav_views"]=self.nav_views_packet();
        state["chat_tabs"]=r.tabs.packet();state["work_points"]=crate::resume_data::work_points_packet(&r.work_points);
        // Preserve legacy data on a failed migration without making the
        // new cache a prerequisite for saving drafts.
        if p.bot{if let Some(v)=&r.bot_legacy{state["bot"]=v.clone();}}
        let retry=r.writer.as_ref().is_some_and(|w|w.error().is_some());
        let aux_needed=durable||r.dev_archive.dirty||r.aux_dirty||r.aux_critical||retry;
        let delay=if aux_needed{r.aux_write_gate.delay_ms(std::time::Instant::now(),durable||r.dev_archive.urgent||r.aux_critical||r.bot_revoked||retry)}else{None};
        if let Some(ms)=delay{SetTimer(self.hwnd,crate::timer_ids::AUX_FLUSH,ms.max(50),None);}
        let aux=if aux_needed&&delay.is_none(){KillTimer(self.hwnd,crate::timer_ids::AUX_FLUSH);r.file_tools.data.prune(date_ui::now());Some(crate::resume_writer::Aux{archive:r.dev_archive.snapshot_packet(),file_tools:crate::file_tools_data::Snapshot::new(&r.file_tools.data,active_transfers)})}else{None};
        let critical=r.aux_critical||r.bot_revoked&&had_bot||durable&&r.aux_fence_pending.is_some();
        if r.writer.is_none(){r.writer=Some(crate::resume_writer::Writer::new(p.clone(),m.me)?);}
        // Retain only temp paths referenced by the current manifest.
        fn refs(v:&Value,out:&mut std::collections::BTreeSet<String>){if let Some(p)=v["volatile_temp"].as_str(){out.insert(p.to_owned());}if let Some(o)=v.as_object(){for x in o.values(){refs(x,out)}}else if let Some(a)=v.as_array(){for x in a{refs(x,out)}}}
        let mut live=std::collections::BTreeSet::new();refs(&state,&mut live);holds.retain(|path,_|live.contains(path));r.temp_holds.retain(|path,_|live.contains(path));
        let writer=r.writer.as_ref().unwrap().handle();drop(m);drop(r);
        let main=Some(crate::resume_writer::Main{packet:state,holds});let has_aux=aux.is_some();
        if let Some(end)=deadline{
            let result=writer.commit_until(main,aux,bot,critical,end);self.finish_durable_save(&result,has_aux,had_bot,critical);return result
        }
        let ticket=writer.begin(main,aux,bot,critical,durable);
        self.save_ticket(ticket,has_aux,had_bot,critical,durable)
    }
    fn finish_durable_save(&self,result:&Result<(),String>,has_aux:bool,had_bot:bool,critical:bool){
        let mut r=self.resume.borrow_mut();
        if result.is_ok(){
            if has_aux{r.dev_archive.mark_saved();r.aux_write_gate.queued(std::time::Instant::now());r.aux_dirty=false;r.aux_critical=false;r.aux_blocked=r.startup_reconcile_pending;r.aux_fence_pending=None;r.aux_retry_at=None;r.aux_warning=None;r.aux_warned=false;}
            if had_bot{r.bot.dirty=false;r.bot_revoked=false;r.bot_legacy=None;}
        }else if critical||r.aux_fence_pending.is_some(){r.aux_critical=true;r.aux_dirty=true;r.aux_blocked=true;}
    }
    fn save_ticket(&self,ticket:Result<crate::resume_writer::Ticket,String>,has_aux:bool,had_bot:bool,critical:bool,durable:bool)->Result<(),String>{
        if durable{if critical{self.resume.borrow_mut().aux_blocked=true;}let result=ticket.and_then(|ticket|unsafe{self.wait_durable_checkpoint(ticket)});self.finish_durable_save(&result,has_aux,had_bot,critical);return result}
        match ticket{
            Ok(ticket)=>{
                let mut r=self.resume.borrow_mut();if has_aux{r.dev_archive.mark_saved();r.aux_write_gate.queued(std::time::Instant::now());r.aux_dirty=false;r.aux_critical=false;}
                if had_bot{r.bot.dirty=false;r.bot_revoked=false;}
                if critical{
                    // Immediately hide affected archive/file metadata. Only a
                    // durable Mark acknowledgement can unblock this view.
                    r.aux_blocked=true;r.aux_retry_at=None;
                    let old_bot=r.aux_fence_pending.as_ref().is_some_and(|p|p.bot);
                    r.aux_fence_pending=Some(PendingFence{ticket,bot:had_bot||old_bot});drop(r);
                    unsafe{SetTimer(self.hwnd,crate::timer_ids::SAVE_ACK,150,None);self.redraw();}
                }
                Ok(())
            },
            Err(e)=>{if critical{let mut r=self.resume.borrow_mut();r.aux_critical=true;r.aux_dirty=true;r.aux_blocked=true;r.aux_retry_at=Some(std::time::Instant::now()+std::time::Duration::from_secs(5));if !r.aux_warned&&r.aux_warning.is_none(){r.aux_warning=Some(e.clone());}unsafe{SetTimer(self.hwnd,crate::timer_ids::SAVE_ACK,1000,None);}}Err(e)}
        }
    }
    pub(crate) unsafe fn save_ack_tick(&self){
        let result={let mut r=self.resume.borrow_mut();r.aux_fence_pending.as_mut().and_then(|p|p.ticket.poll())};
        if let Some(result)=result{
            let mut r=self.resume.borrow_mut();let had_bot=r.aux_fence_pending.take().is_some_and(|p|p.bot);
            match result{Ok(())=>{if !r.aux_critical&&!r.startup_reconcile_pending{r.aux_blocked=false;}r.aux_retry_at=None;r.aux_warning=None;r.aux_warned=false;},Err(e)=>{r.aux_blocked=true;r.aux_dirty=true;r.aux_critical=true;r.bot_revoked|=had_bot;r.aux_retry_at=Some(std::time::Instant::now()+std::time::Duration::from_secs(5));if !r.aux_warned&&r.aux_warning.is_none(){r.aux_warning=Some(e);}}}drop(r);self.redraw();
        }
        let retry={let r=self.resume.borrow();r.loaded&&r.aux_fence_pending.is_none()&&r.aux_retry_at.is_some_and(|at|std::time::Instant::now()>=at)};
        if retry{let _=self.persist_aux(false);}
        if !self.locked.get()&&!self.busy.get()&&IsWindowVisible(self.hwnd)!=0{let warning={let mut r=self.resume.borrow_mut();let w=r.aux_warning.take();if w.is_some(){r.aux_warned=true;}w};if let Some(e)=warning{self.alert(&format!("Локальные журналы скрыты: запись отзыва ещё не подтверждена. Hadal повторит попытку. {e}"));}}
        let r=self.resume.borrow();if r.aux_fence_pending.is_some(){SetTimer(self.hwnd,crate::timer_ids::SAVE_ACK,150,None);}else if r.aux_retry_at.is_some(){SetTimer(self.hwnd,crate::timer_ids::SAVE_ACK,1000,None);}else{KillTimer(self.hwnd,crate::timer_ids::SAVE_ACK);}
    }
    pub fn persist_aux_now(&self){let _=self.persist_aux(false);}
    pub fn persist_aux_durable(&self)->Result<(),String>{self.persist_aux(true)}
    fn persist_aux(&self,durable:bool)->Result<(),String>{
      if self.saving_ui.get(){return if durable{Err("Сохранение уже выполняется.".into())}else{Ok(())}}
      let Some(p)=self.profile()else{return Ok(())};let me=self.model.borrow().me;if me<=0{return Ok(())}let Ok(mut r)=self.resume.try_borrow_mut()else{return Err("Данные заняты".into())};
      if !r.loaded||!durable&&r.startup_reconcile_pending&&!r.aux_critical&&!r.bot_revoked||!durable&&(!r.dev_archive.dirty&&!r.aux_dirty&&!r.aux_critical&&!r.bot_revoked||r.aux_retry_at.is_some_and(|at|std::time::Instant::now()<at)){return Ok(())}
      if let Some(ms)=r.aux_write_gate.delay_ms(std::time::Instant::now(),durable||r.dev_archive.urgent||r.aux_critical||r.bot_revoked||r.aux_retry_at.is_some()){
          unsafe{SetTimer(self.hwnd,crate::timer_ids::AUX_FLUSH,ms.max(50),None);}return Ok(())
      }
      unsafe{KillTimer(self.hwnd,crate::timer_ids::AUX_FLUSH);}
      let aux=crate::resume_writer::Aux{archive:r.dev_archive.snapshot_packet(),file_tools:crate::file_tools_data::Snapshot::new(&r.file_tools.data,vec![])};
      let bot=if p.bot&&r.bot_loaded&&r.bot_revoked{Some(r.bot.snapshot())}else{None};let had_bot=bot.is_some();let critical=r.aux_critical||had_bot||durable&&r.aux_fence_pending.is_some();
      if r.writer.is_none(){match crate::resume_writer::Writer::new(p,me){Ok(w)=>r.writer=Some(w),Err(e)=>{if critical{r.aux_blocked=true;r.aux_retry_at=Some(std::time::Instant::now()+std::time::Duration::from_secs(5));if !r.aux_warned&&r.aux_warning.is_none(){r.aux_warning=Some(e.clone());}unsafe{SetTimer(self.hwnd,crate::timer_ids::SAVE_ACK,1000,None);}}return Err(e)}}}
      let writer=r.writer.as_ref().unwrap().handle();drop(r);let ticket=writer.begin(None,Some(aux),bot,critical,durable);
      self.save_ticket(ticket,true,had_bot,critical,durable)
    }
    pub(crate) fn retire_resume_writer(&self)->Option<crate::resume_writer::Retired>{self.resume.borrow_mut().writer.take().map(|w|w.retire())}
    pub(crate) fn session_loading(&self)->bool{self.resume.try_borrow().is_ok_and(|r|r.session_load.is_some())}
    pub unsafe fn restore_session(&self,p:&profiles::Profile,me:i64,retry:bool){
        if self.resume.borrow().loaded||self.session_loading(){return}
        let attempt=crate::startup_timing::resume_begin();let status=self.model.borrow().status.clone();
        let Some(permit)=SessionReadPermit::acquire()else{self.restore_session_failed(attempt,&status,None);self.finish_identify(p,me,retry);return};
        let cancel=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));let cancelled=cancel.clone();let profile=p.clone();let hwnd=self.hwnd as isize;let(tx,rx)=std::sync::mpsc::sync_channel(1);
        let spawn=std::thread::Builder::new().name("Hadal profile restore".into()).spawn(move||{let _permit=permit;let result=read_session(&profile,me,&cancelled);if !cancelled.load(std::sync::atomic::Ordering::Acquire)&&tx.send(result).is_ok(){unsafe{PostMessageW(hwnd as HWND,SESSION_RESTORE_READY,0,0);}}});
        if spawn.is_err(){self.restore_session_failed(attempt,&status,None);self.finish_identify(p,me,retry);return}
        self.resume.borrow_mut().session_load=Some(SessionLoadJob{profile:p.clone(),me,status,retry,attempt,cancel,rx});
        {let mut m=self.model.borrow_mut();m.ready=false;m.status="Восстанавливаю локальные данные…".into();}
        self.input_visible();self.redraw();SetTimer(self.hwnd,crate::timer_ids::SESSION_RESTORE,100,None);
    }
    unsafe fn restore_session_failed(&self,attempt:Option<crate::startup_timing::Ticket>,status:&str,reason:Option<&str>){
        crate::startup_timing::resume_done(attempt,false,None,None);
        self.resume.borrow_mut().load_failed=true;{let mut m=self.model.borrow_mut();m.ready=true;m.status=status.to_owned();}
        self.input_visible();self.alert(reason.unwrap_or("Не удалось открыть сохранённые данные; редактор отключён. F5 повторяет чтение."));
    }
    pub(crate) unsafe fn restore_session_tick(&self){
        let result={let r=self.resume.borrow();let Some(job)=r.session_load.as_ref()else{KillTimer(self.hwnd,crate::timer_ids::SESSION_RESTORE);return};job.rx.try_recv()};
        let result=match result{Ok(v)=>Some(v),Err(std::sync::mpsc::TryRecvError::Disconnected)=>None,Err(std::sync::mpsc::TryRecvError::Empty)=>return};
        let Some(job)=self.resume.borrow_mut().session_load.take()else{return};KillTimer(self.hwnd,crate::timer_ids::SESSION_RESTORE);
        if self.profile().as_ref()!=Some(&job.profile)||self.model.borrow().me!=job.me{return}
        let p=&job.profile;let me=job.me;let attempt=job.attempt;
        let mut conflict=false;let prepared=match result{Some(read)=>{for (d,span) in read.durations.into_iter().zip([crate::startup_timing::Span::Main,crate::startup_timing::Span::Aux,crate::startup_timing::Span::Fence,crate::startup_timing::Span::Bot,crate::startup_timing::Span::Prepare]){if let Some(d)=d{crate::startup_timing::finish_elapsed(attempt,span,d);}}conflict=read.prepared.as_ref().is_err_and(|e|e==profiles::AUX_VERSION_CONFLICT);read.prepared.ok()},None=>None};
        let Some(mut loaded)=prepared else{self.restore_session_failed(attempt,&job.status,conflict.then_some(profiles::AUX_VERSION_CONFLICT));self.finish_identify(p,me,job.retry);self.drain();return};
        let fail_closed=loaded.fail_closed;let startup_apply=crate::startup_timing::timer();let data=&mut loaded.data;
        let mut r=self.resume.borrow_mut();r.loaded=true;r.load_failed=false;r.aux_dirty=loaded.aux_needs_write;r.aux_critical=fail_closed;r.aux_blocked=true;r.startup_reconcile_pending=true;
        r.draft_sync=loaded.draft_sync;let policy=std::mem::take(&mut r.dev_archive.policy);r.dev_archive=loaded.archive;r.dev_archive.policy=policy;if r.dev_archive.purge_denied(){r.aux_critical=true;r.aux_blocked=true;}
        r.file_tools.data=loaded.files;{let r=&mut *r;let before=r.file_tools.data.chats.len()+r.file_tools.data.transfer_history.len()+usize::from(r.file_tools.data.last_download.is_some());
            r.file_tools.data.chats.retain(|id,_|!r.dev_archive.policy.denied(*id));r.file_tools.data.transfer_history.retain(|row|!r.dev_archive.policy.denied(row.chat));if r.file_tools.data.last_download.is_some_and(|(chat,_)|r.dev_archive.policy.denied(chat)){r.file_tools.data.last_download=None;}
            let after=r.file_tools.data.chats.len()+r.file_tools.data.transfer_history.len()+usize::from(r.file_tools.data.last_download.is_some());if after!=before{r.aux_critical=true;r.aux_dirty=true;}}
        if let Some(id)=data["folder_view"]["id"].as_i64().and_then(|n|i32::try_from(n).ok()){let first=data["folder_view"]["first"].as_u64().unwrap_or(0).min(1500)as usize;let mut m=self.model.borrow_mut();if m.folders.choices().iter().any(|c|c.0==id){m.folders.active=id;m.first=first;m.folders.restore_first=Some(first);}else{m.folders.restore=Some((id,first));}}
        self.model.borrow_mut().group_state.scopes=loaded.scopes;
        self.stickers.borrow_mut().restore_recents(format!("{}:{}",p.id,me),&data["emoji_recents"]);
        self.stickers.borrow_mut().restore_picker_view(&data["picker_view"]);
        self.restore_nav_views(&data["nav_views"]);
        r.notices=crate::notice::Prefs::parse(&data["notices"]);
        r.tabs=crate::chat_tabs_data::Tabs::load(&data["chat_tabs"]);r.work_points=crate::resume_data::work_points_load(&data["work_points"]);
        r.ghost=data["ghost"]==true;r.overrides=serde_json::from_value(std::mem::take(&mut data["overrides"])).unwrap_or_default();
        self.book.borrow_mut().restore_keys(&data["keys"]);
        r.drafts=loaded.drafts;r.recover=loaded.recover;let unknown=r.recover.iter().filter(|v|v["failed"]!=true).count();let mut bot_error=false;
        if p.bot{if fail_closed{r.bot.clear();r.bot_loaded=true;r.bot_revoked=true;}else{match loaded.bot.take().unwrap_or_else(||Err("Снимок бота недоступен.".into())){Ok(snapshot)=>{let legacy=data["bot"].is_array();r.bot.restore(snapshot.as_ref().unwrap_or(&data["bot"]),cutoff());r.bot_loaded=true;if legacy{r.bot_legacy=Some(std::mem::take(&mut data["bot"]));r.bot.dirty=true;}},Err(_)=>{r.bot_read_failed=true;bot_error=true;if data["bot"].is_array(){r.bot_legacy=Some(std::mem::take(&mut data["bot"]));}}}}
            let chats=r.bot.chats().collect::<std::collections::BTreeSet<_>>();r.bot_restore_pending.extend(chats);}
        r.unique_scope_refs_ready=loaded.unique_refs.is_some();r.unique_scope_refs=loaded.unique_refs.unwrap_or_default();drop(r);config::clear_value(data);
        {let mut m=self.model.borrow_mut();m.ready=true;m.status=job.status.clone();}
        loaded.mcp.prune_after_load(p,date_ui::now(),self.hwnd as isize);self.targets.replace(loaded.mcp.targets());self.mcp_scope.replace(loaded.mcp);self.prune_scopes(None,false);
        crate::startup_timing::finish(startup_apply,crate::startup_timing::Span::Apply);
        let startup_finalize=crate::startup_timing::timer();
        self.notice_center_load(p,me);self.persist_aux_now();self.input_visible();self.sync_draft_later();
        self.pump_bot_restore();
        crate::startup_timing::finish(startup_finalize,crate::startup_timing::Span::Finalize);
        crate::startup_timing::resume_done(attempt,true,Some(fail_closed),p.bot.then_some(bot_error));crate::startup_timing::editor_ready(self);
        self.finish_identify(p,me,job.retry);
        if bot_error{self.alert("Не удалось открыть или перенести историю бота. Старый файл оставлен; вход и черновики не затронуты.");}
        if unknown>0{self.alert(&format!("Без подтверждения осталось сообщений: {unknown}. Автоповтора нет. Проверь переписку. В исходном чате: «Данные и чтение → Восстановить неотправленное» или сочетание {}.",self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));}
        self.drain();
    }
    pub(crate) unsafe fn finish_restore_reconcile(&self){
        let changed={let mut r=self.resume.borrow_mut();if !r.startup_reconcile_pending{return}r.startup_reconcile_pending=false;
            if !r.aux_critical&&r.aux_fence_pending.is_none()&&r.aux_retry_at.is_none(){r.aux_blocked=false;}true};
        if changed{self.persist_aux_now();self.pump_bot_restore();self.redraw();}
    }
    pub fn pump_bot_restore(&self) {
        let mut r = self.resume.borrow_mut();if r.startup_reconcile_pending{return}
        for _ in 0..24 {
            let Some(&id) = r.bot_restore_pending.front() else { break };
            if !self.send(json!({"@type":"getChat","chat_id":id,"@extra":{"op":"bot_restore","chat":id}})) {
                break;
            }
            r.bot_restore_pending.pop_front();
        }
    }
    pub fn flush_bot_cache(&self)->Result<(),String>{self.persist_aux(false)}
    pub unsafe fn finish_bot_logout(&self){
        let Some(p)=self.profile()else{return};if !p.bot||!self.resume.borrow().delete_bot_on_logout{return}
        {let mut r=self.resume.borrow_mut();r.delete_bot_on_logout=false;r.bot_read_failed=false;r.bot.clear();r.bot_loaded=true;r.bot_revoked=true;r.bot_legacy=None;r.bot_restore_pending.clear();}
        match self.persist_aux(true){Ok(())=>{self.resume.borrow_mut().bot_loaded=false;let _=self.checkpoint_later();},Err(e)=>self.alert(&format!("Не удалось очистить историю бота: {e}"))}
    }
    pub unsafe fn recover_send(&self) -> bool {
        let Some(chat) = self.model.borrow().current_id() else {
            return false;
        };
        let k = (chat, self.current_topic());let target=self.current_topic_target();let profile=self.profile();let me=self.model.borrow().me;if !self.empty_recover_composer(){self.alert("Сначала сохрани или отправь текущий черновик.");return true}
        let r = self.resume.borrow();
        let Some(i) = r
            .recover
            .iter()
            .position(|v| {let route=&v["format"]["_hadal_send_route"];let matching=if route.is_object(){key(v).0==chat&&route["target"]==target}else{key(v)==k};matching&&(v["text"].is_string()||v["file"].is_object()||v["format"]["_hadal_remote"].is_object())})
        else {
            return false;
        };
        let v = r.recover[i].clone();
        drop(r);
        if v["failed"] != true {
            self.busy.set(true);
            let yes=modal::confirm(self.hwnd,"Статус неизвестен","Сообщение могло дойти. Проверь переписку перед повторной отправкой. Вернуть в поле ввода?","Восстановить");
            self.busy.set(false);
            if !yes {
                return true;
            }
        }
        if self.model.borrow().current_id()!=Some(k.0)||self.current_topic()!=k.1||self.current_topic_target()!=target||self.profile()!=profile||self.model.borrow().me!=me||!self.show_editor()||!self.empty_recover_composer(){return true}
        if v["format"]["_hadal_remote"].is_object(){
            if self.restore_remote_send(&v){{let mut r=self.resume.borrow_mut();if let Some(i)=r.recover.iter().position(|row|row==&v){r.recover.remove(i);}}let _=self.checkpoint_later();}return true
        }
        if v["file"].is_object(){self.start_restore(vec![(0,v["file"].clone())],RestoreMode::Recover(v));}else{self.commit_recovered(v,None);}
        true
    }
    unsafe fn empty_recover_composer(&self)->bool{let ui=self.ui.borrow();get_text(self.editor).is_empty()&&ui.uploads.is_empty()&&ui.edit.is_none()&&ui.reply.is_none()&&ui.forward.is_empty()&&self.resume.borrow().missing.is_empty()}
    unsafe fn commit_recovered(&self,v:Value,file:Option<Upload>){if !self.empty_recover_composer(){return}let mut r=self.resume.borrow_mut();let Some(index)=r.recover.iter().position(|row|row==&v)else{return};r.recover.remove(index);drop(r);
        let mut ui=self.ui.borrow_mut();if let Some(f)=file{ui.uploads.push(f);}ui.format=v["format"].clone();ui.reply=v["reply"].as_i64();drop(ui);self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));self.refresh_ui();let _=self.checkpoint_later();
    }
    fn restore_scope(&self)->Option<(String,i64,i64,i32,Value)>{let p=self.profile()?;let m=self.model.borrow();let chat=m.current_id()?;let me=m.me;drop(m);Some((p.id,me,chat,self.current_topic(),self.current_topic_target()))}
    unsafe fn start_restore(&self,records:Vec<(usize,Value)>,mode:RestoreMode){
        if records.is_empty()||self.resume.borrow().restore_job.is_some(){return}let Some(scope)=self.restore_scope()else{return};let Some(p)=self.profile()else{return};let me=scope.1;let holds=self.resume.borrow().temp_holds.clone();let (tx,rx)=std::sync::mpsc::sync_channel(1);let hwnd=self.hwnd as usize;if RESTORE_ACTIVE.swap(true,std::sync::atomic::Ordering::AcqRel){return}let lease=RestoreLease;
        if std::thread::Builder::new().name("Hadal draft restore".into()).spawn(move||{let _lease=lease;let result=records.into_iter().map(|(i,v)|{let f=unpack(&v,Some((&p,me)),&holds);(i,v,f)}).collect::<Vec<_>>();if tx.send(result).is_ok(){unsafe{PostMessageW(hwnd as HWND,network::NEW,0,0);}}}).is_ok(){self.resume.borrow_mut().restore_job=Some(RestoreJob{scope,mode,rx});self.redraw();}
    }
    pub unsafe fn retry_missing_draft_files(&self){let missing=self.resume.borrow().missing.clone();self.start_restore(missing,RestoreMode::Missing);}
    pub unsafe fn poll_draft_restore(&self){
        let result={let mut r=self.resume.borrow_mut();let Some(job)=r.restore_job.as_ref()else{return};match job.rx.try_recv(){Ok(v)=>Some((r.restore_job.take().unwrap(),v)),Err(std::sync::mpsc::TryRecvError::Empty)=>None,Err(std::sync::mpsc::TryRecvError::Disconnected)=>{r.restore_job=None;return}}};let Some((job,rows))=result else{return};
        if self.locked.get()||self.restore_scope().as_ref()!=Some(&job.scope){if !self.locked.get()&&self.resume.borrow().missing_count()>0{self.retry_missing_draft_files();}return}
        match job.mode{
          RestoreMode::Missing=>{for (pos,v,file) in rows{let Some(f)=file else{continue};let mut r=self.resume.borrow_mut();let Some(index)=r.missing.iter().position(|(i,x)|*i==pos&&x==&v)else{continue};r.missing.remove(index);let prior_missing=r.missing.iter().filter(|(i,_)|*i<pos).count();drop(r);let mut ui=self.ui.borrow_mut();let pos=pos.saturating_sub(prior_missing).min(ui.uploads.len());ui.uploads.insert(pos,f);}if self.resume.borrow().missing_count()>0{self.alert("Некоторые вложения недоступны. Исходные записи сохранены; повтори попытку или явно удали недоступные через меню вложений.");}self.refresh_ui();}
          RestoreMode::Recover(v)=>{if let Some((_,_,Some(f)))=rows.into_iter().next(){self.commit_recovered(v,Some(f));}else{self.alert("Не удалось восстановить файл. Запись оставлена для повторной попытки.");}}
        }
    }
    pub unsafe fn discard_missing_draft_files(&self){let scope=(self.profile().map(|p|p.id),self.model.borrow().current_id(),self.current_topic());let before=self.resume.borrow().missing.clone();if !before.is_empty()&&self.approve("Недоступные вложения","Удалить сохранённые недоступные вложения из этого черновика? Это нельзя отменить.","Удалить")&&scope==(self.profile().map(|p|p.id),self.model.borrow().current_id(),self.current_topic())&&self.resume.borrow().missing==before{self.resume.borrow_mut().missing.clear();let _=self.checkpoint_later();self.refresh_ui();}}
    pub fn work_point_allowed(&self,chat:i64)->bool{!self.locked.get()&&self.model.borrow().ready&&!self.model.borrow().stream&&self.resume.borrow().loaded&&self.resume.borrow().dev_archive.policy.allowed(chat)}
    pub unsafe fn save_work_point(&self){
        let Some(view)=self.nav_current_view()else{return};if !self.work_point_allowed(view.key.chat){self.alert("Точка возврата доступна только в разрешённом обычном чате.");return}
        let scope=(self.profile().map(|p|p.id),self.model.borrow().me,view.key,self.current_topic_target());
        // A reference to the actual saved draft, not a duplicated message/body.
        let Some(task)=modal::prompt(self.hwnd,"Точка возврата к работе","Название локальной задачи. Точка запоминает чат, тему, позицию и ссылку на актуальный черновик; не копирует сообщения.",false,80)else{return};let task=task.trim().to_owned();if task.is_empty()||task.chars().count()>80||task.chars().any(char::is_control){return}
        if !self.work_point_allowed(view.key.chat)||scope!=(self.profile().map(|p|p.id),self.model.borrow().me,crate::nav_data::Key{chat:self.model.borrow().current_id().unwrap_or(0),topic:self.current_topic()},self.current_topic_target())||self.nav_current_view()!=Some(view){self.alert("Контекст изменился. Сохрани точку заново.");return}
        if let Err(e)=self.persist_work_point(view,task){self.alert(&e);}
    }
    unsafe fn persist_work_point(&self,view:crate::nav_data::View,task:String)->Result<(),String>{
        if !self.work_point_allowed(view.key.chat)||self.nav_current_view()!=Some(view)||task.is_empty()||task.chars().count()>80||task.chars().any(char::is_control){return Err("Контекст рабочей точки изменился.".into())}
        self.stash()?;
        let old=self.resume.borrow().work_points.clone();let draft=self.resume.borrow().drafts.contains_key(&(view.key.chat,view.key.topic));
        {let mut r=self.resume.borrow_mut();r.work_points.retain(|p|p.view.key!=view.key||p.task!=task);r.work_points.insert(0,crate::resume_data::WorkPoint{view,task,at:date_ui::now(),draft});r.work_points.truncate(32);}
        if let Err(e)=self.checkpoint(){self.resume.borrow_mut().work_points=old;return Err(e)}
        Ok(())
    }
    pub unsafe fn open_work_point(&self,point:crate::resume_data::WorkPoint){if let Err(e)=self.restore_work_point(point){self.alert(&e);}}
    unsafe fn restore_work_point(&self,point:crate::resume_data::WorkPoint)->Result<(),String>{
        if !self.work_point_allowed(point.view.key.chat)||!self.resume.borrow().work_points.contains(&point){return Ok(())}
        self.nav_leave_current(true);
        if self.nav_restore_view(point.view){Ok(())}else{Err("Чат или тема рабочей точки недоступны.".into())}
    }
    pub unsafe fn remove_work_points(&self){let old=self.resume.borrow().work_points.clone();let scope=(self.profile().map(|p|p.id),self.model.borrow().me);if old.is_empty()||!self.approve("Удалить точки возврата?","Черновики и сообщения не затрагиваются.","Удалить")||scope!=(self.profile().map(|p|p.id),self.model.borrow().me)||self.resume.borrow().work_points!=old{return}self.resume.borrow_mut().work_points.clear();if let Err(e)=self.checkpoint(){self.resume.borrow_mut().work_points=old;self.alert(&e);}}
    pub unsafe fn leave_ready(&self)->bool{
        if !self.leave_for_retire(){return false}
        if self.resume.borrow().load_failed{return true}
        self.transfer_retire_snapshot();if let Err(e)=self.checkpoint(){self.alert(&format!("Не удалось сохранить данные. Переход отменён: {e}"));return false}true
    }
    /// A caller releasing the exact session uses one final durable checkpoint
    /// after all user confirmations and transfer retirement, rather than two
    /// full archive snapshots for the same profile departure.
    pub(crate) unsafe fn leave_for_retire(&self)->bool{
        if !self.attachment_wait(){return false}
        if !self.record_confirm_leave(){return false;}
        if self.book.borrow().pending() > 0
            || self.ui.borrow().edit.as_ref().is_some_and(|e| e.sending)
        {
            self.busy.set(true);
            let leave=modal::confirm(self.hwnd,"Ожидание Telegram","Есть неподтверждённые отправки. Продолжить и сохранить их со статусом «неизвестно»? Для ожидания выбери отмену.","Продолжить");
            self.busy.set(false);
            if !leave {
                return false;
            }
        }
        let transfers=self.transfer_pending_count();
        if transfers>0&&!self.approve("Незавершённые передачи",&format!("Активных передач: {transfers}. При выходе или смене профиля задачи не переносятся; неподтверждённые результаты сохраняются как «неизвестно». Локальное сохранение может быть отменено. Продолжить?"),"Продолжить"){return false;}
        if self.resume.borrow().load_failed&&!self.approve("Данные профиля недоступны","Старая сохранённая копия не изменена; ввод был отключён. Завершить сеанс?","Выйти"){return false}
        self.live_location_stop();
        if self.live_location_active(){
            // The sensor is already stopped. Do not claim server acknowledgement
            // or block exit indefinitely when TDLib is unable to reach Telegram.
            if !self.approve("Геопозиция ещё останавливается","Новые координаты больше не собираются. Telegram пока не подтвердил остановку сообщения. Можно отменить выход и дождаться подтверждения; при выходе Hadal повторит запрос и восстановит очистку при следующем входе. Само сообщение ограничено выбранным сроком.","Выйти сейчас"){return false}
        }
        true
    }
}


#[cfg(test)]
mod work_point_native_tests{
 use super::*;
 const CHILD_ENV:&str="HADAL_TEST_WORK_POINT_ROOT";
 #[test]
 fn work_point_native_isolated_process(){
  let root=std::env::temp_dir().join(format!("Hadal-workpoint-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
  std::fs::create_dir(&root).unwrap();
  struct Fixture(std::path::PathBuf);
  impl Drop for Fixture{fn drop(&mut self){
      if let (Ok(parent),Ok(path))=(std::env::temp_dir().canonicalize(),self.0.canonicalize()){
          if path.parent()==Some(parent.as_path())&&path.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.starts_with("Hadal-workpoint-test-")){let _=std::fs::remove_dir_all(path);}
      }
  }}
  let root=Fixture(root);
  use std::os::windows::process::CommandExt;
  let mut child=std::process::Command::new(std::env::current_exe().unwrap())
   .args(["--exact","resume::work_point_native_tests::work_point_native_child","--nocapture"])
   .env("LOCALAPPDATA",&root.0).env(CHILD_ENV,&root.0).creation_flags(0x08000000).spawn().unwrap();
  let deadline=std::time::Instant::now()+std::time::Duration::from_secs(45);
  let status=loop{if let Some(s)=child.try_wait().unwrap(){break s}if std::time::Instant::now()>=deadline{let _=child.kill();let _=child.wait();panic!("isolated work point test timed out")}std::thread::sleep(std::time::Duration::from_millis(50));};
  assert!(status.success());
  assert!(root.0.join("Hadal").exists(),"isolated native child must actually run");
 }
 #[test]
 fn work_point_native_child(){
  let Some(root)=std::env::var_os(CHILD_ENV)else{return};
  assert_eq!(std::env::var_os("LOCALAPPDATA"),Some(root.clone()));
  assert!(std::path::Path::new(&root).file_name().and_then(|n|n.to_str()).is_some_and(|n|n.starts_with("Hadal-workpoint-test-")));
  unsafe{
   let _apartment=accessibility::Apartment::new();let _graphics=rich_layout::ThreadGraphics;
   let p=profiles::create("Synthetic work point",false).unwrap();
   let a=crate::create().unwrap();
   let (mut session,commands,_events)=network::memory_session();
   session.profile=p.clone();a.session.replace(Some(session));
   a.model.replace(Model::login(&p.name,false,0));
   {let mut m=a.model.borrow_mut();m.ready=true;m.connected=true;m.me=111;}
   for (id,name) in [(31,"First"),(32,"Second")]{
    let chat=json!({"@type":"updateNewChat","chat":{"id":id,"title":name,"type":{"@type":"chatTypePrivate","user_id":id},"has_protected_content":false,"message_auto_delete_time":0,"permissions":{"can_send_basic_messages":true},"positions":[{"list":{"@type":"chatListMain"},"order":id.to_string()}]}});
    a.dev_archive_event(&chat);a.model.borrow_mut().handle(&chat);
   }
   a.model.borrow_mut().sort_live();
   let first=a.model.borrow().ids[&31];let second=a.model.borrow().ids[&32];
   a.resume.borrow_mut().loaded=true;
   a.select(first);commands.try_iter().for_each(drop);
   assert_eq!(a.model.borrow().current_id(),Some(31));
   let data=dialogs::message(&json!({"@type":"message","id":310,"chat_id":31,"date":1700000000,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"Synthetic anchor"}}})).unwrap();
   {let mut m=a.model.borrow_mut();let c=&mut m.chats[first];c.recent=vec![model::Line{data,time:"12:00".into(),body:"Synthetic anchor".into()}];c.loading=false;c.retry=None;c.anchor.set(Some((310,100)));c.newer=false;}
   a.scroll.set(40);a.update_input(&accounts::wide("Synthetic local draft"));
   let view=a.nav_current_view().unwrap();assert_eq!(view.key.chat,31);assert!(!view.latest);
   a.persist_work_point(view,"Synthetic task".into()).unwrap();
   let point=a.resume.borrow().work_points[0].clone();assert!(point.draft);
   let stored=profiles::resume(&p,111,None).unwrap();assert_eq!(stored["work_points"][0]["chat"],31);assert_eq!(stored["work_points"][0]["text"],Value::Null);
   a.select(second);commands.try_iter().for_each(drop);
   a.update_input(&accounts::wide("Other draft"));
   a.restore_work_point(point.clone()).unwrap();
   assert_eq!(a.profile(),Some(p.clone()));
   assert_eq!(a.model.borrow().current_id(),Some(31));assert_eq!(a.current_topic(),view.key.topic);
   assert_eq!(get_text(a.editor),"Synthetic local draft");
   assert!(commands.try_iter().all(|q|q["@type"]!="sendMessage"));
   // Exercise actual Win32 callback while hidden and then cancel. No user
   // session shutdown or externally delivered commands occur in this fixture.
   a.update_input(&accounts::wide("Changed just before session end"));
   assert_eq!(SendMessageW(a.hwnd,WM_QUERYENDSESSION,0,0),1);
   SendMessageW(a.hwnd,WM_ENDSESSION,0,0);
   assert!(!a.session_ending.get()&&a.session.borrow().is_some());
   let stored=profiles::resume(&p,111,None).unwrap();
   assert!(stored["drafts"].as_array().unwrap().iter().any(|d|d["chat"]==31&&d["text"]=="Changed just before session end"));
   SendMessageW(a.hwnd,WM_ENDSESSION,1,0);
   assert!(a.session_ending.get()&&a.session.borrow().is_none());
   DestroyWindow(a.hwnd);
  }
 }
}

#[cfg(test)]mod draft_excerpt_tests{use super::*;#[test]fn draft_preview_masks_spoilers_codes_and_bounds(){let fmt=json!({"text":"hello secret","entities":[{"offset":6,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]});let label=Resume::draft_excerpt(1,2,"hello secret",&fmt,0);assert!(label.starts_with("Черновик: hello"));assert!(!label.contains("secret"));assert!(Resume::draft_excerpt(1,2,"Код для входа 123456",&Value::Null,0).contains("код скрыт"));assert!(Resume::draft_excerpt(1,2,&"x".repeat(500),&Value::Null,0).ends_with('…'));assert_eq!(Resume::draft_excerpt(1,2,"",&Value::Null,3),"Черновик: вложений 3");}}

#[cfg(test)]#[test]#[ignore="explicit isolated Windows storage only"]fn prepared_profile_worker_respects_fence(){
 let path=std::env::var_os("HADAL_TEST_DIR").expect("isolated test dir");let root=std::path::PathBuf::from(&path);assert!(root.is_absolute()&&!root.exists());std::fs::create_dir(&root).unwrap();std::env::set_var("LOCALAPPDATA",&root);
 let profile=profiles::create("Synthetic restore",false).unwrap();let me=17;
 profiles::resume(&profile,me,Some(&json!({"aux_separated":true,"drafts":[{"chat":23,"topic":7,"text":"fixture draft","files":[]}],"recover":[],"scopes":[],"scope_watermark":0}))).unwrap();
 profiles::resume_aux(&profile,me,Some(&json!({"dev_archive":{"scope":"all_ordinary","deleted":true,"rows":[{"chat":23,"id":18,"kind":"delete","previous":"fixture"}]},"file_tools":{}}))).unwrap();
 profiles::resume_fence(&profile,me,Some(&json!({"pending":false}))).unwrap();
 let p=profile.clone();let result=std::thread::spawn(move||read_session(&p,me,&std::sync::atomic::AtomicBool::new(false))).join().unwrap();assert!(result.durations[0].is_some()&&result.durations[4].is_some());let clean=result.prepared.unwrap();assert!(!clean.fail_closed);assert_eq!(clean.drafts[&(23,7)]["text"],"fixture draft");drop(clean);
 profiles::resume_fence(&profile,me,Some(&json!({"pending":true}))).unwrap();
 let p=profile.clone();let result=std::thread::spawn(move||read_session(&p,me,&std::sync::atomic::AtomicBool::new(false))).join().unwrap().prepared.unwrap();assert!(result.fail_closed);assert_eq!(result.archive.packet()["rows"],json!([]));assert_eq!(result.drafts[&(23,7)]["text"],"fixture draft");
}
