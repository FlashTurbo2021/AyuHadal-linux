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
        let list=v["list"]["@type"].as_str();
        let order=if matches!(list,Some("storyListMain"|"storyListArchive")){n(&v["order"])}else{0};
        Some(Self{chat,archive:list==Some("storyListArchive"),order,max_read:i32::try_from(n(&v["max_read_story_id"])).unwrap_or(0),stories})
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
/// Keep a compact author index. Full story metadata is only needed for the
/// current viewer, never for every author in the main list and archive.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Author{
    pub chat:i64,
    pub total:usize,
    pub unread:usize,
    pub added:u64,
    archive:bool,
    order:i64,
}

#[derive(Default)]
pub struct Catalog{
    authors:std::collections::BTreeMap<i64,Author>,
    order:[std::collections::BTreeSet<(i64,i64)>;2],
    revision:u64,
}
impl Catalog{
    pub fn revision(&self)->u64{self.revision}
    pub fn has(&self,archive:bool)->bool{!self.order[archive as usize].is_empty()}
    pub fn update(&mut self,a:&Active){
        let old=self.authors.remove(&a.chat);
        if let Some(old)=old{self.order[old.archive as usize].remove(&(old.order,old.chat));}
        if a.order<=0||a.stories.is_empty(){return}
        let added=if let Some(old)=old.filter(|r|r.archive==a.archive){old.added}
            else{self.revision=self.revision.saturating_add(1);self.revision};
        self.order[a.archive as usize].insert((a.order,a.chat));
        self.authors.insert(a.chat,Author{chat:a.chat,total:a.stories.len(),
            unread:a.stories.iter().filter(|v|v.id>a.max_read).count(),added,archive:a.archive,order:a.order});
    }
    pub fn list(&self,archive:bool)->Vec<Author>{
        self.order[archive as usize].iter().rev().filter_map(|(_,id)|self.authors.get(id).copied()).collect()
    }
}

pub const PAGE:usize=64;

#[cfg(test)]
mod index_tests{
    use super::*;
    fn author(chat:i64,archive:bool)->Active{
        Active{chat,archive,order:10000-chat,max_read:if chat%2==0{0}else{3},
            stories:vec![Info{id:3,date:0,close_friends:false,live:false}]}
    }
    #[test]fn all_2050_authors_are_reachable_in_their_own_list(){
        let mut catalog=Catalog::default();
        for id in 1..=2048{catalog.update(&author(id,false));}
        let revision=catalog.revision();
        catalog.update(&author(2049,false));catalog.update(&author(2050,false));
        catalog.update(&author(9_000,true));
        let list=catalog.list(false);
        assert_eq!(list.len(),2050);
        let mut cursor=Cursor::default();
        let all=cursor.matches(&list,|_|panic!("empty query should not allocate names"));
        let slot=cursor.jump_to(&list,&all,Some(revision));
        let last=cursor.range(all.len());
        assert_eq!(slot,0);assert_eq!(last,2048..2050);
        assert_eq!(list[all[last.start]].chat,2049);
        assert_eq!(list[all[last.end-1]].chat,2050);
        cursor.change_filter(String::new(),true);
        let unread=cursor.matches(&list,|_|unreachable!());
        assert_eq!(unread.len(),1025);
        let focus=cursor.jump_to(&list,&unread,Some(revision));
        assert_eq!(list[unread[cursor.first+focus]].chat,2050);
        cursor.change_filter("Автор 2049".into(),false);
        let matches=cursor.matches(&list,|id|format!("АВТОР {id}"));
        assert_eq!(matches,[2048]);assert_eq!(cursor.first,0);
        assert_eq!(catalog.list(true)[0].chat,9000);
        catalog.update(&author(2050,true));
        assert_eq!(catalog.list(false).len(),2049);
        assert_eq!(catalog.list(true).len(),2);
    }
    #[test]fn cancellation_never_grants_a_story_view(){
        let mut consent=Consent::default();
        assert!(!consent.permits("a",10,true));
        assert!(!consent.confirm("a".into(),10,false));
        assert!(!consent.permits("a",10,true));
        assert!(consent.permits("a",10,false));
        assert!(consent.confirm("a".into(),10,true));
        assert!(consent.permits("a",10,true));
        assert!(!consent.permits("b",10,true));
        assert!(!consent.permits("a",11,true));
    }
}
#[derive(Clone,Default)]
pub struct Cursor{
    pub query:String,
    pub unread:bool,
    pub first:usize,
    pub selected:Option<i64>,
}
impl Cursor{
    pub fn range(&mut self,total:usize)->std::ops::Range<usize>{
        self.first=self.first.min(total.saturating_sub(1))/PAGE*PAGE;
        self.first..(self.first+PAGE).min(total)
    }
    pub fn jump_to(&mut self,rows:&[Author],matches:&[usize],after:Option<u64>)->usize{
        let at=after.and_then(|revision|matches.iter().position(|&i|rows[i].added>revision))
            .or_else(||self.selected.and_then(|id|matches.iter().position(|&i|rows[i].chat==id)));
        if let Some(i)=at{self.first=i;}
        let range=self.range(matches.len());
        at.unwrap_or(range.start)-range.start
    }
    pub fn change_filter(&mut self,query:String,unread:bool){
        if self.query!=query||self.unread!=unread{
            self.first=0;self.selected=None;self.query=query;self.unread=unread;
        }
    }
    pub fn matches(&self,rows:&[Author],title:impl Fn(i64)->String)->Vec<usize>{
        let query=self.query.trim().to_lowercase();
        rows.iter().enumerate().filter(|(_,r)|!self.unread||r.unread>0)
            .filter(|(_,r)|query.is_empty()||title(r.chat).to_lowercase().contains(&query))
            .map(|(i,_)|i).collect()
    }
}

/// Acknowledgement is local to this author and this viewing sequence.
#[derive(Default)]
pub struct Consent(Option<(String,i64)>);
impl Consent{
    pub fn permits(&self,profile:&str,chat:i64,hidden:bool)->bool{
        !hidden||self.0.as_ref().is_some_and(|(p,c)|p==profile&&*c==chat)
    }
    pub fn confirm(&mut self,profile:String,chat:i64,accepted:bool)->bool{
        self.0=accepted.then_some((profile,chat));accepted
    }
}

#[cfg(test)]mod tests{use super::*;#[test]fn only_current_active_and_authorized_scope(){
    let a=Active::parse(&json!({"@type":"chatActiveStories","chat_id":2,"list":{"@type":"storyListMain"},"stories":[{"story_id":7},{"story_id":9}]})).unwrap();
    let k=Key{chat:2,id:7};let v=json!({"@type":"story","id":7,"poster_chat_id":2,"can_be_forwarded":false});
    assert!(authorized(&v,k,&a,1));assert_eq!(a.adjacent(k,true),Some(Key{chat:2,id:9}));assert!(a.adjacent(k,false).is_none());
    assert!(!authorized(&v,Key{chat:2,id:3},&a,1));let mut v=v;v["is_visible_only_for_self"]=json!(true);assert!(!authorized(&v,k,&a,1));
}}
