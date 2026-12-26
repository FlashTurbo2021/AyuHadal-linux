//! Portable validation for server-backed history events and selections.
use serde_json::Value;
pub fn number(v:&Value)->i64 {v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
#[derive(Clone,Copy,Debug,Default)]
pub struct Counts{pub mentions:u32,pub reactions:u32}
fn count(v:&Value)->u32{number(v).clamp(0,i64::from(u32::MAX)) as u32}
impl Counts {
    pub fn from(v:&Value)->Self{Self{mentions:count(&v["unread_mention_count"]),reactions:count(&v["unread_reaction_count"])}}
    pub fn any(self)->bool{self.mentions>0||self.reactions>0}
    pub fn update(&mut self,v:&Value)->bool{
        match v["@type"].as_str().unwrap_or_default(){
            "updateMessageMentionRead"|"updateChatUnreadMentionCount"=>self.mentions=count(&v["unread_mention_count"]),
            "updateMessageUnreadReactions"|"updateChatUnreadReactionCount"=>self.reactions=count(&v["unread_reaction_count"]),
            _=>return false
        }true
    }
    pub fn caption(self)->String{
        let mut s=String::new();
        if self.mentions>0{s.push('@');}
        if self.reactions>0{s.push('♥');}
        s
    }
}
pub fn sorted_ids(ids:&[i64])->Option<Vec<i64>>{
    if ids.is_empty() || ids.len()>100 || ids.iter().any(|id|*id<=0){return None}
    let mut ids=ids.to_vec();ids.sort_unstable();ids.dedup();Some(ids)
}
fn topic_matches(msg:&Value,topic:i32)->bool{
    topic==0 || msg["topic_id"].is_null() ||
        msg["topic_id"]["@type"]=="messageTopicForum" && number(&msg["topic_id"]["forum_topic_id"])==i64::from(topic)
}
pub fn verified_row(row: &Value, chat: i64, topic: i32, id: i64) -> bool {
    row["@type"] == "message" && number(&row["chat_id"]) == chat && number(&row["id"]) == id
        && row["sending_state"].is_null() && topic_matches(row, topic)
}
/// getMessages preserves request order and uses null for missing messages.
pub fn verified_rows<'a>(v:&'a Value,chat:i64,topic:i32,ids:&[i64])->Option<&'a [Value]>{
    if v["@type"]!="messages"{return None}
    let rows=v["messages"].as_array()?;
    if rows.len()!=ids.len(){return None}
    for (row,&id) in rows.iter().zip(ids){
        if !verified_row(row,chat,topic,id) { return None; }
    }
    Some(rows)
}
/// Result is positional. Null means failure for that ID, not success.
pub fn failed_forwards(v:&Value,target:i64,ids:&[i64])->Option<Vec<i64>>{
    if v["@type"]!="messages"{return None}
    let rows=v["messages"].as_array()?;
    if rows.len()!=ids.len(){return None}
    let mut failed=Vec::new();
    for (row,&id) in rows.iter().zip(ids){
        if row.is_null(){failed.push(id)}
        else if row["@type"]!="message" || number(&row["chat_id"])!=target || number(&row["id"])<=0 {return None}
    }
    Some(failed)
}
pub fn unread_page(v:&Value,chat:i64,topic:i32,oldest:Option<i64>)->Option<(Option<i64>,i64)>{
    if v["@type"]!="foundChatMessages"{return None}
    let rows=v["messages"].as_array()?;
    let mut best=oldest;
    for msg in rows{
        let id=number(&msg["id"]);
        if msg["@type"]!="message" || number(&msg["chat_id"])!=chat || id<=0 || !topic_matches(msg,topic){continue}
        best=Some(best.map_or(id,|old|old.min(id)));
    }
    Some((best,number(&v["next_from_message_id"])))
}
#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn counts_follow_exact_updates(){
        let mut c=Counts::from(&json!({"unread_mention_count":3,"unread_reaction_count":2}));
        assert_eq!(c.caption(),"@♥");
        c.update(&json!({"@type":"updateMessageMentionRead","unread_mention_count":0}));
        assert_eq!(c.mentions,0);assert_eq!(c.reactions,2);
        c.update(&json!({"@type":"updateMessageUnreadReactions","unread_reaction_count":-5}));assert!(!c.any());
    }
    fn msg(id:i64,chat:i64)->Value{json!({"@type":"message","id":id,"chat_id":chat})}
    #[test]fn verify_ids_topics_and_nulls(){
        assert_eq!(sorted_ids(&[20,1,1]),Some(vec![1,20]));
        assert!(sorted_ids(&[-1]).is_none());assert!(sorted_ids(&[1;101]).is_none());
        let v=|a,b|json!({"@type":"messages","messages":[a,b]});
        assert!(verified_rows(&v(msg(1,2),msg(20,2)),2,0,&[1,20]).is_some());
        assert!(verified_rows(&v(msg(1,2),Value::Null),2,0,&[1,20]).is_none());
        assert!(verified_rows(&v(msg(1,2),msg(20,3)),2,0,&[1,20]).is_none());
        assert!(verified_rows(&v(msg(20,2),msg(1,2)),2,0,&[1,20]).is_none());
        let mut wrong=msg(20,2);wrong["topic_id"]=json!({"@type":"messageTopicForum","forum_topic_id":4});
        assert!(verified_rows(&v(msg(1,2),wrong),2,3,&[1,20]).is_none());
    }
    #[test]fn forwards_only_failed_ids_can_be_retried(){
        let v=json!({"@type":"messages","messages":[msg(100,50),null,msg(101,50)]});
        assert_eq!(failed_forwards(&v,50,&[1,2,3]),Some(vec![2]));
        assert!(failed_forwards(&v,51,&[1,2,3]).is_none());
        assert!(failed_forwards(&v,50,&[1,2]).is_none());
    }
    #[test]fn chooses_oldest_across_pages_ignoring_wrong_chat_or_topic(){
        let a=json!({"@type":"foundChatMessages","messages":[msg(8,3),msg(6,3),msg(1,4)],"next_from_message_id":5});
        let (best,next)=unread_page(&a,3,0,None).unwrap();assert_eq!((best,next),(Some(6),5));
        let b=json!({"@type":"foundChatMessages","messages":[msg(4,3),msg(2,3)],"next_from_message_id":0});
        assert_eq!(unread_page(&b,3,0,best),Some((Some(2),0)));
        assert!(unread_page(&json!({"@type":"error"}),3,0,None).is_none());
    }
}
