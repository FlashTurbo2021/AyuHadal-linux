//! Edge-triggered wake handshake and bounded adjacent-state reduction.
use std::sync::atomic::{AtomicBool,Ordering};
use serde_json::Value;
#[derive(Default)]pub struct Wake(AtomicBool);
impl Wake{pub fn arm(&self)->bool{!self.0.swap(true,Ordering::AcqRel)}pub fn disarm(&self){self.0.store(false,Ordering::Release);}}
fn same_except(a:&Value,b:&Value,fields:&[&str])->bool{let (Some(a),Some(b))=(a.as_object(),b.as_object())else{return false};a.len()==b.len()&&a.iter().all(|(k,v)|fields.contains(&k.as_str())||b.get(k)==Some(v))&&b.keys().all(|k|a.contains_key(k))}
fn growing(a:&Value,b:&Value,fields:&[&str])->bool{fields.iter().all(|k|match(a[*k].as_i64(),b[*k].as_i64()){(Some(x),Some(y))=>x>=0&&y>=x,(None,None)=>a[*k].is_null()&&b[*k].is_null(),_=>false})}
fn progress(a:&Value,b:&Value)->bool{
 let (a,b)=(&a["file"],&b["file"]);let (al,bl)=(&a["local"],&b["local"]);let (ar,br)=(&a["remote"],&b["remote"]);
 if !a["id"].as_i64().is_some_and(|id|id>0&&id<=i64::from(i32::MAX))||a["id"]!=b["id"]{return false}
 let active=al["is_downloading_active"]==true&&al["is_downloading_completed"]==false||ar["is_uploading_active"]==true&&ar["is_uploading_completed"]==false;
 active&&same_except(a,b,&["local","remote"])&&same_except(al,bl,&["downloaded_size","downloaded_prefix_size"])&&same_except(ar,br,&["uploaded_size"])&&growing(al,bl,&["downloaded_size","downloaded_prefix_size"])&&growing(ar,br,&["uploaded_size"])
}
pub fn replaceable(old:&Value,new:&Value)->bool{
 if !old["@extra"].is_null()||!new["@extra"].is_null()||old["@type"]!=new["@type"]{return false}
 match old["@type"].as_str(){Some("updateFile")=>same_except(old,new,&["file"])&&progress(old,new),Some("updateChatAction")=>{
  old["chat_id"].as_i64().is_some_and(|n|n!=0)&&old["sender_id"]["user_id"].as_i64().is_some_and(|id|id>0)&&matches!(old["action"]["@type"].as_str(),Some("chatActionTyping"|"chatActionUploadingVideo"|"chatActionRecordingVoiceNote"|"chatActionUploadingVoiceNote"|"chatActionUploadingPhoto"|"chatActionUploadingDocument"|"chatActionRecordingVideoNote"))&&old==new
 },_=>false}
}
#[derive(Default)]pub struct Coalescer(Option<Value>);
impl Coalescer{pub fn push(&mut self,v:Value)->Option<Value>{if self.0.as_ref().is_some_and(|prev|replaceable(prev,&v)){self.0=Some(v);None}else{self.0.replace(v)}}pub fn finish(&mut self)->Option<Value>{self.0.take()}}
#[cfg(test)]mod tests{
 use super::*;use serde_json::json;
 fn file(id:i64,n:i64,done:bool)->Value{json!({"@type":"updateFile","file":{"id":id,"size":500,"local":{"path":"tmp","is_downloading_active":!done,"is_downloading_completed":done,"downloaded_size":n,"downloaded_prefix_size":n,"download_offset":0},"remote":{"is_uploading_active":false,"is_uploading_completed":true,"uploaded_size":500}}})}
 fn typing(id:i64,action:&str)->Value{json!({"@type":"updateChatAction","chat_id":1,"sender_id":{"@type":"messageSenderUser","user_id":id},"action":{"@type":action}})}
 #[test]fn burst_and_recheck(){let w=Wake::default();assert!(w.arm());for _ in 0..512{assert!(!w.arm())}w.disarm();assert!(w.arm())}
 #[test]fn burst_500_preserves_barriers(){let mut events=Vec::new();let mut c=Coalescer::default();let mut out=Vec::new();
 for i in 0..230{events.push(file(1,i,false))}events.push(file(1,230,true));events.push(json!({"@type":"updateDeleteMessages","message_ids":[17]}));for _ in 0..230{events.push(typing(4,"chatActionTyping"))}events.push(typing(4,"chatActionCancel"));for i in 0..35{events.push(file(2,i,false))}events.push(file(2,1,false));events.push(json!({"@type":"ok","@extra":{"op":"cancel_download"}}));assert_eq!(events.len(),500);
 for e in events{out.extend(c.push(e))}out.extend(c.finish());assert_eq!(out,vec![file(1,229,false),file(1,230,true),json!({"@type":"updateDeleteMessages","message_ids":[17]}),typing(4,"chatActionTyping"),typing(4,"chatActionCancel"),file(2,34,false),file(2,1,false),json!({"@type":"ok","@extra":{"op":"cancel_download"}})]);}
}

/// Conservative list-order invalidation for the TDLib event drain.
pub fn order_may_change(v:&Value,bot:bool)->bool{
    let ty=v["@type"].as_str().unwrap_or("");
    matches!(ty,"updateChatPosition"|"updateChatAddedToList"|"updateChatRemovedFromList"|"updateChatLastMessage"|"updateChatDraftMessage"|"updateChatFolders"|"chat"|"updateNewChat"|"localError"|"closed"|"updateAuthorizationState")
       ||v["@extra"]=="me"||bot&&matches!(ty,"message"|"messages"|"updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"|"updateDeleteMessages")
}
#[test]fn no_sort_for_status_reaction_notification_or_media(){use serde_json::json;for kind in ["updateChatAction","updateFile","updateNotificationGroup","updateMessageInteractionInfo","updateUserStatus","updateChatReadInbox"]{assert!(!order_may_change(&json!({"@type":kind}),false));}assert!(order_may_change(&json!({"@type":"updateChatPosition"}),false));assert!(order_may_change(&json!({"@type":"updateNewMessage"}),true));assert!(!order_may_change(&json!({"@type":"updateNewMessage"}),false));}
