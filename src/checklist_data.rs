//! Typed TDLib checklist validation and mutation planning. The visible snapshot
//! is never the source of authority for server permissions.
use serde_json::{json,Value};
use std::collections::BTreeSet;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Limits{pub title:usize,pub task:usize,pub count:usize}
impl Limits{
    pub fn new(title:i64,task:i64,count:i64)->Option<Self>{
        Some(Self{title:usize::try_from(title).ok().filter(|x|(1..=4096).contains(x))?,task:usize::try_from(task).ok().filter(|x|(1..=4096).contains(x))?,count:usize::try_from(count).ok().filter(|x|(1..=1000).contains(x))?})
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Task{pub id:i32,pub text:Value,pub done:bool}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Draft{pub title:Value,pub tasks:Vec<Task>,pub others_add:bool,pub others_mark:bool,high_water:i32}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct Rights{pub add:bool,pub mark:bool,pub edit:bool}
impl Rights{
    pub fn parse(properties:&Value,premium:bool)->Self{
        if properties["@type"]!="messageProperties"{return Self::default()}
        Self{add:premium&&properties["can_add_tasks"]==true,mark:premium&&properties["can_mark_tasks_as_done"]==true,edit:premium&&properties["can_be_edited"]==true}
    }
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Mutation{Create(Value),Edit(Value),Add(Vec<Value>),Mark{done:Vec<i32>,undone:Vec<i32>}}
pub fn plain(s:&str)->Value{json!({"@type":"formattedText","text":s,"entities":[]})}
pub fn text(v:&Value)->&str{v["text"].as_str().unwrap_or_default()}
fn num(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
fn valid_text(s:&str,max:usize,task:bool)->bool{
    !s.trim().is_empty()&&s.chars().count()<=max&&!s.contains('\0')&&(!task||!s.contains(['\n','\r']))
}
fn fmt(v:&Value,max:usize,task:bool)->Option<Value>{
    let s=v["text"].as_str()?;
    if !valid_text(s,max,task){return None}
    let len=s.encode_utf16().count();
    let units=s.encode_utf16().collect::<Vec<_>>();
    let boundary=|at:usize|at==len||at==0||!matches!(units[at],0xdc00..=0xdfff);
    let mut entities=Vec::new();
    for e in v["entities"].as_array().into_iter().flatten().take(1000){
        let Some(ty)=e["type"]["@type"].as_str()else{continue};
        if !matches!(ty,"textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough"|"textEntityTypeSpoiler"|"textEntityTypeCustomEmoji"|"textEntityTypeDateTime"){continue}
        let Some(start)=e["offset"].as_u64().and_then(|x|usize::try_from(x).ok())else{continue};
        let Some(n)=e["length"].as_u64().and_then(|x|usize::try_from(x).ok())else{continue};
        let Some(end)=start.checked_add(n)else{continue};if n==0||end>len||!boundary(start)||!boundary(end){continue}
        let kind=if ty=="textEntityTypeCustomEmoji"{let id=num(&e["type"]["custom_emoji_id"]);if id<=0{continue}json!({"@type":ty,"custom_emoji_id":id.to_string()})}
            else if ty=="textEntityTypeDateTime"{e["type"].clone()}else{json!({"@type":ty})};
        entities.push(json!({"@type":"textEntity","offset":start,"length":n,"type":kind}));
    }
    if v["entities"].as_array().is_some_and(|a|a.iter().any(|e|e["type"]["@type"]=="textEntityTypeSpoiler"))&&!entities.iter().any(|v|v["type"]["@type"]=="textEntityTypeSpoiler"){
        // Never accidentally publish a previously hidden span after a malformed edit.
        return None
    }
    Some(json!({"@type":"formattedText","text":s,"entities":entities}))
}
impl Draft{
    pub fn empty()->Self{Self{title:plain(""),tasks:vec![],others_add:false,others_mark:false,high_water:0}}
    pub fn parse(list:&Value)->Option<Self>{
        let title=list["title"].clone();if !title["text"].is_string(){return None}
        let tasks=list["tasks"].as_array()?;if tasks.len()>1000{return None}
        let mut ids=BTreeSet::new();let mut out=Vec::new();
        for t in tasks{let id=i32::try_from(num(&t["id"])).ok().filter(|id|*id>0)?;if !ids.insert(id)||!t["text"]["text"].is_string(){return None}
            if text(&t["text"]).len()>16384{return None}
            out.push(Task{id,text:t["text"].clone(),done:num(&t["completion_date"])>0});
        }
        if text(&title).len()>16384{return None}
        let high_water=out.iter().map(|t|t.id).max().unwrap_or(0);
        Some(Self{title,tasks:out,others_add:list["others_can_add_tasks"]==true,others_mark:list["others_can_mark_tasks_as_done"]==true,high_water})
    }
    pub fn update_title(&mut self,s:&str){if text(&self.title)!=s{self.title=plain(s);}}
    pub fn next_id(&self)->Option<i32>{self.high_water.max(self.tasks.iter().map(|t|t.id).max().unwrap_or(0)).checked_add(1).filter(|i|*i>0)}
    pub fn push(&mut self,s:&str,limits:Limits)->bool{
        if self.tasks.len()>=limits.count||!valid_text(s,limits.task,true){return false}
        if let Some(id)=self.next_id(){self.high_water=id;self.tasks.push(Task{id,text:plain(s),done:false});true}else{false}
    }
    pub fn edit_task(&mut self,i:usize,s:&str,limits:Limits)->bool{
        if !valid_text(s,limits.task,true){return false}
        let Some(task)=self.tasks.get_mut(i)else{return false};
        if text(&task.text)!=s{task.text=plain(s);}
        true
    }
    pub fn input(&self,limits:Limits)->Option<Value>{
        if self.tasks.is_empty()||self.tasks.len()>limits.count{return None}
        let title=fmt(&self.title,limits.title,false)?;let mut ids=BTreeSet::new();
        let mut rows=vec![];
        for t in &self.tasks{if t.id<=0||!ids.insert(t.id){return None}
            rows.push(json!({"@type":"inputChecklistTask","id":t.id,"text":fmt(&t.text,limits.task,true)?}));
        }
        Some(json!({"@type":"inputChecklist","title":title,"tasks":rows,"others_can_add_tasks":self.others_add,"others_can_mark_tasks_as_done":self.others_mark}))
    }
    pub fn additions(&self,original:&Self,limits:Limits)->Option<Vec<Value>>{
        if self.tasks.len()<=original.tasks.len()||self.tasks.len()>limits.count||self.title!=original.title||self.others_add!=original.others_add||self.others_mark!=original.others_mark{return None}
        if self.tasks[..original.tasks.len()]!=original.tasks{return None}
        let input=self.input(limits)?;Some(input["tasks"].as_array()?.iter().skip(original.tasks.len()).cloned().collect())
    }
    pub fn marks(&self,original:&Self)->Option<(Vec<i32>,Vec<i32>)>{
        if self.tasks.len()!=original.tasks.len()||self.title!=original.title||self.others_add!=original.others_add||self.others_mark!=original.others_mark{return None}
        let(mut done,mut undone)=(vec![],vec![]);
        for(a,b)in self.tasks.iter().zip(&original.tasks){
            if a.id!=b.id||a.text!=b.text{return None}
            if a.done!=b.done{if a.done{done.push(a.id)}else{undone.push(a.id)}}
        }
        (!done.is_empty()||!undone.is_empty()).then_some((done,undone))
    }
}
pub fn ordinary_message(v:&Value,chat:i64,id:i64)->bool{
    v["@type"]=="message"&&num(&v["chat_id"])==chat&&num(&v["id"])==id&&v["content"]["@type"]=="messageChecklist"&&v["can_be_saved"]==true
        &&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null()&&v["sending_state"].is_null()
        &&v["scheduling_state"].is_null()&&v["auto_delete_in"].as_f64().unwrap_or(0.)<=0.&&v["self_destruct_in"].as_f64().unwrap_or(0.)<=0.
}
#[cfg(test)]
mod tests{
    use super::*;
    fn limits()->Limits{Limits::new(50,20,3).unwrap()}
    #[test]fn create_and_mark_add_are_identity_bound(){
        let mut d=Draft::empty();d.update_title("List");assert!(d.push("a",limits()));assert!(d.push("b",limits()));
        let input=d.input(limits()).unwrap();assert_eq!(input["tasks"][1]["id"],2);
        let original=d.clone();d.tasks[1].done=true;assert_eq!(d.marks(&original),Some((vec![2],vec![])));
        assert!(d.additions(&original,limits()).is_none());
        d=original.clone();assert!(d.push("c",limits()));assert_eq!(d.additions(&original,limits()).unwrap()[0]["id"],3);
        assert!(!d.push("d",limits()));assert!(!d.edit_task(1,"a\nb",limits()));
        d.tasks.pop();assert!(d.push("new",limits()));assert_eq!(d.tasks.last().unwrap().id,4);
        d.tasks[0].text=plain("changed");assert!(d.additions(&original,limits()).is_none());
    }
    #[test]fn edit_preserves_unchanged_entities(){
        let mut d=Draft::empty();d.update_title("List");d.push("😀hello",limits());
        d.tasks[0].text["entities"]=json!([{"offset":2,"length":5,"type":{"@type":"textEntityTypeBold"}}]);
        assert_eq!(d.input(limits()).unwrap()["tasks"][0]["text"]["entities"][0]["offset"],2);
        d.edit_task(0,"😀hello",limits());assert_eq!(d.tasks[0].text["entities"].as_array().unwrap().len(),1);
        d.edit_task(0,"other",limits());assert_eq!(d.tasks[0].text["entities"].as_array().unwrap().len(),0);
        assert!(!Rights::parse(&json!({"@type":"messageProperties","can_add_tasks":true}),false).add);
    }
}
