//! Explicitly scoped local work contexts. No filesystem discovery, background
//! commands, network access or Telegram reads. Event bodies are transient;
//! durable metadata is bounded and attached to the existing MCP receipt key.
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};

pub const MAX_TASKS:usize=64;
pub const MAX_BATCH:usize=12;
pub const ALL:u8=31;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum State{Queued,Running,NeedsInput,Done,Error}
impl State{
    pub fn parse(s:&str)->Option<Self>{Some(match s{"queued"=>Self::Queued,"running"=>Self::Running,"needs_input"=>Self::NeedsInput,"done"=>Self::Done,"error"=>Self::Error,_=>return None})}
    pub fn wire(self)->&'static str{match self{Self::Queued=>"queued",Self::Running=>"running",Self::NeedsInput=>"needs_input",Self::Done=>"done",Self::Error=>"error"}}
    pub fn label(self)->&'static str{match self{Self::Queued=>"В очереди",Self::Running=>"В работе",Self::NeedsInput=>"Нужен ответ",Self::Done=>"Готово",Self::Error=>"Ошибка"}}
    pub fn bit(self)->u8{1<<self as u8}
}
fn label(s:&str,max:usize)->Option<String>{crate::mcp_scope::safe_label(s,max)}
pub fn id(s:&str)->bool{crate::mcp_scope::key(s)}
pub fn text(s:&str,max:usize)->bool{!s.trim().is_empty()&&s.chars().count()<=max&&!s.chars().any(|c|c.is_control()&&!matches!(c,'\n'|'\t')||matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))}
pub fn possible_secret(s:&str)->bool{let s=s.to_ascii_lowercase();["authorization:","bearer ","api_key=","api-key:","api_key:","password=","password:","private key-----","-----begin","sk-proj-","ghp_","github_pat_","bot_token=","hadal_mcp_token","пароль:","токен:"] .iter().any(|x|s.contains(x))||s.split_whitespace().any(|w|w.len()>=64&&w.bytes().all(|b|b.is_ascii_hexdigit()))}
pub fn local_path_in_text(s:&str)->bool{let lower=s.to_ascii_lowercase();let b=s.as_bytes();b.windows(3).any(|w|w[0].is_ascii_alphabetic()&&w[1]==b':'&&w[2]==b'\\')||["\\\\","/home/","/workspace/","/users/","file://","c:/users/"].iter().any(|x|lower.contains(x))}
pub fn safe_link(s:&str)->bool{
    if s.len()>500||!s.is_ascii()||s.bytes().any(|b|b.is_ascii_control()||b.is_ascii_whitespace()||matches!(b,b'\\'|b'?'|b'#'|b'%'|b'@'|b'"'|b'\'')){return false}
    let Some(rest)=s.strip_prefix("https://")else{return false};let Some((host,path))=rest.split_once('/')else{return false};
    matches!(host,"github.com"|"chatgpt.com")&&!path.is_empty()&&!path.starts_with('/')&&!path.split('/').any(|p|matches!(p,"."|".."))&&path.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'/'|b'-'|b'_'|b'.'|b'~'))
}
#[derive(Clone,Debug,PartialEq,Eq)]pub struct EventMeta{pub task:String,pub name:String,pub state:State}
impl EventMeta{
    pub fn decode(v:&Value)->Option<Self>{let task=v["task_id"].as_str()?.to_owned();if !id(&task){return None}let name=label(v["task_name"].as_str()?,80)?;if possible_secret(&name)||local_path_in_text(&name){return None}Some(Self{task,name,state:State::parse(v["state"].as_str()?)?})}
    pub fn encode(&self)->Value{json!({"task_id":self.task,"task_name":self.name,"state":self.state.wire()})}
}
#[derive(Clone,Debug,PartialEq,Eq)]pub struct Event{pub meta:EventMeta,pub summary:String,pub link:Option<String>}
impl Event{
    pub fn decode(v:&Value)->Option<Self>{let fields=v.as_object()?;if fields.keys().any(|s|!matches!(s.as_str(),"task_id"|"task_name"|"state"|"summary"|"link")) {return None}let meta=EventMeta::decode(v)?;let summary=v["summary"].as_str()?.trim().to_owned();if !text(&summary,180)||local_path_in_text(&summary){return None}let link=if v.get("link").is_none(){None}else{let s=v["link"].as_str()?;if !safe_link(s){return None}Some(s.to_owned())};Some(Self{meta,summary,link})}
}
pub fn events(v:&Value)->Option<Vec<Event>>{let a=v.as_array()?;if a.is_empty()||a.len()>MAX_BATCH{return None}let rows=a.iter().map(Event::decode).collect::<Option<Vec<_>>>()?;let mut keys=BTreeSet::new();if rows.iter().any(|e|!keys.insert((&e.meta.task,e.meta.state.wire()))){return None}Some(rows)}
#[derive(Clone,Debug,Default,PartialEq,Eq)]pub struct TaskLink{pub task:String,pub folder:String,pub message_links:Vec<String>}
impl TaskLink{
    fn decode(v:&Value)->Option<Self>{let task=v["task"].as_str()?.to_owned();let folder=v["folder"].as_str()?.to_owned();let a=v["message_links"].as_array()?;if !id(&task)||folder.len()>4096||folder.contains('\0')||folder.chars().any(char::is_control)||a.len()>32{return None}let links=a.iter().map(|s|s.as_str().filter(|s|telegram_link(s)).map(str::to_owned)).collect::<Option<Vec<_>>>()?;Some(Self{task,folder,message_links:links})}
    fn encode(&self)->Value{json!({"task":self.task,"folder":self.folder,"message_links":self.message_links})}
}
pub fn telegram_link(s:&str)->bool{let Some(p)=s.strip_prefix("https://t.me/")else{return false};!p.is_empty()&&p.len()<=256&&p.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'/'|b'-'))&&!p.starts_with('/')&&!p.split('/').any(|p|p.is_empty())&&p.rsplit('/').next().is_some_and(|x|x.bytes().all(|b|b.is_ascii_digit()))}
#[derive(Clone,Debug,PartialEq,Eq)]pub struct Prefs{pub events:bool,pub mask:u8,pub bundle:bool,pub preview:bool,pub help:bool,pub folder:String,pub tasks:Vec<TaskLink>}
impl Default for Prefs{fn default()->Self{Self{events:false,mask:ALL,bundle:true,preview:false,help:false,folder:String::new(),tasks:vec![]}}}
impl Prefs{
    pub fn decode(v:&Value)->Option<Self>{let folder=v["folder"].as_str()?.to_owned();if folder.len()>4096||folder.chars().any(char::is_control){return None}let tasks=v["tasks"].as_array()?;if tasks.len()>MAX_TASKS{return None}let tasks=tasks.iter().map(TaskLink::decode).collect::<Option<Vec<_>>>()?;let mut keys=BTreeSet::new();if tasks.iter().any(|t|!keys.insert(&t.task)){return None}let mask=u8::try_from(v["mask"].as_u64()?).ok()?;if mask&!ALL!=0{return None}Some(Self{events:v["events"].as_bool()?,mask,bundle:v["bundle"].as_bool()?,preview:v["preview"].as_bool()?,help:v["help"].as_bool()?,folder,tasks})}
    pub fn encode(&self)->Value{json!({"events":self.events,"mask":self.mask,"bundle":self.bundle,"preview":self.preview,"help":self.help,"folder":self.folder,"tasks":self.tasks.iter().map(TaskLink::encode).collect::<Vec<_>>()})}
    pub fn route_body(&self,events:&[Event])->Result<Option<(String,Vec<EventMeta>)>,&'static str>{if !self.events{return Err("Поток рабочих событий не разрешён для этого маршрута.")}if !self.bundle&&events.len()!=1{return Err("Группировка выключена. Используй отдельные уникальные ключи для отдельных событий.")};let selected=events.iter().filter(|e|self.mask&e.meta.state.bit()!=0).collect::<Vec<_>>();if selected.is_empty(){return Ok(None)}let mut body=if selected.len()>1{format!("Рабочие события · {}",selected.len())}else{"Рабочее событие".into()};for e in &selected {body.push_str(&format!("\n\n{} · {} [{}]\n{}",e.meta.state.label(),e.meta.name,e.meta.task,e.summary));if let Some(link)=&e.link{body.push('\n');body.push_str(link)}}if body.chars().count()>3300{return Err("Сводка слишком длинная; раздели её на несколько явно разных ключей.")}Ok(Some((body,selected.into_iter().map(|e|e.meta.clone()).collect())))}
}
#[derive(Clone,Debug,PartialEq,Eq)]pub struct EventRecord{pub route:String,pub key:String,pub entries:Vec<EventMeta>}
impl EventRecord{fn decode(v:&Value)->Option<Self>{let route=v["route"].as_str()?.to_owned();let key=v["key"].as_str()?.to_owned();let a=v["entries"].as_array()?;if !crate::mcp_scope::handle(&route)||!id(&key)||a.is_empty()||a.len()>MAX_BATCH{return None}Some(Self{route,key,entries:a.iter().map(EventMeta::decode).collect::<Option<_>>()?})}fn encode(&self)->Value{json!({"route":self.route,"key":self.key,"entries":self.entries.iter().map(EventMeta::encode).collect::<Vec<_>>()})}}
#[derive(Clone,Debug,Default)]pub struct Work{pub prefs:BTreeMap<String,Prefs>,pub records:Vec<EventRecord>}
impl Work{
    pub fn encode(&self)->Value{let prefs=self.prefs.iter().map(|(r,p)|(r.clone(),p.encode())).collect::<serde_json::Map<_,_>>();json!({"prefs":prefs,"records":self.records.iter().map(EventRecord::encode).collect::<Vec<_>>()})}
    pub fn decode(v:&Value)->Option<Self>{if v.is_null(){return Some(Self::default())}let p=v["prefs"].as_object()?;let r=v["records"].as_array()?;if p.len()>crate::mcp_scope::MAX_GRANTS||r.len()>crate::mcp_scope::MAX_KEYS{return None}let mut prefs=BTreeMap::new();for (k,v) in p{if !crate::mcp_scope::handle(k){return None}prefs.insert(k.clone(),Prefs::decode(v)?);}let records=r.iter().map(EventRecord::decode).collect::<Option<Vec<_>>>()?;let mut keys=BTreeSet::new();if records.iter().any(|r|!keys.insert((&r.route,&r.key))){return None}Some(Self{prefs,records})}
}

#[cfg(test)]mod tests{
use super::*;
fn e(state:&str)->Value{json!({"task_id":"build-1","task_name":"Hadal","state":state,"summary":"Сборка работает","link":"https://github.com/kpaakeh/Hadal"})}
#[test]fn structured_events_bound_filter_and_redact_local_context(){let mut p=Prefs::default();assert!(p.route_body(&events(&json!([e("done")])).unwrap()).is_err());p.events=true;p.mask=State::Done.bit();let (body,meta)=p.route_body(&events(&json!([e("running"),e("done")])).unwrap()).unwrap().unwrap();assert_eq!(meta.len(),1);assert!(body.contains("Готово")&&!body.contains("В работе"));let mut x=e("done");x["summary"]=json!("C:\\Users\\owner\\private");assert!(events(&json!([x])).is_none());assert!(!safe_link("https://github.com@evil.example/a"));assert!(!safe_link("https://github.com/a?token=abc"));assert!(possible_secret("authorization: Bearer abc"));assert!(telegram_link("https://t.me/c/123/456"));assert!(!telegram_link("https://t.me/share/url"));}
#[test]fn metadata_roundtrip_never_contains_body_or_credentials(){let e=Event::decode(&e("done")).unwrap();let mut w=Work::default();w.records.push(EventRecord{route:"route_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),key:"done".into(),entries:vec![e.meta]});let encoded=w.encode();assert!(!encoded.to_string().contains("Сборка работает"));assert!(!encoded.to_string().contains("github.com"));assert_eq!(Work::decode(&encoded).unwrap().records,w.records);}
}
