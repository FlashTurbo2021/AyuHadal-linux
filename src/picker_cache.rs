//! Per-session bounded cache of exact TDLib picker reads. Data is retained
//! serialized, without callback extras or message content. A warm reopen
//! replays the same protocol object through the ordinary picker handler.
//! Pending request tokens belong to the transport, while their waiter may
//! advance to a new view generation when a user returns before the response.
use serde_json::{json,Value};
use std::{collections::{BTreeMap,VecDeque},time::{Duration,Instant}};
const MAX_ENTRIES:usize=24;
const MAX_PENDING:usize=32;
const MAX_BYTES:usize=12*1024*1024;
const MAX_ENTRY:usize=4*1024*1024;
const MAX_AGE:Duration=Duration::from_secs(30*60);
struct Entry{key:String,body:Vec<u8>,at:Instant,method:String,invalidated:bool}
struct Pending{key:String,method:String,extra:Value,at:Instant}
#[derive(Default)]
pub(super) struct Cache{entries:VecDeque<Entry>,pending:BTreeMap<u64,Pending>,failed:VecDeque<(String,Instant)>,serial:u64,bytes:usize}
pub(super) struct Plan{pub replay:Option<Value>,pub send:Option<Value>,pub pending:bool,pub rejected:bool,pub suppressed:bool}
fn cacheable(v:&Value)->bool{
    let op=v["@extra"]["op"].as_str().unwrap_or_default();
    matches!((op,v["@type"].as_str().unwrap_or_default()),
        ("picker_packs","getInstalledStickerSets")|
        ("picker_items","getRecentStickers"|"getFavoriteStickers"|"getStickerSet"|"searchStickers")|
        ("picker_catalog","getTrendingStickerSets"|"getArchivedStickerSets")|
        ("picker_gif_bot","searchPublicChat")|
        ("picker_gifs","getSavedAnimations"|"getInlineQueryResults"))
}
fn key(v:&Value)->Option<(String,String)>{
    if !cacheable(v){return None}let method=v["@type"].as_str()?.to_owned();
    let mut request=v.clone();request.as_object_mut()?.remove("@extra");
    let key=serde_json::to_string(&request).ok()?;if key.len()>8192{return None}
    Some((key,method))
}
fn fresh_for(method:&str)->Duration{
    Duration::from_secs(match method{"getInlineQueryResults"=>20,"searchStickers"=>60,"getTrendingStickerSets"|"getArchivedStickerSets"=>120,_=>180})
}
fn valid_response(method:&str,v:&Value)->bool{
    matches!((method,v["@type"].as_str().unwrap_or_default()),
        ("getInstalledStickerSets","stickerSets")|
        ("getRecentStickers"|"getFavoriteStickers"|"searchStickers","stickers")|
        ("getStickerSet","stickerSet")|
        ("getTrendingStickerSets","trendingStickerSets")|
        ("getArchivedStickerSets","stickerSets")|
        ("searchPublicChat","chat")|
        ("getSavedAnimations","animations")|
        ("getInlineQueryResults","inlineQueryResults"))
}
impl Cache{
    fn reap(&mut self,now:Instant){
        self.pending.retain(|_,p|now.saturating_duration_since(p.at)<Duration::from_secs(30));
        self.failed.retain(|(_,at)|now.saturating_duration_since(*at)<Duration::from_secs(5));
        self.entries.retain(|entry|now.saturating_duration_since(entry.at)<MAX_AGE);
        self.bytes=self.entries.iter().map(|e|e.body.len()).sum();
    }
    pub(super) fn plan(&mut self,mut req:Value,now:Instant)->Plan{
        self.reap(now);
        let Some((key,method))=key(&req)else{return Plan{replay:None,send:Some(req),pending:false,rejected:false,suppressed:false}};
        let mut replay=None;let mut fresh=false;
        if let Some(i)=self.entries.iter().position(|e|e.key==key){
            let entry=self.entries.remove(i).unwrap();fresh=!entry.invalidated&&now.saturating_duration_since(entry.at)<fresh_for(&method);
            // Old inline query IDs are not safe to send. Other stale reads can
            // remain visible while the exact same request revalidates them.
            if fresh||method!="getInlineQueryResults"{
                if let Ok(mut body)=serde_json::from_slice::<Value>(&entry.body){
                    body["@extra"]=req["@extra"].clone();replay=Some(body);
                }
            }
            self.entries.push_front(entry);
        }
        if fresh&&replay.is_some(){return Plan{replay,send:None,pending:false,rejected:false,suppressed:false}}
        let mut extra=req["@extra"].clone();if replay.is_some(){extra["_picker_refresh"]=json!(true);}
        if let Some(p)=self.pending.values_mut().find(|p|p.key==key){p.extra=extra;return Plan{replay,send:None,pending:true,rejected:false,suppressed:false}}
        if replay.is_some()&&self.failed.iter().any(|(failed,_)|*failed==key){return Plan{replay,send:None,pending:false,rejected:false,suppressed:true}}
        if self.pending.len()>=MAX_PENDING{return Plan{replay,send:None,pending:false,rejected:true,suppressed:false}}
        self.serial=self.serial.wrapping_add(1).max(1);let token=self.serial;
        self.pending.insert(token,Pending{key,method,extra,at:now});req["@extra"]["_picker_cache_token"]=json!(token);
        Plan{replay,send:Some(req),pending:true,rejected:false,suppressed:false}
    }
    pub(super) fn complete(&mut self,v:&Value,now:Instant)->Option<Value>{
        let token=v["@extra"]["_picker_cache_token"].as_u64()?;
        self.reap(now);let p=self.pending.remove(&token)?;
        let exact=if p.method=="getStickerSet"{let req=serde_json::from_str::<Value>(&p.key).ok()?;let number=|x:&Value|x.as_i64().or_else(||x.as_str()?.parse().ok());number(&v["id"])==number(&req["set_id"])&&number(&v["id"]).is_some()}else{true};
        let valid=valid_response(&p.method,v)&&exact;
        if valid{self.failed.retain(|(key,_)|*key!=p.key);
            let mut plain=v.clone();plain.as_object_mut()?.remove("@extra");
            if let Ok(body)=serde_json::to_vec(&plain){if body.len()<=MAX_ENTRY{
                if let Some(i)=self.entries.iter().position(|e|e.key==p.key){let old=self.entries.remove(i).unwrap();self.bytes=self.bytes.saturating_sub(old.body.len());}
                while self.entries.len()>=MAX_ENTRIES||self.bytes+body.len()>MAX_BYTES{
                    if let Some(old)=self.entries.pop_back(){self.bytes=self.bytes.saturating_sub(old.body.len());}else{break}
                }
                self.bytes+=body.len();self.entries.push_front(Entry{key:p.key.clone(),body,at:now,method:p.method.clone(),invalidated:false});
            }}
        }
        if !valid{self.failed_key(p.key.clone(),now);}
        let mut mapped=if valid||v["@type"]=="error"{v.clone()}else{json!({"@type":"error","message":"Telegram вернул некорректный результат запроса"})};mapped["@extra"]=p.extra;Some(mapped)
    }
    pub(super) fn expire_active(&mut self,generation:u64,now:Instant)->bool{let expired=self.pending.values().any(|p|p.extra["generation"].as_u64()==Some(generation)&&now.saturating_duration_since(p.at)>=Duration::from_secs(30));self.reap(now);expired}
    fn failed_key(&mut self,key:String,now:Instant){self.failed.retain(|(old,_)|*old!=key);self.failed.push_front((key,now));self.failed.truncate(MAX_PENDING);}
    pub(super) fn fail(&mut self,req:&Value){if let Some(token)=req["@extra"]["_picker_cache_token"].as_u64(){if let Some(p)=self.pending.remove(&token){self.failed_key(p.key,Instant::now());}}}
    pub(super) fn invalidate(&mut self,methods:&[&str]){
        for e in &mut self.entries{if methods.contains(&e.method.as_str()){e.invalidated=true;}}
        self.pending.retain(|_,p|!methods.contains(&p.method.as_str()));self.failed.clear();
    }
    pub(super) fn fresh_replay(&self,req:&Value,now:Instant)->Option<Value>{let(key,method)=key(req)?;let e=self.entries.iter().find(|e|e.key==key&&!e.invalidated&&now.saturating_duration_since(e.at)<fresh_for(&method))?;let mut body:Value=serde_json::from_slice(&e.body).ok()?;body["@extra"]=req["@extra"].clone();Some(body)}
}
#[cfg(test)]mod tests{
    use super::*;
    fn req(tab:&str,gen:u64)->Value{json!({"@type":"getInstalledStickerSets","sticker_type":{"@type":tab},"@extra":{"op":"picker_packs","generation":gen}})}
    fn reply(request:&Value)->Value{json!({"@type":"stickerSets","sets":[{"id":"7"}],"@extra":request["@extra"]})}
    #[test]fn twenty_switches_two_distinct_real_requests_and_inflight_retarget(){
        let now=Instant::now();let mut c=Cache::default();let a=c.plan(req("emoji",1),now).send.unwrap();let b=c.plan(req("regular",2),now).send.unwrap();
        for n in 3..23{let tab=if n%2==1{"emoji"}else{"regular"};let plan=c.plan(req(tab,n),now);assert!(plan.send.is_none()&&plan.pending);}
        let aa=c.complete(&reply(&a),now).unwrap();let bb=c.complete(&reply(&b),now).unwrap();assert_eq!(aa["@extra"]["generation"],21);assert_eq!(bb["@extra"]["generation"],22);
        let start=Instant::now();for n in 23..43{let plan=c.plan(req(if n%2==1{"emoji"}else{"regular"},n),now);assert!(plan.send.is_none());assert_eq!(plan.replay.unwrap()["@extra"]["generation"],n);}
        eprintln!("20 warm metadata switches: {} us, no TDLib requests",start.elapsed().as_micros());
    }
    #[test]fn refresh_invalidation_and_late_response_are_safe(){
        let now=Instant::now();let mut c=Cache::default();let a=c.plan(req("emoji",1),now).send.unwrap();c.complete(&reply(&a),now);
        let p=c.plan(req("emoji",2),now+Duration::from_secs(181));assert!(p.replay.is_some()&&p.pending);let update=p.send.unwrap();
        c.invalidate(&["getInstalledStickerSets"]);assert!(c.complete(&reply(&update),now+Duration::from_secs(182)).is_none());
        let next=c.plan(req("emoji",3),now+Duration::from_secs(183));assert!(next.replay.is_some()&&next.send.is_some());
    }
    #[test]fn inline_ids_expire_and_context_keys_are_distinct(){
        let now=Instant::now();let mut c=Cache::default();
        let request=|chat,n|json!({"@type":"getInlineQueryResults","bot_user_id":9,"chat_id":chat,"query":"gif","offset":"","@extra":{"op":"picker_gifs","generation":n}});
        let a=c.plan(request(1,1),now).send.unwrap();c.complete(&json!({"@type":"inlineQueryResults","inline_query_id":"100","results":[],"@extra":a["@extra"]}),now);
        assert!(c.plan(request(2,2),now).send.is_some());assert!(c.plan(request(1,3),now).replay.is_some());let stale=c.plan(request(1,4),now+Duration::from_secs(21));assert!(stale.replay.is_none()&&stale.send.is_some());
    }
    #[test]fn cached_offline_reopen_has_no_retry_storm(){
        let now=Instant::now();let mut c=Cache::default();let original=c.plan(req("emoji",1),now).send.unwrap();c.complete(&reply(&original),now);
        c.invalidate(&["getInstalledStickerSets"]);let later=now+Duration::from_secs(1);let stale=c.plan(req("emoji",2),later).send.unwrap();
        c.complete(&json!({"@type":"error","message":"offline","@extra":stale["@extra"]}),later);
        for n in 3..23{let plan=c.plan(req("emoji",n),later);assert!(plan.replay.is_some()&&plan.send.is_none()&&plan.suppressed);}
        assert!(c.plan(req("emoji",23),later+Duration::from_secs(6)).send.is_some());
    }
    #[test]fn warm_large_metadata_and_retention_bound(){
        let now=Instant::now();let mut c=Cache::default();let sets=(0..100).map(|id|json!({"id":id+1,"title":format!("Набор {id}"),"covers":(0..8).map(|n|json!({"id":id*8+n,"emoji":"😀","sticker":{"id":id*8+n+1,"size":12345,"local":{"path":""},"remote":{"id":"fixture-local","unique_id":"fixture"}}})).collect::<Vec<_>>()})).collect::<Vec<_>>();
        let r=c.plan(req("emoji",1),now).send.unwrap();c.complete(&json!({"@type":"stickerSets","sets":sets,"@extra":r["@extra"]}),now);
        let bytes=c.bytes;let at=Instant::now();for n in 2..22{let p=c.plan(req("emoji",n),now);assert!(p.send.is_none()&&p.replay.is_some());}
        eprintln!("20 warm switches of {} bytes metadata: {} us, zero transport requests",bytes,at.elapsed().as_micros());
        for i in 0..50{let r=c.plan(req(&format!("scope-{i}"),i+100),now).send.unwrap();c.complete(&reply(&r),now);}
        assert!(c.entries.len()<=MAX_ENTRIES&&c.bytes<=MAX_BYTES);
    }

}
