use super::*;
use crate::live::number;
use serde_json::{json, Value};
#[derive(Default)]
pub struct Search {
    pub active: bool,
    generation: u64,
    serial:u64,
    pending:std::collections::BTreeMap<u64,(Value,String,std::time::Instant)>,
    failures:Vec<(Value,String)>,
    pub selected:usize,
    pub tab_mode:bool,
    pub tab_searched:bool,
    pub tab_query:String,
    pub rows: Vec<ResultRow>,
    pub first: usize,
    pub label: String,
    request: Value,
    date: Option<(u16, u16, u16)>,
    pub more: bool,
    saved_scope:Option<(i64,i32,i64)>,
    local_scope:Option<(i64,i32,Value)>,
}
#[derive(Clone)]
pub struct ResultRow {
    pub chat: i64,
    pub id: i64,
    pub title: String,
    pub detail: String,
    pub contact: bool,
    pub topic:i32,
}
impl ResultRow{
    pub fn display_title<'a>(&'a self,m:&'a Model)->&'a str{
        if self.id==0&&self.topic==0 {
            if let Some(c)=m.ids.get(&self.chat).and_then(|i|m.chats.get(*i)){if !c.name.trim().is_empty(){return &c.name}}
            if self.contact{if let Some(name)=m.users.get(&self.chat){if !name.trim().is_empty(){return name}}}
        }
        &self.title
    }
}
impl Search {
    pub fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Default::default()
        };
    }
    fn start(&mut self, label: &str) {
        self.reset();
        self.active = true;
        self.label = label.into();
    }
    pub fn pending(&self)->bool{!self.pending.is_empty()}
    pub fn failed(&self)->bool{!self.failures.is_empty()}
    pub fn status(&self)->&'static str{match (self.pending(),self.failed(),self.rows.is_empty()){(true,_,true)=>"Ищу…",(true,_,false)=>"Ищу ещё…",(false,true,true)=>"Ошибка поиска",(false,true,false)=>"Частичные результаты",(false,false,true)=>"Нет результатов",_=>""}}
    fn push(&mut self, r: ResultRow) {
        if r.chat==0{return}
        if let Some(old)=self.rows.iter_mut().find(|a|a.chat==r.chat&&a.id==r.id&&a.topic==r.topic){
            old.contact|=r.contact;
            if old.title.starts_with("Telegram · ")&&!r.title.starts_with("Telegram · "){old.title=r.title;}
            if old.detail.is_empty(){old.detail=r.detail;}
        }else{self.rows.push(r)}
    }
}
fn date(s: &str) -> Option<((u16, u16, u16), i64, i64)> {
    let mut nums = s.split('-').map(|n| n.parse::<u16>().ok());
    let (y, m, d) = (nums.next()??, nums.next()??, nums.next()??);
    if nums.next().is_some() || !(1970..=2037).contains(&y) {
        return None;
    }
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    local.wYear = y;
    local.wMonth = m;
    local.wDay = d;
    let timestamp = |time: &SYSTEMTIME| unsafe {
        use windows_sys::Win32::System::Time::*;
        let mut utc = zeroed();
        let mut ft: FILETIME = zeroed();
        if TzSpecificLocalTimeToSystemTime(null(), time, &mut utc) == 0
            || SystemTimeToFileTime(&utc, &mut ft) == 0
        {
            return None;
        }
        Some(
            ((i64::from(ft.dwHighDateTime) << 32) + i64::from(ft.dwLowDateTime)) / 10000000
                - 11644473600,
        )
    };
    let from = timestamp(&local)?;
    local.wHour = 23;
    local.wMinute = 59;
    local.wSecond = 59;
    Some(((y, m, d), from, timestamp(&local)?))
}
impl App {
    fn ask_find(&self, mut req: Value, kind: &str) -> bool {
        let (g,id)={let mut m=self.model.borrow_mut();let f=&mut m.find;f.serial=f.serial.wrapping_add(1);(f.generation,f.serial)};
        let original=req.clone();req["@extra"]=json!({"op":"find","gen":g,"kind":kind,"request":id});
        let ok=self.send(req);let mut m=self.model.borrow_mut();let f=&mut m.find;
        if f.generation==g{if ok{f.pending.insert(id,(original,kind.into(),std::time::Instant::now()));}else if !kind.starts_with("metadata-"){f.failures.push((original,kind.into()));}}
        ok
    }
    pub unsafe fn start_tab_search(&self){
        self.show_topics(false);SetWindowTextW(self.search,w!(""));self.tab_search_changed("");SetFocus(self.search);self.left_redraw();
    }
    pub unsafe fn tab_search_changed(&self,q:&str){
        let mut m=self.model.borrow_mut();let current=m.current_id();let opened=self.resume.borrow().tabs.rows.clone();
        let mut rows=vec![];
        for c in m.chats.iter().filter(|c|!c.private){let Some(d)=c.real.as_ref()else{continue};if crate::secret_data::is_secret(d.id){continue}
            let detail=if opened.iter().any(|k|k.chat==d.id&&k.topic==0){"Уже во вкладках · все темы"}else{"Диалог"};
            if let Some(score)=crate::nav_data::score(&c.name,detail,q){rows.push((score,d.date,ResultRow{chat:d.id,id:0,topic:0,title:c.name.clone(),detail:detail.into(),contact:false}));}
            for t in &c.forum.topics{let title=format!("{} · {}",c.name,t.name);let detail=if opened.iter().any(|k|k.chat==d.id&&k.topic==t.id){"Тема · уже во вкладках"}else{"Тема"};if let Some(score)=crate::nav_data::score(&title,detail,q){rows.push((score,d.date,ResultRow{chat:d.id,id:0,topic:t.id,title,detail:detail.into(),contact:false}));}}
        }rows.sort_by_key(|(score,date,_)|(std::cmp::Reverse(*score),std::cmp::Reverse(*date)));
        let f=&mut m.find;f.start("Открыть во вкладке");f.tab_mode=true;f.tab_query=q.into();f.rows=rows.into_iter().map(|(_,_,x)|x).collect();
        if q.is_empty(){if let Some(id)=current{if let Some(i)=f.rows.iter().position(|r|r.chat==id){f.selected=i;}}}
    }
    pub unsafe fn find_move(&self,delta:i32){
        let mut m=self.model.borrow_mut();let f=&mut m.find;if f.rows.is_empty(){return}f.selected=f.selected.saturating_add_signed(delta as isize).min(f.rows.len()-1);let cap=((self.geo.get().h-TOP)/crate::model::chat_row_height()).max(1)as usize;if f.selected<f.first{f.first=f.selected}else if f.selected>=f.first+cap{f.first=f.selected+1-cap}drop(m);self.left_redraw();
    }
    pub unsafe fn find_enter(&self){
        let (tab,pending,empty,selected,first,failed)={let m=self.model.borrow();let f=&m.find;(f.tab_mode,f.pending(),f.rows.is_empty(),f.selected,f.first,f.failed())};
        if tab&&!pending&&empty&&!failed&&!self.model.borrow().find.tab_searched&&!get_text(self.search).trim().is_empty(){self.search_chats();return}if empty{if failed{self.find_more();}return}self.result_click(selected.saturating_sub(first));
    }
    pub unsafe fn find_tick(&self){
        self.chat_tabs_metadata_tick();
        let changed={let mut m=self.model.borrow_mut();let f=&mut m.find;let stale=f.pending.iter().filter_map(|(&id,(_,_,at))|(at.elapsed().as_secs()>=30).then_some(id)).collect::<Vec<_>>();for id in &stale{if let Some((q,k,_))=f.pending.remove(id){if !k.starts_with("metadata-"){f.failures.push((q,k));}}}!stale.is_empty()};if changed{self.left_redraw();}
    }
    pub unsafe fn search_chats(&self) {
        let text = get_text(self.search);
        let q = text.trim();
        if q.is_empty() || !self.model.borrow().ready || self.model.borrow().bot {
            let i = {
                let m = self.model.borrow();
                let i = m.filtered().nth(m.first);
                i
            };
            if let Some(i) = i {
                self.select(i)
            }
            return;
        }
        let tab=self.model.borrow().find.tab_mode;
        if tab{self.tab_search_changed(q);{let mut m=self.model.borrow_mut();m.find.label="Вкладка · Telegram".into();m.find.tab_searched=true;}}
        else{self.model.borrow_mut().find.start("Чаты и контакты · Telegram");}
        if !tab&&crate::group_data::telegram_link(q).is_some(){
            self.model.borrow_mut().find.reset();
            self.group_link(q);
                } else if let Some(name) = q.strip_prefix('@') {
            self.ask_find(json!({"@type":"searchPublicChat","username":name}), "open");
        } else {
            for method in [
                "searchChats",
                "searchChatsOnServer",
                "searchPublicChats",
                "searchContacts",
            ] {
                self.ask_find(
                    json!({"@type":method,"query":q,"limit":50,"type_filter":null}),
                    "list",
                );
            }
        }
        self.left_redraw();
    }
    pub unsafe fn start_saved_tag_search(&self,me:i64,topic:i32,src:i64,tag:Value,q:&str,label:&str){
        if self.model.borrow().current_id()!=Some(me)||self.current_topic()!=topic||self.locked.get(){return}
        self.show_topics(false);SetWindowTextW(self.search,accounts::wide(q).as_ptr());
        let req=json!({"@type":"searchSavedMessages","saved_messages_topic_id":src,"tag":tag,"query":q,"from_message_id":0,"offset":0,"limit":50});
        {let mut m=self.model.borrow_mut();m.find.start(label);m.find.saved_scope=Some((me,topic,src));m.find.request=req.clone();}
        self.ask_find(req,"messages");self.left_redraw();
    }
    pub unsafe fn search_hashtag(&self,tag:&str){
        let Some(chat)=self.model.borrow().current_id()else{return};
        if self.model.borrow().bot||!self.model.borrow().ready||!tag.starts_with('#'){return}
        self.show_topics(false);
        SetWindowTextW(self.search,accounts::wide(tag).as_ptr());
        let topic=self.current_topic();let target=self.current_topic_target();
        let req=json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":target,"query":tag,"sender_id":null,"from_message_id":0,"offset":0,"limit":50,"filter":null});
        {
            let mut m=self.model.borrow_mut();
            m.find.start(&format!("Хэштег · {tag}"));
            m.find.local_scope=Some((chat,topic,target));
            m.find.request=req.clone();
        }
        self.ask_find(req,"messages");self.left_redraw();
    }
    pub unsafe fn search_messages(&self, global: bool) {
        let (chat, me) = {
            let m = self.model.borrow();
            if m.bot || !m.ready {
                return;
            }
            (m.current_id().unwrap_or(0), m.me)
        };
        if chat == 0 && !global {
            return;
        }
        self.show_topics(false);
        self.busy.set(true);
        let answer = modal::prompt(
            self.hwnd,
            if global {
                "Поиск во всех чатах"
            } else {
                "Поиск в переписке"
            },
            if global {
                "Текст, дата:2026-12-24, тип:фото / видео / файл / ссылка"
            } else {
                "Текст, от:я / @имя / ID, дата:2026-12-24, тип:фото / видео / файл / ссылка"
            },
            false,
            512,
        );
        self.busy.set(false);
        let Some(q) = answer.filter(|q| !q.trim().is_empty()) else {
            return;
        };
        let topic=self.current_topic();let target=self.current_topic_target();
        let mut words = Vec::new();
        let mut filter = Value::Null;
        let mut sender = Value::Null;
        let mut author = None;
        let mut day = None;
        for part in q.split_whitespace() {
            if let Some(kind) = part.strip_prefix("тип:") {
                let name = match kind {
                    "фото" => "Photo",
                    "видео" => "Video",
                    "файл" => "Document",
                    "ссылка" => "Url",
                    "аудио" => "Audio",
                    "голос" => "VoiceNote",
                    "опрос" => "Poll",
                    "закреп" => "Pinned",
                    _ => {
                        self.alert("Неизвестный тип сообщения.");
                        return;
                    }
                };
                filter = json!({"@type":format!("searchMessagesFilter{name}")});
            } else if let Some(s) = part.strip_prefix("дата:") {
                day = date(s);
                if day.is_none() {
                    self.alert("Укажи дату в формате ГГГГ-ММ-ДД.");
                    return;
                }
            } else if let Some(s) = part.strip_prefix("от:") {
                if global {
                    self.alert("Фильтр автора доступен внутри чата.");
                    return;
                }
                if let Some(u) = s.strip_prefix('@') {
                    author = Some(u);
                } else {
                    let id = if s == "я" {
                        me
                    } else {
                        s.parse().unwrap_or(0)
                    };
                    if id == 0 {
                        self.alert("Укажи от:я, от:@имя или от:ID.");
                        return;
                    }
                    sender = if id > 0 {
                        json!({"@type":"messageSenderUser","user_id":id})
                    } else {
                        json!({"@type":"messageSenderChat","chat_id":id})
                    };
                }
            } else {
                words.push(part)
            }
        }
        let query = words.join(" ");
        let req = if global {
            json!({"@type":"searchMessages","query":query,"offset":"","limit":50,"filter":filter,"min_date":day.map_or(0,|x|x.1),"max_date":day.map_or(0,|x|x.2)})
        } else {
            json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":self.current_topic_target(),"sender_id":sender,"query":query,"from_message_id":0,"offset":0,"limit":50,"filter":filter})
        };
        SetWindowTextW(self.search, accounts::wide(&q).as_ptr());
        {
            let mut m = self.model.borrow_mut();
            let f = &mut m.find;
            f.start(if global {
                "Сообщения · все чаты"
            } else {
                "Сообщения · текущий чат"
            });
            f.local_scope=(!global).then_some((chat,topic,target));
            f.request = req;
            f.date = day.map(|x| x.0);
        }
        if let Some(u) = author {
            self.ask_find(json!({"@type":"searchPublicChat","username":u}), "author");
        } else {
            self.find_date();
        }
        self.left_redraw();
    }
    fn find_date(&self) {
        let (req,d)={let m=self.model.borrow();(m.find.request.clone(),m.find.date)};
        if let Some((y,mo,d))=d{if req["@type"]=="searchChatMessages"{let end=date(&format!("{y}-{mo}-{d}")).map_or(0,|x|x.2);self.ask_find(json!({"@type":"getChatMessageByDate","chat_id":req["chat_id"],"date":end}),"date");return}}
        self.ask_find(req,"messages");
    }
    pub fn find_more(&self) {
        let retry={let mut m=self.model.borrow_mut();let f=&mut m.find;if f.pending(){return}std::mem::take(&mut f.failures)};
        if !retry.is_empty(){for (q,k) in retry{self.ask_find(q,&k);}unsafe{self.left_redraw();}return}
        if {let m=self.model.borrow();m.find.tab_mode&&!m.find.tab_searched&&!m.find.tab_query.trim().is_empty()}{unsafe{self.search_chats();}return}
        let req={let mut m=self.model.borrow_mut();let f=&mut m.find;if !f.more{return}f.more=false;f.request.clone()};self.ask_find(req,"messages");unsafe{self.left_redraw();}
    }
    pub unsafe fn find_event(&self, v: &Value) {
        let ex = &v["@extra"];
        let kind = ex["kind"].as_str().unwrap_or_default();
        let mut m = self.model.borrow_mut();
        if ex["gen"].as_u64() != Some(m.find.generation) || !m.find.active {
            return;
        }
        let Some((req,expected,_))=ex["request"].as_u64().and_then(|id|m.find.pending.remove(&id))else{return};
        if expected!=kind{return}
        let response=v["@type"].as_str().unwrap_or_default();
        let valid=match kind{"list"=>matches!(response,"chats"|"users"),"messages"=>matches!(response,"messages"|"foundChatMessages"|"foundMessages"),"date"=>response=="message","open"|"author"=>response=="chat","link"=>response=="messageLinkInfo","metadata-chat"=>response=="chat","metadata-user"=>response=="user",k if k.starts_with("resolve:")=>response=="chat",_=>false};
        if !valid {if !kind.starts_with("metadata-"){m.find.failures.push((req,expected));}return}
        if kind=="metadata-chat"||kind=="metadata-user"{
            let id=number(&v["id"]);
            if id==number(&req[if kind=="metadata-chat"{"chat_id"}else{"user_id"}])&&m.find.rows.iter().any(|r|r.id==0&&r.chat==id){
                if kind=="metadata-chat"{m.chat_update(v);m.topic_update(v);}else{m.users.insert(id,dialogs::person(v));}
            }
            drop(m);self.left_redraw();return;
        }
        if let Some(value) = kind.strip_prefix("resolve:") {
            let (id,topic)=value.split_once(':').map_or((value,"0"),|p|p);
            let id=id.parse().unwrap_or_default();let topic=topic.parse().unwrap_or_default();
            let chat = number(&v["id"]);
            if chat!=number(&req["chat_id"]){return}
            m.chat_update(v);m.topic_update(v);
            if m.ids.contains_key(&chat) {
                drop(m);
                if topic>0{self.jump_forum_result(chat,id,topic);}else{self.jump(chat,id,true)}
            } else {
                m.find.label = "Чат недоступен".into();
            }
            return;
        }
        match kind {
            "link" => {
                let chat = number(&v["chat_id"]);
                let id = number(&v["message"]["id"]);
                drop(m);
                self.jump(chat, id, true);
            }
            "open" => {
                let chat = number(&v["id"]);
                let tab=m.find.tab_mode;m.chat_update(v);drop(m);
                if tab&&!crate::secret_data::is_secret(chat){self.model.borrow_mut().find.reset();self.chat_tab_open(chat,0);}else{self.jump(chat,0,true);}
            }
            "author" => {
                let chat = number(&v["id"]);
                m.find.request["sender_id"] = if chat > 0 {
                    json!({"@type":"messageSenderUser","user_id":chat})
                } else {
                    json!({"@type":"messageSenderChat","chat_id":chat})
                };
                drop(m);
                self.find_date();
            }
            "date" => {
                m.find.request["from_message_id"] = v["id"].clone();
                let req = m.find.request.clone();
                drop(m);
                self.ask_find(req, "messages");
            }
            "list" => {
                let contact = v["user_ids"].is_array();let mut resolve=vec![];
                for id in v[if contact { "user_ids" } else { "chat_ids" }]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(number)
                {
                    let c = m.ids.get(&id).map(|&i| &m.chats[i]);
                    let title = c
                        .map(|c| c.name.clone())
                        .or_else(|| m.users.get(&id).cloned())
                        .unwrap_or_else(|| format!("Telegram · {id}"));
                    if title.starts_with("Telegram · ")&&resolve.len()<50{resolve.push(id);}
                    let detail = if contact {
                        "Контакт".into()
                    } else {
                        c.and_then(|c| c.real.as_ref())
                            .map(|d| d.preview.clone())
                            .unwrap_or_default()
                    };
                    m.find.push(ResultRow {
                        chat: id,
                        id: 0,
                        title,
                        detail,
                        contact,topic:0,
                    });
                }
                drop(m);for id in resolve{let (q,k)=if contact{(json!({"@type":"getUser","user_id":id}),"metadata-user")}else{(json!({"@type":"getChat","chat_id":id}),"metadata-chat")};self.ask_find(q,k);}
                self.left_redraw();return;
            }
            "messages" => {
                let mut past = false;
                for raw in v["messages"].as_array().into_iter().flatten() {
                    let Some(msg) = dialogs::message(raw) else {
                        continue;
                    };
                    if let Some((chat,_,target))=&m.find.local_scope{if msg.chat_id!=*chat||!crate::text_data::in_topic(target,raw){continue}}
                    if let Some((me,_,src))=m.find.saved_scope{if msg.chat_id!=me||(src!=0&&(msg.topic["@type"]!="messageTopicSavedMessages"||number(&msg.topic["saved_messages_topic_id"])!=src)){continue}}
                    let day = live::day(msg.date);
                    if let Some(d) = m.find.date {
                        if day != Some(d) {
                            past |= day < Some(d);
                            continue;
                        }
                    }
                    let chat = msg.chat_id;
                    let name = m
                        .ids
                        .get(&chat)
                        .map(|&i| m.chats[i].name.clone())
                        .unwrap_or_else(|| m.author(&msg));
                    let title = if let Some((_, mo, d)) = day {
                        format!("{d:02}.{mo:02} · {name}")
                    } else {
                        name
                    };
                    m.find.push(ResultRow {
                        chat,
                        id: msg.id,
                        title,
                        detail: crate::notice::preview(chat, &crate::rich::preview_message(&msg)),
                        contact: false,topic:if msg.topic["@type"]=="messageTopicForum"{i32::try_from(number(&msg.topic["forum_topic_id"])).unwrap_or(0)}else{0},
                    });
                }
                let f = &mut m.find;
                if f.request["@type"] == "searchMessages" {
                    let next = &v["next_offset"];
                    f.more = !past
                        && next.as_str().is_some_and(|s| !s.is_empty())
                        && next != &f.request["offset"];
                    f.request["offset"] = next.clone();
                } else {
                    let next = &v["next_from_message_id"];
                    f.more = !past && number(next) != 0 && next != &f.request["from_message_id"];
                    f.request["from_message_id"] = next.clone();
                }
            }
            _ => {}
        }
    }
    pub unsafe fn result_click(&self, n: usize) {
        let row = {
            let m = self.model.borrow();
            m.find.rows.get(m.find.first + n).cloned()
        };
        let tab=self.model.borrow().find.tab_mode;let saved_scope=self.model.borrow().find.saved_scope;let local_scope=self.model.borrow().find.local_scope.clone();
        if let Some(r) = row {
            if r.contact && !self.model.borrow().ids.contains_key(&r.chat) {
                self.ask_find(
                    json!({"@type":"createPrivateChat","user_id":r.chat,"force":false}),
                    "open",
                );
            } else if tab{if !crate::secret_data::is_secret(r.chat){self.model.borrow_mut().find.reset();self.chat_tab_open(r.chat,r.topic);}} else if let Some((chat,topic,target))=local_scope{
                if self.model.borrow().current_id()==Some(chat)&&self.current_topic()==topic&&self.current_topic_target()==target&&r.chat==chat{self.jump_same_topic(chat,r.id,topic)}else{self.alert("Вернись в исходную область поиска.");}
            } else if let Some((me,topic,_))=saved_scope{
                if self.model.borrow().current_id()==Some(me)&&self.current_topic()==topic&&r.chat==me{self.jump_same_topic(me,r.id,topic)}else{self.alert("Открой исходный источник Избранного для результата поиска.");}
            } else if r.id>0&&r.topic>0{
                self.jump_forum_result(r.chat,r.id,r.topic);
            } else {
                self.jump(r.chat, r.id, true)
            }
        } else {
            self.find_more()
        }
    }
    unsafe fn jump_forum_result(&self,chat:i64,id:i64,topic:i32){
        if !self.model.borrow().ids.contains_key(&chat){
            self.model.borrow_mut().find.start("Открываю тему…");
            self.ask_find(json!({"@type":"getChat","chat_id":chat}),&format!("resolve:{id}:{topic}"));return
        }
        self.nav_leave_current(true);self.nav_cancel_seek();self.model.borrow_mut().find.reset();
        if !self.nav_restore_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic},row:id,y:HEAD+64,offset:0,latest:false}){self.alert("Тема недоступна.");}
    }
    pub unsafe fn jump(&self, chat:i64,id:i64,remember:bool){
        let mut m=self.model.borrow_mut();let Some(&i)=m.ids.get(&chat)else{if chat!=0{m.find.start("Открываю чат…");drop(m);self.ask_find(json!({"@type":"getChat","chat_id":chat}),&format!("resolve:{id}"));return}drop(m);self.alert("Чат недоступен.");return};let changed=m.current_id()!=Some(chat)||id!=0;m.find.reset();drop(m);
        if remember&&changed{self.nav_leave_current(true);}let _guard=self.nav_replay();self.nav_cancel_seek();self.show_topics(false);SetWindowTextW(self.search,w!(""));
        if self.model.borrow().current_id()!=Some(chat){self.select(i);}if self.model.borrow().current_id()!=Some(chat){return}self.show_topics(false);
        if id!=0{
            let change={let m=self.model.borrow();let c=&m.chats[i];c.forum.active!=0&&!c.recent.iter().any(|r|r.data.id==id)};
            if change{self.switch_topic(0);if self.current_topic()!=0{return}}
            self.nav_apply_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic:self.current_topic()},row:id,y:HEAD+64,offset:0,latest:false});
        }
        self.redraw();
    }
    pub unsafe fn jump_same_topic(&self,chat:i64,id:i64,topic:i32){if self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return}self.nav_leave_current(true);self.nav_cancel_seek();self.model.borrow_mut().find.reset();self.show_topics(false);self.nav_apply_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic},row:id,y:HEAD+64,offset:0,latest:false});}
    pub unsafe fn jump_back(&self){self.nav_step(false);}
    pub unsafe fn jump_forward(&self){self.nav_step(true);}
}


#[test]fn result_names_refresh_without_creating_private_chat(){
 let mut m=Model::new();let mut f=Search::default();
 let row=ResultRow{chat:123,id:0,topic:0,title:"Telegram · 123".into(),detail:"Контакт".into(),contact:true};
 f.push(row.clone());assert_eq!(f.rows[0].display_title(&m),"Telegram · 123");
 m.users.insert(123,"Новое имя".into());
 assert_eq!(f.rows[0].display_title(&m),"Новое имя");assert!(!m.ids.contains_key(&123));
 f.push(ResultRow{title:"Уточнённое имя".into(),contact:false,..row});
 assert_eq!(f.rows.len(),1);assert!(f.rows[0].contact);assert_eq!(f.rows[0].title,"Уточнённое имя");
}
