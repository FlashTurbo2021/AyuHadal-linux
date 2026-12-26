//! Explicit Telegram navigation and group management. TDLib owns identities,
//! membership and authorization; we never infer privileges from a title.
use super::*;
use crate::{group_data::{telegram_link,status_allows,sender,limited_admin,member_role},live::number};
use serde_json::{json,Value};
#[path="group_admin.rs"] mod admin;
#[path="group_invites.rs"] mod invites;
use crate::group_data::MemberFailure;

#[derive(Default)]
pub struct GroupState {
    pub saved: std::collections::BTreeMap<i64,Value>,
    pub saved_done:bool,
    pub member_generation:u64,
    pub sender_pending: Option<i64>,
    pub sender_choices:std::collections::BTreeMap<i64,(usize,std::time::Instant)>,
    pub sender_probe_pending:std::collections::BTreeMap<i64,std::time::Instant>,
    pub scopes: crate::group_data::ScopeStore,
    pub(crate) scope_pending:std::collections::BTreeMap<i32,std::time::Instant>,
    pub(crate) scope_gc_at:Option<std::time::Instant>,
    pub(crate) scope_gc_len:usize,
}
impl App {
    fn group_account(&self) -> Option<i64>{
        let m=self.model.borrow();(!self.locked.get() && !m.stream && m.ready && !m.demo && !m.bot && m.me!=0).then_some(m.me)
    }
    fn group_request(&self,mut req:Value,op:&str,mut extra:Value)->bool{
        let Some(me)=self.group_account() else{return false};
        extra["op"]=json!("group_ui");extra["kind"]=json!(op);extra["me"]=json!(me);extra["profile"]=json!(self.profile().map(|p|p.id));
        req["@extra"]=extra;self.send(req)
    }
    unsafe fn member_page(&self,chat:i64,group:i64,status:&Value,query:&str,offset:i32,history:&Value){
        if group<=0||offset<0||self.model.borrow().current_id()!=Some(chat){return}
        let generation={let mut m=self.model.borrow_mut();let state=&mut m.group_state;state.member_generation=state.member_generation.wrapping_add(1);state.member_generation};
        // Every page, including backward navigation, must pass the full-info
        // rights gate again; no previously authorized page is blindly reused.
        if !self.group_request(json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"member_full",json!({"chat":chat,"status":status,"group":group,"query":query,"offset":offset,"history":history,"generation":generation})){
            self.alert("Нет подключения. Откройте список после подключения к Telegram.");
        }
    }
    unsafe fn member_error(&self,ex:&Value,failure:MemberFailure){
        let chat=number(&ex["chat"]);
        let group=number(&ex["group"]);
        let profile=self.profile();
        let current=||{
            let m=self.model.borrow();
            self.group_account().is_some()&&self.profile()==profile&&m.current_id()==Some(chat)
                &&(group==0||m.group_state.member_generation==ex["generation"].as_u64().unwrap_or(0)
                    &&m.selected().is_some_and(|c|c.supergroup==group))
        };
        if !current(){return}
        if !failure.retry(){self.alert(failure.label());return}
        if !self.approve("Участники",failure.label(),"Повторить")||!current(){return}
        let query=ex["query"].as_str().unwrap_or_default();
        if group!=0{
            self.member_page(chat,group,&ex["status"],query,number(&ex["offset"]) as i32,&ex["history"]);
        }else{
            let request=if let Some(id)=ex["direct"].as_i64(){
                json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":id}})
            }else{
                json!({"@type":"searchChatMembers","chat_id":chat,"query":query,"limit":100,"filter":{"@type":"chatMembersFilterMembers"}})
            };
            if !self.group_request(request,"members",ex.clone()){self.alert(MemberFailure::Offline.label());}
        }
    }
    unsafe fn gmenu(&self,rows:&[(usize,String)])->usize{self.gmenu_danger(rows,&[])}
    unsafe fn gmenu_danger(&self, rows:&[(usize,String)],danger:&[usize])->usize{
        if self.busy.replace(true){return 0}
        let profile=self.profile();let chat=self.model.borrow().current_id();let g=self.geo.get();let choice=popup::show_danger(self.hwnd,rows,danger,g.s((g.side+24).min(g.w-130)),g.s(HEAD));
        self.busy.set(self.locked.get());if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat{0}else{choice}
    }
    unsafe fn gprompt(&self,title:&str,hint:&str,limit:usize)->Option<String>{
        if self.busy.replace(true){return None}
        let profile=self.profile();let chat=self.model.borrow().current_id();let value=modal::prompt(self.hwnd,title,hint,false,limit as _);self.busy.set(self.locked.get());if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat{return None}
        value.map(|s|s.trim().to_owned()).filter(|s|!s.is_empty()&&!s.chars().any(|c|c=='\0'))
    }
    fn group_title(&self,id:i64)->String{
        let m=self.model.borrow();m.ids.get(&id).map(|i|m.chats[*i].name.clone()).or_else(||m.users.get(&id).cloned()).unwrap_or_else(||format!("Telegram · {id}"))
    }
    fn group_identity_title(&self,is_chat:bool,id:i64)->String{
        let m=self.model.borrow();if is_chat{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||format!("Чат {id}"))}else{m.users.get(&id).cloned().unwrap_or_else(||format!("Пользователь {id}"))}
    }
    pub(crate) unsafe fn open_channel_management(&self,chat:i64){
        if let Some(me)=self.group_account(){if self.model.borrow().current_id()==Some(chat){self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":me}}),"manage",json!({"chat":chat,"topics":false}));}}
    }
    pub unsafe fn group_menu(&self){
        let Some(me)=self.group_account() else{return};
        if self.busy.get(){return}
        let (chat,kind,supergroup,forum)={
            let m=self.model.borrow();let c=m.selected();
            (m.current_id().unwrap_or(0),c.and_then(|c|c.real.as_ref()).map(|d|d.kind.clone()).unwrap_or_default(),c.map_or(0,|c|c.supergroup),self.forum_active())
        };
        let mut rows=vec![(1,"Создать группу с участниками…".into()),(2,"Создать канал…".into()),(3,"Открыть ссылку Telegram…".into())];
        if matches!(kind.as_str(),"channel"|"group"){
            rows.extend([(4,"Вступить в чат…".into()),(5,"Покинуть чат…".into()),(6,"Управление чатом и участники…".into())]);
            if supergroup!=0{rows.push((7,"От имени…".into()));}
            if forum{rows.push((8,"Управление темами…".into()));}
        }
        rows.push((9,"Избранное по источникам…".into()));
        if chat==me{rows.push((70,"Метки Избранного…".into()));}
        if chat!=0{rows.extend(self.chat_settings_entries());}
        if chat!=0 && self.model.borrow().selected().is_some_and(|c|c.can_delete_self){
            rows.push((10,"Очистить историю…".into()));rows.push((11,"Удалить чат из списка…".into()));
        }
        let action=self.gmenu_danger(&rows,&[10,11]);
        if self.group_account()!=Some(me){return}
        match action{
            1=>self.group_create(false),2=>self.group_create(true),
            810..=817 if self.model.borrow().current_id()==Some(chat)=>self.chat_settings_action(action),
            3=>{if let Some(link)=self.gprompt("Ссылка Telegram","t.me/… или tg://…",4096){if !self.group_link(&link){self.alert("Это не ссылка Telegram.");}}},
            4 if chat!=0=>{if self.approve("Вступить в чат?", &self.group_title(chat),"Вступить"){self.group_request(json!({"@type":"joinChat","chat_id":chat}),"join",json!({}));}},
            5 if chat!=0=>{if self.approve("Покинуть чат?", &format!("«{}» исчезнет из списка. Это не удаляет историю у других участников.",self.group_title(chat)),"Покинуть"){self.group_request(json!({"@type":"leaveChat","chat_id":chat}),"changed",json!({"chat":chat}));}},
            6|8 if chat!=0=>{self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":me}}),"manage",json!({"chat":chat,"topics":action==8}));},
            7 if chat!=0=>self.sender_menu(),
            9=>self.saved_menu(),
            70=>self.show_saved_tags(),
            10|11 if chat!=0=>{let remove=action==11;
                if self.approve(if remove{"Удалить чат из списка?"}else{"Очистить историю?"}, &format!("«{}» — удалить историю только у себя{}.",self.group_title(chat),if remove{" и убрать чат из списка"}else{""}),if remove{"Удалить"}else{"Очистить"}){
                    self.group_request(json!({"@type":"deleteChatHistory","chat_id":chat,"remove_from_chat_list":remove,"revoke":false}),"changed",json!({"chat":chat}));
                }}, _=>{}
        }
    }
    unsafe fn group_create(&self,channel:bool){
        let Some(title)=self.gprompt(if channel{"Новый канал"}else{"Новая группа"},"Название",128)else{return};
        let modes=if channel{vec![(2,"Закрытый канал".into()),(3,"Публичный канал".into())]}else{
            vec![(1,"Закрытая обычная группа".into()),(2,"Закрытая супергруппа".into()),(3,"Публичная супергруппа".into())]};
        let mode=self.gmenu(&modes);if mode==0{return}
        let username=if mode==3{
            let Some(name)=self.gprompt("Публичный адрес","@username",32)else{return};
            let name=name.trim_start_matches('@').to_owned();
            if name.len()<5||!name.chars().all(|c|c.is_ascii_alphanumeric()||c=='_'){self.alert("Введи корректный публичный адрес (не менее пяти символов).");return}name
        }else{String::new()};
        let description=if mode!=1{self.gprompt("Описание","Описание (можно отменить — останется пустым)",255).unwrap_or_default()}else{String::new()};
        if channel{
            let visibility=if mode==3{format!("Публичный адрес: @{username}")}else{"Закрытый канал".into()};
            if !self.approve("Создать канал?", &format!("{title}\n{visibility}\nОписание: {description}\nБез приглашения участников (добавить можно отдельно)."),"Создать"){return}
            self.create_supergroup(json!({"title":title,"description":description,"username":username,"channel":true,"members":[]}));
        }else{
            if !self.group_request(json!({"@type":"searchContacts","query":"","limit":100}),"create_contacts",json!({"title":title,"description":description,"username":username,"mode":mode})){self.alert("Нет подключения. Не удалось загрузить контакты.");}
        }
    }
    fn create_supergroup(&self,detail:Value){
        if detail["username"].as_str().is_some_and(|s|!s.is_empty()){
            self.group_request(json!({"@type":"checkChatUsername","chat_id":0,"username":detail["username"]}),"create_check_username",json!({"detail":detail}));
        }else{self.create_supergroup_checked(detail);}
    }
    fn create_supergroup_checked(&self,detail:Value){
        self.group_request(json!({"@type":"createNewSupergroupChat","title":detail["title"],"is_forum":false,"is_channel":detail["channel"],"description":detail["description"],"location":null,"message_auto_delete_time":0,"for_import":false}),"create_supergroup",json!({"detail":detail}));
    }
    unsafe fn created_members(&self,chat:i64,detail:&Value){
        if detail["members"].as_array().is_some_and(|v|!v.is_empty()){
            self.send_invites(chat,&detail["members"]);
        }
        self.jump(chat,0,true);
    }
    pub unsafe fn group_link(&self,input:&str)->bool{
        let Some(url)=telegram_link(input) else{return false};
        if self.open_folder_invite(&url)||self.open_mini_link(&url){return true}
        self.group_link_native(&url)
    }
    pub unsafe fn group_link_native(&self,input:&str)->bool{
        let Some(url)=telegram_link(input) else{return false};
        if self.group_account().is_none(){self.alert("Открой личный профиль для ссылок Telegram.");return true}
        if !self.group_request(json!({"@type":"getInternalLinkType","link":url}),"link",json!({})){self.alert("Не удалось запросить ссылку.");}
        true
    }
    pub unsafe fn discussion(&self,id:i64){
        let Some(chat)=self.model.borrow().current_id() else{return};
        self.group_request(json!({"@type":"getMessageProperties","chat_id":chat,"message_id":id}),"thread_rights",json!({"chat":chat,"id":id}));
    }
    pub unsafe fn open_scope(&self,scope:crate::group_data::Scope){
        self.open_scope_at(scope,0);
    }
    pub(crate) unsafe fn open_scope_at(&self,scope:crate::group_data::Scope,anchor:i64){
        self.nav_leave_current(true);let _guard=self.nav_replay();
        let key={let mut m=self.model.borrow_mut();let Some(k)=m.group_state.scopes.intern(scope.clone())else{return};k};
        self.prune_scopes(Some(key),true);
        let idx=self.model.borrow().ids.get(&scope.chat).copied();
        if let Some(idx)=idx{
            if self.model.borrow().current_id()!=Some(scope.chat){self.select(idx);}
            self.show_topics(false);
            if self.model.borrow().current_id()==Some(scope.chat){
                self.switch_topic(key);
                if anchor!=0 && self.current_topic()==key{
                    self.nav_apply_view(crate::nav_data::View{key:crate::nav_data::Key{chat:scope.chat,topic:key},row:anchor,y:HEAD+64,offset:0,latest:false});
                }
            }
        }else{
            if self.group_request(json!({"@type":"getChat","chat_id":scope.chat}),"scope_chat",json!({"scope":key,"anchor":anchor})){self.model.borrow_mut().group_state.scope_pending.insert(key,std::time::Instant::now());}
        }
    }
    pub(crate) fn prune_scopes(&self,keep:Option<i32>,on_open:bool){
        use std::{collections::BTreeSet,time::{Duration,Instant}};
        if !self.resume.borrow().unique_scope_refs_ready{return}
        let now=Instant::now();
        {let m=self.model.borrow();let g=&m.group_state;if g.scopes.len()<=crate::group_data::UNUSED_SCOPE_LIMIT{return}
            if !on_open&&g.scope_gc_at.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(60)){return}
            // When all 512 ordinary cache entries are current, there is no
            // reason to sort every click. Trim in small batches on opens.
            if on_open&&g.scopes.len()<=g.scope_gc_len.max(crate::group_data::UNUSED_SCOPE_LIMIT)+64&&g.scope_gc_at.is_some_and(|at|now.saturating_duration_since(at)<Duration::from_secs(60)){return}}
        let mut keys=BTreeSet::new();if let Some(k)=keep{keys.insert(k);}
        self.resume.borrow().scope_keys(&mut keys);self.book.borrow().scope_keys(&mut keys);self.nav_scope_keys(&mut keys);
        let mut m=self.model.borrow_mut();for chat in &m.chats{
            if chat.forum.active<0{keys.insert(chat.forum.active);}
            keys.extend(chat.topic_drafts.keys().copied().filter(|n|*n<0));
        }
        let g=&mut m.group_state;g.scope_pending.retain(|_,at|now.saturating_duration_since(*at)<Duration::from_secs(90));keys.extend(g.scope_pending.keys().copied());
        g.scopes.prune(&keys);g.scope_gc_at=Some(now);g.scope_gc_len=g.scopes.len();
    }
    pub unsafe fn scope_back(&self){
        if self.model.borrow().selected().is_some_and(|c|c.forum.scope.as_ref().is_some_and(|s|s.saved)){self.show_saved_menu();return}
        if self.nav_can_back(){self.jump_back();}
        else{self.switch_topic(0);}
    }
    pub unsafe fn saved_origin(&self,id:i64){
        let Some(me)=self.group_account()else{return};
        if self.model.borrow().current_id()!=Some(me){return}
        self.group_request(json!({"@type":"getMessage","chat_id":me,"message_id":id}),"saved_origin",json!({}));
    }
    pub fn sender_label(&self,m:&Model)->Option<String>{
        let c=m.selected()?;
        if !m.ready || m.demo || m.bot || !m.can_write() || c.supergroup==0||sender(&c.send_as).is_none(){return None}
        if m.group_state.sender_choices.get(&m.current_id()?).is_none_or(|(count,_)|*count<2){return None}
        if m.group_state.sender_pending==m.current_id(){return Some("От имени: смена отправителя…".into())}
        let (channel,id)=sender(&c.send_as).unwrap_or_else(||{
            let channel=c.real.as_ref().is_some_and(|d|d.kind=="channel");
            (channel,if channel{m.current_id().unwrap_or(0)}else{m.me})
        });
        let name=if m.stream {if channel{"Канал".into()}else{"Личный профиль".into()}}else if channel{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||"От имени чата".into())}else{m.users.get(&id).filter(|s|!s.is_empty()).cloned().unwrap_or_else(||"Личный профиль".into())};
        Some(format!("От имени: {name}  ▾"))
    }
    pub fn sender_strip(&self)->i32 {if self.sender_label(&self.model.borrow()).is_some(){26}else{0}}
    pub(crate) fn composer_bands(&self,m:&Model)->crate::composer_geometry::Bands{let g=self.geo.get();crate::composer_geometry::Bands::new(g.h,g.extra,self.ui.borrow().bar(),self.sender_label(m).is_some())}
    pub(crate) fn history_region(&self,m:&Model)->RECT{let g=self.geo.get();let top=HEAD+self.pinned_height(m)+self.chat_tabs_height(m)+self.reading_filter_height(m);g.rect(g.side,top,g.w-g.side+1,(self.composer_bands(m).sender_top-top).max(0))}
    pub(crate) fn sender_probe(&self,chat:i64){
        let now=std::time::Instant::now();
        {let mut m=self.model.borrow_mut();if m.current_id()!=Some(chat)||!m.ready||m.demo||m.bot||m.stream||!m.can_write()||m.selected().is_none_or(|c|sender(&c.send_as).is_none()){return}
            let g=&mut m.group_state;
            g.sender_probe_pending.retain(|_,at|at.elapsed()<std::time::Duration::from_secs(8));
            if g.sender_probe_pending.contains_key(&chat)||g.sender_choices.get(&chat).is_some_and(|(_,at)|at.elapsed()<std::time::Duration::from_secs(60)){return}
            g.sender_probe_pending.insert(chat,now);
        }
        if !self.group_request(json!({"@type":"getChatAvailableMessageSenders","chat_id":chat}),"sender_probe",json!({"chat":chat})){self.model.borrow_mut().group_state.sender_probe_pending.remove(&chat);}
    }
    pub unsafe fn sender_menu(&self){
        if self.model.borrow().group_state.sender_pending.is_some(){self.alert("Дождись подтверждения смены отправителя.");return}
        let Some(chat)=self.model.borrow().current_id() else{return};
        if self.model.borrow().selected().is_none_or(|c|sender(&c.send_as).is_none()){return}
        self.group_request(json!({"@type":"getChatAvailableMessageSenders","chat_id":chat}),"senders",json!({"chat":chat}));
    }
    unsafe fn saved_menu(&self){
        if self.model.borrow().group_state.saved_done{self.show_saved_menu();return}
        if !self.group_request(json!({"@type":"loadSavedMessagesTopics","limit":100}),"saved",json!({})){self.alert("Не удалось запросить источники.");}
    }
    unsafe fn show_saved_menu(&self){
        let mut topics=self.model.borrow().group_state.saved.values().filter(|v|number(&v["order"])>0).cloned().collect::<Vec<_>>();
        topics.sort_by_key(|v|std::cmp::Reverse(number(&v["order"])));
        let mut rows=vec![(1,"Обычная лента Избранного".into())];
        if self.model.borrow().current_id()==Some(self.model.borrow().me){rows.push((9000,"Метки текущего источника…".into()));}
        rows.extend(topics.iter().enumerate().map(|(i,v)|(i+2,match v["type"]["@type"].as_str(){
            Some("savedMessagesTopicTypeMyNotes")=>"Личные заметки".into(),
            Some("savedMessagesTopicTypeAuthorHidden")=>"Скрытые авторы".into(),
            Some("savedMessagesTopicTypeSavedFromChat")=>self.group_title(number(&v["type"]["chat_id"])),
            _=>"Недоступный источник".into()
        })));
        if !self.model.borrow().group_state.saved_done{rows.push((topics.len()+2,"Загрузить ещё источники…".into()));}
        let choice=self.gmenu(&rows);
        if choice==9000{self.show_saved_tags();return}
        if choice==1{let me=self.model.borrow().me;if self.model.borrow().current_id()!=Some(me){self.jump(me,0,true);}if self.model.borrow().current_id()==Some(me)&&self.current_topic()!=0{self.switch_topic(0);}}else if choice==topics.len()+2{self.saved_menu();}
        else if let Some(topic)=choice.checked_sub(2).and_then(|i|topics.get(i)){
            let tid=number(&topic["id"]);let me=self.model.borrow().me;
            let name=rows.iter().find(|r|r.0==choice).map(|r|r.1.as_str()).unwrap_or("Источник");
            self.open_scope(crate::group_data::Scope{chat:me,id:tid,saved:true,title:format!("Избранное · {name}"),origin_chat:0,origin_message:0});
        }
    }
    unsafe fn group_manage(&self,chat:i64,status:&Value,topics_only:bool){
        if self.model.borrow().current_id()!=Some(chat){return}
        let creator=status["@type"]=="chatMemberStatusCreator"&&status["is_member"]==true;
        let mut rows=vec![(10,"Найти участника…".to_owned())];
        if status_allows(status,"can_invite_users"){rows.push((11,"Пригласить контакт…".to_owned()));}
        if status_allows(status,"can_change_info"){rows.extend([(12,"Изменить название…".into()),(13,"Изменить описание…".into())]);}
        if creator && self.model.borrow().selected().is_some_and(|c|c.supergroup!=0){rows.push((14,"Публичный адрес / закрытый чат…".into()));}
        if creator && self.model.borrow().selected().is_some_and(|c|c.real.as_ref().is_some_and(|d|d.kind=="group")&&c.supergroup!=0){
            rows.push((15,if self.forum_active(){"Выключить режим тем…"}else{"Включить режим тем…"}.into()));
        }
        if !topics_only&&status_allows(status,"can_restrict_members")&&self.model.borrow().selected().is_some_and(|c|c.real.as_ref().is_some_and(|d|d.kind=="group")) {rows.push((30,"Общие права участников…".into()));if self.model.borrow().selected().is_some_and(|c|c.supergroup!=0){rows.push((31,"Медленный режим…".into()));}}
        if !topics_only&&status_allows(status,"can_invite_users"){rows.extend([(32,"Создать пригласительную ссылку…".into()),(33,"Мои пригласительные ссылки…".into()),(35,"Заявки на вступление…".into())]);if creator{rows.push((34,"Ссылки всех администраторов…".into()));}}
        if !topics_only&&(creator||status["@type"]=="chatMemberStatusAdministrator")&&self.model.borrow().selected().is_some_and(|c|c.supergroup!=0){rows.push((36,"Последние действия…".into()));rows.push((37,"Статистика Telegram…".into()));}
        if self.forum_active() && status_allows(status,"can_manage_topics"){
            if topics_only{rows.clear();}
            rows.extend([(20,"Создать тему…".into()),(21,"Переименовать тему…".into()),(22,"Открыть / закрыть тему…".into()),(23,"Закрепить / открепить тему…".into()),(24,"Удалить тему…".into()),(25,"Переместить закреплённую тему…".into())]);
        }
        let choice=self.gmenu_danger(&rows,&[24]);
        if self.model.borrow().current_id()!=Some(chat){return}
        match choice{
            10=>{let mode=self.gmenu(&[(1,"Список / поиск по имени".into()),(2,"Точный ID пользователя…".into())]);if mode==0{return}
                if mode==2{let Some(q)=self.gprompt("Участник","Числовой ID пользователя",32)else{return};let Ok(id)=q.parse::<i64>()else{return};if id<=0{return}self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":id}}),"members",json!({"chat":chat,"status":status,"direct":id}));return}
                let query=self.gprompt("Участники","Поиск по имени; пусто — все",128).unwrap_or_default();
                let group=self.model.borrow().selected().map_or(0,|c|c.supergroup);
                if group!=0{self.member_page(chat,group,status,&query,0,&json!([]));}
                else{self.group_request(json!({"@type":"searchChatMembers","chat_id":chat,"query":query,"limit":100,"filter":{"@type":"chatMembersFilterMembers"}}),"members",json!({"chat":chat,"status":status,"query":query}));}},
            11=>{if !self.group_request(json!({"@type":"searchContacts","query":"","limit":100}),"invite_contacts",json!({"chat":chat})){self.alert("Не удалось загрузить контакты. Проверьте подключение.");}},
            12|13=>{let Some(value)=self.gprompt(if choice==12{"Название"}else{"Описание"},"Новое значение",if choice==12{128}else{255}) else{return};
                let request=if choice==12{json!({"@type":"setChatTitle","chat_id":chat,"title":value})}else{json!({"@type":"setChatDescription","chat_id":chat,"description":value})};
                if self.approve("Сохранить изменения?",&value,"Сохранить"){self.group_request(request,"changed",json!({"chat":chat}));}},
            14=>{let Some(name)=self.gprompt("Публичный адрес","@username или «-», чтобы сделать закрытым",32)else{return};let name=name.trim_start_matches('@');
                let user=if name=="-"{""}else{name};if !user.chars().all(|c|c.is_ascii_alphanumeric()||c=='_'){self.alert("Недопустимый адрес.");return}
                let group=self.model.borrow().selected().map_or(0,|c|c.supergroup);
                if self.approve("Сменить видимость?",if user.is_empty(){"Чат станет закрытым."}else{"Чат станет публичным; его смогут найти по адресу."},"Изменить"){self.group_request(json!({"@type":"setSupergroupUsername","supergroup_id":group,"username":user}),"changed",json!({"chat":chat}));}},
            15=>{let group=self.model.borrow().selected().map_or(0,|c|c.supergroup);let enable=!self.forum_active();if self.approve("Изменить режим тем?",if enable{"В группе появятся темы."}else{"Группа вернётся к обычной ленте."},"Изменить"){self.group_request(json!({"@type":"toggleSupergroupIsForum","supergroup_id":group,"is_forum":enable,"has_forum_tabs":enable,"has_forum_sidebar":enable}),"changed",json!({"chat":chat}));}},
            20=>{if let Some(name)=self.gprompt("Новая тема","Название",128){self.group_request(json!({"@type":"createForumTopic","chat_id":chat,"name":name,"is_name_implicit":false,"icon":{"@type":"forumTopicIcon","color":0x6fb9f0,"custom_emoji_id":"0"}}),"topic_changed",json!({"chat":chat}));}},
            21..=25=>self.topic_management(chat,choice),
            30..=36=>self.admin_menu_action(chat,choice,status),
            37=>self.chat_stats_open(),
            _=>{}
        }
    }
    unsafe fn admin_rights(&self,my:&Value,current:&Value,id:i64)->Option<Value>{
        let mut status=if current["@type"]=="chatMemberStatusAdministrator"{current.clone()}else{limited_admin()};
        let channel=self.model.borrow().selected().is_some_and(|c|c.real.as_ref().is_some_and(|d|d.kind=="channel"));
        let specs=[("can_change_info","Изменять данные чата",true,true),("can_post_messages","Публиковать сообщения",true,false),
            ("can_edit_messages","Редактировать публикации",true,false),("can_delete_messages","Удалять сообщения",true,true),
            ("can_invite_users","Приглашать участников",true,true),("can_restrict_members","Ограничивать участников",true,true),
            ("can_pin_messages","Закреплять сообщения",false,true),("can_manage_topics","Управлять темами",false,true),
            ("can_promote_members","Назначать администраторов",true,true),("can_manage_video_chats","Управлять видеочатами",true,true),
            ("can_post_stories","Публиковать истории",true,true),("can_edit_stories","Редактировать истории",true,true),
            ("can_delete_stories","Удалять истории",true,true),("can_manage_direct_messages","Управлять сообщениями канала",true,false),
            ("can_manage_tags","Управлять тегами",false,true),("can_send_welcome_messages","Приветствовать участников",false,true),
            ("is_anonymous","Анонимный администратор",false,true)];
        let candidates=specs.iter().filter(|(k,_,c,g)| (if channel{*c}else{*g}) && (status_allows(my,k) || *k=="is_anonymous"&&my["@type"]=="chatMemberStatusCreator")).collect::<Vec<_>>();
        status["rights"]["can_manage_chat"]=json!(true);
        if current["@type"]!="chatMemberStatusAdministrator" && !status_allows(my,"can_delete_messages"){status["rights"]["can_delete_messages"]=json!(false);}
        loop{
            let mut rows=vec![(1,"Сохранить права…".into())];
            rows.extend(candidates.iter().enumerate().map(|(i,(key,label,_,_))|(i+2,format!("{} {label}",if status["rights"][*key]==true{"✓"}else{"□"}))));
            let n=self.gmenu(&rows);if n==0{return None}
            if n==1 {
                let enabled=candidates.iter().filter(|(k,_,_,_)|status["rights"][*k]==true).map(|(_,label,_,_)|*label).collect::<Vec<_>>().join(", ");
                if self.approve("Назначить выбранные права?", &format!("{}
{}",self.group_title(id),enabled),"Сохранить"){return Some(status)}
                return None
            }
            if let Some((key,_,_,_))=n.checked_sub(2).and_then(|i|candidates.get(i)){let on=status["rights"][*key]!=true;status["rights"][*key]=json!(on);}
        }
    }
    unsafe fn topic_management(&self,chat:i64,choice:usize){
        let topics={let m=self.model.borrow();let Some(c)=m.selected()else{return};c.forum.topics.iter().map(|t|(t.id,t.name.clone(),t.closed,t.pinned)).collect::<Vec<_>>()};
        if topics.is_empty(){self.load_topics(false);self.alert("Темы загружаются. Открой управление ещё раз.");return}
        let rows=topics.iter().enumerate().map(|(i,t)|(i+1,format!("{}{}",if t.3{"📌 "}else{""},t.1))).collect::<Vec<_>>();
        let n=self.gmenu(&rows);let Some((tid,name,closed,pinned))=n.checked_sub(1).and_then(|i|topics.get(i))else{return};
        let req=match choice{
            21=>{let Some(new)=self.gprompt("Переименовать тему",name,128)else{return};json!({"@type":"editForumTopic","chat_id":chat,"forum_topic_id":tid,"name":new,"edit_icon_custom_emoji":false,"icon_custom_emoji_id":"0"})},
            22=>{if !self.approve(if *closed{"Открыть тему?"}else{"Закрыть тему?"},name,"Подтвердить"){return}json!({"@type":"toggleForumTopicIsClosed","chat_id":chat,"forum_topic_id":tid,"is_closed":!closed})},
            23=>json!({"@type":"toggleForumTopicIsPinned","chat_id":chat,"forum_topic_id":tid,"is_pinned":!pinned}),
            24=>{if !self.approve("Удалить тему и её сообщения?",name,"Удалить"){return}json!({"@type":"deleteForumTopic","chat_id":chat,"forum_topic_id":tid})},
            25=>{
                if !pinned{self.alert("Перемещение возможно только для закреплённых тем.");return}
                if self.model.borrow().selected().is_some_and(|c|c.forum.next.is_some()){self.load_topics(true);self.alert("Сначала загружу оставшиеся темы, чтобы сохранить весь порядок.");return}
                let dir=self.gmenu(&[(1,"Выше".into()),(2,"Ниже".into())]);if dir==0{return}
                let mut ids=topics.iter().filter(|t|t.3).map(|t|t.0).collect::<Vec<_>>();
                let Some(i)=ids.iter().position(|v|v==tid)else{return};
                let Some(j)=i.checked_add_signed(if dir==1{-1}else{1}).filter(|j|*j<ids.len())else{return};ids.swap(i,j);
                json!({"@type":"setPinnedForumTopics","chat_id":chat,"forum_topic_ids":ids})
            },_=>return
        };
        self.group_request(req,"topic_changed",json!({"chat":chat,"deleted":if choice==24{*tid}else{0}}));
    }
}

impl App {
    pub unsafe fn group_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="group_ui"{return false}
        let Some(me)=self.group_account()else{return true};if number(&ex["me"])!=me||ex["profile"].as_str()!=self.profile().as_ref().map(|p|p.id.as_str()){return true}
        if ex["kind"]=="sender_probe"{
            let chat=number(&ex["chat"]);let mut m=self.model.borrow_mut();m.group_state.sender_probe_pending.remove(&chat);
            if v["@type"]=="chatMessageSenders"{
                let count=v["senders"].as_array().into_iter().flatten().filter(|s|s["needs_premium"]!=true&&sender(&s["sender"]).is_some()).filter_map(|s|sender(&s["sender"])).collect::<std::collections::BTreeSet<_>>().len();
                if m.group_state.sender_choices.len()>=128&&!m.group_state.sender_choices.contains_key(&chat){if let Some(old)=m.group_state.sender_choices.iter().min_by_key(|(_,(_,at))|*at).map(|(id,_)|*id){m.group_state.sender_choices.remove(&old);}}
                m.group_state.sender_choices.insert(chat,(count,std::time::Instant::now()));
            }drop(m);self.input_visible();self.redraw();return true
        }
        if v["@type"]=="error"{
            if ex["kind"]=="create_public"{
                self.alert("Чат создан закрытым, но публичный адрес не установлен. Участники не приглашены; проверь адрес через управление чатом.");
                let chat=number(&ex["chat"]);if chat!=0{self.jump(chat,0,true);}
                return true
            }
            if matches!(ex["kind"].as_str(),Some("member_full"|"members")){
                self.member_error(ex,MemberFailure::from_response(v));return true
            }
            if matches!(ex["kind"].as_str(),Some("create_contacts"|"invite_contacts")){
                self.choose_invites(&ex["previous_ids"],ex,true);return true
            }
            if ex["kind"]=="open_chat"&&ex["members"].is_array(){
                self.invite_result(number(&ex["chat"]),&ex["members"],&ex["result"],true);
            }
            if ex["kind"]=="invited"{self.alert("Telegram не подтвердил приглашение. Проверьте список участников перед повтором.");return true}
            if ex["kind"]=="sender_set"{self.model.borrow_mut().group_state.sender_pending=None;self.redraw();}
            if ex["kind"]=="saved" && number(&v["code"])==404 {self.model.borrow_mut().group_state.saved_done=true;self.show_saved_menu();return true}
            self.alert(&format!("Telegram: {}",v["message"].as_str().unwrap_or("Операция недоступна")));return true
        }
        let chat=number(&ex["chat"]);
        if self.admin_event(v){return true}
        let action=ex["kind"].as_str().unwrap_or("");
        match action {
            "link"=>match v["@type"].as_str().unwrap_or(""){
                "internalLinkTypePublicChat"=>{
                    if let Some(name)=v["chat_username"].as_str().filter(|n|!n.is_empty()){
                        self.group_request(json!({"@type":"searchPublicChat","username":name}),"open_chat",json!({}));
                    }
                }
                "internalLinkTypeMessage"=>{self.group_request(json!({"@type":"getMessageLinkInfo","url":v["url"]}),"message_link",json!({}));},
                "internalLinkTypeChatInvite"=>{let link=v["invite_link"].clone();self.group_request(json!({"@type":"checkChatInviteLink","invite_link":link}),"invite_preview",json!({"invite":link}));},
                "internalLinkTypeSavedMessages"=>self.jump(me,0,true),
                "internalLinkTypeVideoChat"|"internalLinkTypeGroupCall"=>{self.open_group_call_link(v);},
                "internalLinkTypeMainWebApp"|"internalLinkTypeWebApp"|"internalLinkTypeAttachmentMenuBot"=>{self.open_verified_mini_link(v);},
                "internalLinkTypeChatFolderInvite"=>{if let Some(url)=v["invite_link"].as_str(){self.open_folder_invite(url);}},
                "internalLinkTypeStickerSet"=>{let name=v["sticker_set_name"].as_str().unwrap_or_default();if !name.is_empty(){self.group_request(json!({"@type":"searchStickerSet","name":name,"ignore_cache":true}),"link_sticker_set",json!({"custom":v["expect_custom_emoji"]}));}},
                "internalLinkTypeBotStart"=>{let name=v["bot_username"].as_str().unwrap_or_default();let param=v["start_parameter"].as_str().unwrap_or_default();if !name.is_empty()&&param.len()<=64&&param.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')){self.group_request(json!({"@type":"searchPublicChat","username":name}),"link_bot_chat",json!({"parameter":param,"name":name}));}},
                _=>self.alert("Этот вид внутренней ссылки не поддерживается. Вход, команды ботов, платежи и авторизация не выполняются автоматически.")
            },
            "link_sticker_set"=>{let id=number(&v["id"]);if v["@type"]=="stickerSet"&&id!=0{self.open_sticker_pack(id,ex["custom"]==true);}else{self.alert("Набор стикеров недоступен.");}},
            "link_bot_chat"=>{let bot=number(&v["type"]["user_id"]);let id=number(&v["id"]);if v["@type"]!="chat"||v["type"]["@type"]!="chatTypePrivate"||bot<=0||id==0{self.alert("Ссылка не относится к доступному боту.");return true}
                self.model.borrow_mut().chat_update(v);self.group_request(json!({"@type":"getUser","user_id":bot}),"link_bot_user",json!({"bot":bot,"chat":id,"parameter":ex["parameter"],"name":ex["name"]}));},
            "link_bot_user"=>{let bot=number(&ex["bot"]);if v["@type"]!="user"||number(&v["id"])!=bot||v["type"]["@type"]!="userTypeBot"||!v["restriction_info"]["restriction_reason"].as_str().unwrap_or_default().is_empty(){self.alert("Бот недоступен.");return true}
                if self.approve("Открыть бота Telegram?",&format!("@{}\nБоту будет отправлена команда /start с параметром ссылки.",ex["name"].as_str().unwrap_or_default()),"Запустить")&&self.group_account()==Some(me){
                    self.jump(chat,0,true);if self.model.borrow().current_id()==Some(chat){self.group_request(json!({"@type":"sendBotStartMessage","bot_user_id":bot,"chat_id":chat,"parameter":ex["parameter"]}),"link_bot_started",json!({"chat":chat}));}
                }},
            "link_bot_started"=>{if v["@type"]=="message"&&number(&v["chat_id"])==chat{if let Some(msg)=dialogs::message(v){self.model.borrow_mut().ingest(msg,true);self.redraw();}}},
            "invite_preview"=>{
                let name=v["title"].as_str().unwrap_or("Чат");
                let info=format!("{}\nУчастников: {}\n{}\n{}",name,number(&v["member_count"]),v["description"].as_str().unwrap_or(""),if v["creates_join_request"]==true{"Потребуется одобрение заявки."}else{"Вступление сразу."});
                if !v["subscription_info"].is_null(){self.alert(&format!("{}\nЭто платная подписка. Hadal не выполняет покупку.",info));return true}
                if self.approve("Приглашение", &info,"Вступить"){
                    self.group_request(json!({"@type":"joinChatByInviteLink","invite_link":ex["invite"]}),"join",json!({}));
                }
            },
            "message_link"=>{
                let chat=number(&v["chat_id"]);let id=number(&v["message"]["id"]);
                if chat==0||id==0{self.alert("Сообщение удалено или доступ к нему ограничен.");return true}
                let topic=&v["topic_id"];let tid=if topic["@type"]=="messageTopicForum"{number(&topic["forum_topic_id"])}else{0};
                if topic["@type"]=="messageTopicThread"{
                    self.group_request(json!({"@type":"getMessageThread","chat_id":chat,"message_id":id}),"linked_thread",json!({"chat":chat,"id":id}));
                }else{self.group_request(json!({"@type":"getChat","chat_id":chat}),"open_link",json!({"chat":chat,"id":id,"topic":tid}));}
            },
            "create_check_username"=>{
                if v["@type"]=="checkChatUsernameResultOk"{self.create_supergroup_checked(ex["detail"].clone());}
                else{self.alert("Публичный адрес недоступен. Чат не создан.");}
            },
            "create_supergroup"=>{
                let chat=number(&v["id"]);let sg=number(&v["type"]["supergroup_id"]);
                if v["@type"]!="chat"||chat==0||sg==0{self.alert("Telegram не подтвердил создание чата.");return true}
                self.model.borrow_mut().chat_update(v);
                if ex["detail"]["username"].as_str().is_some_and(|s|!s.is_empty()){
                    self.group_request(json!({"@type":"setSupergroupUsername","supergroup_id":sg,"username":ex["detail"]["username"]}),"create_public",json!({"chat":chat,"detail":ex["detail"]}));
                }else{self.created_members(chat,&ex["detail"]);}
            },
            "create_public"=>{if v["@type"]=="ok"{self.created_members(chat,&ex["detail"]);}},
            "open_chat"|"created"|"open_link"=>{
                if v["@type"]=="createdBasicGroupChat"{
                    let created=number(&v["chat_id"]);
                    if created==0{self.alert("Telegram не подтвердил создание группы.");return true}
                    if !self.group_request(json!({"@type":"getChat","chat_id":created}),"open_chat",
                        json!({"chat":created,"members":ex["members"],"result":v["failed_to_add_members"]})){
                        self.invite_result(created,&ex["members"],&v["failed_to_add_members"],true);
                    }
                    return true
                }
                if v["@type"]!="chat"{self.alert("Чат недоступен.");return true}
                let id=number(&v["id"]);self.model.borrow_mut().chat_update(v);
                let target=number(&ex["id"]);let topic=number(&ex["topic"]);
                if action=="open_link"&&topic>0{
                    self.group_request(json!({"@type":"getForumTopic","chat_id":id,"forum_topic_id":topic}),"open_topic",json!({"chat":id,"id":target,"topic":topic}));
                }else{self.jump(id,target,true);}
                if action=="open_chat"&&id==chat&&ex["members"].is_array(){self.invite_result(chat,&ex["members"],&ex["result"],true);}
            },
            "open_topic"=>{
                let topic=number(&ex["topic"]) as i32;
                if v["@type"]!="forumTopic" || number(&v["info"]["forum_topic_id"])!=i64::from(topic){self.alert("Тема недоступна.");return true}
                self.model.borrow_mut().topic_update(v);
                self.jump(chat,0,true);
                self.switch_topic(topic);
                if self.current_topic()==topic{
                    let mut m=self.model.borrow_mut();let i=m.active;
                    m.chats[i].position=Some((number(&ex["id"]),HEAD+64));m.chats[i].highlight=number(&ex["id"]);
                    drop(m);self.open_chat(None,Some(chat));
                }else{self.alert("Не удалось открыть тему.");}
            },
            "join"=>match v["@type"].as_str().unwrap_or(""){
                "chatJoinResultSuccess"=>{let id=number(&v["chat_id"]);if id!=0{self.group_request(json!({"@type":"getChat","chat_id":id}),"open_chat",json!({}));}},
                "chatJoinResultRequestSent"=>self.alert("Заявка на вступление отправлена."),
                "chatJoinResultGuardBotApprovalRequired"=>self.alert("Группа требует дополнительного подтверждения через бота. Оно не выполняется автоматически."),
                _=>self.alert("Вступление не подтверждено.")
            },
            "changed"=>{self.redraw();},
            "topic_changed"=>{if self.model.borrow().current_id()==Some(chat){
                let deleted=number(&ex["deleted"]) as i32;
                if deleted>0 && self.current_topic()==deleted{self.switch_topic(0);}
                self.load_topics(false);self.redraw();
            }},
            "manage"=>{if v["@type"]=="chatMember"&&sender(&v["member_id"])==Some((false,me)){self.group_manage(chat,&v["status"],ex["topics"]==true);}},
            "create_contacts"|"invite_contacts"=>self.choose_invites(&v["user_ids"],ex,false),
            "invited"=>self.invite_result(chat,&ex["members"],v,false),
            "invite_retry_rights"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                if crate::group_data::fresh_admin(v,me,"can_invite_users"){
                    self.choose_invites(&ex["failed"],ex,false);
                }else{self.alert("Прав на приглашение участников больше нет.");}
            },
            "member_full"=>{
                let group=number(&ex["group"]);
                if self.model.borrow().current_id()!=Some(chat)||self.model.borrow().group_state.member_generation!=ex["generation"].as_u64().unwrap_or(0)||self.model.borrow().selected().is_none_or(|c|c.supergroup!=group){return true}
                if v["@type"]!="supergroupFullInfo"||v["can_get_members"]!=true{self.member_error(ex,MemberFailure::Denied);return true}
                let query=ex["query"].as_str().unwrap_or("");
                let filter=if query.is_empty(){json!({"@type":"supergroupMembersFilterRecent"})}else{json!({"@type":"supergroupMembersFilterSearch","query":query})};
                if !self.group_request(json!({"@type":"getSupergroupMembers","supergroup_id":group,"filter":filter,"offset":ex["offset"],"limit":100}),"members",ex.clone()){self.member_error(ex,MemberFailure::Offline);}
            },
            "members"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                let group=number(&ex["group"]);
                if group!=0&&(self.model.borrow().group_state.member_generation!=ex["generation"].as_u64().unwrap_or(0)||self.model.borrow().selected().is_none_or(|c|c.supergroup!=group)){return true}
                let raw=if ex["direct"].is_number()&&v["@type"]=="chatMember"&&sender(&v["member_id"])==Some((false,number(&ex["direct"]))){vec![v.clone()]}else if v["@type"]=="chatMembers"{v["members"].as_array().cloned().unwrap_or_default()}else{vec![]};
                let members=crate::group_data::member_page_rows(&raw,&ex["history"]);
                let mut rows=members.iter().enumerate().map(|(i,m)|{
                    let role=member_role(&m["status"]);let tag=m["tag"].as_str().filter(|v|!v.is_empty()).map(|v|format!(" · {v}")).unwrap_or_default();
                    let name=sender(&m["member_id"]).map(|(c,id)|format!("{} · {}",self.group_identity_title(c,id),if c{"Чат"}else{"Профиль"})).unwrap_or_else(||"Недоступный участник".into());
                    (i+1,format!("{name} · {role}{tag}"))
                }).collect::<Vec<_>>();
                let offset=number(&ex["offset"]) as i32;let total=number(&v["total_count"]);let next=offset.saturating_add(raw.len() as i32);let mut history=ex["history"].as_array().cloned().unwrap_or_default();
                if group!=0&&!history.is_empty(){rows.push((1001,"← Предыдущая страница".into()));}
                if group!=0&&!raw.is_empty()&&i64::from(next)<total&&history.len()<1024{rows.push((1002,format!("Следующая страница · {next}/{total} →")));}
                if group==0&&total>raw.len() as i64{self.alert("Telegram вернул не весь список. Уточни имя или введи точный ID.");}
                if rows.is_empty(){self.alert(if ex["direct"].is_number(){"Участник не найден."}else if ex["query"].as_str().is_some_and(|s|!s.is_empty()){"Совпадений нет. Измените запрос."}else{"Список участников пуст."});return true}
                let n=self.gmenu(&rows);if n==1001||n==1002{
                    let next=if n==1001{history.pop().map_or(0,|p|number(&p["offset"]) as i32)}else{
                        history.push(json!({"offset":offset,"seen":members.iter().map(|m|m["member_id"].clone()).collect::<Vec<_>>()}));next
                    };
                    self.member_page(chat,group,&ex["status"],ex["query"].as_str().unwrap_or(""),next,&json!(history));return true
                }
                let Some(member)=n.checked_sub(1).and_then(|i|members.get(i))else{return true};
                let Some((is_chat,id))=sender(&member["member_id"])else{return true};
                let my=&ex["status"];let status=&member["status"];let title=self.group_identity_title(is_chat,id);
                let mut actions=vec![(1,format!("Открыть {} · {title}",if is_chat{"чат"}else{"профиль"}))];
                // Anonymous send-as chat identities are not deanonymized or
                // treated as a user that can become administrator. TDLib lists
                // chat identities only as Left/Banned: allow safe navigation.
                if !is_chat&&id!=me&&status["@type"]!="chatMemberStatusCreator"{
                    if status["@type"]=="chatMemberStatusAdministrator"{
                        if status["can_be_edited"]==true&&status_allows(my,"can_promote_members"){actions.push((2,"Снять права администратора…".into()));actions.push((3,"Изменить права администратора…".into()));}
                    }else if matches!(status["@type"].as_str(),Some("chatMemberStatusMember"|"chatMemberStatusRestricted")){
                        if status_allows(my,"can_promote_members")&&status["@type"]=="chatMemberStatusMember"{actions.push((3,"Назначить администратором…".into()));}
                        if status_allows(my,"can_restrict_members"){actions.push((4,"Удалить участника…".into()));}
                    }
                }
                let a=self.gmenu_danger(&actions,&[2,4]);
                if self.group_account()!=Some(me)||self.model.borrow().current_id()!=Some(chat){return true}
                if a==1 {
                    if is_chat{self.open_chat_profile(id);}else{self.open_user_profile(id);}
                }else if matches!(a,2..=4)&&actions.iter().any(|r|r.0==a)&&self.approve("Изменить роль участника?",&format!("{title}\n{}",actions.iter().find(|r|r.0==a).unwrap().1),"Изменить"){
                    let next=match a{2=>json!({"@type":"chatMemberStatusMember","member_until_date":0}),3=>{let Some(role)=self.admin_rights(my,status,id)else{return true};role},_=>json!({"@type":"chatMemberStatusLeft"})};
                    // Read actor and target membership again immediately before
                    // requesting a mutation; do not act on a stale popup.
                    self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":me}}),"member_actor_check",json!({"chat":chat,"actor_status":my,"member_id":member["member_id"],"old_status":status,"new_status":next,"required":if a==4{"can_restrict_members"}else{"can_promote_members"}}));
                }
            },
            "member_actor_check"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                let permission=ex["required"].as_str().unwrap_or_default();if sender(&v["member_id"])!=Some((false,me))||v["status"]!=ex["actor_status"]||!status_allows(&v["status"],permission){self.alert("Ваши права изменились. Откройте управление заново.");return true}
                self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":ex["member_id"]}),"member_target_check",json!({"chat":chat,"member_id":ex["member_id"],"old_status":ex["old_status"],"new_status":ex["new_status"]}));
            },
            "member_target_check"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                if v["member_id"]!=ex["member_id"]||v["status"]!=ex["old_status"]{self.alert("Роль участника изменилась. Откройте управление заново.");return true}
                self.group_request(json!({"@type":"setChatMemberStatus","chat_id":chat,"member_id":ex["member_id"],"status":ex["new_status"]}),"changed",json!({"chat":chat}));
            },
            "senders"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                let candidates=v["senders"].as_array().into_iter().flatten().filter(|s|s["needs_premium"]!=true&&sender(&s["sender"]).is_some()).cloned().collect::<Vec<_>>();
                let rows=candidates.iter().enumerate().map(|(i,s)|{
                    let (channel,id)=sender(&s["sender"]).unwrap();(i+1,format!("{} · {}",self.group_identity_title(channel,id),if channel{"От имени чата"}else{"Личный профиль"}))
                }).collect::<Vec<_>>();
                if rows.len()<2{self.model.borrow_mut().group_state.sender_choices.insert(chat,(rows.len(),std::time::Instant::now()));self.input_visible();self.redraw();return true}
                let n=self.gmenu(&rows);let Some(s)=n.checked_sub(1).and_then(|i|candidates.get(i))else{return true};
                let (is_chat,id)=sender(&s["sender"]).unwrap();
                if self.model.borrow().current_id()==Some(chat)&&self.approve("Отправлять от имени…", &self.group_identity_title(is_chat,id),"Выбрать"){
                    self.group_request(json!({"@type":"getChatAvailableMessageSenders","chat_id":chat}),"sender_check",json!({"chat":chat,"sender":s["sender"]}));
                }
            },
            "sender_check"=>{
                if self.model.borrow().current_id()!=Some(chat){return true}
                if !v["senders"].as_array().is_some_and(|a|a.iter().any(|s|s["sender"]==ex["sender"]&&s["needs_premium"]!=true)){self.alert("Выбранный отправитель больше недоступен.");return true}
                if self.group_request(json!({"@type":"setChatMessageSender","chat_id":chat,"message_sender_id":ex["sender"]}),"sender_set",json!({"chat":chat,"sender":ex["sender"]})){
                    self.model.borrow_mut().group_state.sender_pending=Some(chat);self.redraw();
                }else{self.alert("Не удалось сменить отправителя.");}
            },
            "sender_set"=>{if v["@type"]=="ok"{let mut m=self.model.borrow_mut();m.group_state.sender_pending=None;if let Some(&i)=m.ids.get(&chat){m.chats[i].send_as=ex["sender"].clone();}drop(m);self.redraw();}},
            "thread_rights"=>{if v["can_get_message_thread"]==true&&self.model.borrow().current_id()==Some(chat){self.group_request(json!({"@type":"getMessageThread","chat_id":chat,"message_id":ex["id"]}),"thread",json!({"chat":chat,"id":ex["id"]}));}else{self.alert("Обсуждение этого сообщения недоступно.");}},
            "linked_thread"=>{
                let target=number(&v["chat_id"]);let root=number(&v["message_thread_id"]);let post=number(&ex["id"]);
                if target==0||root==0{self.alert("Обсуждение недоступно.");return true}
                self.open_scope_at(crate::group_data::Scope{chat:target,id:root,saved:false,title:"Комментарии".into(),origin_chat:chat,origin_message:post},post);
            },
            "thread"=>{
                let target=number(&v["chat_id"]);let root=number(&v["message_thread_id"]);
                if target==0||root==0{self.alert("Обсуждение недоступно.");return true}
                if self.model.borrow().current_id()!=Some(chat){return true}
                self.open_scope(crate::group_data::Scope{chat:target,id:root,saved:false,title:"Комментарии к публикации".into(),origin_chat:chat,origin_message:number(&ex["id"])});
            },
            "scope_chat"=>{
                let key=number(&ex["scope"]) as i32;
                let scope={let mut m=self.model.borrow_mut();m.group_state.scope_pending.remove(&key);m.group_state.scopes.get(&key).cloned()};
                if let Some(scope)=scope.filter(|s|v["@type"]=="chat"&&number(&v["id"])==s.chat){
                    self.model.borrow_mut().chat_update(v);self.open_scope_at(scope,number(&ex["anchor"]));
                }
            },
            "saved"=>self.show_saved_menu(),
            "saved_origin"=>{
                let f=&v["forward_info"];let source=&f["source"];let origin=&f["origin"];
                let (chat,id)=if number(&source["chat_id"])!=0 { (number(&source["chat_id"]),number(&source["message_id"])) }
                    else if origin["@type"]=="messageOriginChannel" {(number(&origin["chat_id"]),number(&origin["message_id"]))}else{(0,0)};
                if v["@type"]!="message" || v["can_be_forwarded"]==false || chat==0 || id==0 {
                    self.alert("Доступная ссылка на оригинал отсутствует.");return true;
                }
                self.group_request(json!({"@type":"getMessage","chat_id":chat,"message_id":id}),"saved_origin_verified",json!({"chat":chat,"id":id}));
            },
            "saved_origin_verified"=>{
                if v["@type"]=="message" && number(&v["id"])==number(&ex["id"]) && number(&v["chat_id"])==chat {
                    self.group_request(json!({"@type":"getChat","chat_id":chat}),"open_link",json!({"chat":chat,"id":ex["id"]}));
                }else{self.alert("Оригинал недоступен.");}
            },
            _=>{}
        }
        true
    }
}
