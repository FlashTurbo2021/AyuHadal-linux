//! Cached local tab search. Only the next page is ranked/materialized; an
//! exact route key excludes prior local/remote results on continuation.
use crate::nav_data::PreparedQuery;
use std::{borrow::Cow,cmp::Reverse,collections::{BinaryHeap,HashMap,HashSet}};
pub(super) const PAGE:usize=150;
const CACHE_LIMIT:usize=32_768;
pub(super) type Key=(i64,i32);
#[derive(Default)]
pub(super) struct Cache{entries:HashMap<Key,Label>,epoch:u64,#[cfg(test)]folds:usize}
struct Label{chat:String,topic:Option<String>,folded:String,seen:u64}
impl Cache{
 fn begin(&mut self){self.epoch=self.epoch.wrapping_add(1);if self.epoch==0{self.entries.clear();}}
 fn folded<'a>(&'a mut self,c:&Candidate<'_>)->Cow<'a,str>{
    use std::collections::hash_map::Entry;
    let admit=self.entries.len()<CACHE_LIMIT;let entry=self.entries.entry(c.key);
    let e=match entry{Entry::Occupied(e)=>e.into_mut(),Entry::Vacant(e) if admit=>e.insert(Label{chat:String::new(),topic:None,folded:String::new(),seen:0}),Entry::Vacant(_)=>{#[cfg(test)]{self.folds+=1;}return Cow::Owned(fold(c))}};
    if e.chat!=c.chat||e.topic.as_deref()!=c.topic||e.seen==0{
        e.chat=c.chat.to_owned();e.topic=c.topic.map(str::to_owned);e.folded=fold(c);
        #[cfg(test)]{self.folds+=1;}
    }
    e.seen=self.epoch;Cow::Borrowed(&e.folded)
 }
 fn touch(&mut self,key:Key){if let Some(e)=self.entries.get_mut(&key){e.seen=self.epoch;}}
 fn finish(&mut self){let epoch=self.epoch;self.entries.retain(|_,e|e.seen==epoch);}
}
fn fold(c:&Candidate<'_>)->String{let mut out=c.chat.to_lowercase();if let Some(t)=c.topic{out.push_str(" · ");out.push_str(&t.to_lowercase());}out}
#[derive(Clone,Copy)]
pub(super) struct Candidate<'a>{pub key:Key,pub chat:&'a str,pub topic:Option<&'a str>,pub date:i64,pub opened:bool,pub current:bool,pub chat_idx:usize,pub topic_idx:Option<usize>}
pub(super) fn detail(topic:bool,opened:bool)->&'static str{match (topic,opened){(true,true)=>"Тема · уже во вкладках",(true,false)=>"Тема",(false,true)=>"Уже во вкладках · все темы",(false,false)=>"Диалог"}}
fn folded_detail(topic:bool,opened:bool)->&'static str{match (topic,opened){(true,true)=>"тема · уже во вкладках",(true,false)=>"тема",(false,true)=>"уже во вкладках · все темы",(false,false)=>"диалог"}}
#[derive(Debug,Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
pub(super) struct Hit{rank:(i32,bool,bool,i64,Reverse<usize>),pub key:Key,pub chat_idx:usize,pub topic_idx:Option<usize>}
/// O(candidates * log(page_size)), only top page owns rankings. Each visible
/// title is case-folded once until that exact source string changes. Empty
/// query needs no title folding; current and existing tabs remain reachable
/// even if their last activity is old.
pub(super) fn page<'a>(cache:&mut Cache,q:&PreparedQuery,candidates:impl Iterator<Item=Candidate<'a>>,excluded:&HashSet<Key>,limit:usize)->(Vec<Hit>,bool){
 let mut heap:BinaryHeap<Reverse<Hit>>=BinaryHeap::with_capacity(limit);
 if !q.empty(){cache.begin();}
 let mut count=0usize;
 for (order,c) in candidates.enumerate(){
    if excluded.contains(&c.key){if !q.empty(){cache.touch(c.key);}continue}
    let score=if q.empty(){Some(0)}else{q.score_folded(&cache.folded(&c),folded_detail(c.topic.is_some(),c.opened))};
    let Some(score)=score else{continue};count=count.saturating_add(1);
    let hit=Hit{rank:(score,q.empty()&&c.current,q.empty()&&c.opened,c.date,Reverse(order)),key:c.key,chat_idx:c.chat_idx,topic_idx:c.topic_idx};
    if heap.len()<limit{heap.push(Reverse(hit));}
    else if heap.peek().is_some_and(|worst|hit>worst.0){heap.pop();heap.push(Reverse(hit));}
 }
 if !q.empty(){cache.finish();}
 let mut result=heap.into_iter().map(|Reverse(hit)|hit).collect::<Vec<_>>();result.sort_unstable_by_key(|r|Reverse(r.rank));
 (result,count>limit)
}
#[cfg(test)]mod tests{
 use super::*;
 fn sample<'a>(id:i64,title:&'a str,topic:Option<&'a str>,opened:bool)->Candidate<'a>{Candidate{key:(id,if topic.is_some(){7}else{0}),chat:title,topic,date:id,opened,current:id==1,chat_idx:id as usize,topic_idx:topic.map(|_|0)}}
 #[test]fn stable_top_pages_and_cache_mutations(){
    let mut c=Cache::default();let mut excluded=HashSet::new();
    let data=[sample(1,"Архив",None,true),sample(2,"Канал",Some("Рабочий"),false),sample(3,"Другой",Some("Рабочий"),true),sample(4,"Рабочий",None,false)];
    let q=PreparedQuery::new("РАБОЧИЙ");let (r,more)=page(&mut c,&q,data.into_iter(),&excluded,2);assert!(more);assert_eq!(r.iter().map(|x|x.key).collect::<Vec<_>>(),vec![(4,0),(3,7)]);assert_eq!(c.folds,4);
    excluded.extend(r.iter().map(|r|r.key));let (r,more)=page(&mut c,&q,data.into_iter(),&excluded,2);assert!(!more);assert_eq!(r[0].key,(2,7));assert_eq!(c.folds,4);
    let mut changed=data;changed[1].topic=Some("Личный");let (r,_)=page(&mut c,&PreparedQuery::new("личный"),changed.into_iter(),&HashSet::new(),2);assert_eq!(r[0].key,(2,7));assert_eq!(c.folds,5);
    let (r,_)=page(&mut c,&PreparedQuery::new(""),data.into_iter(),&HashSet::new(),1);assert_eq!(r[0].key,(1,0));assert_eq!(c.folds,5);
 }
 #[test]fn large_local_search_only_folds_once_and_ranks_bounded_page(){
    let names=(0..10000).map(|i|format!("Чат {i} рабочая встреча")).collect::<Vec<_>>();
    let candidates=||names.iter().enumerate().map(|(i,name)|sample(i as i64+1,name,Some("Тема"),i%1000==0));
    let mut cache=Cache::default();let empty=HashSet::new();
    let (first,more)=page(&mut cache,&PreparedQuery::new("раб"),candidates(),&empty,PAGE);assert_eq!(first.len(),PAGE);assert!(more);assert_eq!(cache.folds,10000);
    let (next,_)=page(&mut cache,&PreparedQuery::new("рабочая"),candidates(),&empty,PAGE);assert_eq!(next.len(),PAGE);assert_eq!(cache.folds,10000);
    let excluded=next.iter().map(|r|r.key).collect::<HashSet<_>>();let (next,_)=page(&mut cache,&PreparedQuery::new("рабочая"),candidates(),&excluded,PAGE);assert!(next.iter().all(|r|!excluded.contains(&r.key)));assert_eq!(cache.folds,10000);
 }
}
