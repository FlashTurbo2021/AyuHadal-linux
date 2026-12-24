//! Profile-local ordered chat destinations; never stores messages, names or drafts.
use serde_json::{json,Value};
pub const LIMIT:usize=12;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Key{pub chat:i64,pub topic:i32}
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct Tabs{pub rows:Vec<Key>}
impl Tabs{
    pub fn add(&mut self,key:Key)->bool{if key.chat==0||crate::secret_data::is_secret(key.chat){return false}if self.rows.contains(&key){return true}if self.rows.len()>=LIMIT{return false}self.rows.push(key);true}
    pub fn remove(&mut self,key:Key)->bool{let Some(i)=self.rows.iter().position(|k|*k==key)else{return false};self.rows.remove(i);true}
    pub fn neighbor(&self,key:Key)->Option<Key>{let i=self.rows.iter().position(|k|*k==key)?;self.rows.get(i+1).or_else(||i.checked_sub(1).and_then(|j|self.rows.get(j))).copied()}
    pub fn cycle(&self,active:Option<Key>,back:bool)->Option<Key>{let n=self.rows.len();if n==0{return None}let i=active.and_then(|k|self.rows.iter().position(|x|*x==k));self.rows.get(match(i,back){(Some(i),true)=>(i+n-1)%n,(Some(i),false)=>(i+1)%n,(None,true)=>n-1,(None,false)=>0}).copied()}
    pub fn packet(&self)->Value{json!(self.rows.iter().map(|k|json!([k.chat,k.topic])).collect::<Vec<_>>())}
    pub fn load(v:&Value)->Self{let mut out=Self::default();for row in v.as_array().into_iter().flatten().take(LIMIT*2){if let (Some(chat),Some(topic))=(row[0].as_i64(),row[1].as_i64().and_then(|t|i32::try_from(t).ok())){out.add(Key{chat,topic});}}out}
}
/// Fit a contiguous selection around the active tab; the overflow menu
/// remains the single source of access to every hidden tab.
pub fn visible(n:usize,active:Option<usize>,capacity:usize)->std::ops::Range<usize>{let cap=capacity.min(n);if cap==0{return 0..0}let start=active.unwrap_or(0).saturating_sub(cap-1).min(n-cap);start..start+cap}
#[cfg(test)]mod tests{
 use super::*;fn k(chat:i64,topic:i32)->Key{Key{chat,topic}}
 #[test]fn unique_scoped_order_and_cap(){let mut t=Tabs::default();assert!(t.add(k(1,0)));assert!(t.add(k(1,0)));assert!(t.add(k(1,3)));assert_eq!(t.rows.len(),2);for id in 2..=11{assert!(t.add(k(id,0)));}assert!(!t.add(k(99,0)));assert!(!t.add(k(0,1)));assert!(!t.add(k(crate::secret_data::chat_id(9).unwrap(),0)));assert_eq!(Tabs::load(&t.packet()),t);}
 #[test]fn cycle_and_close_neighbor(){let mut t=Tabs::default();for i in 1..=3{t.add(k(i,0));}assert_eq!(t.cycle(Some(k(3,0)),false),Some(k(1,0)));assert_eq!(t.cycle(Some(k(1,0)),true),Some(k(3,0)));assert_eq!(t.neighbor(k(2,0)),Some(k(3,0)));assert_eq!(t.neighbor(k(3,0)),Some(k(2,0)));assert!(t.remove(k(2,0)));assert_eq!(t.cycle(Some(k(1,0)),false),Some(k(3,0)));}
 #[test]fn overflow_keeps_active(){assert_eq!(visible(12,Some(11),3),9..12);assert_eq!(visible(12,Some(0),3),0..3);assert_eq!(visible(2,Some(1),6),0..2);assert_eq!(visible(0,None,2),0..0);}
}
