use super::*;
use crate::live::number;
use serde_json::{json, Value};
#[derive(Default)]
pub struct Search {
    pub active: bool,
    generation: u64,
    pub rows: Vec<ResultRow>,
    pub first: usize,
    pub label: String,
    request: Value,
    date: Option<(u16, u16, u16)>,
    pub more: bool,
    saved_scope:Option<(i64,i32,i64)>,
    pub back: Vec<(i64, i32, i64, i32)>,
}
#[derive(Clone)]
pub struct ResultRow {
    pub chat: i64,
    pub id: i64,
    pub title: String,
    pub detail: String,
    pub contact: bool,
}
impl Search {
    pub fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            back: std::mem::take(&mut self.back),
            ..Default::default()
        };
    }
    fn start(&mut self, label: &str) {
        self.reset();
        self.active = true;
        self.label = label.into();
    }
    fn push(&mut self, r: ResultRow) {
        if r.chat != 0 && !self.rows.iter().any(|a| a.chat == r.chat && a.id == r.id) {
            self.rows.push(r)
        }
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
        let g = self.model.borrow().find.generation;
        req["@extra"] = json!({"op":"find","gen":g,"kind":kind});
        self.send(req)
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
        self.model
            .borrow_mut()
            .find
            .start("Чаты и контакты · Telegram");
        if crate::group_data::telegram_link(q).is_some(){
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
        let topic=self.current_topic();
        let req=json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":topics::target(topic),"query":tag,"sender_id":null,"from_message_id":0,"offset":0,"limit":50,"filter":null});
        {
            let mut m=self.model.borrow_mut();
            m.find.start(&format!("Хэштег · {tag}"));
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
        let m = self.model.borrow();
        let f = &m.find;
        if let Some((y, mo, d)) = f.date {
            if f.request["@type"] == "searchChatMessages" {
                let end = date(&format!("{y}-{mo}-{d}")).map_or(0, |x| x.2);
                self.ask_find(json!({"@type":"getChatMessageByDate","chat_id":f.request["chat_id"],"date":end}),"date");
                return;
            }
        }
        self.ask_find(f.request.clone(), "messages");
    }
    pub fn find_more(&self) {
        let req = {
            let mut m = self.model.borrow_mut();
            let f = &mut m.find;
            if !f.more {
                return;
            }
            f.more = false;
            f.request.clone()
        };
        self.ask_find(req,"messages");
    }
    pub unsafe fn find_event(&self, v: &Value) {
        let ex = &v["@extra"];
        let kind = ex["kind"].as_str().unwrap_or_default();
        let mut m = self.model.borrow_mut();
        if ex["gen"].as_u64() != Some(m.find.generation) || !m.find.active {
            return;
        }
        if v["@type"] == "error" {
            if kind != "list" {
                m.find.label = "Не удалось найти · проверь запрос".into();
            }
            return;
        }
        if let Some(value) = kind.strip_prefix("resolve:") {
            let id = value.parse().unwrap_or_default();
            let chat = number(&v["id"]);
            m.chat_update(v);
            if m.ids.contains_key(&chat) {
                drop(m);
                self.jump(chat, id, true)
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
                m.chat_update(v);
                drop(m);
                self.jump(chat, 0, true);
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
                let contact = v["user_ids"].is_array();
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
                        contact,
                    });
                }
            }
            "messages" => {
                let mut past = false;
                for raw in v["messages"].as_array().into_iter().flatten() {
                    let Some(msg) = dialogs::message(raw) else {
                        continue;
                    };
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
                        contact: false,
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
        let saved_scope=self.model.borrow().find.saved_scope;
        if let Some(r) = row {
            if r.contact && !self.model.borrow().ids.contains_key(&r.chat) {
                self.ask_find(
                    json!({"@type":"createPrivateChat","user_id":r.chat,"force":false}),
                    "open",
                );
            } else if let Some((me,topic,_))=saved_scope{
                if self.model.borrow().current_id()==Some(me)&&self.current_topic()==topic&&r.chat==me{self.jump_same_topic(me,r.id,topic)}else{self.alert("Открой исходный источник Избранного для результата поиска.");}
            } else {
                self.jump(r.chat, r.id, true)
            }
        } else {
            self.find_more()
        }
    }
    pub unsafe fn jump(&self, chat: i64, id: i64, remember: bool) {
        let mut m = self.model.borrow_mut();
        let Some(&i) = m.ids.get(&chat) else {
            if chat != 0 {
                m.find.start("Открываю чат…");
                drop(m);
                self.ask_find(
                    json!({"@type":"getChat","chat_id":chat}),
                    &format!("resolve:{id}"),
                );
                return;
            }
            drop(m);
            self.alert("Чат недоступен.");
            return;
        };
        if remember {
            if let Some(c) = m.selected() {
                if let (Some(old), Some((row, y))) = (m.current_id(), c.visible.get()) {
                    let topic = c.forum.active;
                    if m.find.back.len() >= 32 {
                        m.find.back.remove(0);
                    }
                    m.find.back.push((old, topic, row, y));
                }
            }
        }
        m.find.reset();
        drop(m);
        self.show_topics(false);
        SetWindowTextW(self.search, w!(""));
        if id != 0 {
            let change = {
                let m = self.model.borrow();
                let c = &m.chats[i];
                c.forum.active != 0 && !c.recent.iter().any(|r| r.data.id == id)
            };
            if change {
                self.select(i);
                self.show_topics(false);
                self.switch_topic(0);
            }
            let mut m = self.model.borrow_mut();
            let c = &mut m.chats[i];
            c.position = Some((id, HEAD + 64));
            c.highlight = id;
        }
        self.select(i);
        self.show_topics(false);
    }
    pub unsafe fn jump_same_topic(&self,chat:i64,id:i64,topic:i32){
        let mut m=self.model.borrow_mut();
        if m.current_id()!=Some(chat)||m.selected().is_none_or(|c|c.forum.active!=topic){return}
        if let Some((old,y))=m.selected().and_then(|c|c.visible.get()){
            if m.find.back.len()>=32{m.find.back.remove(0);}
            m.find.back.push((chat,topic,old,y));
        }
        m.find.reset();
        let idx=m.active;
        m.chats[idx].position=Some((id,HEAD+64));m.chats[idx].highlight=id;
        drop(m);
        self.show_topics(false);
        self.open_chat(None,Some(chat));self.redraw();
    }
    pub unsafe fn jump_back(&self) {
        let last = self.model.borrow_mut().find.back.pop();
        if let Some((chat, topic, row, y)) = last {
            let idx = self.model.borrow().ids.get(&chat).copied();
            if let Some(i) = idx {
                self.select(i);
                self.show_topics(false);
                if self.current_topic() != topic {
                    self.switch_topic(topic);
                }
                let mut m = self.model.borrow_mut();
                m.chats[i].position = Some((row, y));
                m.chats[i].highlight = 0;
                drop(m);
                self.open_chat(None, Some(chat));
            }
        }
    }
}
