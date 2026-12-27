//! Native tabs route through the normal chat/topic navigation and composer.
use super::*;
use serde_json::{json,Value};
use crate::chat_tabs_data::{Key,Tabs,LIMIT,visible};
const HEIGHT:i32=36;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum Hit{Tab(Key),Close(Key),Add,Overflow}
#[derive(Clone)]struct Control{hit:Hit,label:String,rect:[i32;4],active:bool}
fn inside(r:[i32;4],x:i32,y:i32)->bool{(r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y)}
fn current(m:&Model)->Option<Key>{let c=m.selected()?;let chat=c.real.as_ref()?.id;(!crate::secret_data::is_secret(chat)).then_some(Key{chat,topic:c.forum.active})}
fn title(m:&Model,k:Key)->String{let Some(c)=m.ids.get(&k.chat).and_then(|i|m.chats.get(*i))else{return format!("Чат {}",k.chat)};let name=notice_data::safe_text(&c.name,100);if k.topic==0{return name}let topic=if k.topic>0{c.forum.topics.iter().find(|t|t.id==k.topic).map(|t|t.name.as_str())}else{m.group_state.scopes.get(&k.topic).filter(|s|s.chat==k.chat).map(|s|s.title.as_str())};topic.map_or_else(||format!("{name} · Тема {}",k.topic),|t|format!("{name} · {t}"))}
impl App{
    fn tabs_allowed(&self,m:&Model)->bool{!self.locked.get()&&!m.stream&&!m.bot&&!m.demo&&m.ready&&m.me>0&&self.resume.try_borrow().is_ok_and(|r|r.loaded)}
    fn tabs_label(&self,m:&Model,k:Key,n:usize)->String{
        let r=self.resume.borrow();let chat=m.ids.get(&k.chat).and_then(|i|m.chats.get(*i));
        if chat.is_some_and(|c|c.private){return format!("#{} · Недоступна",n+1)}
        let unresolved=chat.is_none()||k.topic>0&&chat.is_some_and(|c|!c.forum.topics.iter().any(|t|t.id==k.topic))||k.topic<0&&!m.group_state.scopes.get(&k.topic).is_some_and(|s|s.chat==k.chat);
        if unresolved{let failed=r.tab_metadata.contains(&(k,chat.is_some()))||k.topic<0;return format!("#{} · {}",n+1,if failed{"Недоступна"}else{"Загрузка…"})}
        title(m,k)
    }
    pub unsafe fn chat_tabs_metadata_tick(&self){
        let m=self.model.borrow();if !self.tabs_allowed(&m){return}
        let mut r=self.resume.borrow_mut();if let Some((_,k,topic,at))=r.tab_probe{if at.elapsed().as_secs()<15{return}r.tab_probe=None;r.tab_metadata.push((k,topic));}
        let rows=r.tabs.rows.clone();r.tab_metadata.retain(|(k,_)|rows.contains(k));
        let candidate=rows.iter().find_map(|k|{let c=m.ids.get(&k.chat).and_then(|i|m.chats.get(*i));if c.is_none()&&!r.tab_metadata.contains(&(*k,false)){return Some((*k,false))}
            if k.topic>0&&c.is_some_and(|c|!c.forum.topics.iter().any(|t|t.id==k.topic))&&!r.tab_metadata.contains(&(*k,true)){return Some((*k,true))}None});
        let Some((k,topic))=candidate else{return};let nonce=next_token();r.tab_probe=Some((nonce,k,topic,std::time::Instant::now()));drop(r);drop(m);
        let q=if topic{json!({"@type":"getForumTopic","chat_id":k.chat,"forum_topic_id":k.topic,"@extra":{"op":"chat_tab_metadata","token":nonce}})}else{json!({"@type":"getChat","chat_id":k.chat,"@extra":{"op":"chat_tab_metadata","token":nonce}})};
        if !self.send(q){let mut r=self.resume.borrow_mut();r.tab_probe=None;r.tab_metadata.push((k,topic));}
    }
    fn tabs_controls(&self,m:&Model)->Vec<Control>{
        if !self.tabs_allowed(m){return vec![]}let r=self.resume.borrow();let tabs=&r.tabs.rows;if tabs.is_empty(){return vec![]}let g=self.geo.get();let width=g.w-g.side;if width<130{return vec![]}let y=HEAD+self.pinned_height(m);let n=tabs.len();let usable=width-48;let overflow=n>1&&n as i32*104>usable;let available=usable-if overflow{38}else{0};let cap=(available/104).max(1)as usize;let active=current(m);let range=visible(n,active.and_then(|k|tabs.iter().position(|x|*x==k)),cap);let count=range.len().max(1)as i32;let w=(available/count).clamp(1,190);let mut controls=Vec::new();let mut x=g.side+4;for i in range{let k=tabs[i];let selected=active==Some(k);controls.push(Control{hit:Hit::Tab(k),label:self.tabs_label(m,k,i),rect:[x,y+3,w-26,30],active:selected});controls.push(Control{hit:Hit::Close(k),label:"Закрыть вкладку".into(),rect:[x+w-26,y+3,23,30],active:selected});x+=w;}
        if overflow{controls.push(Control{hit:Hit::Overflow,label:"Все вкладки".into(),rect:[g.w-79,y+3,35,30],active:false});}
        controls.push(Control{hit:Hit::Add,label:"Добавить вкладку".into(),rect:[g.w-40,y+3,35,30],active:false});controls
    }
    pub fn chat_tabs_height(&self,m:&Model)->i32{if self.tabs_allowed(m)&&self.resume.borrow().tabs.rows.len()>0&&self.geo.get().w-self.geo.get().side>=130{HEIGHT}else{0}}
    pub unsafe fn chat_tabs_draw(&self,p:&Pen,m:&Model,t:&view::Theme){if self.chat_tabs_height(m)==0{return}let g=p.g;let y=HEAD+self.pinned_height(m);p.fill(g.side,y,g.w-g.side,HEIGHT,t.base);p.fill(g.side,y+HEIGHT-1,g.w-g.side,1,t.line);for c in self.tabs_controls(m){let [x,y,w,h]=c.rect;match c.hit{
        Hit::Tab(_)=>{if c.active{p.pill(x,y,w+20,h,9,t.picked,t.base);}p.text(x+8,y,(w-10).max(1),h,&c.label,SMALL,if c.active{t.accent}else{t.secondary},0);}
        Hit::Close(_)=>p.text(x,y,w,h,"×",NAME,if c.active{t.ink}else{t.soft},DT_CENTER),
        Hit::Add=>p.text(x,y,w,h,"+",NAME,t.accent,DT_CENTER),
        Hit::Overflow=>p.text(x,y,w,h,"⋯",NAME,t.ink,DT_CENTER),
    }}}
    pub fn chat_tabs_accessible(&self,m:&Model)->Vec<(String,String,[i32;4],bool)>{self.tabs_controls(m).into_iter().map(|c|{let key=match c.hit{Hit::Tab(k)=>format!("tab:{}:{}",k.chat,k.topic),Hit::Close(k)=>format!("close-tab:{}:{}",k.chat,k.topic),Hit::Add=>"tab-add".into(),Hit::Overflow=>"tab-overflow".into()};(key,c.label,c.rect,c.active)}).collect()}
    fn tabs_hit(&self,x:i32,y:i32)->Option<Hit>{if self.panel.open()||self.picker_open()||self.contact_is_open(){return None}self.tabs_controls(&self.model.borrow()).into_iter().find(|c|inside(c.rect,x,y)).map(|c|c.hit)}
    pub fn chat_tabs_hit(&self,x:i32,y:i32)->bool{self.tabs_hit(x,y).is_some()}
    pub unsafe fn chat_tabs_click(&self,x:i32,y:i32)->bool{let Some(hit)=self.tabs_hit(x,y)else{let m=self.model.borrow();let g=self.geo.get();let top=HEAD+self.pinned_height(&m);return x>=g.side&&(top..top+self.chat_tabs_height(&m)).contains(&y)};match hit{Hit::Tab(k)=>{self.chat_tab_activate(k);},Hit::Close(k)=>self.chat_tab_close(k),Hit::Add=>self.chat_tabs_menu(),Hit::Overflow=>self.chat_tabs_overflow()};true}
    fn tabs_can_switch(&self)->bool{!self.busy.get()&&!self.locked.get()&&self.tabs_allowed(&self.model.borrow())&&{let ui=self.ui.borrow();ui.forward.is_empty()&&ui.zoom.is_none()&&ui.edit.as_ref().is_none_or(|e|!e.sending)&&ui.recording.is_none()}}
    unsafe fn tabs_save(&self,old:Tabs)->bool{if let Err(e)=self.checkpoint(){self.resume.borrow_mut().tabs=old;self.alert(&e);self.redraw();false}else{self.redraw();true}}
    pub unsafe fn chat_tab_open(&self,chat:i64,topic:i32){if !self.tabs_can_switch(){return}let key=Key{chat,topic};let now=current(&self.model.borrow());let old=self.resume.borrow().tabs.clone();let mut next=old.clone();if next.rows.is_empty(){if let Some(k)=now{next.add(k);}}if !next.add(key){self.alert(&format!("Не больше {LIMIT} вкладок. Закрой одну, чтобы открыть новую."));return}self.resume.borrow_mut().tabs=next;if self.tabs_save(old){self.chat_tab_activate(key);}}
    unsafe fn chat_tab_activate(&self,k:Key)->bool{
        if !self.tabs_can_switch(){return false}let idx={let m=self.model.borrow();m.ids.get(&k.chat).copied()};
        let Some(i)=idx else{let nonce=crate::chat_tabs::next_token();self.resume.borrow_mut().tab_pending=Some((nonce,k));if !self.send(json!({"@type":"getChat","chat_id":k.chat,"@extra":{"op":"chat_tab_lookup","token":nonce}})){self.resume.borrow_mut().tab_pending=None;self.alert("Не удалось запросить чат.");}return false};
        let valid={let m=self.model.borrow();let c=&m.chats[i];if k.topic<0{m.group_state.scopes.get(&k.topic).is_some_and(|s|s.chat==k.chat)}else if k.topic>0{m.is_forum(i)&&c.forum.topics.iter().any(|t|t.id==k.topic)}else{true}};
        if !valid{if k.topic>0{let nonce=next_token();self.resume.borrow_mut().tab_pending=Some((nonce,k));if !self.send(json!({"@type":"getForumTopic","chat_id":k.chat,"forum_topic_id":k.topic,"@extra":{"op":"chat_tab_topic","token":nonce}})){self.resume.borrow_mut().tab_pending=None;self.alert("Не удалось запросить тему.");}}else{self.alert("Ветка недоступна.");}return false}
        self.resume.borrow_mut().tab_pending=None;
        if current(&self.model.borrow())==Some(k){self.redraw();return true}
        if self.resume.borrow().dev_archive.policy.access_revoked(k.chat) {
            let post = self.model.borrow().group_state.scopes.get(&k.topic)
                .is_some_and(|s| s.discussion());
            self.alert(if post {
                "Открой комментарии заново из публикации в канале."
            } else {
                "Нет доступа к этому чату."
            });
            return false;
        }
        self.reading_filter_leave_for_tab();
        if self.model.borrow().current_id() != Some(k.chat) {
            self.select_target(i, Some(k.topic));
        }
        if self.model.borrow().current_id()!=Some(k.chat){return false}
        if self.current_topic()!=k.topic{self.switch_topic(k.topic);}
        let ok=current(&self.model.borrow())==Some(k);self.redraw();ok
    }
    pub unsafe fn chat_tabs_event(&self,v:&Value)->bool{let op=v["@extra"]["op"].as_str().unwrap_or("");if op=="chat_tab_metadata"{
        let pending=self.resume.borrow().tab_probe;if let Some((token,k,topic,_))=pending{if v["@extra"]["token"].as_u64()==Some(token){
            {let mut r=self.resume.borrow_mut();r.tab_probe=None;if !r.tabs.rows.contains(&k){return true}}
            if !self.tabs_allowed(&self.model.borrow()){return true}
            if !topic&&v["@type"]=="chat"&&live::number(&v["id"])==k.chat&&!crate::secret_data::is_secret(k.chat){{let mut m=self.model.borrow_mut();m.chat_update(v);m.topic_update(v);}}
            else if topic&&v["@type"]=="forumTopic"&&live::number(&v["info"]["chat_id"])==k.chat&&live::number(&v["info"]["forum_topic_id"])==i64::from(k.topic)&&v["info"]["is_hidden"]!=true{self.model.borrow_mut().topic_update(v);}
            self.resume.borrow_mut().tab_metadata.push((k,topic));
            // Metadata for an inactive tab changes its label, not the current
            // message plan. The drain separately handles actual order changes.
            let m=self.model.borrow();let g=self.geo.get();let y=HEAD+self.pinned_height(&m);let h=self.chat_tabs_height(&m);if h>0{InvalidateRect(self.hwnd,&g.rect(g.side,y,g.w-g.side,h),0);}
        }}return true
    }if !matches!(op,"chat_tab_lookup"|"chat_tab_topic"){return false}let pending=self.resume.borrow_mut().tab_pending.take();let Some((nonce,k))=pending else{return true};if v["@extra"]["token"].as_u64()!=Some(nonce){self.resume.borrow_mut().tab_pending=Some((nonce,k));return true}if !self.tabs_can_switch()||!self.resume.borrow().tabs.rows.contains(&k){return true}if op=="chat_tab_lookup"&&v["@type"]=="chat"&&live::number(&v["id"])==k.chat&&!crate::secret_data::is_secret(k.chat){{let mut m=self.model.borrow_mut();m.chat_update(v);m.topic_update(v);}}else if op=="chat_tab_topic"&&v["@type"]=="forumTopic"&&live::number(&v["info"]["chat_id"])==k.chat&&live::number(&v["info"]["forum_topic_id"])==i64::from(k.topic)&&v["info"]["is_hidden"]!=true{self.model.borrow_mut().topic_update(v);}else{self.alert("Чат или тема недоступны. Вкладку можно закрыть.");return true}self.chat_tab_activate(k);true}
    pub unsafe fn chat_tabs_cycle(&self,back:bool){if !self.tabs_can_switch(){return}let active=current(&self.model.borrow());let next=self.resume.borrow().tabs.cycle(active,back);if let Some(k)=next{self.chat_tab_activate(k);}}
    unsafe fn chat_tab_close(&self,k:Key){if !self.tabs_can_switch(){return}self.resume.borrow_mut().tab_pending=None;let old=self.resume.borrow().tabs.clone();if !old.rows.contains(&k){return}if current(&self.model.borrow())==Some(k){if let Some(next)=old.neighbor(k){let _=self.chat_tab_activate(next);}}let mut tabs=old.clone();tabs.remove(k);self.resume.borrow_mut().tabs=tabs;self.tabs_save(old);}
    pub unsafe fn chat_tabs_menu(&self){if self.panel.open(){self.close_settings();}if !self.tabs_can_switch(){return}self.start_tab_search();}
    unsafe fn chat_tabs_overflow(&self){if !self.tabs_can_switch(){return}let old=self.resume.borrow().tabs.clone();let choices={let m=self.model.borrow();old.rows.iter().enumerate().map(|(i,k)|(100+i,format!("{}{}",if current(&m)==Some(*k){"✓ "}else{"  "},self.tabs_label(&m,*k,i)))).chain(old.rows.iter().enumerate().map(|(i,k)|(200+i,format!("× Закрыть {}",self.tabs_label(&m,*k,i))))).collect::<Vec<_>>()};let g=self.geo.get();self.busy.set(true);let id=popup::show(self.hwnd,&choices,g.s(g.w-90),g.s(HEAD+HEIGHT));self.busy.set(self.locked.get());if let Some(k)=id.checked_sub(200).and_then(|i|old.rows.get(i)){self.chat_tab_close(*k);}else if let Some(k)=id.checked_sub(100).and_then(|i|old.rows.get(i)){self.chat_tab_activate(*k);}}
}
fn next_token()->u64{static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed)}
