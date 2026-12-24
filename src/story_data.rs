use serde_json::{Value,json};
fn n(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub struct Key{pub chat:i64,pub id:i32}
#[derive(Clone,Debug,Eq,PartialEq)]pub struct Info{pub id:i32,pub date:i64,pub close_friends:bool,pub live:bool}
#[derive(Clone,Debug,Eq,PartialEq)]pub struct Active{pub chat:i64,pub archive:bool,pub order:i64,pub max_read:i32,pub stories:Vec<Info>}
impl Active{
    pub fn parse(v:&Value)->Option<Self>{
        if v["@type"]!="chatActiveStories"{return None}
        let chat=n(&v["chat_id"]);if chat==0{return None}
        let mut seen=std::collections::BTreeSet::new();
        let stories=v["stories"].as_array()?.iter().take(1000).filter_map(|s|{
            let id=i32::try_from(n(&s["story_id"])).ok().filter(|i|*i>0)?;if !seen.insert(id){return None}
            Some(Info{id,date:n(&s["date"]),close_friends:s["is_for_close_friends"]==true,live:s["is_live"]==true})
        }).collect();
        Some(Self{chat,archive:v["list"]["@type"]=="storyListArchive",order:n(&v["order"]),max_read:i32::try_from(n(&v["max_read_story_id"])).unwrap_or(0),stories})
    }
    pub fn contains(&self,key:Key)->bool{self.chat==key.chat&&self.stories.iter().any(|s|s.id==key.id)}
    pub fn adjacent(&self,key:Key,next:bool)->Option<Key>{
        if self.chat!=key.chat{return None}let i=self.stories.iter().position(|s|s.id==key.id)?;
        let at=if next{i.checked_add(1)?}else{i.checked_sub(1)?};Some(Key{chat:key.chat,id:self.stories.get(at)?.id})
    }
}
pub fn authorized(story:&Value,key:Key,active:&Active,me:i64)->bool{
    active.contains(key)&&story["@type"]=="story"&&n(&story["poster_chat_id"])==key.chat&&n(&story["id"])==key.id as i64
        &&story["is_being_posted"]!=true&&(story["is_visible_only_for_self"]!=true||key.chat==me)
}
pub fn identity(story:&Value)->Value{
    let c=&story["content"];let kind=c["@type"].as_str().unwrap_or("");
    let ids:Vec<i64>=match kind{"storyContentPhoto"=>c["photo"]["sizes"].as_array().into_iter().flatten().map(|v|n(&v["photo"]["id"])).collect(),
        "storyContentVideo"=>vec![n(&c["video"]["video"]["id"]),n(&c["alternative_video"]["video"]["id"])],_=>vec![]};
    json!({"kind":kind,"ids":ids,"can_forward":story["can_be_forwarded"],"self_only":story["is_visible_only_for_self"],"caption":story["caption"],"privacy":story["privacy_settings"]})
}
#[cfg(test)]mod tests{use super::*;#[test]fn only_current_active_and_authorized_scope(){
    let a=Active::parse(&json!({"@type":"chatActiveStories","chat_id":2,"list":{"@type":"storyListMain"},"stories":[{"story_id":7},{"story_id":9}]})).unwrap();
    let k=Key{chat:2,id:7};let v=json!({"@type":"story","id":7,"poster_chat_id":2,"can_be_forwarded":false});
    assert!(authorized(&v,k,&a,1));assert_eq!(a.adjacent(k,true),Some(Key{chat:2,id:9}));assert!(a.adjacent(k,false).is_none());
    assert!(!authorized(&v,Key{chat:2,id:3},&a,1));let mut v=v;v["is_visible_only_for_self"]=json!(true);assert!(!authorized(&v,k,&a,1));
}}
