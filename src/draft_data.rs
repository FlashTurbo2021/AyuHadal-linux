//! Three-way draft synchronization without overwriting conflicting drafts.
//! Local attachments and edits are deliberately excluded by the caller.
use serde_json::{json,Value};

pub fn empty()->Value{normalize("",&Value::Null,None)}
pub fn normalize(text:&str,fmt:&Value,reply:Option<i64>)->Value {
    let entities:Vec<Value>=fmt["entities"].as_array().into_iter().flatten().map(|e|{
        let mut v=e.clone();if v.is_object(){v["@type"]=json!("textEntity");}v
    }).collect();
    let preview=&fmt["preview"];
    let opts=json!({"@type":"linkPreviewOptions","is_disabled":preview["is_disabled"]==true,
        "url":preview["url"].as_str().unwrap_or_default(),"force_small_media":preview["force_small_media"]==true,
        "force_large_media":preview["force_large_media"]==true,"show_above_text":preview["show_above_text"]==true});
    json!({"text":text,"entities":entities,"reply":reply.filter(|r|*r>0),"preview":opts})
}
pub fn parse_remote(v:&Value)->Option<Value>{
    if v.is_null(){return Some(empty())}
    if v["content"]["@type"]!="draftMessageContentText"{return None}
    let text=v["content"]["text"]["text"].as_str()?;
    if text.encode_utf16().count()>8192||v["content"]["text"]["entities"].as_array().is_some_and(|e|e.len()>1024){return None}
    let reply=&v["reply_to"];
    let id=if reply.is_null(){None}else if reply["@type"]=="inputMessageReplyToMessage" &&
        reply["quote"].is_null()&&reply["checklist_task_id"].as_i64().unwrap_or(0)==0&&reply["poll_option_id"].as_str().unwrap_or("").is_empty(){
        reply["message_id"].as_i64()
    }else{return None};
    let mut fmt=v["content"]["text"].clone();fmt["preview"]=v["content"]["link_preview_options"].clone();
    Some(normalize(text,&fmt,id))
}
pub fn is_empty(v:&Value)->bool{v["text"].as_str().unwrap_or_default().is_empty()&&v["reply"].is_null()}
pub fn request(v:&Value)->Value{
    if is_empty(v){return Value::Null}
    let reply=v["reply"].as_i64().filter(|n|*n>0).map(|id|json!({"@type":"inputMessageReplyToMessage","message_id":id,"quote":null,"checklist_task_id":0,"poll_option_id":""}));
    json!({"@type":"draftMessage","reply_to":reply,"date":0,
        "content":{"@type":"draftMessageContentText","text":{"@type":"formattedText","text":v["text"].clone(),"entities":v["entities"].clone()},"link_preview_options":v["preview"].clone()},
        "effect_id":"0","suggested_post_info":null})
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Plan{Same,Upload,Apply,Conflict}
pub fn decide(local:&Value,remote:&Value,base:Option<&Value>)->Plan{
    if local==remote||(is_empty(local)&&is_empty(remote)){return Plan::Same}
    if let Some(base)=base{
        if local==base||(is_empty(local)&&is_empty(base)){return Plan::Apply}
        if remote==base||(is_empty(remote)&&is_empty(base)){return Plan::Upload}
        return Plan::Conflict
    }
    if is_empty(local){Plan::Apply}else if is_empty(remote){Plan::Upload}else{Plan::Conflict}
}
/// Keyed, bounded snapshots. Replacing A never changes pending B or a topic;
/// capacity failures leave the original queue untouched.
pub fn put_dirty(map:&mut std::collections::BTreeMap<(i64,i32),Value>,key:(i64,i32),value:Value,cap:usize)->bool{
    if key.0==0||value["text"].as_str().is_none()||map.len()>=cap&&!map.contains_key(&key){return false}
    map.insert(key,value);true
}
pub fn response_matches(expected:u64,response:&Value)->bool{response.as_u64()==Some(expected)}
#[cfg(test)]
mod tests{
    use super::*;
    fn d(t:&str)->Value{normalize(t,&Value::Null,None)}
    #[test]fn rapid_switch_drafts_are_independent(){let mut q=std::collections::BTreeMap::new();assert!(put_dirty(&mut q,(1,0),d("A\nA"),130));assert!(put_dirty(&mut q,(2,0),d("B"),130));assert!(put_dirty(&mut q,(1,9),d("forum"),130));for k in 3..130{assert!(put_dirty(&mut q,(k,0),d("snapshot"),130));}assert!(!put_dirty(&mut q,(500,0),d("new"),130));assert!(put_dirty(&mut q,(1,0),d("A changed"),130));assert_eq!(q[&(2,0)],d("B"));assert_eq!(q[&(1,9)],d("forum"));assert_eq!(q.len(),130);}
    #[test]fn stale_ack_has_no_matching_token(){assert!(response_matches(9,&json!(9)));assert!(!response_matches(9,&json!(8)));assert!(!response_matches(9,&Value::Null));}
    #[test]fn three_way_preserves_conflicting_changes(){
        assert_eq!(decide(&d("local"),&d("remote"),Some(&d("old"))),Plan::Conflict);
        assert_eq!(decide(&d("local"),&d("old"),Some(&d("old"))),Plan::Upload);
        assert_eq!(decide(&d("old"),&d("remote"),Some(&d("old"))),Plan::Apply);
        assert_eq!(decide(&d("old"),&empty(),Some(&d("old"))),Plan::Apply);
        assert_eq!(decide(&d("edited"),&empty(),Some(&d("old"))),Plan::Conflict);
        assert_eq!(decide(&d("local"),&d("remote"),None),Plan::Conflict);
    }
    #[test]fn normalized_utf16_format_and_reply_roundtrip(){
        let d=normalize("😀 тест",&json!({"entities":[{"offset":3,"length":4,"type":{"@type":"textEntityTypeBold"}}]}),Some(123));
        assert_eq!(parse_remote(&request(&d)),Some(d));
        assert!(request(&empty()).is_null());
        assert!(parse_remote(&json!({"content":{"@type":"draftMessageContentRichMessage"}})).is_none());
    }
}
