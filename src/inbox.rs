use super::*;
use crate::{accounts::wide, live::number};
use serde_json::{json, Value};
use std::time::Instant;

fn error_text(v: &Value) -> &'static str {
    if v["code"] == 429 {
        return "Telegram попросил сделать паузу. Попробуй позже.";
    }
    match v["message"].as_str().unwrap_or("") {
        "PHONE_NUMBER_INVALID" => "Проверь номер, включая код страны.",
        "PHONE_CODE_INVALID" | "CODE_INVALID" => "Неверный код. Нажми «Продолжить вход».",
        "PHONE_CODE_EXPIRED" => "Код устарел. Выбери профиль повторно.",
        "PASSWORD_HASH_INVALID" => "Неверный облачный пароль. Попробуй ещё раз.",
        "ACCESS_TOKEN_INVALID" | "ACCESS_TOKEN_EXPIRED" | "TOKEN_INVALID" => {
            "Токен бота недействителен. Проверь его в BotFather."
        }
        "API_ID_INVALID" => "Telegram отклонил параметры приложения.",
        "PHONE_NUMBER_BANNED" => "Номер заблокирован в Telegram.",
        _ => "Telegram отклонил запрос. Проверь введённые данные или повтори позже.",
    }
}
impl App {
    pub fn load_chats(&self, force: bool) {
        if !self.model.borrow().ready || self.loading.get() || (!force && self.done.get()) {
            return;
        }
        if self.model.borrow().bot {
            // Bot accounts get their dialogs from updates and local TDLib state.
            let ids: Vec<i64> = self.targets.borrow().iter().map(|t| t.chat).collect();
            for id in ids {
                self.send(
                    json!({"@type":"getChat","chat_id":id,"@extra":{"op":"bot_lookup","chat":id}}),
                );
            }
            return;
        }
        let folder = self.model.borrow().folders.active;
        self.loading.set(self.send(json!({"@type":"loadChats","chat_list":folders::list(folder),"limit":60,"@extra":{"op":"load","folder":folder}})));
    }
    pub unsafe fn refresh(&self) {
        if self.resume.borrow().load_failed{if let Some(p)=self.profile(){let me=self.model.borrow().me;self.restore_session(&p,me);if self.resume.borrow().load_failed{return}self.recall();}return}
        if self.model.borrow().demo {
            return;
        }
        if !self.model.borrow().ready {
            self.enter_auth();
            return;
        }
        self.load_chats(true);
        let id = self.model.borrow().current_id();
        if id.is_some() {
            self.open_chat(None, id);
            self.load_topics(false);
        }
    }
    pub fn open_chat(&self,old:Option<i64>,new:Option<i64>){self.open_chat_impl(old,new,false);}
    pub fn open_chat_cached(&self,old:Option<i64>,new:Option<i64>){self.open_chat_impl(old,new,true);}
    fn open_chat_impl(&self, old: Option<i64>, new: Option<i64>,use_cache:bool) {
        self.typing.set(None);
        let bot = self.model.borrow().bot;
        let _=old; // Open/close ownership is centralised; refresh is not a new open.
        if !bot{self.sync_open_chat(new);}
        let Some(id) = new else { return };if !bot&&self.resume.borrow().dev_archive.policy.access_revoked(id){return}
        let mut m = self.model.borrow_mut();
        let idx = m.active;
        let c = &mut m.chats[idx];
        c.read_error = false;
        c.divider=if c.forum.active==0{(c.unread>0).then_some(c.boundary)}else if c.forum.active>0{c.forum.topics.iter().find(|t|t.id==c.forum.active&&t.unread>0).map(|t|t.read)}else{None};
        if use_cache&&!bot{
            let key=crate::nav_data::Key{chat:id,topic:c.forum.active};let view=self.nav_saved_view(key).unwrap_or_else(||c.position.map(|(row,y)|crate::nav_data::View{key,row,y,offset:0,latest:false}).unwrap_or(crate::nav_data::View::latest(key)));
            if self.nav_apply_cached(c,view){drop(m);self.pins_start();return}
            if c.position.is_none()&&!view.latest{c.position=view.anchor();}
        }
        if !bot&&c.position.is_none(){if let Some(boundary)=c.divider.filter(|b|*b>0){c.position=Some((boundary,HEAD-35));}}
        let saved=c.position;
        self.nav.suppress_read.set(saved.is_some());
        c.visible.set(None);
        c.anchor.set(saved);
        c.newer = saved.is_some();
        c.has_more = true;
        let from = saved.map_or(0, |v| v.0);
        if bot {
            drop(m);
            self.bot_page(id, from, 0);
            return;
        }
        let mut request = c.forum.history(id,from);
        request["@extra"]["reset"] = json!(true);
        request["@extra"]["target"] = json!(from);
        if saved.is_some() {
            request["offset"] = json!(-20);
        }
        self.request_page(c, request);
        if c.forum.scope.is_none() && c.real
            .as_ref()
            .is_some_and(|d| d.kind == "channel" || d.kind == "private")
        {
            self.send(json!({"@type":"getChatSponsoredMessages","chat_id":id,"@extra":{"op":"sponsored","chat":id}}));
        }
        drop(m);self.pins_start();
    }
    pub fn request_page(&self, c: &mut Chat, mut request: Value) {
        c.page_token = c.page_token.wrapping_add(1);
        request["@extra"]["page_token"] = json!(c.page_token);
        c.loading = self.send(request.clone());
        c.retry = Some(request);
    }
    pub fn retry_page(&self) {
        let mut m = self.model.borrow_mut();
        let i = m.active;
        if let Some(c) = m.chats.get_mut(i) {
            if !c.loading {
                if let Some(req) = c.retry.clone() {
                    self.request_page(c, req);
                }
            }
        }
    }
    pub fn load_older(&self) {
        self.page(false,false,None)
    }
    pub fn load_newer(&self) {
        self.page(true,false,None)
    }
    pub fn load_history_edge(&self,forward:bool){
        let (range,older,newer)=self.ui.borrow().history.ghost_page_info();
        if if forward{newer}else{older}{
            let key={let m=self.model.borrow();m.selected().and_then(|c|c.real.as_ref().map(|d|(d.id,c.forum.active)))};
            if let Some((chat,topic))=key{let moved={let r=self.resume.borrow();!r.aux_blocked&&r.dev_archive.ghost_page(chat,topic,range,forward)};if moved{self.nav_preserve_anchor();self.ui.borrow_mut().history.invalidate();unsafe{self.redraw();}return}}
        }
        self.page(forward,true,None)
    }
    pub fn load_history_projected(&self,forward:bool,projected:Option<i64>){self.page(forward,false,projected)}
    fn page(&self, forward: bool,edge:bool,projected:Option<i64>) {
        let mut m = self.model.borrow_mut();
        let idx = m.active;
        let bot = m.bot;
        if !m.ready {
            return;
        }
        let Some(c) = m.chats.get_mut(idx) else {
            return;
        };
        if c.retry.is_some() || c.loading || (if forward { !c.newer } else { !c.has_more }) {
            return;
        }
        let n = c.recent.len();
        if !edge{if let Some(id) = projected.or_else(||c.visible.get().map(|v|v.0)) {
            if let Some(pos) = c.recent.iter().position(|l| l.data.id == id) {
                if (!forward && pos > 14) || (forward && n - pos > 36 && self.scroll.get() > 0) {
                    return;
                }
            }
        } else if n > 45 {
            return;
        }}
        let Some(row) = (if forward {
            c.recent.last()
        } else {
            c.recent.first()
        }) else {
            return;
        };
        let chat = row.data.chat_id;
        let from = row.data.id;
        if bot {
            drop(m);
            self.bot_page(chat, from, if forward { 1 } else { -1 });
            return;
        }
        let mut req = c.forum.history(chat,from);
        if forward {
            req["offset"] = json!(-44);
            req["@extra"]["forward"] = json!(true);
        }
        self.request_page(c, req);
    }
    pub fn nav_bot_view(&self,v:crate::nav_data::View){self.bot_page(v.key.chat,v.anchor().map_or(0,|p|p.0),0);}
    fn bot_page(&self, id: i64, from: i64, dir: i32) {
        let r = self.resume.borrow();
        let min = crate::resume::cutoff();
        let page = |lo, hi| {
            r.bot
                .range((id, lo)..=(id, hi))
                .filter(|(_, v)| number(&v["date"]) >= min)
                .map(|(_, v)| v.clone())
        };
        let mut items: Vec<_> = if dir > 0 {
            page(from, i64::MAX).take(45).collect()
        } else {
            page(i64::MIN, if from == 0 { i64::MAX } else { from })
                .rev()
                .take(45)
                .collect()
        };
        if dir == 0 && from != 0 {
            items.extend(page(from, i64::MAX).take(20));
        }
        drop(r);
        self.ingest_page(&json!({"@type":"messages","messages":items,"@extra":{"op":"history","chat":id,"from":from,"reset":dir==0,"forward":dir>0}}));
    }
    fn ingest_page(&self, v: &Value) {
        let ex = &v["@extra"];
        let id = number(&ex["chat"]);
        let from = number(&ex["from"]);
        let forward = ex["forward"] == true;
        let reset = ex["reset"] == true;
        let layout_anchor=self.nav_scroll_anchor();
        let mut m = self.model.borrow_mut();
        if self.resume.borrow().dev_archive.policy.access_revoked(id)||m.current_id() != Some(id) {
            return;
        }
        let idx = m.active;
        let c = &mut m.chats[idx];
        if i64::from(c.forum.active) != number(&ex["topic"]) {
            return;
        }
        if reset && ex["target"].is_number() && c.position.map_or(0, |p| p.0) != from {
            return;
        }
        if ex["page_token"].as_u64().is_some_and(|t| t != c.page_token) {
            return;
        }
        c.loading = false;
        if v["@type"] != "messages" {
            return;
        }
        let Some(items) = v["messages"].as_array() else {
            return;
        };
        c.retry = None;
        let mut anchor = if reset {
            c.position.take()
        } else {
            layout_anchor.or(c.visible.get())
        };
        if !reset && from != 0 && !c.recent.iter().any(|r| r.data.id == from) {
            return;
        }
        if reset {c.recent.clear();}
        let old = c.recent.len();
        c.paging = true;
        m.handle(v);
        let c = &mut m.chats[idx];
        c.paging = false;
        if reset&&from>0&&c.divider==Some(from)&&c.highlight==0&&ex["nav_exact"]!=true {
            if let Some(row) = c.recent.iter().find(|r| !r.data.out && r.data.id > from) {
                anchor = Some((row.data.id, HEAD + 45));
            }
        }
        if reset{c.newer=from!=0;if from==0{anchor=None;self.scroll.set(0);self.nav.suppress_read.set(false);}}
        if forward {
            c.newer = items.iter().any(|r| number(&r["id"]) > from);
        } else {
            c.has_more = items.iter().any(|r| from == 0 || number(&r["id"]) < from);
        }
        if c.recent.len()>135{let len=c.recent.len();let pos=anchor.and_then(|(id,_)|c.recent.iter().position(|r|r.data.id==id));let (start,end)=crate::nav_data::keep_window(len,135,forward||reset&&from==0,pos);if end<len{c.recent.truncate(end);c.newer=true;}if start>0{c.recent.drain(..start);c.has_more=true;}}
        if anchor.is_some_and(|(id,_)|!c.recent.iter().any(|r|r.data.id==id)){if let Some((id,y))=anchor{anchor=c.recent.iter().min_by_key(|r|r.data.id.abs_diff(id)).map(|r|(r.data.id,y));}}
        c.anchor.set(anchor);
        let retry = from == 0
            && !items.is_empty()
            && c.recent.len() < 10
            && (reset || old < c.recent.len());
        drop(m);
        if retry {
            self.load_older();
        }
    }
    pub fn viewed(&self) {
        if self.locked.get() || self.reading_filter_active() || self.nav.suppress_read.get() || self.contact_is_open() || self.panel.open()
            || !self.active.get()
            || self.scroll.get() > 0
            || self.busy.get()
            || self.ui.borrow().zoom.is_some()
        {
            return;
        }
        let mut m = self.model.borrow_mut();
        if m.demo || m.bot || !m.ready {
            return;
        }
        let idx = m.active;
        let Some(c) = m.chats.get_mut(idx) else {
            return;
        };
        if c.newer
            || c.retry.is_some()
            || c.loading
            || c.anchor.get().is_some()
            || c.marked
            || c.read_pending.is_some()
            || c.read_error
            || c.real.as_ref().is_some_and(|d| self.invisible(d.id))
        {
            return;
        }
        let Some(last) = c
            .recent
            .iter()
            .rev()
            .find(|r| !r.data.out && !r.data.pending && r.data.id > c.last_seen)
        else {
            return;
        };
        let msg = &last.data;
        let source = if c.forum.scope.as_ref().is_some_and(|s|!s.saved) {
            "messageSourceMessageThreadHistory"
        } else if c.forum.scope.is_some(){return}
        else if c.forum.active > 0 {
            "messageSourceForumTopicHistory"
        } else {
            "messageSourceChatHistory"
        };
        let topic = c.forum.active;
        if self.send(json!({"@type":"viewMessages","chat_id":msg.chat_id,"message_ids":[msg.id],"source":{"@type":source},"force_read":false,"@extra":{"op":"view","chat":msg.chat_id,"id":msg.id,"topic":topic}})){c.read_pending=Some((msg.id,topic));}else{c.read_error=true;}
    }
    pub unsafe fn typing_event(&self) {
        if self.locked.get() || self.updating.get() || GetFocus() != self.editor {
            return;
        }
        let m = self.model.borrow();
        if m.demo || !m.ready || m.bot || !m.can_write() {
            return;
        }
        let Some(chat) = m.current_id() else {
            return;
        };
        if self.invisible(chat)
            || chat == m.me
            || m.selected()
                .is_some_and(|c| c.real.as_ref().is_some_and(|d| d.kind == "channel"))
        {
            return;
        }
        if GetWindowTextLengthW(self.editor) == 0 {
            self.typing.set(None);
            self.send(json!({"@type":"sendChatAction","chat_id":chat,"topic_id":self.current_topic_target(),"action":{"@type":"chatActionCancel"}}));
        } else if self.typing.get().is_none_or(|t| t.elapsed().as_secs() >= 4) {
            self.typing.set(Some(Instant::now()));
            self.send(json!({"@type":"sendChatAction","chat_id":chat,"topic_id":self.current_topic_target(),"action":{"@type":"chatActionTyping"}}));
        }
    }
    unsafe fn identify(&self, v: &Value) {
        let Some(p) = self.profile() else {
            return;
        };
        let me = number(&v["id"]);
        if me <= 0 || p.bot != (v["type"]["@type"] == "userTypeBot") {
            self.disconnect();
            self.reset_model("", false, false);
            self.alert("Тип сеанса не совпал с выбранным профилем. Открой подходящий профиль.");
            return;
        }
        {
            let mut m = self.model.borrow_mut();
            m.ready = true;
            m.me = me;
            m.status = format!(
                "{} · {}",
                if p.bot { "Бот" } else { "В сети" },
                dialogs::person(v)
            );
            if let Some(&idx) = m.ids.get(&me) {
                m.invalidate_chat_filter();
                let c = &mut m.chats[idx];
                if let Some(d) = c.real.as_mut() {
                    d.kind = "saved".into();
                    d.title = "Избранное".into();
                    c.name = d.title.clone();
                    c.letters = "И".into();
                }
            }
        }
        crate::startup_timing::identified();
        self.restore_session(&p, me);
        self.secret_restore_cleanup();
        self.request_text_limits();
        self.sync_notices();
        if let Err(e) = profiles::set_active(&p.id) {
            self.alert(&e);
        }
        let scope=mcp_state::Session::load(&p,me,crate::date_ui::now());
        self.targets.replace(scope.targets());
        self.mcp_scope.replace(scope);
        if !p.bot {
            self.send(
                json!({"@type":"createPrivateChat","user_id":me,"force":false,"@extra":"saved"}),
            );
            for target in self.targets.borrow().iter() {
                self.send(json!({"@type":"getChat","chat_id":target.chat,"@extra":"lookup"}));
            }
        }
        self.load_chats(true);
    }
    unsafe fn event(&self, mut v: Value) {
        if self.secret_event(&mut v){return;}
        if self.recovery_reply_event(&v){return;}
        if self.chat_tabs_event(&v){config::clear_value(&mut v);return;}
        if self.reading_extras_event(&v){config::clear_value(&mut v);return;}
        if self.nav_unread_event(&v)||self.nav_restore_event(&v){return;}
        self.nav_invalidate_event(&v);
        if matches!(v["@type"].as_str(),Some("updateNewMessage"|"updateMessageContent"|"updateDeleteMessages"|"updateMessageEdited"|"updateMessageInteractionInfo")){self.nav_preserve_anchor();}
        if self.mcp_event(&v){config::clear_value(&mut v);return;}
        self.notice_metadata(&v);if self.notice_route_event(&v){return;}
        if self.account_event(&v)||self.call_event(&v){config::clear_value(&mut v);return;}
        if self.checklist_event(&v)||self.poll_voters_event(&v)||self.story_event(&v)||self.reader_media_event(&v){return;}
        self.live_location_event(&v);
        self.dev_archive_event(&v);
        self.file_tools_event(&v);
        self.transfer_policy_event(&v);
        if matches!(v["@type"].as_str(),Some("updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"))&&self.resume.borrow().dev_archive.policy.access_revoked(number(&v["message"]["chat_id"])){config::clear_value(&mut v);return}

        if self.last_download_event(&v)||self.local_stats_event(&v){return;}
        self.draft_event(&v);
        if self.contact_event(&v){return;}
        self.batch_update(&v);
        let ty = v["@type"].as_str().unwrap_or("");
        let extra = &v["@extra"];
        let op = extra["op"].as_str().unwrap_or("");
        let id = number(&extra["chat"]);
        if self.pinned_event(&v)||self.saved_tags_event(&v)||self.message_viewers_event(&v)||self.text_event(&v)||self.origin_event(&v)||self.history_date_event(&v){return;}
        self.quote_source_event(&v);
        if v["@extra"]["op"]=="local_network_type"{return}
        if self.speech_event(&v)||self.card_event(&v){return}
        if ty == "updateNotificationGroup" {
            self.notify(&v);
            return;
        }
        if op == "route" {
            self.route_event(&v);
            return;
        }
        if op == "album" {
            let mut unknown=false;
            if let Some(seqs) = extra["seqs"].as_array() {
                for (i, seq) in seqs.iter().enumerate() {
                    let mut item = if ty == "error" {
                        json!({"@type":"error"})
                    } else {
                        v["messages"][i].clone()
                    };
                    if item["@type"] != "message" && item["@type"] != "error" {
                        unknown=true;continue;
                    }
                    item["@extra"] = json!({"op":"send","seq":seq,"chat":id,"upload":true});
                    self.event(item);
                }
            }
            if unknown&&!self.busy.get(){self.alert("Telegram подтвердил не весь альбом. Неотмеченные элементы не переотправляются автоматически. Проверь историю перед повтором.");}
            return;
        }
        if op == "find" {
            self.find_event(&v);
            return;
        }
        if op == "reaction_open_state" { self.reaction_open_event(&v);return; }
        if op == "reaction_view" { return; }
        if op == "view" || op == "mark" {
            self.read_event(&v);
            return;
        }
        if self.model.borrow().bot {
            self.resume.borrow_mut().bot_event(&v);
            if op == "bot_restore" && ty == "error" {
                // Do not reopen cached chat if Telegram denies access.
                if v["code"] == 403 || v["code"] == 404 {
                    let mut r = self.resume.borrow_mut();
                    let revoked = r.bot.clear_chat(id);
                    r.bot_revoked |= revoked;
                }
                return;
            }
            if op == "bot_restore" && ty == "chat" {
                let mut m = self.model.borrow_mut();
                m.chat_update(&v);
                if let Some(&i) = m.ids.get(&id) {
                    if self.resume.borrow().bot.is_protected(id) {
                        return;
                    }
                    m.chats[i].bot_dialog = true;
                    for (_, msg) in self
                        .resume
                        .borrow()
                        .bot
                        .range((id, i64::MIN)..=(id, i64::MAX))
                        .rev()
                        .take(3)
                    {
                        if let Some(row) = dialogs::message(msg) {
                            m.ingest(row, false);
                        }
                    }
                }
                return;
            }
        }
        if ty == "localError" || ty == "closed" {
            let label = self.profile().map(|p| p.name).unwrap_or_default();
            if ty == "closed" {
                profiles::clear_active();
                self.disconnect();
                self.reset_model("", false, false);
            } else {
                let info = v["text"]
                    .as_str()
                    .unwrap_or("Не удалось запустить Telegram.");
                self.model.borrow_mut().status = info.into();
                if !label.is_empty() {
                    self.alert(info);
                }
            }
            return;
        }
        if self.bot_social_event(&v) || self.group_event(&v) || self.picker_event(&v) || self.file_event(&v) || self.action_event(&v) || self.folder_edit_event(&v) {
            return;
        }
        if extra == "me" && ty == "user" {
            self.picker_premium(&v);
            self.identify(&v);
            return;
        }
        if op == "bot_lookup"
            && (!self.model.borrow().bot
                || !self.targets.borrow().iter().any(|target| target.chat == id)
                || number(&v["id"]) != id)
        {
            return;
        }
        if op == "public_chat" {
            if self.busy.get()
                || !self.model.borrow().ready
                || extra["query"] != self.model.borrow().query
                || GetFocus() != self.search
            {
                return;
            }
            if ty == "chat" {
                let idx = {
                    let mut m = self.model.borrow_mut();
                    m.chat_update(&v);
                    m.ids.get(&number(&v["id"])).copied()
                };
                if let Some(idx) = idx {
                    SetWindowTextW(self.search, w!(""));
                    self.select(idx);
                    return;
                }
            }
            self.alert("Не удалось открыть этот чат. Проверь @имя и соединение с Telegram.");
            return;
        }
        if op == "load" {
            if number(&extra["folder"]) == i64::from(self.model.borrow().folders.active) {
                self.loading.set(false);
                self.done.set(ty == "error" && v["code"] == 404);
                if ty=="error" && v["code"]!=404 {self.model.borrow_mut().folders.restore_first=None;}
            }
            return;
        }
        if ty == "updateChatFolders" {
            let old = self.model.borrow().folders.active;
            self.model.borrow_mut().handle(&v);
            if old != self.model.borrow().folders.active {
                self.loading.set(false);
                self.done.set(false);
                self.load_chats(true);
            }
            return;
        }
        if op == "move_archive" {
            if ty == "error" && !self.busy.get() {
                self.alert(
                    "Telegram не смог переместить чат. Проверь доступ к архиву и соединение.",
                );
            }
            return;
        }
        if op == "history" {
            self.ingest_page(&v);
            return;
        }
        if op == "sponsored" && ty == "sponsoredMessages" {
            let mut m = self.model.borrow_mut();
            if let Some(&i) = m.ids.get(&id) {
                m.chats[i].sponsored =
                    v["messages"]
                        .as_array()
                        .and_then(|a| a.first())
                        .map(|item| {
                            let label = item["title"].as_str().unwrap_or("");
                            let text = crate::rich::preview_content(&item["content"]);
                            (
                                number(&item["message_id"]),
                                format!("Реклама · {label}\n{text}"),
                            )
                        });
            }
            return;
        }
        if ty == "error" && (extra == "auth" || extra == "me" || extra == "logout") {
            let detail = error_text(&v);
            self.model.borrow_mut().status = detail.into();
            if extra == "logout" {
                self.resume.borrow_mut().delete_bot_on_logout = false;
                self.send(json!({"@type":"getMe","@extra":"me"}));
            }
            if !self.busy.get() {
                self.alert(detail);
            }
            return;
        }
        if op == "send" && extra["sticker"] == true && ty == "error" && !self.busy.get() {
            self.alert(error_text(&v));
        }
        let (failed, failed_files, completed) = {
            let mut book = self.book.borrow_mut();
            book.update(&v);
            (book.take_failures(), book.take_failed_uploads(),book.take_completed())
        };
        for (chat,upload) in completed{self.count_send(chat,upload);}
        let reconnect = ty == "updateConnectionState"
            && !self.model.borrow().connected
            && v["state"]["@type"] == "connectionStateReady";
        let anchor=(op=="topics").then(||self.topic_anchor()).flatten();
        self.model.borrow_mut().handle(&v);self.restore_topic_anchor(anchor);
        self.gallery_reconcile();
        if reconnect {
            self.retry_page();
        }
        if !failed.is_empty() {
            for f in failed {
                self.resume.borrow_mut().recover.push(json!({"chat":f.chat,"topic":f.topic,"text":f.text,"reply":f.reply,"format":f.format,"failed":true}));
            }
            if !self.busy.get() {
                self.alert(&format!("Сообщение не отправлено. В исходном чате: «Данные и чтение → Восстановить неотправленное» или сочетание {}.",self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
            }
        }
        if !failed_files.is_empty() {
            let mut m = self.model.borrow_mut();
            for (chat, file) in failed_files {
                if let Some(&idx) = m.ids.get(&chat) {
                    let c = &mut m.chats[idx];
                    let queue = if file.topic == c.forum.active {
                        &mut c.failed_uploads
                    } else {
                        &mut c.topic_drafts.entry(file.topic).or_default().failed_uploads
                    };
                    if queue.len() >= 32 {
                        queue.pop_front();
                    }
                    queue.push_back(file);
                }
            }
            drop(m);
            if !self.busy.get() {
                self.alert(&format!("Вложение не отправлено. В пустом поле этого чата: «Данные и чтение → Восстановить неотправленное» или сочетание {}.",self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
            }
        }
    }
    pub unsafe fn restore_failed(&self) {
        if self.busy.get()
            || GetWindowTextLengthW(self.editor) != 0
            || !self.show_editor()
            || self.ui.borrow().bar()
        {
            return;
        }
        if self.recover_send() {
            return;
        }
        let upload = {
            let mut m = self.model.borrow_mut();
            let idx = m.active;
            m.chats
                .get_mut(idx)
                .and_then(|c| c.failed_uploads.pop_front())
        };
        if let Some(failed) = upload {
            let mut ui = self.ui.borrow_mut();
            ui.format = failed.format;
            ui.uploads.push(failed.file);
            ui.reply = failed.reply;
            drop(ui);
            self.update_input(&wide(&failed.caption));
            self.refresh_ui();
            SetFocus(self.editor);
            return;
        }
        let failed = {
            let mut m = self.model.borrow_mut();
            let idx = m.active;
            m.chats.get_mut(idx).and_then(|c| c.failed.pop_front())
        };
        if let Some(text) = failed {
            self.update_input(&wide(&text));
            SetFocus(self.editor);
        }
    }
    pub unsafe fn drain(&self) {
        let Some(wake)=self.session.borrow().as_ref().map(|s|s.wake.clone())else{return};
        let slice=std::time::Instant::now();let mut changed=false;let mut structural=false;let mut header=false;let mut count=0;
        let mut coalescer=crate::wake_data::Coalescer::default();
        let mut apply=|v:Value|{if !self.session.borrow().as_ref().is_some_and(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)){return}
            changed=true;let typ=v["@type"].as_str().unwrap_or("");let op=v["@extra"]["op"].as_str().unwrap_or("");
            if typ=="updateFile"||matches!(op,"download"|"cancel_download"|"autoload"|"autoload_cancel"){}else if matches!(typ,"updateChatAction"|"updateUserStatus"){header=true}else{structural=true}
            self.event(v);
        };
        loop{if count>=96||count>0&&slice.elapsed()>=std::time::Duration::from_millis(6){break}
            let item=self.session.borrow().as_ref().filter(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)).and_then(|s|s.next_event());let Some(v)=item else{break};count+=1;if let Some(v)=coalescer.push(v){apply(v)}
        }
        if let Some(v)=coalescer.finish(){apply(v);}drop(apply);
        let exhausted=count>=96||count>0&&slice.elapsed()>=std::time::Duration::from_millis(6);
        if let Some(s)=self.session.borrow().as_ref().filter(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)){s.finish_drain(self.hwnd,exhausted);}
        self.poll_draft_restore();self.archive_capture_poll();self.persist_aux_now();
        if !changed{return}
        self.pump_bot_restore();
        self.dev_archive_verify();
        // One bounded DPAPI rewrite per batch after restrictive events,
        // never one full snapshot per deletion.
        if self.resume.borrow().bot_revoked {
            let _ = self.flush_bot_cache();
        }
        if !structural{if header{let g=self.geo.get();if self.contact_is_open(){self.redraw()}else{InvalidateRect(self.hwnd,&g.rect(g.side,0,g.w-g.side,HEAD),0);}}return}
        let restore_more = {
            let mut m = self.model.borrow_mut();
            m.sort_live();
            if let Some(first)=m.folders.restore_first {m.first=first;}
            m.clamp_scroll(self.geo.get().h);
            if let Some(first)=m.folders.restore_first{
                if m.first==first || self.done.get(){m.folders.restore_first=None;false}else{true}
            }else{false}
        };
        if restore_more && !self.loading.get(){self.load_chats(false);}
        if self.nav.open.get() && !self.forum_active() {
            self.show_topics(false);
        }
        self.reconcile_ui();
        self.viewed();
        self.input_visible();
        InvalidateRect(self.hwnd, null(), 0);
    }
}
