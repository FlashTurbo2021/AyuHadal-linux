use super::*;
use crate::live::number;
use serde_json::{json, Value};
impl App {
    pub unsafe fn connection_mode_menu(&self){if self.locked.get(){return}let chat=self.model.borrow().current_id();let profile=self.profile();let hidden=chat.is_some_and(|id|self.invisible(id));let stream=self.resume.borrow().notices.stream;let mut items=vec![(300,format!("Telegram: {}",self.account_ui.connection())),(301,if hidden{"Помечать прочитанным в этом чате".into()}else{"Не помечать прочитанным в этом чате".into()}),(302,if stream{"Отключить стрим-маску".into()}else{"Включить стрим-маску".into()})];if chat.is_none(){items.remove(1);}let g=self.geo.get();let choice=popup::show(self.hwnd,&items,g.s(g.w-118),g.s(HEAD));if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat{return}match choice{301=>if let Some(id)=chat{self.configure_read(Some(id),Some(!hidden));},302=>self.notice_pref(407,None),300=>self.alert(self.account_ui.connection()),_=>{}}}
    pub fn invisible(&self, id: i64) -> bool {
        let r = self.resume.borrow();
        !r.loaded || r.overrides.get(&id).copied().unwrap_or(r.ghost)
    }
    pub unsafe fn configure_read(&self, chat: Option<i64>, value: Option<bool>) {
        let active = self.model.borrow().current_id();
        let old = active.is_some_and(|id| self.invisible(id));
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
            let now = self.invisible(id);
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
        if ok {
            c.last_seen = c.last_seen.max(pending.0);
        }
    }
}
