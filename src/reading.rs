use super::*;
use crate::live::number;
use serde_json::Value;
impl App {
    pub unsafe fn connection_mode_menu(&self){
        if self.locked.get()||self.busy.get(){return}
        let (chat,stream)={
            let m=self.model.borrow();
            if !m.ready||m.demo{return}
            (m.current_id(),m.stream)
        };
        let profile=self.profile();
        let hidden=chat.is_some_and(|id|self.invisible(id));
        let list=if stream{Vec::new()}else{match profiles::list(){Ok(p)=>p,Err(e)=>{self.alert(&e);return}}};
        let mut items=vec![(300,format!("Telegram: {}",self.account_ui.connection()))];if !stream{items.push((305,"Прокси Telegram…".into()));}
        if self.account_ui.worker_failed.get(){items.insert(0,(303,"Переподключиться к Telegram".into()));}
        if chat.is_some(){items.push((301,if hidden{"Обычное прочтение в этом чате".into()}else{"Не отмечать прочтение в этом чате".into()}));}
        items.push((302,if stream{"Отключить стрим-режим".into()}else{"Включить стрим-режим".into()}));
        if !list.is_empty(){
            items.push((0,String::new()));
            for (i,p) in list.iter().enumerate(){
                let active=profile.as_ref()==Some(p);
                items.push((10000+i,format!("{}{} · {} · {}",if active{"✓ "}else{""},p.name,if p.bot{"бот"}else{"личный"},if active{self.account_ui.connection()}else{"не активен"})));
            }
        }
        let g=self.geo.get();self.busy.set(true);
        let choice=popup::show(self.hwnd,&items,g.s(crate::sidebar_layout::RAIL),g.s(g.h-80));
        self.busy.set(self.locked.get());
        if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat||self.model.borrow().stream!=stream{return}
        match choice{
            301=>if let Some(id)=chat{self.configure_read(Some(id),Some(!hidden));},
            302=>self.notice_pref(407,None),
            300=>self.alert(self.account_ui.connection()),
            305 if !stream=>self.proxy_settings(),
            303=>if let Some(p)=profile{self.connect(p);},
            10000.. if !stream=>{
                let Some(target)=list.get(choice-10000) else{return};
                if profile.as_ref()==Some(target)&&!self.account_ui.worker_failed.get(){return}
                // Re-read the selected identity; never silently reuse a menu index.
                if profiles::list().is_ok_and(|ps|ps.contains(target)){self.connect(target.clone());}
                else{self.alert("Профиль изменился. Открой список ещё раз.");}
            }
            _=>{}
        }
    }
    pub fn invisible(&self, id: i64) -> bool {
        let r = self.resume.borrow();
        !r.loaded || r.overrides.get(&id).copied().unwrap_or(r.ghost)
    }
    // A linked discussion must honor the privacy choices for both peers.
    pub(crate) fn discussion_invisible(&self, chat:&Chat)->bool {
        chat.forum.scope.as_ref().is_some_and(|s|
            !s.saved && s.origin_chat!=0 && self.invisible(s.origin_chat))
    }

    pub(crate) fn reading_hidden(&self,m:&Model,id:i64)->bool {
        self.invisible(id) || (m.current_id()==Some(id) && m.selected().is_some_and(|c|self.discussion_invisible(c)))
    }

    pub unsafe fn configure_read(&self, chat: Option<i64>, value: Option<bool>) {
        let active = self.model.borrow().current_id();
        let old = active.is_some_and(|id| self.reading_hidden(&self.model.borrow(),id));
        let mut r = self.resume.borrow_mut();
        let previous = (r.ghost, r.overrides.clone());
        match (chat, value) {
            (Some(id), Some(on)) => {
                r.overrides.insert(id, on);
            }
            (Some(id), None) => {
                r.overrides.remove(&id);
            }
            (None, Some(on)) => r.ghost = on,
            _ => return,
        }
        let loaded = r.loaded;
        drop(r);
        if !loaded || self.checkpoint().is_err() {
            let mut r = self.resume.borrow_mut();
            r.ghost = previous.0;
            r.overrides = previous.1;
            drop(r);
            self.alert("Не удалось сохранить настройки чтения.");
            return;
        }
        if let Some(id) = active {
            let now = self.reading_hidden(&self.model.borrow(),id);
            if old != now {self.sync_open_chat(Some(id));}
        }
        self.redraw();
    }
    pub unsafe fn read_menu(&self, id: i64, x: i32, y: i32) {
        let selected = self.resume.borrow().overrides.get(&id).copied();
        let mut items = Vec::new();
        for (i, (value, label)) in [
            (None, "Как в настройках"),
            (Some(true), "Не отправлять прочтение"),
            (Some(false), "Отправлять прочтение"),
        ]
        .into_iter()
        .enumerate()
        {
            items.push((
                i + 1,
                format!("{}{}", if value == selected { "✓ " } else { "" }, label),
            ));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let n = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(false);
        if (1..=3).contains(&n) {
            self.configure_read(Some(id), [None, Some(true), Some(false)][n - 1]);
        }
    }
    pub unsafe fn read_event(&self, v: &Value) {
        let ex = &v["@extra"];
        let id = number(&ex["chat"]);
        let ok = v["@type"] == "ok";
        let mut m = self.model.borrow_mut();
        let Some(&i) = m.ids.get(&id) else { return };
        let c = &mut m.chats[i];
        if ex["op"] == "mark" {
            if ok {
                drop(m);
                self.send(serde_json::json!({"@type":"getChat","chat_id":id,"@extra":{"op":"marked_refresh","chat":id}}));
            } else {
                drop(m);
                self.alert("Telegram не изменил отметку чата.");
            }
            return;
        }
        let pending = (number(&ex["id"]), number(&ex["topic"]) as i32);
        if c.read_pending != Some(pending) {
            return;
        }
        c.read_pending = None;
        if c.forum.active != pending.1 {
            return;
        }
        c.read_error = !ok;
        if ok {c.last_seen=c.last_seen.max(pending.0);c.read_failures=0;c.read_retry_at=None;}
        else if !matches!(v["code"].as_i64(),Some(400|401|403|404)){c.read_failures=c.read_failures.saturating_add(1);c.read_retry_at=Some(std::time::Instant::now()+std::time::Duration::from_secs(2u64<<c.read_failures.saturating_sub(1).min(4)));}
        else {c.read_retry_at=None;}

    }
}
