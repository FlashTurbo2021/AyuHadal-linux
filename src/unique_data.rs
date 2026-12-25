use crate::{chat_tabs_data::{Key,Tabs},nav_data::{self,View}};
use serde_json::{json,Value};
use std::collections::BTreeSet;
pub const MAX_SETS:usize=16;
pub const MAX_QUEUE:usize=64;
pub const MAX_TEXT:usize=4096;
pub fn name(s:&str)->bool{!s.trim().is_empty()&&s.encode_utf16().count()<=64&&!s.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))}
pub fn key(v:&Value)->Option<Key>{let chat=v[0].as_i64().filter(|n|*n!=0&&!crate::secret_data::is_secret(*n))?;let topic=i32::try_from(v[1].as_i64()?).ok()?;if v.as_array()?.len()!=2{return None}Some(Key{chat,topic})}
pub fn target(k:Key,v:&Value)->bool{if k.topic==0{return v.is_null()}if k.topic>0{return *v==crate::topics::target(k.topic)}v.as_object().is_some_and(|o|o.len()==2)&&match v["@type"].as_str(){Some("messageTopicThread")=>v["message_thread_id"].as_i64().is_some_and(|n|n>0),Some("messageTopicSavedMessages")=>v["saved_messages_topic_id"].as_i64().is_some_and(|n|n!=0),_=>false}}
pub fn text(chat:i64,s:&str)->bool{!s.trim().is_empty()&&s.encode_utf16().count()<=MAX_TEXT&&!s.chars().any(|c|c.is_control()&&!matches!(c,'\r'|'\n'|'\t'))&&!crate::preview_privacy::sensitive(chat,0,s)}
/// Backup is more conservative than normal composing. Only locally authored
/// plain text is eligible; explicit secret markers and common bare tokens
/// are omitted rather than copied to a transferable file.
pub fn portable_safe(chat:i64,me:i64,s:&str)->bool{
 if crate::preview_privacy::sensitive(chat,me,s){return false}
 let mut lower=s.to_lowercase();let marker=["api_hash","api hash","api_key","api key","bot token","bot_token","access_token","refresh_token","auth_token","authorization:","bearer ","password:","пароль:","токен:","-----begin private key"].iter().any(|m|lower.contains(m));crate::config::wipe(&mut lower);if marker{return false}
 for token in s.split_whitespace(){let t=token.trim_matches(|c:char|matches!(c,'"'|'\''|'(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'));
   if t.len()>=32&&t.bytes().all(|b|b.is_ascii_hexdigit()){return false}
   if let Some((id,key))=t.split_once(':'){if id.len()>=6&&id.bytes().all(|b|b.is_ascii_digit())&&key.len()>=30&&key.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')){return false}}
   if t.starts_with("eyJ")&&t.matches('.').count()==2&&t.len()>40&&t.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'|b'.')){return false}
 }true
}
pub fn portable_plain_format(source:&Value,text:&str)->bool{
 if source.as_object().is_some_and(|o|o.iter().any(|(k,v)|!matches!(k.as_str(),"text"|"entities")&&!v.is_null())){return false}
 crate::rich::adjust(source,text)["entities"].as_array().is_some_and(Vec::is_empty)
}
fn view_packet(v:View)->Value{json!({"chat":v.key.chat,"topic":v.key.topic,"row":v.row,"y":v.y,"offset":v.offset,"latest":v.latest})}
fn view_load(v:&Value)->Option<View>{let k=key(&json!([v["chat"],v["topic"]]))?;let latest=v["latest"].as_bool()?;let row=v["row"].as_i64().filter(|n|*n>=0)?;let y=i32::try_from(v["y"].as_i64()?).ok()?.clamp(-100_000,100_000);let offset=i32::try_from(v["offset"].as_i64()?).ok()?.clamp(0,2_000_000);Some(if latest{View::latest(nav_data::Key{chat:k.chat,topic:k.topic})}else{View{key:nav_data::Key{chat:k.chat,topic:k.topic},row,y,offset,latest:false}})}
#[derive(Clone,Debug,Eq,PartialEq)]pub struct Set{pub name:String,pub tabs:Tabs,pub view:Option<View>}
#[derive(Clone,Eq,PartialEq)]pub struct Queued{pub id:String,pub key:Key,pub target:Value,pub body:String,pub attempted:bool}
impl std::fmt::Debug for Queued{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.debug_struct("Queued").field("id",&self.id).field("key",&self.key).field("attempted",&self.attempted).finish_non_exhaustive()}}
impl Drop for Queued{fn drop(&mut self){crate::config::wipe(&mut self.body);}}
#[derive(Clone,Debug,Default,Eq,PartialEq)]pub struct Local{pub active:Option<String>,pub sets:Vec<Set>,pub queue:Vec<Queued>}
impl Local{
 pub fn reserve(&self,index:usize)->Option<Self>{if self.queue.get(index)?.attempted{return None}let mut next=self.clone();next.queue[index].attempted=true;Some(next)}
 pub fn scope_keys(&self)->BTreeSet<i32>{self.sets.iter().flat_map(|s|s.tabs.rows.iter().map(|k|k.topic)).chain(self.queue.iter().map(|q|q.key.topic)).filter(|n|*n<0).collect()}
 pub fn packet(&self)->Value{json!({"version":1,"active":self.active,"sets":self.sets.iter().map(|s|json!({"name":s.name,"tabs":s.tabs.packet(),"view":s.view.map(view_packet)})).collect::<Vec<_>>(),"queue":self.queue.iter().map(|q|json!({"id":q.id,"key":[q.key.chat,q.key.topic],"target":q.target,"body":q.body,"attempted":q.attempted})).collect::<Vec<_>>()})}
 pub fn load(v:&Value)->Option<Self>{
  if v.is_null(){return Some(Self::default())}if v["version"]!=1||v.as_object()?.len()!=4{return None}
  let mut out=Self::default();let sets=v["sets"].as_array()?;if sets.len()>MAX_SETS{return None}
  for s in sets{if s.as_object()?.len()!=3{return None}let n=s["name"].as_str().filter(|s|name(s))?;if out.sets.iter().any(|x|x.name.to_lowercase()==n.to_lowercase()){return None}let rows=s["tabs"].as_array()?;if rows.is_empty()||rows.len()>crate::chat_tabs_data::LIMIT{return None}let mut tabs=Tabs::default();for r in rows{let k=key(r)?;if tabs.rows.contains(&k)||!tabs.add(k){return None}}let view=if s["view"].is_null(){None}else{let v=view_load(&s["view"])?;if !tabs.rows.contains(&Key{chat:v.key.chat,topic:v.key.topic}){return None}Some(v)};out.sets.push(Set{name:n.into(),tabs,view});}
  out.active=if v["active"].is_null(){None}else{let n=v["active"].as_str()?;if !out.sets.iter().any(|s|s.name==n){return None}Some(n.into())};
  let queue=v["queue"].as_array()?;if queue.len()>MAX_QUEUE{return None}let mut ids=BTreeSet::new();
  for q in queue{if q.as_object()?.len()!=5{return None}let id=q["id"].as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit()&& !b.is_ascii_uppercase()))?;if !ids.insert(id){return None}let k=key(&q["key"])?;if !target(k,&q["target"]){return None}let body=q["body"].as_str().filter(|s|text(k.chat,s))?;out.queue.push(Queued{id:id.into(),key:k,target:q["target"].clone(),body:body.into(),attempted:q["attempted"].as_bool()?});}
  Some(out)
 }
}
pub fn preview_retry_seconds(mode:u8)->u8{match mode{2=>15,3=>30,_=>10}}
pub fn preset(mut s:crate::profiles::Settings,mode:usize)->Option<crate::profiles::Settings>{match mode{1=>{s.resource_profile=0;s.motion=true;s.avatars=true;s.thumbnails=true;s.emoji_sound=false},2=>{s.resource_profile=2;s.motion=false;s.avatars=true;s.thumbnails=true;s.emoji_sound=false},3=>{s.resource_profile=3;s.motion=false;s.avatars=false;s.thumbnails=false;s.emoji_sound=false},_=>return None}Some(s)}
#[cfg(test)]mod tests{use super::*;#[test]fn queue_and_set_strict_roundtrip(){let mut d=Local::default();let k=Key{chat:8,topic:7};let mut tabs=Tabs::default();tabs.add(k);d.sets.push(Set{name:"Проект".into(),tabs,view:Some(View::latest(nav_data::Key{chat:8,topic:7}))});d.active=Some("Проект".into());d.queue.push(Queued{id:"abcd".repeat(8),key:k,target:crate::topics::target(7),body:"draft".into(),attempted:true});assert_eq!(Local::load(&d.packet()),Some(d.clone()));let mut bad=d.packet();bad["queue"][0]["target"]["forum_topic_id"]=json!(9);assert!(Local::load(&bad).is_none());let mut bad=d.packet();bad["queue"][0]["body"]=json!("Код для входа 123456");assert!(Local::load(&bad).is_none());let mut bad=d.packet();bad["sets"][0]["view"]["chat"]=json!(999);assert!(Local::load(&bad).is_none());}#[test]fn preset_preserves_window_and_hotkeys(){let mut s=crate::profiles::Settings::default();s.build_quiet=true;s.minimize_to_tray=true;s.text_scale=125;let n=preset(s,3).unwrap();assert!(n.build_quiet&&n.minimize_to_tray);assert_eq!(n.text_scale,125);assert_eq!(n.hotkeys,s.hotkeys);assert_eq!([preview_retry_seconds(0),preview_retry_seconds(2),preview_retry_seconds(3)],[10,15,30]);assert!(!n.effective_motion()&&!n.effective_thumbnails());}}

#[cfg(test)]#[test]fn portable_never_contains_common_auth_material(){for t in ["Код входа 123456","api_hash = a","password: secret","123456789:abcdefghijklmnopqrstuvwxyzabcdefghij","0123456789abcdef0123456789abcdef","eyJabcdefghijk.abcd.abcdefghijklmnopqrstuvwxyz"]{assert!(!portable_safe(1,2,t));}assert!(portable_safe(1,2,"Обычная заметка проекта"));}

#[cfg(test)]#[test]fn durable_queue_reservation_never_replays(){let k=Key{chat:8,topic:-20};let mut d=Local::default();d.queue.push(Queued{id:"abcd".repeat(8),key:k,target:json!({"@type":"messageTopicThread","message_thread_id":4000000000000i64}),body:"test".into(),attempted:false});assert_eq!(d.scope_keys(),BTreeSet::from([-20]));let reserved=d.reserve(0).unwrap();assert!(reserved.reserve(0).is_none());let restarted=Local::load(&reserved.packet()).unwrap();assert!(restarted.reserve(0).is_none());assert_eq!(restarted.queue[0].target,d.queue[0].target);}
