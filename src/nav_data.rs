//! Pure loaded-history scrolling, view trails, and palette matching.
//! Telegram does not publish a trustworthy global pixel height; the thumb's
//! proportion measures exactly the loaded visual slice, with explicit more
//! markers at either end. Offset zero is the bottom of that slice.
use serde_json::{json,Value};
use std::collections::{BTreeMap,VecDeque};
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]pub struct Range{pub top:i32,pub bottom:i32,pub max:i32,pub offset:i32,pub older:bool,pub newer:bool}
impl Range{
    pub fn new(top:i32,bottom:i32,max:i32,offset:i32,older:bool,newer:bool)->Self{let max=max.max(0);Self{top,bottom:bottom.max(top),max,offset:offset.clamp(0,max),older,newer}}
    pub fn height(self)->i32{self.bottom-self.top}
    pub fn page(self)->i32{(self.height()*85/100).max(40)}
    /// Min thumb is a physical grab target, not a fabricated total.
    pub fn thumb(self,min:i32)->(i32,i32){let h=self.height();if h<=0{return(self.top,0)}if self.max==0{return(self.top,h)}let size=((i64::from(h)*i64::from(h)/(i64::from(h)+i64::from(self.max)))as i32).clamp(min.max(1).min(h),h);let travel=h-size;let up=(i64::from(self.offset)*i64::from(travel)+i64::from(self.max)/2)/i64::from(self.max);(self.bottom-size-up as i32,size)}
    pub fn drag(self,pointer:i32,grab:i32,min:i32)->i32{let (_,size)=self.thumb(min);let travel=self.height()-size;if travel<=0||self.max==0{return self.offset}let at=(pointer-grab).clamp(self.top,self.bottom-size);let up=self.bottom-size-at;((i64::from(up)*i64::from(self.max)+i64::from(travel)/2)/i64::from(travel))as i32}
    pub fn track(self,pointer:i32,min:i32)->i32{let (top,h)=self.thumb(min);if pointer<top{self.offset.saturating_add(self.page()).min(self.max)}else if pointer>=top+h{self.offset.saturating_sub(self.page()).max(0)}else{self.offset}}
    pub fn show_latest(self)->bool{self.newer||self.offset>12}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum PageIntent{Edge(bool),Projected(bool)}
pub fn scroll_intent(range:Range,previous:i32,requested:i32,edge:bool)->Option<PageIntent>{
 let old=previous.clamp(0,range.max);let next=requested.clamp(0,range.max);
 if edge&&next==0&&requested<=previous&&range.newer{return Some(PageIntent::Edge(true))}
 if edge&&next==range.max&&requested>=previous&&range.older{return Some(PageIntent::Edge(false))}
 if next>old{Some(PageIntent::Projected(false))}else if next<old{Some(PageIntent::Projected(true))}else{None}
}
#[test]fn deferred_scroll_uses_exact_geometry(){let r=Range::new(100,500,1200,1200,true,true);assert_eq!(scroll_intent(r,0,2_000_000,true),Some(PageIntent::Edge(false)));assert_eq!(scroll_intent(r,900,1100,true),Some(PageIntent::Projected(false)));assert_eq!(scroll_intent(r,1200,-1,true),Some(PageIntent::Edge(true)));}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub struct AnchorRow{pub id:i64,pub top:i32,pub size:i32}
/// Match the oldest actually intersecting visual message, including a long
/// message whose top is off-screen. Distances (`top`) use bottom-origin layout.
pub fn anchor_at(rows:&[AnchorRow],origin:i32,viewport_top:i32,viewport_bottom:i32,offset:i32)->Option<(i64,i32)>{let base=origin.saturating_add(offset);let end=rows.partition_point(|r|r.top.saturating_sub(r.size)<base.saturating_sub(viewport_top));rows[..end].iter().rev().take_while(|r|r.top>base.saturating_sub(viewport_bottom)).find_map(|r|{let y=base.saturating_sub(r.top);(r.id>0&&y<viewport_bottom&&y.saturating_add(r.size)>viewport_top).then_some((r.id,y))})}
/// Trim a contiguous page without losing the currently visible anchor. Returns
/// start/end indices and retained-more markers. No guess at absent IDs.
pub fn keep_window(len:usize,limit:usize,forward:bool,anchor:Option<usize>)->(usize,usize){if len<=limit{return(0,len)}let last=len-limit;let preferred=if forward{last}else{0};let start=anchor.filter(|i|*i<len).map_or(preferred,|i|preferred.clamp(i.saturating_add(1).saturating_sub(limit),i.min(last)));(start,start+limit)}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]pub struct Key{pub chat:i64,pub topic:i32}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub struct View{pub key:Key,pub row:i64,pub y:i32,pub offset:i32,pub latest:bool}
impl View{pub fn latest(key:Key)->Self{Self{key,row:0,y:0,offset:0,latest:true}}pub fn anchor(self)->Option<(i64,i32)>{(self.row>0&&!self.latest).then_some((self.row,self.y))}pub fn equivalent(self,other:Self)->bool{self.key==other.key&&if self.latest&&other.latest{true}else{self.latest==other.latest&&self.row==other.row&&(self.y-other.y).abs()<=3&&(self.offset-other.offset).abs()<=3}}}
const TRAIL:usize=64;
const POSITIONS:usize=128;
const RECENT:usize=32;
#[derive(Clone,Debug,Default)]pub struct Trail{pub back:VecDeque<View>,pub forward:VecDeque<View>,pub recent:VecDeque<View>,positions:BTreeMap<Key,View>,order:VecDeque<Key>}
fn bounded_push(q:&mut VecDeque<View>,v:View){if q.back().is_some_and(|x|x.equivalent(v)){return}q.push_back(v);while q.len()>TRAIL{q.pop_front();}}
impl Trail{
    pub fn remember(&mut self,v:View){bounded_push(&mut self.back,v);self.forward.clear();self.visit(v);}
    pub fn visit(&mut self,v:View){self.positions.insert(v.key,v);self.order.retain(|k|*k!=v.key);self.order.push_back(v.key);while self.order.len()>POSITIONS{if let Some(k)=self.order.pop_front(){self.positions.remove(&k);}}self.recent.retain(|x|x.key!=v.key);self.recent.push_front(v);self.recent.truncate(RECENT);}
    pub fn saved(&self,key:Key)->Option<View>{self.positions.get(&key).copied()}
    pub fn step(&mut self,current:View,forward:bool)->Option<View>{let (from,to)=if forward{(&mut self.forward,&mut self.back)}else{(&mut self.back,&mut self.forward)};while let Some(dest)=from.pop_back(){if !dest.equivalent(current){bounded_push(to,current);return Some(dest)}}None}
    pub fn failed_step(&mut self,current:View,forward:bool){let q=if forward{&mut self.back}else{&mut self.forward};if q.back().is_some_and(|v|v.equivalent(current)){q.pop_back();}}
    pub fn remove_chat(&mut self,chat:i64){self.positions.retain(|k,_|k.chat!=chat);self.order.retain(|k|k.chat!=chat);self.back.retain(|v|v.key.chat!=chat);self.forward.retain(|v|v.key.chat!=chat);self.recent.retain(|v|v.key.chat!=chat);}
    pub(crate) fn scope_keys(&self,out:&mut std::collections::BTreeSet<i32>){
        out.extend(self.positions.keys().map(|k|k.topic).chain(self.back.iter().chain(self.forward.iter()).chain(self.recent.iter()).map(|v|v.key.topic)).filter(|n|*n<0));
    }
    /// Persist positions, not cached messages or a stale cross-session stack.
    pub fn packet(&self)->Value{json!({"version":1,"views":self.order.iter().filter_map(|k|self.positions.get(k)).map(|v|json!({"chat":v.key.chat,"topic":v.key.topic,"row":v.row,"y":v.y,"offset":v.offset,"latest":v.latest})).collect::<Vec<_>>()})}
    pub fn load(v:&Value)->Self{let mut out=Self::default();if v["version"]!=1{return out}for r in v["views"].as_array().into_iter().flatten().take(POSITIONS){let Some(chat)=r["chat"].as_i64().filter(|n|*n!=0&&!crate::secret_data::is_secret(*n))else{continue};let Some(topic)=r["topic"].as_i64().and_then(|n|i32::try_from(n).ok())else{continue};let latest=r["latest"]==true;let row=r["row"].as_i64().unwrap_or(0).max(0);let y=r["y"].as_i64().unwrap_or(0).clamp(-100_000,100_000)as i32;let offset=r["offset"].as_i64().unwrap_or(0).clamp(0,2_000_000)as i32;out.visit(if latest{View::latest(Key{chat,topic})}else{View{key:Key{chat,topic},row,y,offset,latest:false}});}out}
}
/// Ranking for the local command palette. All words must match a visible title
/// or detail; starts-with and exact prefix are preferred. No query is sent.
#[derive(Default)]pub struct PreparedQuery{words:Vec<String>}
impl PreparedQuery{
 pub fn new(raw:&str)->Self{Self{words:raw.trim().to_lowercase().split_whitespace().map(str::to_owned).collect()}}
 pub fn empty(&self)->bool{self.words.is_empty()}
 pub fn score_folded(&self,title:&str,detail:&str)->Option<i32>{score_words(title,detail,self.words.iter().map(String::as_str))}
}
fn score_words<'a>(title:&str,detail:&str,words:impl Iterator<Item=&'a str>)->Option<i32>{let mut score=0i32;for word in words{if title==word{score=score.saturating_add(100)}else if title.starts_with(word){score=score.saturating_add(50)}else if title.contains(word){score=score.saturating_add(24)}else if detail.contains(word){score=score.saturating_add(8)}else{return None}}Some(score)}
// Compatibility for callers without a prepared query. Do not introduce a
// per-row word allocation in other existing search surfaces.
pub fn score(title:&str,detail:&str,query:&str)->Option<i32>{let q=query.trim().to_lowercase();if q.is_empty(){return Some(0)}score_words(&title.to_lowercase(),&detail.to_lowercase(),q.split_whitespace())}
#[cfg(test)]mod tests{use super::*;
 #[test]fn proportional_thumb_and_inverse_drag(){let a=Range::new(100,500,1200,0,true,false);assert_eq!(a.thumb(24),(400,100));let b=Range::new(100,500,1200,1200,true,true);assert_eq!(b.thumb(24),(100,100));assert_eq!(a.drag(110,10,24),1200);assert_eq!(a.drag(410,10,24),0);assert_eq!(a.drag(260,10,24),600);assert_eq!(a.track(110,24),340);assert_eq!(b.track(480,24),860);assert_eq!(Range::new(100,500,0,13,true,true).thumb(24),(100,400));}
 #[test]fn long_row_and_page_trim_preserve_visible_anchor(){let rows=[AnchorRow{id:3,top:80,size:70},AnchorRow{id:2,top:2000,size:1900},AnchorRow{id:1,top:2070,size:60}];assert_eq!(anchor_at(&rows,500,100,520,800),Some((2,-700)));assert_eq!(keep_window(180,135,false,Some(160)),(26,161));assert_eq!(keep_window(180,135,true,Some(5)),(5,140));}
 #[test]fn back_forward_and_normal_navigation_clear_future(){let a=View::latest(Key{chat:1,topic:0});let b=View{key:Key{chat:1,topic:7},row:8,y:110,offset:200,latest:false};let c=View::latest(Key{chat:2,topic:0});let mut t=Trail::default();t.remember(a);t.remember(b);assert_eq!(t.step(c,false),Some(b));assert_eq!(t.step(b,true),Some(c));assert_eq!(t.step(c,false),Some(b));t.remember(b);assert!(t.forward.is_empty());assert_eq!(t.saved(b.key),Some(b));let u=Trail::load(&t.packet());assert_eq!(u.saved(b.key),Some(b));assert!(u.back.is_empty());}
 #[test]fn palette_requires_all_words_and_prefers_title(){assert!(score("Последние загрузки","Файлы","посл загр").unwrap()>score("История","посл загр","посл загр").unwrap());assert!(score("Настройки","Оформление","чат звук").is_none());}
}
