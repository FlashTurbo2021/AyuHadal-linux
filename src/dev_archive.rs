//! Explicit, profile-local diagnostic history across accessible ordinary chats.
//! No network upload, no history fetch, no restoration into a Telegram chat.
use super::*;
use serde_json::{json,Value};
use std::collections::{VecDeque,BTreeMap,BTreeSet};
use std::sync::{mpsc,atomic::{AtomicBool,Ordering}};
use std::{cell::RefCell,sync::Arc};
use crate::archive_data::{self,Key,Policy};
const MAX_ROWS:usize=8192;
const MAX_OBSERVED:usize=16384;
// The ordinary resume envelope caps plaintext at 128 MiB. Keep archived
// rows and previously observed candidates separately bounded, leaving 32 MiB
// of headroom for drafts/account data; an original bitmap may use up to 8 MiB.
const MAX_BYTES:usize=48*1024*1024;
#[derive(Default)]
pub struct State{pub deleted:bool,pub edited:bool,rows:VecDeque<Arc<Value>>,rows_bytes:usize,row_base:u64,row_meta:VecDeque<(usize,u8)>,row_ranks:[BTreeSet<u64>;3],row_lookup:BTreeMap<Key,BTreeSet<u64>>,row_reply:BTreeMap<Key,BTreeSet<u64>>,candidate_reply:BTreeMap<Key,BTreeSet<Key>>,images:RefCell<BTreeMap<Key,(Arc<str>,Arc<str>,Arc<str>)>>,edits:archive_data::EditTracker,observed:BTreeMap<Key,(u64,Arc<Value>)>,clock:u64,bytes:usize,pub policy:Policy,pub dirty:bool,verify_at:BTreeMap<i64,std::time::Instant>,last_verify:Option<std::time::Instant>,deferred:VecDeque<(std::time::Instant,Value)>,revision:u64,ghost_versions:BTreeMap<i64,u64>,ghost_counts:BTreeMap<i64,usize>,ghost_cross:BTreeMap<i64,BTreeMap<i64,usize>>,ghost_clock:u64,ghost_index:RefCell<(u64,BTreeMap<(i64,i32),BTreeMap<(i64,i64),Arc<Value>>>,BTreeMap<Key,(i64,i64)>)>,ghost_cursor:RefCell<BTreeMap<(i64,i32),(i64,i64)>>,candidate_meta:BTreeMap<Key,(usize,u8)>,candidate_age:BTreeSet<(u64,Key)>,candidate_rank:[BTreeSet<(u64,Key)>;3],file_index:BTreeMap<i64,BTreeSet<Key>>,capture:Option<CaptureLane>,capture_backlog:BTreeMap<i64,CaptureRequest>,capture_pending:BTreeSet<i64>}
/// Exact active-chat projection: unrelated archives and unrelated policy
/// metadata cannot discard an already measured active history. Cross-chat
/// quote authorization remains explicit, not represented by a global epoch.
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct Projection{generation:u64,allowed:bool,cross:Vec<(i64,bool)>}
#[derive(Default)]pub struct GhostSlice{pub lines:Vec<model::Line>,pub range:Option<((i64,i64),(i64,i64))>,pub older:bool,pub newer:bool}
pub struct ArchiveSnapshot{deleted:bool,edited:bool,rows:Vec<Arc<Value>>,candidates:Vec<(Key,u64,Arc<Value>)>,byte_hint:usize}
impl ArchiveSnapshot{
    pub(crate) fn byte_hint(&self)->usize{self.byte_hint}
    #[cfg(test)] pub fn packet(&self)->Value{json!({"scope":"all_ordinary","deleted":self.deleted,"edited":self.edited,"rows":self.rows.iter().map(Arc::as_ref).collect::<Vec<_>>(),"candidates":self.candidates.iter().map(|(k,n,v)|json!({"chat":k.0,"id":k.1,"order":n,"data":v.as_ref()})).collect::<Vec<_>>()})}
    /// Serialize the exact existing schema without cloning every immutable
    /// row or its possibly large encoded image strings into an intermediate DOM.
    pub(crate) fn write_packet(&self,out:&mut impl std::io::Write)->std::io::Result<()>{
        write!(out,"{{\"scope\":\"all_ordinary\",\"deleted\":{},\"edited\":{},\"rows\":[",self.deleted,self.edited)?;
        for (i,row) in self.rows.iter().enumerate(){if i!=0{out.write_all(b",")?;}serde_json::to_writer(&mut *out,row.as_ref()).map_err(std::io::Error::other)?;}
        out.write_all(b"],\"candidates\":[")?;
        for (i,(k,n,row)) in self.candidates.iter().enumerate(){if i!=0{out.write_all(b",")?;}write!(out,"{{\"chat\":{},\"id\":{},\"order\":{},\"data\":",k.0,k.1,n)?;serde_json::to_writer(&mut *out,row.as_ref()).map_err(std::io::Error::other)?;out.write_all(b"}")?;}
        out.write_all(b"]}")
    }
}
struct CaptureRequest{file:i64,path:String,keys:Vec<(Key,u64)>}
struct CaptureResult{request:CaptureRequest,image:Option<String>}
struct CaptureLane{tx:mpsc::SyncSender<CaptureRequest>,rx:mpsc::Receiver<CaptureResult>,stop:Arc<AtomicBool>}
impl Drop for CaptureLane{fn drop(&mut self){self.stop.store(true,Ordering::Release);}}
impl CaptureLane{fn new(hwnd:usize)->Option<Self>{let(tx,input)=mpsc::sync_channel::<CaptureRequest>(4);let(out,rx)=mpsc::sync_channel(2);let stop=Arc::new(AtomicBool::new(false));let cancel=stop.clone();
 if std::thread::Builder::new().name("Hadal archive image".into()).spawn(move||{while let Ok(request)=input.recv(){if cancel.load(Ordering::Acquire){break}let image=local_picture(&request.path);if cancel.load(Ordering::Acquire){break}if out.send(CaptureResult{request,image}).is_err(){break}unsafe{PostMessageW(hwnd as HWND,network::NEW,0,0);}}}).is_err(){return None}Some(Self{tx,rx,stop})}}
pub(crate) fn size(v:&Value)->usize{
 fn str_size(s:&str)->usize{2+s.len()+s.bytes().map(|b|match b{92|34|10|13|9=>1,0..=31=>5,_=>0}).sum::<usize>()}
 match v{Value::Null=>4,Value::Bool(b)=>if *b{4}else{5},Value::Number(n)=>n.to_string().len(),Value::String(s)=>str_size(s),Value::Array(a)=>2+a.iter().map(size).sum::<usize>()+a.len().saturating_sub(1),Value::Object(o)=>2+o.iter().map(|(k,x)|str_size(k)+1+if matches!(k.as_str(),"preview"|"fallback")&&x.as_str().is_some_and(|s|s.len()>4096){x.as_str().unwrap().len()+2}else{size(x)}).sum::<usize>()+o.len().saturating_sub(1)}
}
fn image_refs(row:&Value)->BTreeSet<i64>{let mut ids=BTreeSet::new();for field in ["media","article"]{let item=&row[field];for name in ["id","original_id","preview_id"]{let id=live::number(&item[name]);if id>0&&archive_data::needs_image(item,id){ids.insert(id);}}}ids}
fn reply_source(row:&Value,chat:i64)->Option<Key>{let id=live::number(&row["reply"]["id"]);if id<=0{return None}let src=live::number(&row["reply"]["chat"]);Some((if src==0{chat}else{src},id))}
fn neutral_reply(v:&mut Value){if v["reply"].is_object(){v["reply"]["quote"]=json!("");v["reply"]["sender"]=json!(0);v["reply"]["name"]=json!("");v["reply"]["label"]=json!("Исходное сообщение недоступно");}}
impl State{
    pub fn snapshot_packet(&self)->ArchiveSnapshot{ArchiveSnapshot{deleted:self.deleted,edited:self.edited,byte_hint:self.rows_bytes.saturating_add(if self.deleted||self.edited{self.bytes}else{0}).saturating_add(self.observed.len().saturating_mul(100)).saturating_add(1024),rows:self.rows.iter().cloned().collect(),candidates:if self.deleted||self.edited{self.observed.iter().map(|(&k,(n,v))|(k,*n,v.clone())).collect()}else{vec![]}}}
    #[cfg(test)] pub fn packet(&self)->Value{self.snapshot_packet().packet()}
    #[cfg(test)] pub fn load(v:&Value)->Self{Self::load_owned(v.clone())}
    pub fn load_owned(mut v:Value)->Self{
        if !v.is_object(){config::clear_value(&mut v);return Self::default()}
        // A per-chat opt-in from build.12 must not silently enable account-wide recording.
        let global=v["scope"]=="all_ordinary";
        let mut s=Self{deleted:global&&v["deleted"]==true,edited:global&&v["edited"]==true,..Default::default()};
        let take_rows=|v:&mut Value|match std::mem::take(v){Value::Array(a)=>a,mut other=>{config::clear_value(&mut other);Vec::new()}};
        let mut rows=take_rows(&mut v["rows"]);
        let skip=rows.len().saturating_sub(MAX_ROWS);for mut row in rows.drain(..skip){config::clear_value(&mut row);}
        for mut row in rows{if row.is_object()&&live::number(&row["chat"])!=0&&!crate::secret_data::is_secret(live::number(&row["chat"])){s.push_row(Arc::new(row));}else{config::clear_value(&mut row);}}
        s.trim_rows(MAX_BYTES);
        if global&&(s.deleted||s.edited){let mut raw=take_rows(&mut v["candidates"]);raw.sort_by_key(|v|v["order"].as_u64().unwrap_or_default());let skip=raw.len().saturating_sub(MAX_OBSERVED);for mut entry in raw.drain(..skip){config::clear_value(&mut entry);}
            for mut entry in raw{if !entry.is_object(){config::clear_value(&mut entry);continue}let k=(live::number(&entry["chat"]),live::number(&entry["id"]));let mut data=std::mem::take(&mut entry["data"]);if k.0!=0&&k.1>0&&(!data["previous"].as_str().unwrap_or_default().is_empty()||data["media"].is_object()||data["summary"].as_str().is_some_and(|t|!t.is_empty()))&&data["previous"].as_str().unwrap_or_default().len()<=32768&&!crate::secret_data::is_secret(k.0){s.observe(k,data);}else{config::clear_value(&mut data);}config::clear_value(&mut entry);}}
        config::clear_value(&mut v);s.dirty=false;s.changed_rows();s
    }
    // Reverse provenance indexes cover all saved nested quote references,
    // including references in a different chat. Restricted source text is
    // removed in RAM before any collection/publish step.
    fn scrub_source(&mut self,source:Key)->bool{let mut changed=false;
      if let Some(ids)=self.row_reply.get(&source).cloned(){for seq in ids{let at=(seq-self.row_base)as usize;if self.rows[at]["reply"]["label"]!="Исходное сообщение недоступно"{neutral_reply(Arc::make_mut(&mut self.rows[at]));self.row_changed(at);changed=true;}}}
      if let Some(keys)=self.candidate_reply.get(&source).cloned(){for k in keys{let Some((n,old))=self.observed.remove(&k)else{continue};if old["reply"]["label"]=="Исходное сообщение недоступно"{self.observed.insert(k,(n,old));continue}self.unlink_candidate(k,n,&old);let mut row=old.as_ref().clone();neutral_reply(&mut row);self.link_candidate(k,n,&row);self.observed.insert(k,(n,Arc::new(row)));changed=true;}}
      changed
    }
    pub fn purge_denied(&mut self)->bool{
      let sources=self.row_reply.keys().chain(self.candidate_reply.keys()).copied().filter(|k|self.policy.denied(k.0)).collect::<BTreeSet<_>>();let mut changed=false;for src in sources{changed|=self.scrub_source(src);}
      let before=self.rows.len();let policy=&self.policy;self.rows.retain(|v|!policy.denied(live::number(&v["chat"])));self.images.get_mut().retain(|k,_|!policy.denied(k.0));let removed=before!=self.rows.len();changed|=removed;
      let keys:Vec<_>=self.observed.keys().copied().filter(|k|policy.denied(k.0)).collect();self.edits.retain(|k|!policy.denied(k.0));changed|=!keys.is_empty();for k in keys{self.forget(k);}if removed{self.rebuild_rows();}if changed{self.dirty=true;self.pause_capture();self.changed_rows();}changed
    }
    fn purge_message(&mut self,k:Key)->bool{
      let nested=self.scrub_source(k);let image=self.images.get_mut().remove(&k).is_some();let before=self.rows.len();self.rows.retain(|v|Self::row_key(v)!=k);let removed=before!=self.rows.len();if removed{self.rebuild_rows();}self.edits.clear_key(k);
      self.deferred.retain(|(_,v)|!(archive_data::key(v)==k||(live::number(&v["chat_id"])==k.0&&(live::number(&v["message_id"])==k.1||v["message_ids"].as_array().into_iter().flatten().any(|id|live::number(id)==k.1)))));let observed=self.observed.contains_key(&k);self.forget(k);if removed||nested{self.changed_rows();}let changed=image||removed||observed||nested;if changed{self.dirty=true;self.pause_capture();}changed
    }
    fn unlink_candidate(&mut self,k:Key,n:u64,v:&Value){let (bytes,rank)=self.candidate_meta.remove(&k).unwrap_or_else(||(size(v),archive_data::row_image_rank(v)));self.bytes=self.bytes.saturating_sub(bytes);self.candidate_age.remove(&(n,k));self.candidate_rank[usize::from(rank.min(2))].remove(&(n,k));if let Some(src)=reply_source(v,k.0){if let Some(keys)=self.candidate_reply.get_mut(&src){keys.remove(&k);if keys.is_empty(){self.candidate_reply.remove(&src);}}}for id in image_refs(v){if let Some(keys)=self.file_index.get_mut(&id){keys.remove(&k);if keys.is_empty(){self.file_index.remove(&id);}}}}
    fn link_candidate(&mut self,k:Key,n:u64,v:&Value){let bytes=size(v);let rank=archive_data::row_image_rank(v).min(2);self.bytes+=bytes;self.candidate_meta.insert(k,(bytes,rank));self.candidate_age.insert((n,k));self.candidate_rank[usize::from(rank)].insert((n,k));if let Some(src)=reply_source(v,k.0){self.candidate_reply.entry(src).or_default().insert(k);}for id in image_refs(v){self.file_index.entry(id).or_default().insert(k);}}
    fn rebuild_candidates(&mut self){self.bytes=0;self.candidate_meta.clear();self.candidate_age.clear();for x in &mut self.candidate_rank{x.clear();}self.file_index.clear();self.candidate_reply.clear();let entries=self.observed.iter().map(|(&k,(n,v))|(k,*n,v.clone())).collect::<Vec<_>>();for(k,n,v)in entries{self.link_candidate(k,n,&v);}}
    fn forget(&mut self,k:Key){if let Some((n,v))=self.observed.remove(&k){self.unlink_candidate(k,n,&v);}}
    fn remove_row_image_ref(&mut self,row:&Value){self.images.get_mut().remove(&(live::number(&row["chat"]),live::number(&row["id"])));}
    fn row_key(v:&Value)->Key{(live::number(&v["chat"]),live::number(&v["id"]))}
    fn mark_ghost(&mut self,chat:i64){self.ghost_clock=self.ghost_clock.wrapping_add(1).max(1);self.ghost_versions.insert(chat,self.ghost_clock);}
    fn link_ghost(&mut self,row:&Value){if row["kind"]!="delete"{return}let chat=Self::row_key(row).0;*self.ghost_counts.entry(chat).or_default()+=1;if let Some((src,_))=reply_source(row,chat).filter(|(src,_)|*src!=chat){*self.ghost_cross.entry(chat).or_default().entry(src).or_default()+=1;}self.mark_ghost(chat);}
    fn unlink_ghost(&mut self,row:&Value){if row["kind"]!="delete"{return}let chat=Self::row_key(row).0;if let Some(n)=self.ghost_counts.get_mut(&chat){*n=n.saturating_sub(1);if *n==0{self.ghost_counts.remove(&chat);self.ghost_versions.remove(&chat);self.ghost_cross.remove(&chat);return}}
        if let Some((src,_))=reply_source(row,chat).filter(|(src,_)|*src!=chat){if let Some(cross)=self.ghost_cross.get_mut(&chat){if let Some(n)=cross.get_mut(&src){*n=n.saturating_sub(1);if *n==0{cross.remove(&src);}}if cross.is_empty(){self.ghost_cross.remove(&chat);}}}self.mark_ghost(chat);
    }
    pub fn projection(&self,chat:i64)->Projection{let Some(&generation)=self.ghost_versions.get(&chat)else{return Projection::default()};Projection{generation,allowed:self.policy.allowed(chat),cross:self.ghost_cross.get(&chat).into_iter().flat_map(|x|x.keys()).map(|id|(*id,self.policy.allowed(*id))).collect()}}

    fn push_row(&mut self,row:Arc<Value>){let bytes=size(&row);let rank=archive_data::row_image_rank(&row).min(2);let seq=self.row_base+self.rows.len() as u64;self.row_meta.push_back((bytes,rank));self.row_ranks[rank as usize].insert(seq);let key=Self::row_key(&row);self.row_lookup.entry(key).or_default().insert(seq);if let Some(src)=reply_source(&row,key.0){self.row_reply.entry(src).or_default().insert(seq);}self.rows_bytes+=bytes;self.link_ghost(&row);self.rows.push_back(row);}
    fn rebuild_rows(&mut self){let rows=std::mem::take(&mut self.rows);let old_versions=std::mem::take(&mut self.ghost_versions);let old_counts=std::mem::take(&mut self.ghost_counts);self.ghost_cross.clear();self.rows_bytes=0;self.row_meta.clear();self.row_base=0;self.row_lookup.clear();self.row_reply.clear();for r in &mut self.row_ranks{r.clear();}for row in rows{self.push_row(row);}for (&chat,&count) in &self.ghost_counts{if old_counts.get(&chat)==Some(&count){if let Some(&v)=old_versions.get(&chat){self.ghost_versions.insert(chat,v);}}}}
    fn pop_row(&mut self)->bool{let Some(row)=self.rows.pop_front()else{return false};let (bytes,rank)=self.row_meta.pop_front().expect("archive row index");let seq=self.row_base;self.row_base+=1;self.rows_bytes=self.rows_bytes.saturating_sub(bytes);self.row_ranks[rank as usize].remove(&seq);let key=Self::row_key(&row);if let Some(src)=reply_source(&row,key.0){if let Some(ids)=self.row_reply.get_mut(&src){ids.remove(&seq);if ids.is_empty(){self.row_reply.remove(&src);}}}if let Some(ids)=self.row_lookup.get_mut(&key){ids.remove(&seq);if ids.is_empty(){self.row_lookup.remove(&key);}}self.remove_row_image_ref(&row);self.unlink_ghost(&row);true}
    fn row_changed(&mut self,at:usize){let (old,rank)=self.row_meta[at];let row=&self.rows[at];let bytes=size(row);let next=archive_data::row_image_rank(row).min(2);let seq=self.row_base+at as u64;self.row_meta[at]=(bytes,next);self.row_ranks[rank as usize].remove(&seq);self.row_ranks[next as usize].insert(seq);self.rows_bytes=self.rows_bytes.saturating_sub(old).saturating_add(bytes);let key=Self::row_key(row);let ghost=row["kind"]=="delete";self.images.get_mut().remove(&key);if ghost{self.mark_ghost(key.0);}}
    fn trim_rows(&mut self,limit:usize){
      while self.rows.len()>MAX_ROWS{if !self.pop_row(){break}}
      while self.rows_bytes>limit{
        let pick=[2,1].into_iter().find_map(|rank|self.row_ranks[rank].first().map(|&seq|((seq-self.row_base)as usize,rank as u8)));
        if let Some((at,rank))=pick{if archive_data::demote_row_image(Arc::make_mut(&mut self.rows[at]),rank){self.row_changed(at);continue}}
        if !self.pop_row(){break}
      }
    }
    fn oldest(&self)->Option<Key>{self.candidate_age.first().map(|(_,k)|*k)}
    fn trim_candidates(&mut self,limit:usize){
      while self.observed.len()>MAX_OBSERVED{if let Some(k)=self.oldest(){self.forget(k)}else{break}}
      while self.bytes>limit{
        let pick=[2,1].into_iter().find_map(|rank|self.candidate_rank[rank].first().map(|&(n,k)|(n,k,rank as u8)));
        if let Some((n,k,rank))=pick{if let Some((_,old))=self.observed.remove(&k){self.unlink_candidate(k,n,&old);let mut v=old.as_ref().clone();if archive_data::demote_row_image(&mut v,rank){self.link_candidate(k,n,&v);self.observed.insert(k,(n,Arc::new(v)));continue}}}
        if let Some(k)=self.oldest(){self.forget(k)}else{break}
      }
    }
    fn observe(&mut self,k:Key,mut v:Value){if let Some((_,old))=self.observed.get(&k){archive_data::merge_image(&old["media"],&mut v["media"]);archive_data::merge_image(&old["article"],&mut v["article"]);}self.forget(k);self.clock=self.clock.wrapping_add(1);let n=self.clock;self.link_candidate(k,n,&v);self.observed.insert(k,(n,Arc::new(v)));self.trim_candidates(MAX_BYTES);self.dirty=true;}
    pub fn pause_capture(&mut self){self.capture.take();self.capture_backlog.clear();self.capture_pending.clear();self.deferred.clear();self.edits=Default::default();}
    fn clear_observed(&mut self){self.observed.clear();self.rebuild_candidates();self.pause_capture();}
    fn queue_capture(&mut self,hwnd:usize,file:i64,path:String){
      if path.is_empty()||self.capture_pending.contains(&file)||self.capture_backlog.contains_key(&file){return}let Some(keys)=self.file_index.get(&file)else{return};let keys=keys.iter().filter(|k|self.policy.allowed(k.0)).filter_map(|k|self.observed.get(k).map(|(n,_)|(*k,*n))).take(1024).collect::<Vec<_>>();if keys.is_empty(){return}
      if self.capture.is_none(){self.capture=CaptureLane::new(hwnd)}if self.capture_backlog.len()<256{self.capture_backlog.insert(file,CaptureRequest{file,path,keys});}self.feed_capture();
    }
    fn feed_capture(&mut self){let Some(lane)=&self.capture else{return};while let Some((id,req))=self.capture_backlog.pop_first(){match lane.tx.try_send(req){Ok(())=>{self.capture_pending.insert(id);},Err(mpsc::TrySendError::Full(req))=>{self.capture_backlog.insert(id,req);break},Err(mpsc::TrySendError::Disconnected(_))=>break}}}
    fn drain_capture(&mut self,excluded:impl Fn(i64)->bool){let mut ready=vec![];if let Some(lane)=&self.capture{for _ in 0..2{if let Ok(r)=lane.rx.try_recv(){ready.push(r)}else{break}}}
      for r in ready{let file=r.request.file;self.capture_pending.remove(&file);if excluded(file){continue}let Some(image)=r.image else{continue};for (k,generation) in r.request.keys{if !self.policy.allowed(k.0){continue}let Some((n,old))=self.observed.get(&k)else{
            let pick=self.row_lookup.get(&k).and_then(|ids|ids.iter().rev().map(|&seq|(seq-self.row_base)as usize).find(|&at|self.rows[at]["kind"]=="delete"&&image_refs(&self.rows[at]).contains(&file)));
            if let Some(at)=pick{let row=Arc::make_mut(&mut self.rows[at]);let mut changed=false;for field in ["media","article"]{changed|=archive_data::accept_image(&mut row[field],file,&image);}if changed{self.row_changed(at);self.trim_rows(MAX_BYTES);self.changed_rows();self.dirty=true;}}continue};if *n!=generation&&!image_refs(old).contains(&file){continue}let mut row=old.as_ref().clone();let mut changed=false;for field in ["media","article"]{changed|=archive_data::accept_image(&mut row[field],file,&image);}if changed{self.observe(k,row);self.dirty=true;}}}
      self.feed_capture();
    }
    fn add(&mut self,entry:Value){if self.rows.back().map(Arc::as_ref)==Some(&entry){return}if entry["kind"]=="delete"&&self.row_lookup.get(&Self::row_key(&entry)).is_some_and(|seqs|seqs.iter().rev().any(|seq|self.rows[(seq-self.row_base)as usize]["kind"]=="delete")){return}self.remove_row_image_ref(&entry);self.push_row(Arc::new(entry));self.trim_rows(MAX_BYTES);self.dirty=true;self.changed_rows();}
    fn add_edit(&mut self,k:Key,before:Value,after:Value,date:i64){if !self.edited||!self.policy.allowed(k.0){return}let mut entry=before;let changed=entry["styles"]!=after["styles"];entry["chat"]=json!(k.0);entry["id"]=json!(k.1);entry["observed"]=json!(crate::date_ui::now());entry["edit_date"]=json!(date);entry["kind"]=json!("edit");entry["new"]=after["previous"].clone();entry["styles_changed"]=json!(changed);self.add(entry);}
    pub fn deleted_entry(&self,chat:i64,id:i64)->Option<Value>{self.policy.allowed(chat).then(||self.rows.iter().rev().find(|r|r["kind"]=="delete"&&live::number(&r["chat"])==chat&&live::number(&r["id"])==id).map(|v|v.as_ref().clone())).flatten()}
    pub fn edit_versions(&self,chat:i64,id:i64)->Vec<Value>{if !self.policy.allowed(chat){return vec![]}self.rows.iter().filter(|v|live::number(&v["chat"])==chat&&live::number(&v["id"])==id&&v["kind"]=="edit").map(|v|v.as_ref().clone()).collect()}
    pub fn revision(&self)->u64{self.revision}
    fn changed_rows(&mut self){self.revision=self.revision.wrapping_add(1).max(1);self.ghost_index.get_mut().1.clear();self.ghost_index.get_mut().2.clear();}
    fn index_ghosts(&self){let mut i=self.ghost_index.borrow_mut();if i.0==self.revision{return}i.1.clear();i.2.clear();for row in &self.rows{if row["kind"]=="delete"{let chat=live::number(&row["chat"]);let id=live::number(&row["id"]);let key=(live::number(&row["date"]),id);let topic=i32::try_from(live::number(&row["topic"]["forum_topic_id"])).unwrap_or(0);i.1.entry((chat,0)).or_default().insert(key,row.clone());if topic>0{i.1.entry((chat,topic)).or_default().insert(key,row.clone());}i.2.insert((chat,id),key);}}i.0=self.revision;}
    pub fn reset_ghost_cursor(&self,chat:i64,topic:i32){self.ghost_cursor.borrow_mut().remove(&(chat,topic));}
    pub fn ghost_page(&self,chat:i64,topic:i32,range:Option<((i64,i64),(i64,i64))>,forward:bool)->bool{
        let Some((first,last))=range else{return false};let key=if forward{last}else{first};let mut cursors=self.ghost_cursor.borrow_mut();if cursors.get(&(chat,topic))==Some(&key){return false}
        cursors.insert((chat,topic),key);true
    }
    pub fn deleted_slice(&self,chat:&model::Chat,me:i64,anchor:Option<i64>)->GhostSlice{
        const LIMIT:usize=135;
        let Some(id)=chat.real.as_ref().map(|d|d.id)else{return GhostSlice::default()};if !self.policy.allowed(id)||chat.private{return GhostSlice::default()}
        self.index_ghosts();let index=self.ghost_index.borrow();let topic=if chat.forum.scope.is_some(){0}else{chat.forum.active.max(0)};let Some(rows)=index.1.get(&(id,topic))else{return GhostSlice::default()};
        let real=chat.recent.iter().map(|m|m.data.id).collect::<BTreeSet<_>>();
        let low=if chat.has_more{chat.recent.first().map(|m|(m.data.date,m.data.id))}else{None};
        let high=if chat.newer{chat.recent.last().map(|m|(m.data.date,m.data.id))}else{None};
        if low.zip(high).is_some_and(|(lo,hi)|lo>hi){return GhostSlice::default()}
        use std::ops::Bound::{Included,Excluded,Unbounded};
        let lo=low.map_or(Unbounded,Included);let hi=high.map_or(Unbounded,Included);
        let eligible=|k:&(i64,i64),v:&Arc<Value>|{k.1>0&&!real.contains(&k.1)&&chat.forum.scope.as_ref().is_none_or(|scope|scope.matches(&v["topic"],k.1))};
        let cursor=self.ghost_cursor.borrow().get(&(id,chat.forum.active)).copied();
        let pivot=cursor.or_else(||anchor.and_then(|id2|index.2.get(&(id,id2)).copied())).or_else(||anchor.and_then(|id2|chat.recent.iter().find(|l|l.data.id==id2).map(|l|(l.data.date,id2))));
        // Keep bounded key walks in both directions of the index. A special
        // discussion/saved scope can filter keys by its dynamic predicate.
        let (keys,start,end,older,newer)=if let Some(mut p)=pivot{
            if let Some(l)=low{p=p.max(l)}if let Some(h)=high{p=p.min(h)}
            let mut before=rows.range((lo,Included(p))).rev().filter(|(k,v)|eligible(k,v)).take(LIMIT+1).map(|(k,_)|*k).collect::<Vec<_>>();
            let more_before=before.len()>LIMIT;if more_before{before.pop();}before.reverse();let middle=before.len();
            let mut after=if high==Some(p){vec![]}else{rows.range((Excluded(p),hi)).filter(|(k,v)|eligible(k,v)).take(LIMIT+1).map(|(k,_)|*k).collect::<Vec<_>>()};
            let more_after=after.len()>LIMIT;if more_after{after.pop();}before.extend(after);let total=before.len();let end=middle.saturating_add(LIMIT/2).min(total).max(LIMIT.min(total));let start=end.saturating_sub(LIMIT);
            (before,start,end,more_before||start>0,more_after||end<total)
        }else{
            let mut keys=rows.range((lo,hi)).rev().filter(|(k,v)|eligible(k,v)).take(LIMIT+1).map(|(k,_)|*k).collect::<Vec<_>>();let older=keys.len()>LIMIT;if older{keys.pop();}keys.reverse();let end=keys.len();(keys,0,end,older,false)
        };
        if keys.is_empty()||start==end{return GhostSlice::default()}
        let mut lines=vec![];let active=keys[start..end].iter().map(|k|(id,k.1)).collect::<BTreeSet<_>>();self.images.borrow_mut().retain(|k,_|active.contains(k));
        for k in &keys[start..end]{let v=&rows[k];let refs=self.images.borrow_mut().entry((id,k.1)).or_insert_with(||preview_refs(v)).clone();let mut row=None;
            if reply_source(v,id).is_some_and(|(src,_)|!self.policy.allowed(src)){let mut x=v.as_ref().clone();neutral_reply(&mut x);row=Some(x);}
            if let Some(msg)=restore_ghost(row.as_ref().unwrap_or(v.as_ref()),me,refs){if chat.forum.accept(&msg){let body=msg.text.clone();let time=live::time(msg.date);lines.push(model::Line{data:msg,time,body});}}
        }
        GhostSlice{lines,range:Some((keys[start],keys[end-1])),older,newer}
    }
    pub fn deleted_lines(&self,chat:&model::Chat,me:i64)->Vec<model::Line>{self.deleted_slice(chat,me,None).lines}

}
fn pack_origin(o:&crate::text_data::ForwardOrigin)->Value{use crate::text_data::ForwardOrigin::*;match o{None=>Value::Null,User(id)=>json!({"origin":{"@type":"messageOriginUser","sender_user_id":id}}),Hidden(name)=>json!({"origin":{"@type":"messageOriginHiddenUser","sender_name":name}}),Chat(id,sig)=>json!({"origin":{"@type":"messageOriginChat","sender_chat_id":id,"author_signature":sig}}),Channel(id,msg,sig)=>json!({"origin":{"@type":"messageOriginChannel","chat_id":id,"message_id":msg,"author_signature":sig}}),Unknown=>json!({"origin":{}})}}
fn snapshot(msg:&dialogs::Message)->Option<Value>{
    if !msg.archive_safe||msg.protected||msg.restricted||msg.pending||msg.failed||crate::secret_data::is_secret(msg.chat_id){return None}
    let text=msg.format["text"].as_str().or_else(||msg.plain.then_some(msg.text.as_str())).unwrap_or_default();
    if text.len()>32768{return None}let previous=crate::rich_layout::masked(text,&msg.format);
    let summary=if previous.is_empty()&&!msg.plain{crate::rich::preview_message(msg).chars().take(2048).collect::<String>()}else{previous.clone()};
    let media=msg.attachment.as_ref().map(|a|{
        let original=if a.kind=="photo"||a.is_sticker()&&!a.sticker_tgs&&!a.sticker_webm{a.file.id}else{0};
        json!({"id":a.file.id,"original_id":original,"preview_id":a.thumb.as_ref().map_or(original,|t|t.id),"kind":a.kind,"name":a.name.chars().take(512).collect::<String>(),"width":a.width,"height":a.height,"duration":a.duration,"size":a.file.size.max(0),"sticker_webp":a.sticker_webp,"sticker_tgs":a.sticker_tgs,"sticker_webm":a.sticker_webm,"spoiler":a.spoiler})
    }).unwrap_or(Value::Null);
    let card=msg.card.as_ref().map(|c|c.archive_face()).unwrap_or_default();
    let article=msg.article.as_ref().map(|v|json!({"id":v.thumb.as_ref().map_or(0,|f|f.id),"preview_id":v.thumb.as_ref().map_or(0,|f|f.id),"site":v.site,"title":v.title,"description":v.description,"above":v.above,"instant":v.instant})).unwrap_or_default();
    let special=msg.special.as_ref().map(|s|json!({"label":s.label,"detail":s.detail,"actors":s.actors,"service":s.service,"fallback":s.fallback})).unwrap_or_default();
    if previous.is_empty()&&summary.is_empty()&&media.is_null()&&card.is_null()&&article.is_null(){return None}
    let mut format=archive_data::visible_format(&previous,&msg.format);let face=archive_data::social_face(&msg.format);if face["poll"].is_object()||face["keys"].as_array().is_some_and(|a|!a.is_empty()){format["archive_social"]=face;}
    Some(json!({"sender":msg.sender,"sender_is_chat":msg.sender_is_chat,"sender_is_user":msg.sender_is_user,"channel":msg.channel,"channel_post":msg.channel_post,"signature":msg.signature,"sender_tag":msg.sender_tag,"out":msg.out,"topic":msg.topic,"date":msg.date,"edited":msg.edited,"pinned":msg.pinned,"views":msg.views,"album":msg.album_id,"plain":msg.plain,"card":card,"article":article,"special":special,"forwarded":pack_origin(&msg.forwarded),"reactions":msg.reactions,"reply":msg.reply.as_ref().map(|r|json!({"id":r.id,"chat":r.chat,"quote":r.quote,"sender":r.sender,"name":r.name,"label":r.label})),"previous":previous,"summary":summary,"format":format,"styles":archive_data::style_shape(&msg.format),"media":media}))
}
fn preview_refs(v:&Value)->(Arc<str>,Arc<str>,Arc<str>){let media=&v["media"];let article=&v["article"];(Arc::from(media["preview"].as_str().filter(|s|s.len()<=archive_data::MAX_IMAGE_B64&&media["spoiler"]!=true).unwrap_or_default()),Arc::from(article["preview"].as_str().filter(|s|s.len()<=archive_data::MAX_IMAGE_B64).unwrap_or_default()),Arc::from(media["fallback"].as_str().filter(|s|s.len()<=archive_data::MAX_IMAGE_B64&&media["spoiler"]!=true).unwrap_or_default()))}
fn restore_ghost(v:&Value,me:i64,refs:(Arc<str>,Arc<str>,Arc<str>))->Option<dialogs::Message>{
    let chat=live::number(&v["chat"]);let id=live::number(&v["id"]);let sender=live::number(&v["sender"]);if id<=0||chat==0||crate::secret_data::is_secret(chat){return None}
    let previous=v["previous"].as_str().unwrap_or_default();let summary=v["summary"].as_str().unwrap_or(previous);let text=if !previous.is_empty(){previous}else{summary};let data=&v["media"];
    let attachment=if data.is_object(){let kind=data["kind"].as_str().unwrap_or("").to_owned();if kind.is_empty(){None}else{Some(media::Attachment{kind,file:media::File{size:live::number(&data["size"]).max(0),..Default::default()},name:data["name"].as_str().unwrap_or("").to_owned(),width:live::number(&data["width"]).clamp(0,10000)as i32,height:live::number(&data["height"]).clamp(0,10000)as i32,duration:live::number(&data["duration"]).clamp(0,i32::MAX as i64)as i32,caption:previous.to_owned(),sticker_webp:data["sticker_webp"]==true,sticker_tgs:data["sticker_tgs"]==true,sticker_webm:data["sticker_webm"]==true,spoiler:data["spoiler"]==true,..Default::default()})}}else{None};
    let format=if v["format"].is_object(){v["format"].clone()}else{json!({"text":text})};let reply=v["reply"].is_object().then(||actions::Reply{id:live::number(&v["reply"]["id"]),chat:live::number(&v["reply"]["chat"]),quote:v["reply"]["quote"].as_str().unwrap_or_default().to_owned(),sender:live::number(&v["reply"]["sender"]),name:v["reply"]["name"].as_str().unwrap_or_default().to_owned(),label:v["reply"]["label"].as_str().unwrap_or_default().to_owned(),thumb:None});let reactions:Vec<(String,i64,bool)>=serde_json::from_value(v["reactions"].clone()).unwrap_or_default();
    let stored_article=&v["article"];let article=stored_article.is_object().then(||crate::articles::Preview{site:stored_article["site"].as_str().unwrap_or_default().to_owned(),title:stored_article["title"].as_str().unwrap_or_default().to_owned(),description:stored_article["description"].as_str().unwrap_or_default().to_owned(),above:stored_article["above"]==true,instant:stored_article["instant"]==true,..Default::default()});
    let stored_special=&v["special"];let special=stored_special.is_object().then(||crate::service_messages::Special{label:stored_special["label"].as_str().unwrap_or_default().to_owned(),detail:stored_special["detail"].as_str().unwrap_or_default().to_owned(),actors:stored_special["actors"].as_array().into_iter().flatten().map(live::number).filter(|x|*x>0).take(8).collect(),service:stored_special["service"]==true,fallback:stored_special["fallback"]==true,target:0});
    let card=crate::media_card::Card::from_archive(&v["card"]);
    Some(dialogs::Message{id,chat_id:chat,local_deleted:true,local_receipt:v["receipt"].as_bool(),album_id:live::number(&v["album"]),card:card.map(Box::new),article:article.map(Box::new),special:special.map(Box::new),local_article_preview:refs.1,local_preview:refs.0,local_fallback:refs.2,date:live::number(&v["date"]),sender,out:v["out"].as_bool().unwrap_or(sender==me),sender_is_user:v["sender_is_user"].as_bool().unwrap_or(sender>0),sender_is_chat:v["sender_is_chat"]==true,channel:live::number(&v["channel"]),channel_post:v["channel_post"]==true,signature:v["signature"].as_str().unwrap_or_default().to_owned(),sender_tag:v["sender_tag"].as_str().unwrap_or_default().to_owned(),topic:v["topic"].clone(),text:text.to_owned(),format,plain:v["plain"].as_bool().unwrap_or(attachment.is_none()),attachment:attachment.map(Box::new),reply:reply.map(Box::new),reactions,edited:v["edited"]==true,pinned:v["pinned"]==true,views:live::number(&v["views"]).max(0),forwarded:crate::text_data::ForwardOrigin::parse(&v["forwarded"]),..Default::default()})
}
fn local_picture(path:&str)->Option<String>{let data=crate::pictures::local_bytes_bounded(path,archive_data::MAX_IMAGE_BYTES as u64)?;if !archive_data::image_bytes_valid(&data){return None}Some(crate::calls_data::b64_encode(&data))}
impl App{
    /// Actual completed, locally authorized file only. A file's displayed
    /// identifier/path is not persisted; the snapshot contains encoded pixels.
    fn archive_image_jobs(&self,s:&mut State,msg:&dialogs::Message){let files=self.files.borrow();let mut found=vec![];if let Some(a)=&msg.attachment{if !a.spoiler{found.push(&a.file);if let Some(f)=&a.thumb{found.push(f);}}}if let Some(f)=msg.article.as_ref().and_then(|v|v.thumb.as_ref()){found.push(f);}for file in found{if !files.secret_excluded(file.id){let path=files.latest(file).path.clone();s.queue_capture(self.hwnd as usize,file.id,path);}}}
    fn archive_snapshot(&self,msg:&dialogs::Message,old:Option<&Value>,policy:&Policy)->Option<Value>{
        let mut row=snapshot(msg)?;if reply_source(&row,msg.chat_id).is_some_and(|(chat,_)|!policy.allowed(chat)){neutral_reply(&mut row);}
        if let Some(old)=old{archive_data::merge_image(&old["media"],&mut row["media"]);archive_data::merge_image(&old["article"],&mut row["article"]);}

        if msg.out&&!msg.channel_post{let m=self.model.borrow();if let Some(c)=m.ids.get(&msg.chat_id).and_then(|idx|m.chats.get(*idx)){if c.real.as_ref().is_some_and(|d|matches!(d.kind.as_str(),"private"|"group")){let topic=live::number(&msg.topic["forum_topic_id"]) as i32;let read=if topic==0{c.outbox}else{c.forum.topics.iter().find(|t|t.id==topic).map_or(0,|t|t.outbox)};row["receipt"]=json!(read>=msg.id);}}}
        Some(row)
    }

    /// Check only chat/group metadata for previously archived chats after
    /// restart, never request their histories just to recover removed content.
    pub fn archive_capture_poll(&self){let m=self.model.borrow();let mut r=self.resume.borrow_mut();let s=&mut r.dev_archive;if self.locked.get()||m.stream||m.bot||!m.ready{ s.pause_capture();return }let chat=m.current_id().unwrap_or(0);drop(m);let files=self.files.borrow();let before=s.projection(chat);s.drain_capture(|file|files.secret_excluded(file));let redraw=s.projection(chat)!=before;drop(files);drop(r);if redraw{unsafe{let m=self.model.borrow();InvalidateRect(self.hwnd,&self.history_region(&m),0);}}}
    pub fn dev_archive_verify(&self){
        let m=self.model.borrow();if !m.ready||!m.connected||m.bot||m.stream{ return }drop(m);
        let now=std::time::Instant::now();let requests={let mut r=self.resume.borrow_mut();if !r.loaded{return}let s=&mut r.dev_archive;if s.last_verify.is_some_and(|t|t.elapsed()<std::time::Duration::from_secs(2)){return}s.last_verify=Some(now);
            s.deferred.retain(|(at,_)|at.elapsed()<std::time::Duration::from_secs(60));let keys=s.rows.iter().rev().map(|v|live::number(&v["chat"])).chain(s.deferred.iter().map(|(_,v)|live::number(&v["chat_id"]))).collect::<std::collections::BTreeSet<_>>();
            s.verify_at.retain(|k,t|keys.contains(k)&&t.elapsed()<std::time::Duration::from_secs(20));let mut requests=vec![];
            for k in keys{if requests.len()>=16{break}if s.verify_at.contains_key(&k){continue}if let Some(mut req)=s.policy.verification_request(k){req["@extra"]=json!({"op":"dev_archive_verify","chat":k});s.verify_at.insert(k,now);requests.push(req);}}requests
        };
        for req in requests{let _=self.send(req);}
    }
    pub unsafe fn dev_archive_event(&self,v:&Value){
        let typ=v["@type"].as_str().unwrap_or_default();
        let mut scope=self.resume.borrow_mut();let r=&mut *scope;let loaded=r.loaded;let s=&mut r.dev_archive;
        let prior_policy=s.policy.revision();s.policy.event(v);let meta=matches!(typ,"chat"|"updateNewChat"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateBasicGroup"|"updateSupergroup"|"basicGroup"|"supergroup");if meta{let changed_policy=prior_policy!=s.policy.revision();if changed_policy&&s.purge_denied(){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}if v["@extra"]["op"]=="dev_archive_verify"{s.verify_at.remove(&live::number(&v["@extra"]["chat"]));}}
        if meta&&!s.deferred.is_empty()&&!self.locked.get()&&!self.model.borrow().stream{let mut ready=Vec::new();let mut waiting=VecDeque::new();while let Some((at,event))=s.deferred.pop_front(){if at.elapsed()>=std::time::Duration::from_secs(60){continue}let chat=live::number(&event["chat_id"]);if s.policy.allowed(chat){ready.push(event);}else if !s.policy.denied(chat){waiting.push_back((at,event));}}s.deferred=waiting;
            if !ready.is_empty(){drop(scope);for event in ready{self.dev_archive_event(&event);}return}
        }
        // Restrictions can arrive while collection is paused, locked, in
        // stream mode or both switches turned off. Purge prior records/cached
        // pixels before checking the collection gate, without storing new data.
        let mut restricted_keys=vec![];
        if typ=="updateMessageContent"&&archive_data::restricted_content(&v["new_content"]){restricted_keys.push((live::number(&v["chat_id"]),live::number(&v["message_id"])));}
        let mut raw=vec![];match typ{"updateNewMessage"|"updateMessageSendSucceeded"=>raw.push(&v["message"]),"message"=>raw.push(v),"messages"=>raw.extend(v["messages"].as_array().into_iter().flatten().take(100)),"chat"|"updateChatLastMessage"=>raw.push(&v["last_message"]),"updateNewChat"=>raw.push(&v["chat"]["last_message"]),_=>{}}
        for message in raw{let k=archive_data::key(message);if k.0!=0&&k.1>0&&message["sending_state"].is_null()&&!archive_data::message_allowed(message){restricted_keys.push(k);}}
        if !restricted_keys.is_empty(){let mut changed=false;for k in restricted_keys{changed|=s.purge_message(k);}if changed{self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}}
        if typ=="updateMessageContent"&&archive_data::restricted_content(&v["new_content"]){return}
        if !loaded||(!s.deleted&&!s.edited){return}
        let m=self.model.borrow();if self.locked.get()||m.stream||m.bot||!m.ready{s.pause_capture();return}
        if typ=="updateFile"{let raw=&v["file"];let file=live::number(&raw["id"]);if file>0&&raw["local"]["is_downloading_completed"]==true&&!self.files.borrow().secret_excluded(file){s.queue_capture(self.hwnd as usize,file,raw["local"]["path"].as_str().unwrap_or_default().to_owned());}return}
        let mut incoming=vec![];
        match typ{
            "updateNewMessage"|"updateMessageSendSucceeded"=>incoming.push(&v["message"]),
            "message"=>incoming.push(v),
            "messages"=>incoming.extend(v["messages"].as_array().into_iter().flatten().take(100)),
            "chat"=>incoming.push(&v["last_message"]),
            "updateNewChat"=>incoming.push(&v["chat"]["last_message"]),
            "updateChatLastMessage"=>incoming.push(&v["last_message"]),
            _=>{}
        }
        for raw in incoming{let k=archive_data::key(raw);if !s.policy.allowed(k.0){
            if s.policy.denied(k.0){if s.purge_message(k){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}}
            else if archive_data::message_allowed(raw)&&size(raw)<=32768{
                // Chat/group membership updates may arrive after an ordinary
                // message in a different chat. Keep only a brief RAM candidate
                // and verify access before recording any diagnostic snapshot.
                s.deferred.push_back((std::time::Instant::now(),raw.clone()));
                while s.deferred.len()>128||s.deferred.iter().map(|(_,v)|size(v)).sum::<usize>()>512*1024{s.deferred.pop_front();}
            }
            continue
        }if !archive_data::message_allowed(raw){if k.0!=0&&k.1>0&&raw["sending_state"].is_null(){if s.purge_message(k){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}}else{s.forget(k);}continue}if let Some(msg)=dialogs::message(raw){if let Some(row)=self.archive_snapshot(&msg,s.observed.get(&k).map(|(_,old)|old.as_ref()),&s.policy){s.observe(k,row);self.archive_image_jobs(s,&msg);}}}
        let chat=live::number(&v["chat_id"]);
        if matches!(typ,"updateMessageContent"|"updateMessageEdited"|"updateDeleteMessages")&&!s.policy.allowed(chat)&&!s.policy.denied(chat){
            let known_key=|id:i64|s.observed.contains_key(&(chat,id))||s.deferred.iter().any(|(_,raw)|raw["@type"]=="message"&&archive_data::key(raw)==(chat,id));
            let known=if matches!(typ,"updateMessageContent"|"updateMessageEdited"){known_key(live::number(&v["message_id"]))}else{v["is_permanent"]==true&&v["from_cache"]!=true&&v["message_ids"].as_array().into_iter().flatten().any(|id|known_key(live::number(id)))};
            // The old candidate was already locally observed; keep this update
            // briefly in non-persistent memory until its chat access is verified.
            if known&&typ=="updateMessageContent"&&(archive_data::restricted_content(&v["new_content"])){if s.purge_message((chat,live::number(&v["message_id"]))){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}return}
            if known&&size(v)<=32768{s.deferred.push_back((std::time::Instant::now(),v.clone()));while s.deferred.len()>128||s.deferred.iter().map(|(_,v)|size(v)).sum::<usize>()>512*1024{s.deferred.pop_front();}}
            return
        }
        if s.policy.allowed(chat)&&typ=="updateMessageEdited"{let k=(chat,live::number(&v["message_id"]));if s.edited{if let Some((before,after,date))=s.edits.metadata(k,live::number(&v["edit_date"]),std::time::Instant::now()){s.add_edit(k,before,after,date);}}return}
        if s.policy.allowed(chat)&&matches!(typ,"updateMessageContent"|"updateDeleteMessages"){
            let deleted=typ=="updateDeleteMessages";if deleted&&(v["from_cache"]==true||v["is_permanent"]!=true){return}
            let ids=if !deleted{vec![live::number(&v["message_id"])]}else{v["message_ids"].as_array().into_iter().flatten().map(live::number).collect()};
            for id in ids{let k=(chat,id);if id<=0{continue}
                let model_msg=m.ids.get(&chat).and_then(|i|m.chats.get(*i)).and_then(|c|c.recent.iter().find(|l|l.data.id==id)).map(|l|&l.data);
                let cached=model_msg.and_then(|msg|self.archive_snapshot(msg,s.observed.get(&k).map(|(_,old)|old.as_ref()),&s.policy));
                if model_msg.is_some()&&cached.is_none(){if s.purge_message(k){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}continue}
                let Some(mut old)=s.observed.get(&k).map(|(_,v)|v.as_ref().clone()).or_else(||cached.clone())else{continue};
                if let Some(cached)=cached{if deleted{old=cached;}else{archive_data::merge_image(&cached["media"],&mut old["media"]);archive_data::merge_image(&cached["article"],&mut old["article"]);}}
                if deleted{if s.deleted{let mut entry=old;entry["chat"]=json!(chat);entry["id"]=json!(id);entry["observed"]=json!(crate::date_ui::now());entry["kind"]=json!("delete");entry["new"]=Value::Null;s.add(entry);}s.dirty|=s.observed.contains_key(&k);s.forget(k);continue}
                let content=&v["new_content"];if archive_data::restricted_content(content){if s.purge_message(k){self.files.borrow_mut().pictures.clear_archive();r.aux_critical=true;}continue}
                // Reparse exactly the new content with original identity, scope and
                // access eligibility; never reconstruct missing media or old text.
                let sender=if old["sender_is_chat"]==true{json!({"@type":"messageSenderChat","chat_id":old["sender"]})}else{json!({"@type":"messageSenderUser","user_id":old["sender"]})};let raw=json!({"@type":"message","chat_id":chat,"id":id,"sender_id":sender,"date":old["date"],"author_signature":old["signature"],"sender_tag":old["sender_tag"],"forward_info":old["forwarded"],"is_outgoing":old["out"],"is_channel_post":old["channel_post"],"topic_id":old["topic"],"media_album_id":old["album"],"can_be_saved":true,"content":content});
                let Some(mut after)=dialogs::message(&raw).as_ref().and_then(|msg|self.archive_snapshot(msg,Some(&old),&s.policy))else{continue};after["reply"]=old["reply"].clone();after["reactions"]=old["reactions"].clone();after["edited"]=json!(true);after["pinned"]=old["pinned"].clone();after["views"]=old["views"].clone();archive_data::merge_image(&old["media"],&mut after["media"]);archive_data::merge_image(&old["article"],&mut after["article"]);
                if s.edited{if let Some((before,next,date))=s.edits.content(k,old,after.clone(),std::time::Instant::now()){s.add_edit(k,before,next,date);}}
                s.observe(k,after);
            }
        }
    }
    pub fn archive_has_edits(&self,chat:i64,id:i64)->bool{
        if self.locked.get()||self.model.borrow().stream{return false}
        let r=self.resume.borrow();!r.aux_blocked&&r.dev_archive.policy.allowed(chat)&&r.dev_archive.rows.iter().any(|v|v["kind"]=="edit"&&live::number(&v["chat"])==chat&&live::number(&v["id"])==id)
    }
    fn archive_context_valid(&self,profile:&Option<profiles::Profile>,chat:i64)->bool{
        !self.locked.get()&&self.profile().as_ref()==profile.as_ref()&&!self.model.borrow().stream&&self.model.borrow().current_id()==Some(chat)&&{let r=self.resume.borrow();!r.aux_blocked&&r.dev_archive.policy.allowed(chat)}
    }
    fn archive_preview_text(row:&Value)->String{
        let text=row["previous"].as_str().filter(|s|!s.is_empty()).or_else(||row["summary"].as_str()).unwrap_or("Медиа");
        let extra=[row["card"]["title"].as_str(),row["card"]["detail"].as_str(),row["article"]["site"].as_str(),row["article"]["title"].as_str(),row["article"]["description"].as_str()].into_iter().flatten().filter(|v|!v.is_empty()&&*v!=text).collect::<Vec<_>>().join("\n");
        if extra.is_empty(){text.to_owned()}else{format!("{text}\n\n{extra}")}
    }
    fn archive_preview_image(row:&Value)->Option<&str>{
        row["media"]["preview"].as_str().filter(|s|!s.is_empty()&&s.len()<=archive_data::MAX_IMAGE_B64&&row["media"]["spoiler"]!=true).or_else(||row["article"]["preview"].as_str().filter(|s|!s.is_empty()&&s.len()<=archive_data::MAX_IMAGE_B64))
    }
    fn archive_preview_fallback(row:&Value)->Option<&str>{row["media"]["fallback"].as_str().filter(|s|!s.is_empty()&&s.len()<=archive_data::MAX_IMAGE_B64&&row["media"]["spoiler"]!=true)}
    pub unsafe fn archive_deleted_context(&self,chat:i64,id:i64,x:i32,y:i32){
        let profile=self.profile();if !self.archive_context_valid(&profile,chat){return}
        let Some(row)=self.resume.borrow().dev_archive.deleted_entry(chat,id)else{return};
        let mut items=vec![(1,"Удалённое сообщение · локальная копия".into())];
        if self.archive_has_edits(chat,id){items.push((2,"История редактирования".into()));}
        let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(self.locked.get());
        if !self.archive_context_valid(&profile,chat){return}
        if n==2{self.show_archive_versions(chat,id);}
        else if n==1{
            let text=Self::archive_preview_text(&row);
            let fmt=if row["format"].is_object(){row["format"].clone()}else{json!({"text":text})};
            let guard=||self.archive_context_valid(&profile,chat)&&self.resume.borrow().dev_archive.deleted_entry(chat,id).is_some();
            self.busy.set(true);modal::rich_preview(self.hwnd,"Удалённое сообщение",&text,&fmt,Self::archive_preview_image(&row),Self::archive_preview_fallback(&row),&guard);self.busy.set(self.locked.get());
        }
    }
    pub unsafe fn show_archive_versions(&self,chat:i64,id:i64){
        let profile=self.profile();let mut page=0usize;
        loop{
            if !self.archive_context_valid(&profile,chat){return}
            let rows=self.resume.borrow().dev_archive.edit_versions(chat,id);if rows.is_empty(){self.alert("Предыдущие версии этого сообщения не сохранены локально.");return}
            let count=rows.len();page=page.min((count-1)/18);
            let mut items=rows.iter().enumerate().rev().skip(page*18).take(18).map(|(i,r)|{
                let edit=live::number(&r["edit_date"]);let at=if edit>0{edit}else{live::number(&r["observed"])};
                let date=crate::live::day(at).map(|(y,m,d)|format!("{d:02}.{m:02}.{y}")).unwrap_or_default();
                let text=r["previous"].as_str().filter(|s|!s.is_empty()).or_else(||r["summary"].as_str()).unwrap_or("Медиа");
                let text=crate::preview_privacy::redact(chat,live::number(&r["sender"]),text,text);
                (10000+i,format!("{date} {} · {}",live::time(at),text.replace('\n'," ").chars().take(55).collect::<String>()))
            }).collect::<Vec<_>>();
            if page>0{items.push((1,"← Новее".into()));}if (page+1)*18<count{items.push((2,"Старее →".into()));}
            let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(g.side+40),g.s(HEAD+20));self.busy.set(self.locked.get());
            if n==0||!self.archive_context_valid(&profile,chat){return}
            if n==1{page=page.saturating_sub(1);continue}if n==2{page+=1;continue}
            let Some(r)=n.checked_sub(10000).and_then(|i|rows.get(i))else{return};
            let text=Self::archive_preview_text(r);
            let fmt=if r["format"].is_object(){r["format"].clone()}else{json!({"text":text})};
            let guard=||self.archive_context_valid(&profile,chat)&&self.archive_has_edits(chat,id);
            self.busy.set(true);modal::rich_preview(self.hwnd,"Предыдущая версия сообщения",&text,&fmt,Self::archive_preview_image(r),Self::archive_preview_fallback(r),&guard);self.busy.set(self.locked.get());
        }
    }
    unsafe fn dev_journal(&self){
        self.dev_archive_verify();
        let mut page=0usize;let profile=self.profile();
        loop{
            if self.locked.get()||self.profile()!=profile{return}
            let records={let r=self.resume.borrow();if r.aux_blocked{return}let s=&r.dev_archive;s.rows.iter().rev().filter(|v|s.policy.allowed(live::number(&v["chat"]))).cloned().collect::<Vec<_>>()};
            if records.is_empty(){self.alert("Журнал пуст или доступ к чату ещё не проверен.");return}
            let count=records.len();page=page.min((count-1)/18);let mut items=Vec::new();
            for (i,v) in records.iter().enumerate().skip(page*18).take(18){let chat=live::number(&v["chat"]);let name={let m=self.model.borrow();m.ids.get(&chat).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||chat.to_string())};
                let kind=if v["kind"]=="delete"{"Удалено"}else{"Изменено"};items.push((10000+i,format!("{} · {}",kind,name.chars().take(24).collect::<String>())));}
            if page>0{items.push((1,"← Новее".into()));}if (page+1)*18<count{items.push((2,"Старее →".into()));}
            let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(g.side+40),g.s(HEAD+20));self.busy.set(self.locked.get());
            if self.locked.get()||self.profile()!=profile{return}
            match n{0=>return,1=>{page=page.saturating_sub(1);},2=>{page+=1;},_=>{if let Some(v)=n.checked_sub(10000).and_then(|i|records.get(i)){let chat=live::number(&v["chat"]);if !self.resume.borrow().dev_archive.policy.allowed(chat){continue}let text=format!("{} · чат {} · сообщение {}\n\n{}{}",if v["kind"]=="delete"{"Удаление"}else if v["styles_changed"]==true{"Изменение текста/форматирования"}else{"Предыдущая версия"},chat,v["id"],v["previous"].as_str().unwrap_or(""),v["new"].as_str().map(|x|format!("\n\n→ {x}")).unwrap_or_default());self.busy.set(true);modal::confirm(self.hwnd,"Dev · локальная версия",&text,"Закрыть");self.busy.set(self.locked.get());}}}
        }
    }
    pub unsafe fn dev_settings(&self){
        let m=self.model.borrow();if m.stream||m.bot||!m.ready{drop(m);self.alert("Dev-журнал доступен после входа в обычный аккаунт.");return}drop(m);
        let (d,e,deleted_n,edited_n)={let r=self.resume.borrow();let s=&r.dev_archive;let allowed=|v:&&Arc<Value>|s.policy.allowed(live::number(&v["chat"]));(s.deleted,s.edited,s.rows.iter().filter(allowed).filter(|v|v["kind"]=="delete").count(),s.rows.iter().filter(allowed).filter(|v|v["kind"]=="edit").count())};
        let items=vec![(1,format!("{} · Удалённые · все чаты",if d{"✓"}else{"○"})),(2,format!("{} · Правки · все чаты",if e{"✓"}else{"○"})),(3,format!("Журнал: удалено {deleted_n}, правки {edited_n}")),(4,"Отключить сбор".into()),(5,"Очистить журнал".into()),(6,"Локальный предпросмотр бота…".into())];
        let g=self.geo.get();self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(g.side+40),g.s(HEAD+20));self.busy.set(self.locked.get());
        if self.locked.get()||n==0{return}
        if n==3{self.dev_journal();return;}if n==6{self.bot_fixture_preview();return;}
        if n==5&&!self.approve("Очистить Dev-журнал?","Локальные диагностические записи будут удалены без восстановления.","Очистить"){return}
        if ((n==1&&!d)||(n==2&&!e)) && !self.approve("Включить локальную диагностику для всего аккаунта?","Включается для всех доступных обычных чатов. Только уже полученные обычные сообщения; защищённые, секретные и исчезающие сообщения исключены. Журнал зашифрован и ограничен 8192 событиями/48 МиБ; кандидаты до 16384/48 МиБ. Сохраняются также полученные оригиналы фото до 8 МиБ (или доступная миниатюра), без скачивания удалённых файлов. При заполнении сначала освобождаются старые изображения, затем сами записи. Используйте только с согласия участников теста. Ничего не отправляется из журнала в Telegram.","Включить"){return}
        {let mut r=self.resume.borrow_mut();let s=&mut r.dev_archive;match n{1=>s.deleted=!s.deleted,2=>s.edited=!s.edited,4=>{s.deleted=false;s.edited=false;},5=>{s.rows.clear();s.rebuild_rows();s.changed_rows();s.images.get_mut().clear();s.clear_observed();},_=>{}}if !s.deleted&&!s.edited{s.clear_observed();}s.dirty=true;}
        if matches!(n,1|2){let m=self.model.borrow();let mut r=self.resume.borrow_mut();let s=&mut r.dev_archive;if s.deleted||s.edited{for c in &m.chats{for l in &c.recent{let k=(l.data.chat_id,l.data.id);if s.policy.allowed(k.0)&&!s.observed.contains_key(&k){if let Some(row)=self.archive_snapshot(&l.data,None,&s.policy){s.observe(k,row);self.archive_image_jobs(s,&l.data);}}}}}}
        if n==5{self.files.borrow_mut().pictures.clear_archive();self.resume.borrow_mut().aux_critical=true;}
        if let Err(e)=self.persist_aux_durable(){self.alert(&e);}
        self.redraw();
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn allow(s:&mut State,id:i64){s.policy.event(&json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0}));}
    fn row(msg:&dialogs::Message)->Value{let mut v=snapshot(msg).unwrap();v["kind"]=json!("delete");v["chat"]=json!(msg.chat_id);v["id"]=json!(msg.id);v}
    #[test]
    fn original_photo_roundtrip_retains_album_without_network_identity(){
        let msg=dialogs::message(&json!({"@type":"message","chat_id":10,"id":20,"sender_id":{"@type":"messageSenderUser","user_id":7},"date":1700000000,"media_album_id":"99","can_be_saved":true,"content":{"@type":"messagePhoto","caption":{"text":"Снимок"},"photo":{"sizes":[{"width":384,"height":256,"photo":{"id":101}},{"width":100,"height":67,"photo":{"id":102}}]}}})).unwrap();
        let mut v=row(&msg);let original=include_bytes!("../fixtures/archive-original.png");assert!(original.len()>96*1024);
        let path=std::env::current_exe().unwrap().with_file_name(format!("archive-{}-original.png",std::process::id()));std::fs::write(&path,original).unwrap();let encoded=local_picture(path.to_str().unwrap()).unwrap();std::fs::remove_file(path).unwrap();
        assert!(archive_data::accept_image(&mut v["media"],101,&encoded));
        let mut state=State::default();state.deleted=true;allow(&mut state,10);state.add(v);
        let mut restored=State::load(&state.packet());allow(&mut restored,10);let r=restored.deleted_entry(10,20).unwrap();
        let ghost=restore_ghost(&r,0,preview_refs(&r)).unwrap();assert_eq!(ghost.album_id,99);assert!(ghost.local_deleted);assert_eq!(ghost.attachment.as_ref().unwrap().caption,"Снимок");assert_eq!(ghost.attachment.as_ref().unwrap().file.id,0);assert!(ghost.attachment.as_ref().unwrap().file.path.is_empty());assert_eq!(crate::calls_data::b64_decode(&ghost.local_preview,archive_data::MAX_IMAGE_BYTES).unwrap().as_slice(),original);
        // Metadata and access revocation after DPAPI restoration are separate.
        restored.policy.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":10,"has_protected_content":true}));restored.purge_denied();assert!(restored.deleted_entry(10,20).is_none());assert!(restored.packet()["rows"].as_array().unwrap().is_empty());
    }
    #[test]
    fn card_face_is_restored_but_action_payload_not_persisted(){
        let msg=dialogs::message(&json!({"@type":"message","chat_id":10,"id":21,"date":1700000000,"can_be_saved":true,"content":{"@type":"messageContact","contact":{"first_name":"Пётр","last_name":"Тест","phone_number":"+1234567890","user_id":4444}}})).unwrap();
        let v=row(&msg);assert_eq!(v["card"]["title"],"Пётр Тест");assert!(!v.to_string().contains("1234567890"));assert!(!v.to_string().contains("4444"));let ghost=restore_ghost(&v,0,preview_refs(&v)).unwrap();assert!(matches!(ghost.card.as_deref(),Some(crate::media_card::Card::Archived{..})));
    }
    #[test]
    fn quota_demotes_images_before_discarding_text_or_album_metadata(){
        let mut s=State::default();let mut v=json!({"kind":"delete","chat":10,"id":20,"album":99,"previous":"caption","media":{"id":8,"original_id":8,"preview_id":7,"kind":"photo","width":100}});
        let full="A".repeat(8000);assert!(archive_data::accept_image(&mut v["media"],7,"AAAA"));assert!(archive_data::accept_image(&mut v["media"],8,&full));s.add(v.clone());s.add(json!({"kind":"delete","chat":10,"id":21,"previous":"text"}));
        let limit=s.rows_bytes.saturating_sub(4000);s.trim_rows(limit);assert_eq!(s.rows.len(),2);assert_eq!(s.rows[0]["album"],99);assert_eq!(s.rows[0]["media"]["preview"],"AAAA");assert_eq!(s.rows[1]["previous"],"text");
        s.observe((10,20),v);s.observe((10,21),json!({"previous":"text"}));let limit=s.bytes.saturating_sub(4000);s.trim_candidates(limit);assert_eq!(s.observed.len(),2);assert_eq!(s.observed[&(10,20)].1["media"]["preview"],"AAAA");assert_eq!(s.observed[&(10,21)].1["previous"],"text");
    }

    #[test]fn ghost_projection_pages_8192_rows_without_materializing_all(){
        let mut s=State::default();allow(&mut s,10);s.deleted=true;for id in 1..=8192{s.add(json!({"chat":10,"id":id,"date":id,"kind":"delete","previous":"old","plain":true}));}
        let c=model::Chat{real:Some(dialogs::Dialog{id:10,title:"test".into(),kind:"private".into(),unread:0,preview:"".into(),date:0,order:0,can_send:true}),..Default::default()};
        let a=s.deleted_slice(&c,1,None);assert_eq!(a.lines.len(),135);assert!(a.older&&!a.newer);assert!(s.ghost_page(10,0,a.range,false));let b=s.deleted_slice(&c,1,None);assert_eq!(b.lines.len(),135);assert!(b.range.unwrap().0<a.range.unwrap().0);s.policy.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":10,"has_protected_content":true}));assert!(s.purge_denied());assert!(s.deleted_slice(&c,1,None).lines.is_empty());
    }
    #[test]fn nested_reply_and_candidate_file_index_revoked(){
        let mut s=State::default();allow(&mut s,10);allow(&mut s,20);let value=json!({"chat":20,"id":5,"kind":"delete","previous":"reply","reply":{"chat":10,"id":99,"quote":"source","name":"source name","label":"source label"},"media":{"id":123,"preview_id":124,"original_id":123,"kind":"photo"}});
        s.add(value.clone());s.observe((20,5),value);assert_eq!(s.file_index.get(&123).unwrap().len(),1);assert!(s.file_index.get(&555).is_none());s.policy.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":10,"has_protected_content":true}));assert!(s.purge_denied());assert_eq!(s.deleted_entry(20,5).unwrap()["reply"]["quote"],"");assert_eq!(s.observed[&(20,5)].1["reply"]["name"],"");assert!(s.purge_message((20,5)));assert!(s.file_index.get(&123).is_none());
    }
}

#[cfg(test)]mod scope_projection_tests{use super::*;#[test]fn archive_projection_changes_only_affected_chat_or_quote_source(){let mut s=State::default();for id in [1,2,3]{s.policy.event(&json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0}));}s.add(json!({"chat":1,"id":10,"kind":"delete","date":1,"reply":{"id":12,"chat":3}}));let p=s.projection(1);s.add(json!({"chat":2,"id":20,"kind":"delete","date":2}));assert_eq!(s.projection(1),p);s.policy.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":2,"has_protected_content":true}));s.purge_denied();assert_eq!(s.projection(1),p);s.policy.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":3,"has_protected_content":true}));assert_ne!(s.projection(1),p);s.purge_denied();assert_ne!(s.projection(1),p);let after=s.projection(1);s.add(json!({"chat":1,"id":11,"kind":"edit","date":3}));assert_eq!(s.projection(1),after);assert!(s.purge_message((1,10)));assert_eq!(s.projection(1),Projection::default());}}
