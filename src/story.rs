//! Active-story list and authorization-bound native viewer. A view is reported
//! only after pixels or native playback are actually ready, and closed once.
use super::*;
use crate::{story_data::{self as data,Active,Key},native_reader_media::ResultAction};
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
#[path="story_picker.rs"] mod picker;
use picker::Picker;
static SERIAL:AtomicU64=AtomicU64::new(1);
fn token()->u64{SERIAL.fetch_add(1,Ordering::Relaxed)}
fn n(v:&Value)->i64{live::number(v)}
#[derive(Clone)]
enum Pending{Index{archive:bool,revision:u64},List{chat:i64,wanted:Option<i32>},Message{chat:i64,id:i64},Story(Key)}
struct View{profile:String,key:Key,token:u64,identity:Value,revoked:bool,opened:bool,report_error:bool}
#[derive(Default)]pub struct State{
    catalog:data::Catalog,
    cursors:[data::Cursor;2],
    consent:data::Consent,
    active:Option<Active>,
    picker:Option<HWND>,
    refresh:bool,
    pending:Option<(u64,String,Pending)>,
    view:Option<View>,
    done:[bool;2],
}
impl State{
    unsafe fn update_author(&mut self,a:&Active){
        self.catalog.update(a);
        if let Some(h)=self.picker.filter(|_|!self.refresh){
            self.refresh=PostMessageW(h,picker::SYNC,0,0)!=0;
        }
    }
}
impl App{
    fn story_profile(&self)->Option<String>{let p=self.profile()?;let m=self.model.borrow();(!self.locked.get()&&m.ready&&!m.demo&&!m.bot&&!m.stream).then_some(p.id)}
    fn story_title(&self,chat:i64)->String{
        let m=self.model.borrow();m.ids.get(&chat).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).or_else(||m.users.get(&chat).cloned()).unwrap_or_else(||format!("Чат Telegram {chat}"))
    }
    unsafe fn story_menu(&self,items:&[(usize,String)])->usize{
        if self.locked.get()||self.busy.get()||items.is_empty(){return 0}
        let profile=self.story_profile();let prior=self.busy.replace(true);
        let picked=Picker::run(self,items);
        self.busy.set(prior||self.locked.get());if self.story_profile()==profile{picked}else{0}
    }
    fn story_request(&self,mut request:Value,kind:Pending)->bool{
        let Some(profile)=self.story_profile()else{return false};
        let mut s=self.story_state.borrow_mut();
        if s.view.is_some(){return false}
        let t=token();s.pending=Some((t,profile,kind));request["@extra"]=json!({"op":"story_read","token":t});
        if !self.send(request){s.pending=None;return false}true
    }
    pub unsafe fn story_index(&self,archive:bool){
        if self.story_profile().is_none(){return}
        self.story_state.borrow_mut().consent=data::Consent::default();
        let loaded={let s=self.story_state.borrow();s.catalog.has(archive)||s.done[archive as usize]};
        if loaded{self.story_show_index(archive,None)}else{self.story_load_index(archive)}
    }
    unsafe fn story_load_index(&self,archive:bool){
        let ty=if archive{"storyListArchive"}else{"storyListMain"};
        let revision=self.story_state.borrow().catalog.revision();
        if !self.story_request(json!({"@type":"loadActiveStories","story_list":{"@type":ty}}),
            Pending::Index{archive,revision}){self.alert("Не удалось запросить список историй.");}
    }
    unsafe fn story_show_index(&self,mut archive:bool,mut after:Option<u64>){
        let Some(profile)=self.story_profile()else{return};
        if self.busy.get(){return}
        loop{
            let i=archive as usize;
            let (authors,done,cursor)={
                let s=self.story_state.borrow();
                (s.catalog.list(archive),s.done[i],s.cursors[i].clone())
            };
            self.busy.set(true);
            let (action,cursor)=Picker::index(self,authors,cursor,archive,done,after.take());
            self.busy.set(self.locked.get());
            if self.story_profile().as_ref()!=Some(&profile){return}
            let selected=cursor.selected;
            self.story_state.borrow_mut().cursors[i]=cursor;
            match action{
                picker::SWITCH=>{
                    archive=!archive;
                    let ready={let s=self.story_state.borrow();s.done[archive as usize]||s.catalog.has(archive)};
                    if !ready{self.story_load_index(archive);return}
                },
                picker::LOAD if !done=>{self.story_load_index(archive);return},
                picker::OPEN=>{
                    if let Some(chat)=selected{self.story_chat(chat);}
                    return
                },
                _=>return,
            }
        }
    }

    fn story_hidden(&self,chat:i64)->bool{
        let r=self.resume.borrow();
        !r.loaded||r.ghost||r.overrides.get(&chat)==Some(&true)
            ||self.model.borrow().current_id().is_some_and(|id|r.overrides.get(&id)==Some(&true))
    }

    // Calls can be retried from the call window without going through the
    // story list. A live session consumes the sequence acknowledgement.
    pub(crate) unsafe fn story_consent(&self,chat:i64)->bool{
        let accepted=self.story_sequence_consent(chat);
        self.story_state.borrow_mut().consent=data::Consent::default();
        accepted
    }

    unsafe fn story_sequence_consent(&self,chat:i64)->bool{
        self.story_confirm_with(chat,|text,guard|modal::guarded_confirm(self.hwnd,"Просмотр может быть виден",text,"Смотреть",guard))
    }

    fn story_confirm_with(&self,chat:i64,confirm:impl FnOnce(&str,&dyn Fn()->bool)->bool)->bool{
        let Some(profile)=self.story_profile()else{return false};
        let hidden=self.story_hidden(chat);
        if self.story_state.borrow().consent.permits(&profile,chat,hidden){return true}
        if self.busy.replace(true){return false}
        let current=||self.story_profile().as_ref()==Some(&profile);
        let text=format!("{}\n\n«Невидимка» скрывает отметки чтения в чатах. Telegram может показать автору, что вы посмотрели историю или прямой эфир.",self.story_title(chat));
        let yes=confirm(&text,&current);
        self.busy.set(self.locked.get());
        if !current(){return false}
        self.story_state.borrow_mut().consent.confirm(profile,chat,yes)
    }
    pub unsafe fn story_chat(&self,chat:i64){
        self.story_state.borrow_mut().consent=data::Consent::default();
        if chat==0||!self.story_request(json!({"@type":"getChatActiveStories","chat_id":chat}),Pending::List{chat,wanted:None}){self.alert("Истории этого чата недоступны.");}
    }
    pub unsafe fn story_message(&self,chat:i64,id:i64){
        self.story_state.borrow_mut().consent=data::Consent::default();
        let m=self.model.borrow();let valid=m.current_id()==Some(chat)&&m.row(id).is_some_and(|r|!r.data.restricted&&!r.data.protected);drop(m);
        if !valid{return}
        if !self.story_request(json!({"@type":"getMessage","chat_id":chat,"message_id":id}),Pending::Message{chat,id}){self.alert("Не удалось запросить историю.");}
    }
    unsafe fn story_choose(&self,a:Active,wanted:Option<i32>){
        if a.stories.is_empty(){self.alert("Нет доступных активных историй.");return}
        if let Some(id)=wanted{let key=Key{chat:a.chat,id};if a.contains(key){self.story_fetch(key);}else{self.alert("Эта история истекла, удалена или недоступна.");}return}
        let menu=a.stories.iter().enumerate().map(|(i,s)|{
            let date=live::day(s.date).map(|(y,m,d)|format!("{d:02}.{m:02}.{y} {}",live::time(s.date))).unwrap_or_default();
            (100+i,format!("{} · {}{}{}",if s.id>a.max_read{"Новая"}else{"Просмотрена"},date,if s.close_friends{" · близкие друзья"}else{""},if s.live{" · эфир"}else{""}))
        }).collect::<Vec<_>>();let n=self.story_menu(&menu);
        if let Some(s)=n.checked_sub(100).and_then(|i|a.stories.get(i)){self.story_fetch(Key{chat:a.chat,id:s.id});}
    }
    unsafe fn story_fetch(&self,key:Key){
        if !self.story_sequence_consent(key.chat){return}
        if !self.story_state.borrow().active.as_ref().is_some_and(|a|a.contains(key)){self.alert("История больше не активна.");return}
        if !self.story_request(json!({"@type":"getStory","story_poster_chat_id":key.chat,"story_id":key.id,"only_local":false}),Pending::Story(key)){self.alert("Не удалось открыть историю.");}
    }
    fn story_view_valid(&self,t:u64,key:Key,profile:&str)->bool{
        if self.story_profile().as_deref()!=Some(profile){return false}
        let s=self.story_state.borrow();
        s.consent.permits(profile,key.chat,self.story_hidden(key.chat))&&s.view.as_ref().is_some_and(|v|v.profile==profile&&v.token==t&&v.key==key&&!v.revoked)
            &&s.active.as_ref().is_some_and(|a|a.contains(key))
    }
    fn story_mark_visible(&self,t:u64,key:Key){
        let Some(profile)=self.story_profile()else{return};
        if !self.story_view_valid(t,key,&profile){return}
        let mut s=self.story_state.borrow_mut();let Some(v)=s.view.as_mut().filter(|v|v.token==t&&v.key==key&&!v.revoked&&!v.opened)else{return};
        if self.send(json!({"@type":"openStory","story_poster_chat_id":key.chat,"story_id":key.id,"@extra":{"op":"story_visible","token":t}})){v.opened=true;}else{v.report_error=true;}
    }
    fn story_close_view(&self,v:View){
        if v.opened&&self.profile().is_some_and(|p|p.id==v.profile){let _=self.send(json!({"@type":"closeStory","story_poster_chat_id":v.key.chat,"story_id":v.key.id,"@extra":{"op":"story_closed","token":v.token}}));}
    }
    pub fn story_reset(&self){
        let (old,picker)={let mut s=self.story_state.borrow_mut();let old=(s.view.take(),s.picker.take());*s=State::default();old};
        if let Some(h)=picker{unsafe{EndDialog(h,0);}}
        if let Some(v)=old{self.story_close_view(v);}
    }
    unsafe fn story_show(&self,t:u64,profile:String,key:Key,story:&Value){
        if self.story_profile().as_deref()!=Some(&profile)||!self.story_sequence_consent(key.chat){return}
        let snapshot=self.story_state.borrow().active.clone();
        if !snapshot.as_ref().is_some_and(|a|data::authorized(story,key,a,self.model.borrow().me)){self.alert("История истекла, удалена или недоступна.");return}
        let active=snapshot.unwrap();let(prev,next)=(active.adjacent(key,false),active.adjacent(key,true));
        let Some(item)=crate::reader_media_data::story(&story["content"])else{
            let mut choices=vec![(1,"Закрыть".into())];if prev.is_some(){choices.push((2,"Предыдущая история".into()));}if next.is_some(){choices.push((3,"Следующая история".into()));}
            let live=story["content"]["@type"]=="storyContentLive";let group_call_id=n(&story["content"]["group_call_id"]);
            if live&&(1..=i32::MAX as i64).contains(&group_call_id){choices.insert(0,(4,"Смотреть прямой эфир · без микрофона и камеры".into()));}
            else{self.alert("Формат истории недоступен или Telegram не дал файл.");}
            match self.story_menu(&choices){
                2=>if let Some(k)=prev{self.story_fetch(k)},3=>if let Some(k)=next{self.story_fetch(k)},
                4 if live&&self.story_state.borrow().active.as_ref().is_some_and(|a|a.contains(key))=>self.open_live_story(key.chat,group_call_id as i32,key.id,story["can_be_forwarded"]!=true),
                _=>{}
            }return
        };
        if self.busy.get(){return}
        let protected=story["can_be_forwarded"]!=true;let caption=crate::rich_semantics::masked(story["caption"]["text"].as_str().unwrap_or(""),&story["caption"]);
        self.story_state.borrow_mut().view=Some(View{profile:profile.clone(),key,token:t,identity:data::identity(story),revoked:false,opened:false,report_error:false});
        let title=format!("{} · История{}",self.story_title(key.chat),if protected{" · защищена"}else{""});let valid=||self.story_view_valid(t,key,&profile);
        let marked=||{if valid(){self.story_mark_visible(t,key);}};
        let action=self.reader_media_view(self.hwnd,item,&title,&caption,protected,prev.is_some(),next.is_some(),&valid,&marked);
        let still_valid=valid();
        let old={let mut s=self.story_state.borrow_mut();if s.view.as_ref().is_some_and(|v|v.token==t){s.view.take()}else{None}};
        let report_error=old.as_ref().is_some_and(|v|v.report_error);if let Some(v)=old{self.story_close_view(v);}
        if report_error&&still_valid{self.alert("Telegram не подтвердил отметку просмотра истории.");}
        if !still_valid{return}
        let latest=self.story_state.borrow().active.clone();
        if let Some(a)=latest{match action{ResultAction::Prev=>if let Some(k)=a.adjacent(key,false){self.story_fetch(k)},ResultAction::Next=>if let Some(k)=a.adjacent(key,true){self.story_fetch(k)},_=>{}}}
    }
    pub unsafe fn story_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if ty=="updateChatActiveStories"{
            if let Some(a)=Active::parse(&v["active_stories"]){let mut s=self.story_state.borrow_mut();
                if let Some(view)=s.view.as_mut().filter(|v|v.key.chat==a.chat&&!a.contains(v.key)){view.revoked=true;}
                s.update_author(&a);
                if s.active.as_ref().is_some_and(|old|old.chat==a.chat){s.active=(!a.stories.is_empty()).then_some(a);}
            }return false
        }
        if ty=="updateStoryDeleted"{
            let key=Key{chat:n(&v["story_poster_chat_id"]),id:n(&v["story_id"])as i32};let mut s=self.story_state.borrow_mut();
            if let Some(a)=s.active.as_mut().filter(|a|a.chat==key.chat){a.stories.retain(|v|v.id!=key.id);let changed=a.clone();s.update_author(&changed);}
            if let Some(view)=s.view.as_mut().filter(|v|v.key==key){view.revoked=true;}return false
        }
        if ty=="updateStory"{
            let story=&v["story"];let key=Key{chat:n(&story["poster_chat_id"]),id:n(&story["id"])as i32};let mut s=self.story_state.borrow_mut();
            if let Some(view)=s.view.as_mut().filter(|v|v.key==key){if data::identity(story)!=view.identity{view.revoked=true;}}return false
        }
        if op=="story_visible"{let t=ex["token"].as_u64().unwrap_or_default();if ty=="error"{if let Some(s)=self.story_state.borrow_mut().view.as_mut().filter(|v|v.token==t){s.report_error=true;}}return true}
        if op=="story_closed"{return true}
        if op!="story_read"{return false}
        let t=ex["token"].as_u64().unwrap_or_default();let pending={let mut s=self.story_state.borrow_mut();if s.pending.as_ref().is_some_and(|(a,_,_)|*a==t){s.pending.take()}else{None}};
        let Some((_,profile,pending))=pending.filter(|(_,p,_)|self.story_profile().as_ref()==Some(p))else{return true};
        match pending{
            Pending::Index{archive,revision}=>{
                if ty=="error"{
                    if n(&v["code"])==404{self.story_state.borrow_mut().done[archive as usize]=true;}
                    else{self.alert("Не удалось получить список историй.");}
                }
                self.story_show_index(archive,Some(revision));
            }
            Pending::List{chat,wanted}=>{
                let Some(a)=Active::parse(v).filter(|a|a.chat==chat)else{self.alert("Telegram не вернул доступные истории этого чата.");return true};
                {let mut s=self.story_state.borrow_mut();s.catalog.update(&a);s.active=Some(a.clone());}
                self.story_choose(a,wanted);
            }
            Pending::Message{chat,id}=>{
                let c=&v["content"];let poster=n(&c["story_poster_chat_id"]);let sid=n(&c["story_id"]);
                let valid=ty=="message"&&n(&v["chat_id"])==chat&&n(&v["id"])==id&&self.model.borrow().current_id()==Some(chat)&&v["can_be_saved"]==true&&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null()&&c["@type"]=="messageStory"&&poster!=0&&(1..=i32::MAX as i64).contains(&sid);
                if valid{if !self.story_request(json!({"@type":"getChatActiveStories","chat_id":poster}),Pending::List{chat:poster,wanted:Some(sid as i32)}){self.alert("Не удалось проверить срок истории.");}}
            }
            Pending::Story(key)=>{
                self.story_show(t,profile,key,v);
                let mut s=self.story_state.borrow_mut();
                let continuing=matches!(&s.pending,Some((_,_,Pending::Story(next))) if next.chat==key.chat);
                if !continuing{s.consent=data::Consent::default();}
            },
        }true
    }
}

#[test]
fn hidden_story_cancel_or_profile_switch_never_marks_a_view(){unsafe{
    let _apartment=accessibility::Apartment::new();
    let _graphics=rich_layout::ThreadGraphics;
    let app=create().unwrap();
    app.reset_model("Тест",false,false);
    {let mut m=app.model.borrow_mut();m.ready=true;m.connected=true;m.me=111;}
    let (a,commands,_events)=network::memory_session();
    app.session.replace(Some(a));
    {let mut r=app.resume.borrow_mut();r.loaded=true;r.ghost=true;}
    let key=Key{chat:123,id:1};
    let active=Active{chat:key.chat,order:1,archive:false,max_read:0,
        stories:vec![data::Info{id:key.id,date:1,close_friends:false,live:false}]};
    app.story_state.borrow_mut().active=Some(active);
    let original=app.story_profile().unwrap();
    let view=||View{key,profile:original.clone(),token:101,identity:Value::Null,revoked:false,opened:false,report_error:false};
    assert!(!app.story_confirm_with(key.chat,|text,current|{assert!(current()&&text.contains("Невидимка"));false}));
    app.story_state.borrow_mut().view=Some(view());
    app.story_mark_visible(101,key);
    assert!(commands.try_recv().is_err());
    assert!(app.invisible(key.chat));
    assert!(app.story_confirm_with(key.chat,|_,_|true));
    app.story_mark_visible(101,key);app.story_mark_visible(101,key);
    assert_eq!(commands.try_recv().unwrap()["@type"],"openStory");
    assert!(commands.try_recv().is_err());
    let (mut second,other,_events2)=network::memory_session();
    second.profile.id="second".into();
    app.session.replace(Some(second));
    app.story_reset();
    assert!(other.try_recv().is_err());
    app.story_state.borrow_mut().pending=Some((102,original.clone(),Pending::Story(key)));
    assert!(app.story_event(&json!({"@type":"story","id":key.id,"poster_chat_id":key.chat,"@extra":{"op":"story_read","token":102}})));
    assert!(app.story_state.borrow().view.is_none());
    assert!(other.try_recv().is_err());
    app.session.replace(None);
    app.resume.borrow_mut().loaded=false;
    DestroyWindow(app.hwnd);
}}
