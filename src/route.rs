use super::*;
use crate::live::number;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct Route {
    from: i64,
    to: i64,
    ids: Vec<i64>,
    forum: bool,
    token: u64,
    send_copy:bool,
    remove_caption:bool,
}
impl App {
    fn still_valid(&self, r: &Route) -> bool {
        let m = self.model.borrow();
        let ui = self.ui.borrow();
        !self.locked.get()&&m.current_id() == Some(r.from)
            && ui.forward == r.ids
            && ui.caps(&m, &r.ids).2
            && (!r.send_copy||ui.can_copy(&r.ids,m.ids.get(&r.to).and_then(|&i|m.chats[i].real.as_ref()).is_some_and(|d|d.kind=="secret")))
            && m.ids
                .get(&r.to)
                .is_some_and(|&i| m.chat_rights(i).text && m.is_forum(i) == r.forum)
    }
    unsafe fn route_query(&self, mut route: Route, mut query: Value, choice: i32, title: &str) {
        route.token = NEXT.fetch_add(1, Ordering::Relaxed);
        query["@extra"] = json!({"op":"route","token":route.token,"topic":choice,"title":title});
        if self.send(query) {
            self.ui.borrow_mut().route = Some(route)
        } else {
            self.alert("Не удалось запросить темы.")
        }
    }
    pub unsafe fn forward_to(&self, idx: usize) {
        if self.ui.borrow().forward_send.is_some() || self.ui.borrow().batch.is_some(){ return; }
        self.ui.borrow_mut().route = None;
        let m = self.model.borrow();
        let (Some(from), Some(to)) = (
            m.current_id(),
            m.chats.get(idx).and_then(|c| c.real.as_ref()).map(|d| d.id),
        ) else {
            return;
        };
        let r = Route {
            from,
            to,
            ids: self.ui.borrow().forward.clone(),
            forum: m.is_forum(idx),
            token: 0,send_copy:false,remove_caption:false,
        };
        drop(m);
        if !self.still_valid(&r) {
            self.alert("Пересылка в этот чат недоступна.");
            return;
        }
        if r.forum {
            self.route_query(r, topics::list(to, None), 0, "");
        } else {
            self.approve_route(r, 0, "");
        }
    }
    unsafe fn approve_route(&self, mut r: Route, topic: i32, name: &str) {
        let title = {
            let m = self.model.borrow();
            let Some(&i) = m.ids.get(&r.to) else { return };
            m.chats[i].name.clone()
        };
        let suffix = if r.forum {
            format!("\nТема — {name} · {topic}")
        } else {
            String::new()
        };
        let secret=self.model.borrow().ids.get(&r.to).and_then(|&i|self.model.borrow().chats.get(i).and_then(|c|c.real.as_ref()).map(|d|d.kind=="secret")).unwrap_or(false);
        let can_copy=self.ui.borrow().can_copy(&r.ids,secret);
        let can_forward=!secret&&self.ui.borrow().can_forward_attributed(&r.ids);
        if can_copy{
            let captions=r.ids.iter().any(|id|self.model.borrow().row(*id).is_none_or(|l|l.data.attachment.as_ref().is_some_and(|m|!m.caption.is_empty())));
            let mut choices=vec![(2,"Без автора · сохранить подпись".into())];
            if can_forward{choices.insert(0,(1,"Обычная пересылка · с автором".into()));}
            if captions{choices.push((3,"Без автора и подписи".into()));}
            if secret{choices.retain(|(n,_)|*n!=1);}
            let g=self.geo.get();self.busy.set(true);let choice=popup::show(self.hwnd,&choices,g.s(g.side+40),g.s(g.h-240));self.busy.set(self.locked.get());
            if self.locked.get()||choice==0{return}
            r.send_copy=choice>=2;r.remove_caption=choice==3;
        }else if !can_forward{self.alert("Telegram не разрешает выбранный способ пересылки этому получателю.");return}
        if !self.approve(
            "Переслать сообщения",
            &format!(
                "Получатель — {title}\nID — {}{suffix}\nСообщений — {}\n{}",
                r.to,
                r.ids.len(),if r.remove_caption{"Без автора и подписи"}else if r.send_copy{"Без автора, подпись сохранится"}else{"С автором"}
            ),
            "Переслать",
        ) {
            return;
        }
        if !self.still_valid(&r) {
            self.alert("Условия пересылки изменились.");
            return;
        }
        if r.forum {
            let request = json!({"@type":"getForumTopic","chat_id":r.to,"forum_topic_id":topic});
            self.route_query(r, request, topic, name);
        } else {
            self.commit_route(&r, 0);
        }
    }
    unsafe fn commit_route(&self, r: &Route, topic: i32) {
        if !self.still_valid(r) || r.forum != (topic > 0) {
            return;
        }
        self.request_batch(&r.ids,crate::selection::Purpose::CommitForward{to:r.to,topic,forum:r.forum,send_copy:r.send_copy,remove_caption:r.send_copy&&r.remove_caption});
    }
    pub unsafe fn route_event(&self, v: &Value) {
        let ex = &v["@extra"];
        let mut ui = self.ui.borrow_mut();
        if ui
            .route
            .as_ref()
            .is_none_or(|r| Some(r.token) != ex["token"].as_u64())
        {
            return;
        }
        let r = ui.route.take().unwrap();
        drop(ui);
        if !self.still_valid(&r) || self.busy.get() {
            return;
        }
        let choice = number(&ex["topic"]) as i32;
        let allowed = |info: &Value| {
            number(&info["chat_id"]) == r.to
                && number(&info["forum_topic_id"]) > 0
                && info["is_closed"] == false
                && info["is_hidden"] != true
        };
        let name = |info: &Value| {
            if info["is_general"] == true {
                "Общий чат".to_owned()
            } else {
                info["name"].as_str().unwrap_or("").to_owned()
            }
        };
        if choice > 0 {
            let info = &v["info"];
            if v["@type"] == "forumTopic"
                && allowed(info)
                && number(&info["forum_topic_id"]) == i64::from(choice)
                && ex["title"] == name(info)
            {
                self.commit_route(&r, choice);
            } else {
                self.alert("Тема изменилась или недоступна. Сообщения не отправлены.");
            }
            return;
        }
        let Some(rows) = v["topics"].as_array() else {
            self.alert("Telegram не вернул темы. Пересылка отменена.");
            return;
        };
        let mut choices = Vec::new();
        for row in rows {
            let info = &row["info"];
            if allowed(info) {
                choices.push((number(&info["forum_topic_id"]) as i32, name(info)));
            }
        }
        let next = (
            number(&v["next_offset_date"]),
            number(&v["next_offset_message_id"]),
            number(&v["next_offset_forum_topic_id"]) as i32,
        );
        let mut items = choices
            .iter()
            .enumerate()
            .map(|(i, (_, label))| (i + 1, label.clone()))
            .collect::<Vec<_>>();
        if !rows.is_empty() && next != (0, 0, 0) {
            items.push((choices.len() + 1, "Ещё темы…".into()));
        }
        if items.is_empty() {
            self.alert("Нет открытых тем для пересылки.");
            return;
        }
        let g = self.geo.get();
        self.busy.set(true);
        let n = popup::show(self.hwnd, &items, g.s(30), g.s(100));
        self.busy.set(self.locked.get());
        if n == 0 || !self.still_valid(&r) {
            return;
        }
        if let Some((id, label)) = choices.get(n - 1) {
            self.approve_route(r, *id, label);
        } else {
            let req = topics::list(r.to, Some(next));
            self.route_query(r, req, 0, "");
        }
    }
}
