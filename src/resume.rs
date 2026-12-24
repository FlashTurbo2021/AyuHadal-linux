use super::*;
use crate::{
    interaction::{Edit, Upload},
    live::number,
};
use serde_json::{json, Value};
use std::collections::HashMap;
#[path = "bot_cache.rs"]
mod bot_cache;
pub use bot_cache::cutoff;

#[derive(Default)]
pub struct Resume {
    pub draft_sync: crate::draft_sync::State,
    pub dev_archive: crate::dev_archive::State,
    pub file_tools: crate::file_tools::State,
    drafts: HashMap<(i64, i32), Value>,
    pub recover: Vec<Value>,
    pub bot: bot_cache::BotCache,
    bot_loaded: bool,
    bot_read_failed: bool,
    pub delete_bot_on_logout: bool,
    pub bot_restore_pending: std::collections::VecDeque<i64>,
    pub bot_revoked: bool,
    pub loaded: bool,
    pub notices: crate::notice::Prefs,
    pub tabs:crate::chat_tabs_data::Tabs,
    pub tab_pending:Option<(u64,crate::chat_tabs_data::Key)>,
    pub ghost: bool,
    pub overrides: HashMap<i64, bool>,
}
fn key(v: &Value) -> (i64, i32) {
    (number(&v["chat"]), number(&v["topic"]) as i32)
}
pub fn pack(f: &Upload) -> Result<Value, String> {
    let digest=f.recent_digest.or_else(||f.recent_lock.as_ref().and_then(|g|g.digest()));
    if f.temp.is_none()&&f.recent_lock.is_some()&&digest.is_none(){return Err(if f.recent_lock.as_ref().is_some_and(|g|g.failed()){"SHA-256 вложения недоступен. Удали вложение и выбери его заново."}else{"Идёт SHA-256 вложения; дождись завершения проверки перед сменой чата или выходом."}.into())}
    let mut data = json!({"recent_digest":digest,"name":f.name,"path":f.path,"photo":f.photo,"can":f.can_photo,"kind":f.kind.key(),"info":f.info.json(),"spoiler":f.spoiler,"strip_metadata":f.strip_metadata,"conversion":f.conversion.map(|q|q.key())});
    if let Some(t) = &f.temp {
        use std::fmt::Write;
        if !std::fs::metadata(&t.0).is_ok_and(|m|m.len()<=32*1024*1024){return Err("Временное вложение слишком большое для черновика.".into())}
        let bytes = std::fs::read(&t.0).map_err(|_| "Не удалось сохранить вложение")?;
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(s, "{b:02x}");
        }
        data["snapshot"] = Value::String(s);
        data["snapshot_name"]=Value::String(t.0.file_name().unwrap_or_default().to_string_lossy().to_string());
    }
    Ok(data)
}
fn unpack(v: &Value) -> Option<Upload> {
    let temp = if let Some(s) = v["snapshot"].as_str().or_else(||v["png"].as_str()) {
        if s.len()>64*1024*1024||s.len()%2!=0{return None}
        let bytes = s
            .as_bytes()
            .chunks_exact(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(if let Some(name)=v["snapshot_name"].as_str(){paste::snapshot_named(&bytes,name).ok()?}
             else{paste::snapshot(&bytes,true).ok()?})
    } else {
        None
    };
    let path = if let Some(t) = &temp {
        t.0.to_str()?.to_owned()
    } else {
        v["path"].as_str()?.to_owned()
    };
    // A persisted inline snapshot contains its actual bytes (not a pointer to
    // someone else's file). Recreate and lock it; ordinary paths await explicit
    // SHA-256 revalidation. No file reads merely for restoring an external path.
    let digest=serde_json::from_value::<[u8;32]>(v["recent_digest"].clone()).ok();
    let recent_lock=if temp.is_some(){
        let guard=crate::file_tools::LockedFile::capture(&path,false).ok()?;
        if let Some(expected)=digest{if guard.hash(&std::sync::atomic::AtomicBool::new(false)).ok()!=Some(expected){return None}}
        Some(guard)
    }else{None};
    Some(Upload {
        recent_lock,recent_digest:digest,
        path,
        temp,
        name: v["name"].as_str()?.into(),
        photo: v["photo"] == true,
        can_photo: v["can"] == true,
        kind:if v["kind"].is_null()&&v["can"]==true{crate::media_input::Kind::Photo}else{crate::media_input::Kind::parse(v["kind"].as_str().unwrap_or(""))},
        info:crate::media_input::Info::from_json(&v["info"]),
        spoiler:v["spoiler"]==true,
        strip_metadata:v["strip_metadata"]==true,
        conversion:v["conversion"].as_str().and_then(crate::media_input::VideoQuality::parse),
    })
}
impl Resume {
    pub fn offline_drafts(&self)->HashMap<(i64,i32),String>{
        self.drafts.iter().filter(|((chat,_),v)|self.dev_archive.policy.allowed(*chat)&&v["edit"].is_null()).map(|(k,v)|(*k,format!("{}\nВложений: {}",crate::rich_semantics::masked(v["text"].as_str().unwrap_or(""),&v["format"]),v["files"].as_array().map_or(0,Vec::len)))).collect()
    }
    pub fn contains_unsent(&self,chat:i64)->bool {
        self.drafts.iter().any(|(&(id,_),v)| id==chat && v["edit"].is_null() &&
          (v["text"].as_str().is_some_and(|x|!x.trim().is_empty())||v["files"].as_array().is_some_and(|x|!x.is_empty())))
    }

    pub fn bot_event(&mut self, v: &Value) -> bool {
        let revoked = self.bot.event(v, cutoff());
        self.bot_revoked |= revoked;
        revoked
    }
    fn save_bot(&mut self, p: &profiles::Profile, me: i64) -> Result<(), String> {
        if !self.bot_loaded || !p.bot {
            return Ok(());
        }
        self.bot.prune(cutoff());
        if self.bot.dirty {
            profiles::bot_history(p, me, Some(&self.bot.snapshot()))?;
            self.bot.dirty = false;
        }
        Ok(())
    }
}
impl App {
    pub unsafe fn stash(&self) -> Result<(), String> {
        let m = self.model.borrow();
        let Some(id) = m.current_id() else {
            return Ok(());
        };
        let topic = m.chats[m.active].forum.active;
        let ui = self.ui.borrow();
        let text = get_text(self.editor);
        let files = ui.uploads.iter().map(pack).collect::<Result<Vec<_>, _>>()?;
        let edit = ui
            .edit
            .as_ref()
            .map(|e| json!({"id":e.id,"draft":e.draft,"caption":e.caption,"pending":e.sending}));
        let mut r = self.resume.borrow_mut();
        if text.is_empty() && files.is_empty() && ui.reply.is_none() && edit.is_none() {
            r.drafts.remove(&(id, topic));
        } else {
            r.drafts.insert((id,topic),json!({"chat":id,"topic":topic,"text":text,"files":files,"reply":ui.reply,"edit":edit,"format":ui.format,"editing":ui.editing,"split":ui.split_files}));
        }
        drop(r);drop(ui);drop(m);
        self.queue_current_draft();
        Ok(())
    }
    pub unsafe fn recall(&self) {
        let Some(id) = self.model.borrow().current_id() else {
            return;
        };
        let k = (id, self.current_topic());
        let data = self.resume.borrow().drafts.get(&k).cloned();
        if let Some(v) = data {
            let mut ui = self.ui.borrow_mut();
            ui.format = v["format"].clone();
            ui.editing = v["editing"].clone();
            ui.split_files = v["split"] == true;
            ui.reply = v["reply"].as_i64();
            ui.uploads = v["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(unpack)
                .collect();
            let edit = &v["edit"];
            ui.edit = edit["id"].as_i64().map(|id| Edit {
                id,
                draft: edit["draft"].as_str().unwrap_or_default().into(),
                caption: edit["caption"] == true,
                sending: false,
            });
            drop(ui);
            self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));
            if edit["pending"] == true {
                self.alert("Изменение не подтверждено. Проверь сообщение перед сохранением.")
            }
        }
    }
    /// Apply a remote update only to the same inactive, plain-text draft;
    /// local files/ongoing edits are never replaced by a remote snapshot.
    pub unsafe fn store_inactive_synced_draft(&self,k:(i64,i32),old:&Value,new:&Value)->bool{
        let mut r=self.resume.borrow_mut();
        if let Some(v)=r.drafts.get(&k){
            if v["files"].as_array().is_some_and(|a|!a.is_empty())||!v["edit"].is_null(){return false}
            let text=v["text"].as_str().unwrap_or_default();let fmt=crate::rich::adjust(&v["format"],text);
            if crate::draft_data::normalize(text,&fmt,v["reply"].as_i64())!=*old{return false}
        }else if !crate::draft_data::is_empty(old){return false}
        if crate::draft_data::is_empty(new){r.drafts.remove(&k);}else{r.drafts.insert(k,json!({"chat":k.0,"topic":k.1,"text":new["text"],"files":[],"reply":new["reply"],"format":{"text":new["text"],"entities":new["entities"],"preview":new["preview"]},"edit":null}));}
        drop(r);let mut m=self.model.borrow_mut();if let Some(idx)=m.ids.get(&k.0).copied(){let c=&mut m.chats[idx];let text=new["text"].as_str().unwrap_or_default().to_owned();if c.forum.active==k.1{c.draft=text;}else if let Some(d)=c.topic_drafts.get_mut(&k.1){d.text=text;}}
        true
    }
    pub unsafe fn checkpoint(&self) -> Result<(), String> {
        let Some(p) = self.profile() else {
            return Ok(());
        };
        if !self.resume.borrow().loaded {
            return Ok(());
        }
        self.stash()?;
        let book = self.book.borrow().checkpoint()?;
        let active_transfers=self.transfer_snapshot_rows();
        let mut r = self.resume.borrow_mut();
        let mut recover = r.recover.clone();
        recover.extend(book["rows"].as_array().into_iter().flatten().cloned());
        let m = self.model.borrow();
        for c in &m.chats {
            let Some(d) = &c.real else { continue };
            for (topic, texts, uploads) in
                std::iter::once((c.forum.active, &c.failed, &c.failed_uploads)).chain(
                    c.topic_drafts
                        .iter()
                        .map(|(&t, d)| (t, &d.failed, &d.failed_uploads)),
                )
            {
                for text in texts {
                    recover.push(json!({"chat":d.id,"topic":topic,"text":text,"failed":true}));
                }
                for f in uploads {
                    recover.push(json!({"chat":d.id,"topic":topic,"text":f.caption,"file":pack(&f.file)?,"reply":f.reply,"format":f.format,"failed":true}));
                }
            }
        }
        let bot_result = r.save_bot(&p, m.me);
        let mut state = json!({"notices":r.notices.value(),"ghost":r.ghost,"overrides":r.overrides,"drafts":r.drafts.values().collect::<Vec<_>>(),"recover":recover,"keys":book["keys"]});
        state["scopes"]=json!(m.group_state.scopes.iter().map(|(key,scope)|scope.pack(*key)).collect::<Vec<_>>());
        state["folder_view"]=json!({"id":m.folders.active,"first":m.folders.restore_first.unwrap_or(m.first)});
        state["emoji_recents"]=json!(self.stickers.borrow().saved_recents(&format!("{}:{}",p.id,m.me)));
        state["draft_sync"]=r.draft_sync.packet();
        state["dev_archive"]=r.dev_archive.packet();
        r.file_tools.data.prune(date_ui::now());
        state["file_tools"]=r.file_tools.data.packet();
        // On process loss, do not silently claim in-flight transfer success.
        let mut history=r.file_tools.data.transfer_history.clone();
        for mut row in active_transfers{row.phase=crate::transfer_data::Phase::Unknown;row.path.clear();crate::transfer_data::insert(&mut history,row);}
        state["file_tools"]["transfer_history"]=json!(history.iter().map(crate::transfer_data::Row::packet).collect::<Vec<_>>());
        state["nav_views"]=self.nav_views_packet();
        state["chat_tabs"]=r.tabs.packet();
        // Preserve legacy data on a failed migration without making the
        // new cache a prerequisite for saving drafts.
        if p.bot && (bot_result.is_err() || r.bot_read_failed) {
            if let Ok(mut old) = profiles::resume(&p, m.me, None) {
                if let Some(legacy) = old.as_object_mut().and_then(|o| o.remove("bot")) {
                    state["bot"] = legacy;
                }
            }
        }
        profiles::resume(&p, m.me, Some(&state))?;
        r.dev_archive.dirty=false;
        bot_result
    }
    pub unsafe fn restore_session(&self, p: &profiles::Profile, me: i64) {
        if self.resume.borrow().loaded {
            return;
        }
        let Ok(data) = profiles::resume(p, me, None) else {
            self.alert(
                "Не удалось открыть сохранённые данные. Старый файл оставлен без изменений.",
            );
            return;
        };
        let mut r = self.resume.borrow_mut();
        r.loaded = true;
        r.draft_sync=crate::draft_sync::State::restore(&data["draft_sync"]);
        let policy=std::mem::take(&mut r.dev_archive.policy);
        r.dev_archive=crate::dev_archive::State::load(&data["dev_archive"]);
        r.dev_archive.policy=policy;
        r.dev_archive.purge_denied();
        r.file_tools.data=crate::file_tools_data::State::load(&data["file_tools"],date_ui::now());
        {let r=&mut *r;r.file_tools.data.chats.retain(|id,_|!r.dev_archive.policy.denied(*id));}
        if let Some(id)=data["folder_view"]["id"].as_i64().and_then(|n|i32::try_from(n).ok()){
            let first=data["folder_view"]["first"].as_u64().unwrap_or(0).min(1500) as usize;
            let mut m=self.model.borrow_mut();
            if m.folders.choices().iter().any(|c|c.0==id){m.folders.active=id;m.first=first;m.folders.restore_first=Some(first);}
            else {m.folders.restore=Some((id,first));}
        }
        self.model.borrow_mut().group_state.scopes=data["scopes"].as_array().into_iter().flatten().filter_map(crate::group_data::Scope::unpack).collect();
        self.stickers.borrow_mut().restore_recents(format!("{}:{}",p.id,me),&data["emoji_recents"]);
        self.restore_nav_views(&data["nav_views"]);
        r.notices = crate::notice::Prefs::parse(&data["notices"]);
        r.tabs=crate::chat_tabs_data::Tabs::load(&data["chat_tabs"]);
        r.ghost = data["ghost"] == true;
        r.overrides = serde_json::from_value(data["overrides"].clone()).unwrap_or_default();
        self.book.borrow_mut().restore_keys(&data["keys"]);
        for d in data["drafts"].as_array().into_iter().flatten() {
            r.drafts.insert(key(d), d.clone());
        }
        r.recover = data["recover"].as_array().cloned().unwrap_or_default();
        let unknown = r.recover.iter().filter(|v| v["failed"] != true).count();
        let mut bot_error = false;
        if p.bot {
            match profiles::bot_history(p, me, None) {
                Ok(snapshot) => {
                    let legacy = data["bot"].is_array();
                    let stored = snapshot.as_ref().unwrap_or(&data["bot"]);
                    r.bot.restore(stored, cutoff());
                    r.bot_loaded = true;
                    // Save the new snapshot before dropping the legacy field.
                    // An empty snapshot prevents accidental resurrection.
                    if r.save_bot(p, me).is_err() {
                        bot_error = true;
                    } else if legacy {
                        let mut migrated = data.clone();
                        if let Some(obj) = migrated.as_object_mut() {
                            obj.remove("bot");
                        }
                        if profiles::resume(p, me, Some(&migrated)).is_err() {
                            bot_error = true;
                        }
                    }
                }
                Err(_) => {
                    r.bot_read_failed = true;
                    bot_error = true;
                }
            }
            let chats: std::collections::BTreeSet<_> = r.bot.chats().collect();
            r.bot_restore_pending.extend(chats);

        }
        drop(r);
        self.sync_draft_later();
        self.pump_bot_restore();
        if bot_error {
            self.alert("Не удалось открыть или перенести историю бота. Старый файл оставлен; вход и черновики не затронуты.");
        }
        if unknown > 0 {
            self.alert(&format!("Без подтверждения осталось сообщений: {unknown}. Автоповтора нет. Проверь переписку. В исходном чате: «Данные и чтение → Восстановить неотправленное» или сочетание {}.",self.shortcut_label(crate::hotkey_data::Action::RestoreFailed)));
        }
    }
    pub fn pump_bot_restore(&self) {
        let mut r = self.resume.borrow_mut();
        for _ in 0..24 {
            let Some(&id) = r.bot_restore_pending.front() else { break };
            if !self.send(json!({"@type":"getChat","chat_id":id,"@extra":{"op":"bot_restore","chat":id}})) {
                break;
            }
            r.bot_restore_pending.pop_front();
        }
    }
    pub fn flush_bot_cache(&self) -> Result<(), String> {
        let Some(p) = self.profile() else { return Ok(()) };
        let me = self.model.borrow().me;
        let mut r = self.resume.borrow_mut();
        r.bot_revoked = false;
        r.save_bot(&p, me)
    }
    pub unsafe fn finish_bot_logout(&self) {
        let Some(p) = self.profile() else { return };
        let me = self.model.borrow().me;
        let mut state = self.resume.borrow_mut();
        if !p.bot || !state.delete_bot_on_logout {
            return;
        }
        state.delete_bot_on_logout = false;
        state.bot_read_failed = false;
        state.bot.clear();
        state.bot_restore_pending.clear();
        // Keep only an empty encrypted marker; do not let an old embedded
        // cache revive after explicit deletion, even when migration failed.
        if profiles::bot_history(&p, me, Some(&state.bot.snapshot())).is_err() {
            state.bot.dirty = true;
            state.bot_loaded = true;
            drop(state);
            self.alert("Не удалось очистить сохранённую историю бота. Попробуй снова после входа.");
            return;
        }
        state.bot.dirty = false;
        state.bot_loaded = false;
        drop(state);
        // Best effort remove legacy history left by previous versions.
        if let Ok(mut old) = profiles::resume(&p, me, None) {
            if old.as_object_mut().and_then(|o| o.remove("bot")).is_some()
                && profiles::resume(&p, me, Some(&old)).is_err()
            {
                self.alert("Новая история очищена, но не удалось удалить старую копию истории.");
            }
        }
    }
    pub unsafe fn recover_send(&self) -> bool {
        let Some(chat) = self.model.borrow().current_id() else {
            return false;
        };
        let k = (chat, self.current_topic());
        let mut r = self.resume.borrow_mut();
        let Some(i) = r
            .recover
            .iter()
            .position(|v| key(v) == k && (v["text"].is_string() || v["file"].is_object()))
        else {
            return false;
        };
        let v = r.recover.remove(i);
        drop(r);
        if v["failed"] != true {
            self.busy.set(true);
            let yes=modal::confirm(self.hwnd,"Статус неизвестен","Сообщение могло дойти. Проверь переписку перед повторной отправкой. Вернуть в поле ввода?","Восстановить");
            self.busy.set(false);
            if !yes {
                self.resume.borrow_mut().recover.push(v);
                return true;
            }
        }
        let mut ui = self.ui.borrow_mut();
        if let Some(f) = unpack(&v["file"]) {
            ui.uploads.push(f);
        }
        ui.format = v["format"].clone();
        ui.reply = v["reply"].as_i64();
        drop(ui);
        self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));
        self.refresh_ui();
        true
    }
    pub unsafe fn leave_ready(&self) -> bool {
        if self.book.borrow().pending() > 0
            || self.ui.borrow().edit.as_ref().is_some_and(|e| e.sending)
        {
            self.busy.set(true);
            let leave=modal::confirm(self.hwnd,"Ожидание Telegram","Есть неподтверждённые отправки. Продолжить и сохранить их со статусом «неизвестно»? Для ожидания выбери отмену.","Продолжить");
            self.busy.set(false);
            if !leave {
                return false;
            }
        }
        let transfers=self.transfer_pending_count();
        if transfers>0&&!self.approve("Незавершённые передачи",&format!("Активных передач: {transfers}. При выходе или смене профиля задачи не переносятся; неподтверждённые результаты сохраняются как «неизвестно». Локальное сохранение может быть отменено. Продолжить?"),"Продолжить"){return false;}
        if self.checkpoint().is_err() {
            self.alert("Не удалось сохранить данные. Переход отменён.");
            return false;
        }
        self.live_location_stop();
        if self.live_location_active(){
            // The sensor is already stopped. Do not claim server acknowledgement
            // or block exit indefinitely when TDLib is unable to reach Telegram.
            if !self.approve("Геопозиция ещё останавливается","Новые координаты больше не собираются. Telegram пока не подтвердил остановку сообщения. Можно отменить выход и дождаться подтверждения; при выходе Hadal повторит запрос и восстановит очистку при следующем входе. Само сообщение ограничено выбранным сроком.","Выйти сейчас"){return false}
        }
        true
    }
}
