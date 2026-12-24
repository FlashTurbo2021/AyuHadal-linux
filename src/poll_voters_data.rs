use serde_json::Value;
use std::collections::BTreeSet;
fn n(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn allowed(p:&Value)->bool{p["@type"]=="poll"&&p["is_anonymous"]==false&&p["can_get_voters"]==true&&p["can_see_results"]==true}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Voter{pub chat:bool,pub id:i64,pub date:i64}
#[derive(Default)]
pub struct Pages{pub rows:Vec<Voter>,pub offset:i32,pub total:i32,pub finished:bool,seen:BTreeSet<(bool,i64)>}
impl Pages{
    pub fn append(&mut self,v:&Value)->bool{
        if v["@type"]!="pollVoters"{return false}
        let Some(raw)=v["voters"].as_array().filter(|a|a.len()<=50)else{return false};
        let total=n(&v["total_count"]).clamp(0,i32::MAX as i64)as i32;
        if self.offset>0&&total!=self.total{return false}
        for r in raw{let s=&r["voter_id"];let(chat,id)=match s["@type"].as_str(){
            Some("messageSenderUser")=>(false,n(&s["user_id"])),Some("messageSenderChat")=>(true,n(&s["chat_id"])),_=>continue};
            if id!=0&&(chat||id>0)&&self.seen.insert((chat,id)){self.rows.push(Voter{chat,id,date:n(&r["date"])});}
        }
        self.total=total;self.offset=self.offset.saturating_add(raw.len()as i32);
        self.finished=raw.is_empty()||self.offset>=total||self.offset>=5000;true
    }
}
#[cfg(test)]mod tests{
    use super::*;use serde_json::json;
    #[test]fn short_pages_continue_and_duplicate_does_not_shift_offset(){
        let mut p=Pages::default();let a=json!({"@type":"pollVoters","total_count":4,"voters":[{"voter_id":{"@type":"messageSenderUser","user_id":1},"date":1}]});
        assert!(p.append(&a));assert_eq!(p.offset,1);assert!(!p.finished);
        assert!(p.append(&a));assert_eq!(p.rows.len(),1);assert_eq!(p.offset,2);
        assert!(!p.append(&json!({"@type":"pollVoters","total_count":3,"voters":[]})));
        assert!(p.append(&json!({"@type":"pollVoters","total_count":4,"voters":[{"voter_id":{"@type":"messageSenderChat","chat_id":-2},"date":2},{"voter_id":{"@type":"messageSenderUser","user_id":3}}]})));
        assert!(p.finished);assert_eq!(p.rows.len(),3);
        assert!(!allowed(&json!({"@type":"poll","is_anonymous":true,"can_get_voters":true,"can_see_results":true})));
    }
}
