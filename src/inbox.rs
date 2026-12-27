use super::*;
use crate::live::number;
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
#[path="inbox_dirty.rs"] mod dirty;
impl App {
    pub fn load_chats(&self, force: bool) {
        if !self.model.borrow().ready {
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
        let next={self.model.borrow_mut().folders.begin_load(force,Instant::now())};let Some((folder,token))=next else{self.folder_load_flags();return};
        if !self.send(json!({"@type":"loadChats","chat_list":folders::list(folder),"limit":60,"@extra":{"op":"load","folder":folder,"token":token}})){
            self.model.borrow_mut().folders.finish_load(folder,token,folders::LoadState::Failed);
        }
        self.folder_load_flags();
    }
    fn load_archive_preview(&self,force:bool){
        let token={let mut m=self.model.borrow_mut();if !m.ready||m.bot||m.demo{return}m.folders.begin_archive_preview(force,Instant::now())};
        let Some(token)=token else{return};
        if !self.send(json!({"@type":"loadChats","chat_list":folders::list(-1),"limit":3,"@extra":{"op":"load","folder":-1,"token":token}})){
            self.model.borrow_mut().folders.finish_load(-1,token,folders::LoadState::Failed);
        }
    }
    pub(crate) fn folder_load_flags(&self){let state=self.model.borrow().folders.load_state();self.loading.set(state.pending());self.done.set(state.done());}
    pub(crate) unsafe fn folder_load_tick(&self){
        let (active,archive)={let mut m=self.model.borrow_mut();let old=m.folders.archive_revision();let active=m.folders.expire_loads(Instant::now());(active,old!=m.folders.archive_revision())};
        if active{self.folder_load_flags();self.model.borrow_mut().folders.restore_first=None;}
        if active||archive{self.left_redraw();}
    }

    pub unsafe fn refresh(&self) {
        if self.session_loading() { return }
        if self.save_notice().is_some() { self.retry_local_save(); return }
        if self.model.borrow().demo {
            return;
        }
        if !self.model.borrow().ready {
            self.enter_auth();
            return;
        }
        self.load_chats(true);
        self.load_archive_preview(true);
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
        let Some(id) = new else { return };if !bot && self.resume.borrow().dev_archive.policy.access_revoked(id)
            && self.model.borrow().discussion_guest(id).is_none() {return}
        if !bot{self.sender_probe(id);}
        let mut m = self.model.borrow_mut();
        let idx = m.active;
        let thread=m.thread_read();
        let c = &mut m.chats[idx];
        c.read_error = false;c.read_retry_at=None;c.read_failures=0;
        c.divider=if let Some(t)=thread{
            c.last_seen=c.last_seen.max(t.boundary);
            (t.count>0 && c.last_seen==t.boundary).then_some(t.boundary)
        }else if c.forum.active==0{(c.unread>0).then_some(c.boundary)}
        else if c.forum.active>0{c.forum.topics.iter().find(|t|t.id==c.forum.active&&t.unread>0).map(|t|t.read)}
        else{None};
        if use_cache&&!bot{
            let key=crate::nav_data::Key{chat:id,topic:c.forum.active};let view=self.nav_saved_view(key).unwrap_or_else(||c.position.map(|(row,y)|crate::nav_data::View{key,row,y,offset:0,latest:false}).unwrap_or(crate::nav_data::View::latest(key)));
            // The latest cached slice might not span the first unseen comment.
            let seek_thread = thread.is_some() && c.divider.is_some() && view.latest;
            if !seek_thread && self.nav_apply_cached(c,view){drop(m);self.pins_start();return}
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
        if m.current_id() != Some(id) { return; }
        let guest = m.discussion_guest(id);
        if self.resume.borrow().dev_archive.policy.access_revoked(id) && guest.is_none() {
            return;
        }
        let guest = guest.is_some();
        let idx = m.active;
        let c = &mut m.chats[idx];
        if i64::from(c.forum.active) != number(&ex["topic"]) {
            return;
        }
        if reset && ex["target"].is_number() && c.position.map_or(0, |p| p.0) != from {
            return;
        }
        if guest && (!c.loading || ex["page_token"].as_u64()!=Some(c.page_token)) {return}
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
        // Preserve neighbouring rows when a partial reset response is tied to
        // the existing contiguous range by an actual overlapping message ID.
        let overlap=reset&&items.iter().any(|row|number(&row["chat_id"])==id&&c.recent.iter().any(|l|l.data.id==number(&row["id"])));
        let retained_older=overlap&&c.has_more;
        if reset&&!overlap{c.recent.clear();}
        let old = c.recent.len();
        c.paging = true;
        if guest {
            if let Some(g)=m.group_state.guest.as_mut(){g.loaded=true;}
        }
        m.handle(v);
        let thread=m.thread_read();
        let viewport_top=if reset && from>0 {
            HEAD+self.pinned_height(&m)+self.chat_tabs_height(&m)+self.reading_filter_height(&m)
        } else {HEAD};
        let c = &mut m.chats[idx];
        c.paging = false;
        if reset&&from>0&&c.divider==Some(from)&&c.highlight==0&&ex["nav_exact"]!=true {
            if let Some(row) = c.recent.iter().find(|r| !r.data.out && r.data.id > from) {
                anchor = Some((row.data.id, viewport_top + 45));
            }
        }
        let known_tail=if c.forum.scope.is_some(){thread.map_or(0,|t|t.last)}else if c.forum.active>0{c.forum.topics.iter().find(|t|t.id==c.forum.active).map_or(0,|t|t.last)}else{c.server_last_message};
        let reached_tail=known_tail>0&&c.recent.last().is_some_and(|r|r.data.id==known_tail);
        if reset{c.newer=from!=0&&!reached_tail;if from==0{anchor=None;self.scroll.set(0);self.nav.suppress_read.set(false);}}
        if forward {
            c.newer = !reached_tail&&items.iter().any(|r| number(&r["id"]) > from);
        } else {
            c.has_more = retained_older||items.iter().any(|r| from == 0 || number(&r["id"]) < from)||(reset&&from>0&&!items.is_empty()&&c.recent.len()<10);
        }
        if c.recent.len()>135{let len=c.recent.len();let pos=anchor.and_then(|(id,_)|c.recent.iter().position(|r|r.data.id==id));let (start,end)=crate::nav_data::keep_window(len,135,forward||reset&&from==0,pos);if end<len{c.recent.truncate(end);c.newer=true;}if start>0{c.recent.drain(..start);c.has_more=true;}}
        if anchor.is_some_and(|(id,_)|!c.recent.iter().any(|r|r.data.id==id)){if let Some((id,y))=anchor{anchor=c.recent.iter().min_by_key(|r|r.data.id.abs_diff(id)).map(|r|(r.data.id,y));}}
        c.anchor.set(anchor);
        let retry = !forward && !items.is_empty() && c.has_more && c.recent.len()<10 && (reset || old<c.recent.len());
        drop(m);
        if retry {
            self.load_older();
        }
    }
    pub fn viewed(&self) {
        if self.ui.borrow().history.pending() || self.locked.get() || self.reading_filter_active() || self.nav.suppress_read.get() || self.contact_is_open() || self.panel.open()
            || !self.active.get()
            || unsafe{IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0}
            || self.picker_open()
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
            || c.read_error&&c.read_retry_at.is_none_or(|at|at>std::time::Instant::now())
            || self.discussion_invisible(c)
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
        if !self.ui.borrow().hits.iter().any(|h|h.id==msg.id){return}
        let source = if c.forum.scope.as_ref().is_some_and(|s|!s.saved) {
            "messageSourceMessageThreadHistory"
        } else if c.forum.scope.is_some(){return}
        else if c.forum.active > 0 {
            "messageSourceForumTopicHistory"
        } else {
            "messageSourceChatHistory"
        };
        let topic = c.forum.active;
        if self.send(json!({"@type":"viewMessages","chat_id":msg.chat_id,"message_ids":[msg.id],"source":{"@type":source},"force_read":false,"@extra":{"op":"view","chat":msg.chat_id,"id":msg.id,"topic":topic}})){c.read_pending=Some((msg.id,topic));}else{c.read_error=true;c.read_failures=c.read_failures.saturating_add(1);c.read_retry_at=Some(std::time::Instant::now()+std::time::Duration::from_secs(2u64<<c.read_failures.saturating_sub(1).min(4)));}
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
        if self.reading_hidden(&m,chat)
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
        // Never rebind a live receipt book, writer or draft set to a different
        // Telegram identity, even if a fresh authorization uses the same slot.
        let previous = self.model.borrow().me;
        if previous > 0 && me != previous {
            self.account_ui.worker_failed.set(true);
            if self.disconnect() {
                self.reset_model("", false, false);
                self.alert("Пользователь Telegram изменился. Открой профиль повторно.");
            }
            return;
        }
        if me <= 0 || p.bot != (v["type"]["@type"] == "userTypeBot") {
            if !self.disconnect(){return}
            self.reset_model("", false, false);
            self.alert("Тип сеанса не совпал с выбранным профилем. Открой подходящий профиль.");
            return;
        }
        {
            let mut m = self.model.borrow_mut();
            m.ready = true;
            m.me = me;
            if v["is_premium"]==true {m.premium_users.insert(me);}else if v["is_premium"]==false{m.premium_users.remove(&me);}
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
        self.restore_session(&p,me,false);
    }
    pub(crate) unsafe fn finish_identify(&self,p:&profiles::Profile,me:i64,retry:bool){
        if self.profile().as_ref()!=Some(p)||self.model.borrow().me!=me{return}
        self.secret_restore_cleanup();
        self.request_text_limits();
        self.sync_notices();
        if let Err(e) = profiles::set_active(&p.id) {
            self.alert(&e);
        }
        if !p.bot {
            self.send(
                json!({"@type":"createPrivateChat","user_id":me,"force":false,"@extra":"saved"}),
            );
            for target in self.targets.borrow().iter() {
                self.send(json!({"@type":"getChat","chat_id":target.chat,"@extra":"lookup"}));
            }
        }
        self.load_chats(true);
        self.load_archive_preview(retry);
        if retry&&self.resume.borrow().loaded{self.recall();}
    }
    unsafe fn event(&self, mut v: Value) {
        if v["@type"]=="updateSupergroup" {self.discussion_membership(&v["supergroup"]);}
        if v["@extra"]["op"]=="group_ui" && v["@extra"]["kind"]=="discussion" && v["@type"]=="supergroup" {
            // The one-shot guest check must not overwrite live membership or archive metadata.
            self.group_event(&v);
            return;
        }
        if matches!(v["@extra"]["op"].as_str(),Some("history"|"nav_first_unread")) && number(&v["@extra"]["topic"]) < 0 {
            let m=self.model.borrow();
            if let Some(scope)=m.selected().and_then(|c|c.forum.scope.as_ref()).filter(|s|s.discussion()) {
                if scope.chat != number(&v["@extra"]["chat"]) || m.selected().is_none_or(|c|i64::from(c.forum.active)!=number(&v["@extra"]["topic"])) {return}
                if let Some(rows)=v["messages"].as_array_mut(){
                    rows.retain(|row|number(&row["chat_id"])==scope.chat && scope.matches(&row["topic_id"],number(&row["id"])));
                }
            }
        }
        if v["@extra"]["op"]=="sidebar_topics"{
            self.model.borrow_mut().topic_update(&v);
            config::clear_value(&mut v);
            return;
        }
        if self.secret_event(&mut v){return;}
        if v["@extra"]["op"] == "scheduled" {
            self.scheduled_event(&mut v);
            config::clear_value(&mut v);
            return;
        }
        if self.gallery_event(&v){config::clear_value(&mut v);return;}
        if self.recovery_reply_event(&v){return;}
        if self.chat_tabs_event(&v){config::clear_value(&mut v);return;}
        if self.reading_extras_event(&v){config::clear_value(&mut v);return;}
        if self.nav_unread_event(&v)||self.nav_restore_event(&v){return;}
        self.nav_invalidate_event(&v);
        if self.model.borrow().history_affects_layout(&v){self.nav_preserve_anchor();}
        if self.mcp_event(&v){config::clear_value(&mut v);return;}
        if self.notice_chat_search_event(&v) { config::clear_value(&mut v); return }
        if self.chat_stats_event(&v)||self.call_log_event(&v)||self.translation_event(&v)||self.notice_quick_reply_event(&v)||self.notice_sound_event(&v){return;}
        self.notice_metadata(&v);if self.notice_route_event(&v){return;}
        if v["@type"]=="updateChatMessageSender"{let chat=number(&v["chat_id"]);self.model.borrow_mut().group_state.sender_choices.remove(&chat);}
        if self.account_event(&v)||self.call_event(&v){config::clear_value(&mut v);return;}
        if self.checklist_event(&v)||self.poll_voters_event(&v)||self.story_event(&v)||self.reader_media_event(&v){return;}
        if self.miniapp_permission_event(&v){config::clear_value(&mut v);return;}
        self.live_location_event(&v);
        self.dev_archive_event(&v);
        self.file_tools_event(&v);
        self.transfer_policy_event(&v);
        if matches!(v["@type"].as_str(),Some("updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed")) ||
            (v["@type"]=="message" && v["@extra"]["op"]=="send") {
            let raw=if v["@type"]=="message"{&v}else{&v["message"]};
            let chat=number(&raw["chat_id"]);
            if self.resume.borrow().dev_archive.policy.access_revoked(chat) &&
                !self.model.borrow().discussion_guest(chat).is_some_and(|g|g.accepts(raw)) {
                // A late receipt still belongs to the original queue, even
                // after the person has left a transient discussion.
                if v["@type"]!="updateNewMessage" { self.book.borrow_mut().update(&v); self.flush_receipt_changes(); }
                config::clear_value(&mut v);
                return;
            }
        }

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
            if self.model.borrow().find.bot_local { self.refresh_local_bot_search(); }
            if op == "bot_restore" && ty == "error" {
                // Do not reopen cached chat if Telegram denies access.
                if v["code"] == 403 || v["code"] == 404 {
                    let mut r = self.resume.borrow_mut();
                    let revoked = r.bot.clear_chat(id);
                    r.bot_revoked |= revoked;
                    drop(r);
                    self.refresh_local_bot_search();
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
            // Keep the retiring profile, editor and receipt book intact until
            // the checkpoint is durable. A dead worker is not an ordinary
            // network outage; sending is now explicitly disabled.
            self.account_ui.worker_failed.set(true);
            if ty == "closed" && v["logged_out"] == true {
                // disconnect() seals transfers and waits for the final writer
                // acknowledgement. On failure it leaves this profile intact.
                if self.disconnect() {
                    profiles::clear_active();
                    self.reset_model("",false,false);
                }
            } else {
                let saved = self.checkpoint().is_ok();
                self.hide_notice();
                let info=v["text"].as_str().unwrap_or("Поток Telegram завершился.");
                let message=if saved{format!("{info} Данные сохранены. Нажми «Переподключить» или выбери профиль повторно.")}
                    else{format!("{info} Не удалось сохранить данные на диск. Черновики остаются в открытом клиенте. Освободи место или восстанови доступ к папке, затем нажми «Переподключить».")};
                self.model.borrow_mut().status=message.clone();
                if self.profile().is_some(){self.alert(&message);}
                self.redraw();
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
            let folder=number(&extra["folder"]) as i32;let token=extra["token"].as_u64().unwrap_or(0);
            let state=if ty=="ok"{folders::LoadState::Ready}else if ty=="error"&&v["code"]==404{folders::LoadState::Exhausted}else{folders::LoadState::Failed};
            let (active,preview)={let mut m=self.model.borrow_mut();let preview=m.folders.is_archive_preview(folder,token);(m.folders.finish_load(folder,token,state),preview)};
            if active{self.folder_load_flags();if state.failed(){self.model.borrow_mut().folders.restore_first=None;}
                // A successful page can contain only chats filtered out of the
                // current local view. Establish the 404 boundary before saying empty.
                if state==folders::LoadState::Ready&&(preview||self.model.borrow().chats.iter().all(|c|!c.real.as_ref().is_some_and(|d|d.kind!="secret"&&(c.list_order(folder)>0||folder==0&&d.kind=="saved"&&!c.archived())))){self.load_chats(false);}
            }
            return;
        }
        if ty == "updateChatFolders" {
            let old = self.model.borrow().folders.active;
            self.model.borrow_mut().handle(&v);
            if old != self.model.borrow().folders.active {
                self.folder_load_flags();
                self.load_chats(false);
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
                if i==m.active{m.history_version=m.history_version.wrapping_add(1);}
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
        self.book.borrow_mut().update(&v);
        let reconnect = ty == "updateConnectionState"
            && !self.model.borrow().connected
            && v["state"]["@type"] == "connectionStateReady";
        let anchor=(op=="topics").then(||self.topic_anchor()).flatten();
        self.model.borrow_mut().handle(&v);self.restore_topic_anchor(anchor);
        self.gallery_reconcile();
        if reconnect {
            self.retry_page();
            self.load_archive_preview(true);
        }
        self.flush_receipt_changes();
    }
    unsafe fn flush_receipt_changes(&self) {
        let (failed, failed_files, completed) = {
            let mut book = self.book.borrow_mut();
            (book.take_failures(), book.take_failed_uploads(),book.take_completed())
        };
        for (chat,upload) in completed{self.count_send(chat,upload);}
        if !failed.is_empty() || !failed_files.is_empty() {
            self.resume.borrow_mut().store_failures(failed, failed_files);
            let _ = self.checkpoint_later();
            if !self.busy.get() && !self.locked.get() {
                self.alert(&format!("Не удалось отправить. В исходном чате открой очередь восстановления клавишами {}.", self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
            }
        }
    }
    pub unsafe fn drain(&self) {
        if self.session_loading(){return}
        let Some(wake)=self.session.borrow().as_ref().map(|s|s.wake.clone())else{return};
        let slice=std::time::Instant::now();let mut changed=false;let mut count=0;
        let mut paint=dirty::Dirty::default();let mut ordering=dirty::OrderBatch::default();
        let (before_filter,before_archive)={let m=self.model.borrow();(m.filter_revision(),m.folders.archive_revision())};
        let mut coalescer=crate::wake_data::Coalescer::default();
        let mut apply=|v:Value|{if !self.session.borrow().as_ref().is_some_and(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)){return}
            changed=true;let probe=dirty::Probe::before(self,&v);let typ=v["@type"].as_str().unwrap_or("").to_owned();
            self.event(v);
            probe.after(self,&typ,&mut paint,&mut ordering);
        };
        loop{if count>=96||count>0&&slice.elapsed()>=std::time::Duration::from_millis(6){break}
            let item=self.session.borrow().as_ref().filter(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)).and_then(|s|s.next_event());let Some(v)=item else{break};count+=1;
            // Do not pull one event beyond getMe while its local resume
            // packet is loading. Keep the existing wake armed; the restore
            // completion explicitly resumes this same bounded inbox.
            if v["@extra"]=="me"{if let Some(old)=coalescer.finish(){apply(old)}apply(v);if self.session_loading(){break}continue}
            if let Some(v)=coalescer.push(v){apply(v)}
        }
        if let Some(v)=coalescer.finish(){apply(v);}drop(apply);if self.session_loading(){return}
        let exhausted=count>=96||count>0&&slice.elapsed()>=std::time::Duration::from_millis(6);
        if let Some(s)=self.session.borrow().as_ref().filter(|s|std::sync::Arc::ptr_eq(&s.wake,&wake)){s.finish_drain(self.hwnd,exhausted);}
        self.poll_draft_restore();self.archive_capture_poll();self.persist_aux_now();
        if !exhausted{self.finish_restore_reconcile();}
        if !changed{return}
        self.pump_bot_restore();
        self.dev_archive_verify();
        // One bounded DPAPI rewrite per batch after restrictive events,
        // never one full snapshot per deletion.
        if self.resume.borrow().bot_revoked {
            let _ = self.flush_bot_cache();
        }
        let mut restore_more=false;{
            let mut m=self.model.borrow_mut();
            if ordering.full||!ordering.changed.is_empty(){if ordering.full{m.sort_live();}else{m.merge_live_order(&ordering.changed);}}
            if before_filter!=m.filter_revision(){paint.left=true;paint.header=true;}
            if before_archive!=m.folders.archive_revision(){paint.left=true;}
            if paint.left||paint.full||m.folders.restore_first.is_some(){
                if let Some(first)=m.folders.restore_first {m.first=first;}
                m.clamp_scroll(self.geo.get().h);
                if let Some(first)=m.folders.restore_first{if m.first==first||self.done.get(){m.folders.restore_first=None;}else{restore_more=true;}}
            }
        }
        if restore_more && !self.loading.get(){self.load_chats(false);}
        if paint.active_work(){
            if self.nav.open.get()&&!self.forum_active(){self.show_topics(false);}
            self.reconcile_ui();
            let current=self.model.borrow().current_id();if let Some(chat)=current{self.sender_probe(chat);}
            self.input_visible();
        }
        if !paint.right&&(paint.active_work()||paint.history||paint.viewed){self.viewed();}
        if paint.full{InvalidateRect(self.hwnd,null(),0);return}
        let g=self.geo.get();let m=self.model.borrow();
        if paint.left{InvalidateRect(self.hwnd,&g.rect(0,0,g.side,g.h),0);}else{
            if paint.unread{InvalidateRect(self.hwnd,&g.rect(crate::sidebar_layout::RAIL,crate::sidebar_layout::FILTER_Y,g.side-crate::sidebar_layout::RAIL,crate::sidebar_layout::FILTER_H),0);}
            if !paint.rows.is_empty()&&!self.nav.open.get()&&!m.find.active{let top=m.chat_list_top();let visible=((g.h-top).max(0)/crate::model::chat_row_height()+1)as usize;for (n,i) in m.filtered().skip(m.first).take(visible).enumerate(){if m.chats[i].real.as_ref().is_some_and(|d|paint.rows.contains(&d.id)){let y=top+n as i32*crate::model::chat_row_height();InvalidateRect(self.hwnd,&g.rect(0,y,g.side,crate::model::chat_row_height()),0);}}}
        }
        if paint.right{InvalidateRect(self.hwnd,&g.rect(g.side,0,g.w-g.side,g.h),0);return}
        if paint.header{InvalidateRect(self.hwnd,&g.rect(g.side,0,g.w-g.side,HEAD),0);}
        if paint.tabs{let height=self.pinned_height(&m)+self.chat_tabs_height(&m)+self.reading_filter_height(&m);if height>0{InvalidateRect(self.hwnd,&g.rect(g.side,HEAD,g.w-g.side,height),0);}}
        if paint.history||paint.layout{InvalidateRect(self.hwnd,&self.history_region(&m),0);}
        if paint.compose||paint.reconcile{let top=self.composer_bands(&m).sender_top;InvalidateRect(self.hwnd,&g.rect(g.side,top,g.w-g.side,g.h-top),0);}

    }
}
