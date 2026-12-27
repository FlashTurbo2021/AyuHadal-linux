//! Server Saved Messages tags (not local chat labels). Scope and request token
//! are checked after every native interaction, including a label mutation.
use super::*;
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
static NEXT:AtomicU64=AtomicU64::new(1);
pub(crate) fn tag_key(v:&Value)->Option<String>{match v["@type"].as_str()?{"reactionTypeEmoji"=>v["emoji"].as_str().filter(|s|!s.is_empty()&&s.len()<=128).map(str::to_owned),"reactionTypeCustomEmoji"=>{let id=live::number(&v["custom_emoji_id"]);(id!=0).then(||format!("custom:{id}"))},_=>None}}
impl App{
    pub(crate) fn saved_tag_scope(&self)->Option<(i64,i32,i64)>{let m=self.model.borrow();if self.locked.get()||m.stream||m.demo||m.bot||!m.ready||m.me<=0||m.current_id()!=Some(m.me){return None}let c=m.selected()?;let src=c.forum.scope.as_ref().filter(|s|s.saved).map_or(0,|s|s.id);Some((m.me,c.forum.active,src))}
    pub unsafe fn show_saved_tags(&self){let Some((me,topic,src))=self.saved_tag_scope()else{self.alert("Открой Избранное или его источник.");return};let token=NEXT.fetch_add(1,Ordering::Relaxed);self.ui.borrow_mut().saved_tags_token=token;
        if !self.send(json!({"@type":"getSavedMessagesTags","saved_messages_topic_id":src,"@extra":{"op":"saved_tags","step":"list","me":me,"topic":topic,"src":src,"token":token}})){self.alert("Не удалось запросить метки Telegram.");}}
    fn saved_tag_current(&self,ex:&Value)->bool{self.saved_tag_scope()==Some((live::number(&ex["me"]),live::number(&ex["topic"])as i32,live::number(&ex["src"])))&&ex["token"].as_u64()==Some(self.ui.borrow().saved_tags_token)}
    unsafe fn tag_popup(&self,items:&[(usize,String)])->usize{if self.busy.replace(true){return 0}let g=self.geo.get();let n=popup::show(self.hwnd,items,g.s(g.side+40),g.s(HEAD+8));self.busy.set(self.locked.get());n}
    pub unsafe fn saved_tags_event(&self,v:&Value)->bool{let ex=&v["@extra"];if ex["op"]!="saved_tags"{return false}if !self.saved_tag_current(ex){return true}
        if v["@type"]=="error"{self.alert("Telegram не выполнил действие с метками. Проверь доступность функции Premium и состояние сети.");return true}
        let src=live::number(&ex["src"]);let me=live::number(&ex["me"]);let topic=live::number(&ex["topic"])as i32;
        match ex["step"].as_str().unwrap_or_default(){
            "list"=>{if v["@type"]!="savedMessagesTags"{return true}let tags=v["tags"].as_array().into_iter().flatten().filter(|t|tag_key(&t["tag"]).is_some()).cloned().collect::<Vec<_>>();
                let mut items=vec![(1,"Поиск по всему текущему источнику…".into())];for (i,tag) in tags.iter().enumerate(){let key=tag_key(&tag["tag"]).unwrap_or_default();let glyph=self.reaction_label(&key);let label=tag["label"].as_str().unwrap_or_default();items.push((10000+i,format!("{glyph} {} ({})",if label.is_empty(){if key.starts_with("custom:"){&key}else{"Метка"}}else{label},live::number(&tag["count"]).max(0))));}
                let n=self.tag_popup(&items);if !self.saved_tag_current(ex)||n==0{return true}
                if n==1{self.busy.set(true);let q=modal::prompt(self.hwnd,"Поиск по Избранному","Текст сообщения",false,512);self.busy.set(self.locked.get());if let Some(q)=q.filter(|q|!q.trim().is_empty()){if self.saved_tag_current(ex){self.start_saved_tag_search(me,topic,src,Value::Null,&q,"Поиск в Избранном");}}return true}
                let Some(t)=n.checked_sub(10000).and_then(|i|tags.get(i))else{return true};let tag=t["tag"].clone();let key=tag_key(&tag).unwrap_or_default();let old=t["label"].as_str().unwrap_or_default().to_owned();let title=if old.is_empty(){format!("Метка {}",self.reaction_label(&key))}else{old.clone()};let premium=self.model.borrow().premium_users.contains(&me)||self.premium_reactions();let mut actions=vec![(1,"Все сообщения с меткой".into()),(2,"Поиск по тексту с меткой…".into())];if premium{actions.push((3,"Переименовать метку…".into()));if !old.is_empty(){actions.push((4,"Убрать название метки".into()));}}
                let choice=self.tag_popup(&actions);if !self.saved_tag_current(ex){return true}
                match choice{1=>self.start_saved_tag_search(me,topic,src,tag,"",&title),2=>{self.busy.set(true);let q=modal::prompt(self.hwnd,"Поиск с меткой","Текст сообщения",false,512);self.busy.set(self.locked.get());if let Some(q)=q.filter(|q|!q.trim().is_empty()){if self.saved_tag_current(ex){self.start_saved_tag_search(me,topic,src,tag,&q,&title);}}},3|4=>{if !premium{return true}let label=if choice==4{String::new()}else{self.busy.set(true);let v=modal::prompt(self.hwnd,"Название метки","До 12 символов",false,24);self.busy.set(self.locked.get());let Some(v)=v else{return true};let v=v.trim().to_owned();if v.is_empty()||v.chars().count()>12||v.chars().any(|c|c.is_control()){self.alert("Название должно содержать от 1 до 12 символов.");return true}v};if !self.saved_tag_current(ex)||!self.approve("Изменить название метки?",&format!("{} → {}\nИзменение применяется к этой метке во всём Избранном.",title,if label.is_empty(){"(без названия)"}else{&label}),"Сохранить")||!self.saved_tag_current(ex){return true}let mut e=ex.clone();e["step"]=json!("verify_label");e["tag"]=tag;e["old"]=json!(old);e["label"]=json!(label);self.send(json!({"@type":"getSavedMessagesTags","saved_messages_topic_id":src,"@extra":e}));},_=>{}}
            },
            "verify_label"=>{if v["@type"]!="savedMessagesTags"||!v["tags"].as_array().into_iter().flatten().any(|t|tag_key(&t["tag"])==tag_key(&ex["tag"])&&t["label"]==ex["old"]){self.alert("Метка изменена или недоступна на сервере. Ничего не перезаписано.");return true}
                if !self.model.borrow().premium_users.contains(&me)&&!self.premium_reactions(){self.alert("Изменение названий меток доступно в Telegram Premium.");return true}let mut e=ex.clone();e["step"]=json!("label_done");self.send(json!({"@type":"setSavedMessagesTagLabel","tag":ex["tag"],"label":ex["label"],"@extra":e}));},
            "label_done"=>{if v["@type"]=="ok"{self.show_saved_tags();}},_=>{}
        }
        true
    }
}
