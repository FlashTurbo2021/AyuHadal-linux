//! Account-local, bounded UI metadata. No media bytes, private chat or secret payloads.
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
const WEEK:i64=7*86400;
#[derive(Clone,Default,Debug,PartialEq,Eq)]
pub struct Recent {pub path:String,pub name:String,pub size:u64,pub stamp:u64,pub at:i64,pub digest:Option<[u8;32]>}
#[derive(Clone,Default,Debug,PartialEq,Eq)]
pub struct Row {pub id:i64,pub date:i64,pub out:bool,pub text:String}
#[derive(Clone,Default,Debug,PartialEq,Eq)]
pub struct Chat {pub title:String,pub observed:i64,pub read:i64,pub rows:Vec<Row>,pub access_at:i64}
#[derive(Clone,Default,Debug)]
pub struct Stats {pub sends:u64,pub uploads:u64,pub downloads:u64,pub exports:u64}
#[derive(Default,Debug)]
pub struct State {pub recent:Vec<Recent>,pub chats:BTreeMap<i64,Chat>,pub rules:BTreeMap<String,String>,pub stats:Stats,pub last_download:Option<(i64,i64)>,pub last_sync:i64,pub transfer_history:Vec<crate::transfer_data::Row>,pub permissive_offline:bool,pub cache_target_mib:u32}
pub const ACCESS_TTL:i64=24*3600;
pub fn fresh_access(at:i64,now:i64)->bool{at>0&&at<=now&&now-at<=ACCESS_TTL}
pub fn short(s:&str,n:usize)->String{s.chars().take(n).collect()}
/// TDLib 1.8.72: approximate aggregate; unknown file types excluded.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Storage {pub files_size:u64,pub file_count:u32,pub database_size:u64}
pub fn storage(v:&Value)->Option<Storage>{
 if v["@type"]!="storageStatisticsFast"{return None}
 let int53=|key:&str|v[key].as_u64().filter(|n|*n<=9_007_199_254_740_991);
 Some(Storage{files_size:int53("files_size")?,file_count:v["file_count"].as_u64().filter(|n|*n<=i32::MAX as u64)? as u32,database_size:int53("database_size")?})
}
/// TDLib optimizeStorage with return_deleted_file_statistics=true. This
/// reports only the bytes the backend says it deleted, not a disk estimate.
pub fn deleted_storage(v:&Value)->Option<Storage>{
 if v["@type"]!="storageStatistics"{return None}
 Some(Storage{files_size:v["size"].as_u64().filter(|n|*n<=9_007_199_254_740_991)?,file_count:v["count"].as_u64().filter(|n|*n<=i32::MAX as u64)?as u32,database_size:0})
}
pub fn cleanup_request(chats:&[i64],target_mib:u32,nonce:u64)->Option<Value>{
 if chats.is_empty()||chats.len()>128||chats.iter().any(|id|*id==0||crate::secret_data::is_secret(*id))||!matches!(target_mib,256|1024|4096){return None}
 // Explicit allowlist of ordinary cloud media; no secret, database, temp,
 // documents (may be unique), voice/video-note or unrelated profiles.
 Some(json!({"@type":"optimizeStorage","size":u64::from(target_mib)*1024*1024,
  "ttl":i32::MAX,"count":i32::MAX,"immunity_delay":7*86400,
  "file_types":[{"@type":"fileTypePhoto"},{"@type":"fileTypeVideo"},{"@type":"fileTypeAnimation"},{"@type":"fileTypeThumbnail"}],
  "chat_ids":chats,"exclude_chat_ids":[],"return_deleted_file_statistics":true,"chat_limit":0,
  "@extra":{"op":"local_cache_cleanup","nonce":nonce}}))
}
pub const KINDS:[(&str,&str);6]=[("photo","Изображения"),("video","Видео"),("audio","Аудио"),("archive","Архивы"),("document","Документы"),("other","Прочие файлы")];
pub fn kind(name:&str)->&'static str {match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(){
"jpg"|"jpeg"|"png"|"webp"|"gif"|"bmp"|"heic"|"tiff"|"avif"=>"photo",
"mp4"|"mkv"|"avi"|"mov"|"webm"|"m4v"=>"video",
"mp3"|"flac"|"ogg"|"opus"|"wav"|"m4a"|"aac"=>"audio",
"zip"|"rar"|"7z"|"tar"|"gz"|"bz2"|"xz"|"jar"=>"archive",
"pdf"|"doc"|"docx"|"txt"|"rtf"|"xlsx"|"xls"|"ppt"|"pptx"|"odt"|"csv"=>"document",
_=>"other"}}
impl State{
 pub fn prune(&mut self,now:i64){
  self.recent.retain(|r|r.at>=now-WEEK&&r.at<=now&&r.path.len()<=32768&&!r.path.is_empty());
  self.recent.sort_by_key(|r|std::cmp::Reverse(r.at));self.recent.truncate(24);
  self.chats.retain(|id,c|*id!=0&&!crate::secret_data::is_secret(*id)&&c.observed>=now-WEEK&&c.observed<=now);
  for c in self.chats.values_mut(){c.title=short(&c.title,180);c.rows.retain(|r|r.id>0&&!r.text.is_empty());c.rows.sort_by_key(|r|r.id);c.rows.dedup_by_key(|r|r.id);if c.rows.len()>24{c.rows.drain(..c.rows.len()-24);} for r in &mut c.rows{r.text=short(&r.text,2000);}}
  while self.chats.len()>48{let id=*self.chats.iter().min_by_key(|(_,c)|c.observed).unwrap().0;self.chats.remove(&id);}
  self.rules.retain(|k,v|v.len()<=32768&&(KINDS.iter().any(|(x,_)|x==k)||k.strip_prefix("chat:").and_then(|x|x.parse::<i64>().ok()).is_some()));
  while self.rules.len()>128{self.rules.pop_first();}
 }
 pub fn packet(&self)->Value{json!({"recent":self.recent.iter().map(|r|json!([r.path,r.name,r.size,r.stamp,r.at,r.digest])).collect::<Vec<_>>(),"cache":self.chats.iter().map(|(id,c)|json!([id,c.title,c.observed,c.read,c.rows.iter().map(|r|json!([r.id,r.date,r.out,r.text])).collect::<Vec<_>>(),c.access_at])).collect::<Vec<_>>(),"rules":self.rules,"stats":[self.stats.sends,self.stats.uploads,self.stats.downloads,self.stats.exports],"last_download":self.last_download,"last_sync":self.last_sync,"permissive_offline":self.permissive_offline,"cache_target_mib":self.cache_target_mib,"transfer_history":self.transfer_history.iter().map(crate::transfer_data::Row::packet).collect::<Vec<_>>()})}
 pub fn load(v:&Value,now:i64)->Self{let mut s=Self::default();
  s.recent=v["recent"].as_array().into_iter().flatten().take(24).filter_map(|r|Some(Recent{path:r[0].as_str()?.into(),name:short(r[1].as_str()?,256),size:r[2].as_u64()?,stamp:r[3].as_u64()?,at:r[4].as_i64()?,digest:serde_json::from_value(r[5].clone()).ok()})).collect();
  s.chats=v["cache"].as_array().into_iter().flatten().take(48).filter_map(|c|Some((c[0].as_i64()?,Chat{title:short(c[1].as_str()?,180),observed:c[2].as_i64()?,read:c[3].as_i64()?,access_at:c[5].as_i64().filter(|at|*at>0&&*at<=now).unwrap_or(0),rows:c[4].as_array()?.iter().take(24).filter_map(|r|Some(Row{id:r[0].as_i64()?,date:r[1].as_i64()?,out:r[2].as_bool()?,text:short(r[3].as_str()?,2000)})).collect()}))).collect();
  s.rules=v["rules"].as_object().into_iter().flatten().take(128).filter_map(|(k,v)|Some((k.clone(),v.as_str()?.into()))).collect();
  let n=|i:usize|v["stats"][i].as_u64().unwrap_or(0);s.stats=Stats{sends:n(0),uploads:n(1),downloads:n(2),exports:n(3)};
  s.last_download=v["last_download"][0].as_i64().zip(v["last_download"][1].as_i64());if s.last_download.is_some_and(|(id,msg)|id==0||msg<=0||crate::secret_data::is_secret(id)){s.last_download=None;}s.permissive_offline=v["permissive_offline"]==true;s.cache_target_mib=v["cache_target_mib"].as_u64().filter(|n|matches!(n,256|1024|4096)).unwrap_or(1024)as u32;s.last_sync=v["last_sync"].as_i64().unwrap_or(0).min(now);s.transfer_history=crate::transfer_data::load(&v["transfer_history"]);s.prune(now);s}
 pub fn remember(&mut self,r:Recent){if self.recent.iter().any(|x|x.path.eq_ignore_ascii_case(&r.path)&&x.at>r.at){return}self.recent.retain(|x|!x.path.eq_ignore_ascii_case(&r.path));let now=r.at;self.recent.insert(0,r);self.prune(now);}
 pub fn observe(&mut self,id:i64,title:&str,read:i64,mut row:Row,now:i64){if id==0||crate::secret_data::is_secret(id)||row.id<=0||row.text.is_empty(){return}
  if !self.chats.contains_key(&id)&&self.chats.len()>=48{if let Some((&old,_))=self.chats.iter().min_by_key(|(_,c)|c.observed){self.chats.remove(&old);}}
  let c=self.chats.entry(id).or_default();if c.title!=title{c.title=short(title,180);}c.observed=now;c.read=read.max(c.read);c.access_at=now.max(c.access_at);row.text=short(&row.text,2000);
  match c.rows.binary_search_by_key(&row.id,|r|r.id){Ok(i)=>c.rows[i]=row,Err(i)=>{if c.rows.len()<24{c.rows.insert(i,row)}else if i>0{c.rows.remove(0);c.rows.insert(i-1,row)}}}
  self.last_sync=now;
 }
 pub fn verify_access(&mut self,id:i64,now:i64){if let Some(c)=self.chats.get_mut(&id){c.access_at=now;}}
 pub fn remove(&mut self,chat:i64,id:i64){if let Some(c)=self.chats.get_mut(&chat){c.rows.retain(|r|r.id!=id);}}
 pub fn propose(&self,chat:i64,name:&str)->Option<&str>{self.rules.get(&format!("chat:{chat}")).or_else(||self.rules.get(kind(name))).map(String::as_str)}
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn recent_is_bounded_and_expiring(){let mut s=State::default();for i in 0..30{s.remember(Recent{path:format!("C:/f{i}"),at:100+i,..Default::default()})}assert_eq!(s.recent.len(),24);assert_eq!(s.recent[0].path,"C:/f29");s.prune(WEEK+200);assert!(s.recent.is_empty());}
 #[test]fn cache_replaces_and_deletes(){let mut s=State::default();for i in 1..30{s.observe(1,"x",5,Row{id:i,text:"safe".into(),..Default::default()},1000);}assert_eq!(s.chats[&1].rows.len(),24);s.remove(1,29);assert!(s.chats[&1].rows.iter().all(|r|r.id!=29));let t=State::load(&s.packet(),1001);assert_eq!(t.chats[&1].read,5);assert_eq!(t.last_sync,1000);}
 #[test]fn secret_cache_is_rejected_on_observe_and_load(){let id=crate::secret_data::chat_id(42).unwrap();let mut s=State::default();s.observe(id,"private",1,Row{id:1,text:"secret".into(),..Default::default()},1000);assert!(s.chats.is_empty());s.chats.insert(id,Chat{title:"private".into(),observed:1000,..Default::default()});s.last_download=Some((id,1));let s=State::load(&s.packet(),1000);assert!(s.chats.is_empty()&&s.last_download.is_none());}
 #[test]fn recent_digest_survives_roundtrip(){let mut s=State::default();s.remember(Recent{path:"C:/file".into(),digest:Some([42;32]),at:1000,..Default::default()});let restored=State::load(&s.packet(),1000);assert_eq!(restored.recent[0].digest,Some([42;32]));}
 #[test]fn aggregate_tdlib_schema_and_bounds(){
 let v=json!({"@type":"storageStatisticsFast","files_size":123456,"file_count":12,"database_size":345,"language_pack_database_size":0,"log_size":9});
 assert_eq!(storage(&v),Some(Storage{files_size:123456,file_count:12,database_size:345}));
 assert!(storage(&json!({"@type":"error","code":500})).is_none());
 let mut bad=v.clone();bad["files_size"]=json!(-1);assert!(storage(&bad).is_none());
 let mut bad=v.clone();bad["file_count"]=json!(2147483648u64);assert!(storage(&bad).is_none());
 let mut bad=v.clone();bad["database_size"]=json!(9007199254740992u64);assert!(storage(&bad).is_none());
 }
 #[test]fn chat_rule_overrides_type(){let mut s=State::default();s.rules.insert("photo".into(),"a".into());s.rules.insert("chat:17".into(),"b".into());assert_eq!(s.propose(17,"x.PNG"),Some("b"));assert_eq!(s.propose(18,"x.PNG"),Some("a"));assert_eq!(kind("x.tar.gz"),"archive");}
 #[test]fn access_proof_is_independent_and_expires(){let mut s=State::default();s.observe(1,"x",0,Row{id:1,text:"old".into(),..Default::default()},1000);s.verify_access(1,2000);let t=State::load(&s.packet(),2001);let c=&t.chats[&1];assert_eq!(c.observed,1000);assert_eq!(c.access_at,2000);assert!(fresh_access(c.access_at,2001));assert!(!fresh_access(c.access_at,2000+ACCESS_TTL+1));assert!(!fresh_access(0,2000));assert!(!fresh_access(3000,2000));}
 #[test]fn observe_sorted_bounded_does_not_rebuild_other_chat(){let mut s=State::default();s.observe(1,"one",0,Row{id:1,text:"one".into(),..Default::default()},100);let ptr=s.chats[&1].rows.as_ptr();for i in (1..100).rev(){s.observe(2,"two",0,Row{id:i,text:"x".into(),..Default::default()},100);}assert_eq!(s.chats[&2].rows[0].id,76);assert_eq!(s.chats[&1].rows.as_ptr(),ptr);assert_eq!(s.chats[&2].rows.len(),24);}
}


#[cfg(test)]
mod cleanup_tests{
 use super::*;
 #[test]fn no_wildcard_or_secret_cleanup_request(){
  assert!(cleanup_request(&[],1024,1).is_none());
  assert!(cleanup_request(&[0],1024,1).is_none());
  assert!(cleanup_request(&[crate::secret_data::chat_id(42).unwrap()],1024,1).is_none());
  let v=cleanup_request(&[22,-1005],256,1).unwrap();
  assert_eq!(v["chat_ids"],json!([22,-1005]));assert_eq!(v["size"],256*1024*1024);
  assert_eq!(v["return_deleted_file_statistics"],true);
  assert!(!v["file_types"].as_array().unwrap().iter().any(|f|f["@type"]=="fileTypeSecret"||f["@type"]=="fileTypeDocument"));
 }
 #[test]fn only_acknowledged_deletion_is_reported(){
  assert_eq!(deleted_storage(&json!({"@type":"storageStatistics","size":25,"count":4})).unwrap().files_size,25);
  assert!(deleted_storage(&json!({"@type":"error","size":25,"count":4})).is_none());
  assert!(deleted_storage(&json!({"@type":"storageStatistics","size":25,"count":-1})).is_none());
 }
}
