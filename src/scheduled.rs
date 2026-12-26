//! Single-flight scheduling per profile. No message content goes into @extra.
//! A terminal acknowledgement belongs to the submitted command even after a
//! deletion update has invalidated the open list or a modal has taken focus.
use super::*;
use crate::text_data::{self, num};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static SERIAL: AtomicU64 = AtomicU64::new(1);

struct Scope {
    profile: String,
    me: i64,
    chat: i64,
    topic: i32,
    target: Value,
    epoch: u64,
}

impl Scope {
    fn same_profile(&self, app: &App) -> bool {
        app.model.borrow().me == self.me && app.profile().is_some_and(|p| p.id == self.profile)
    }

    fn same_place(&self, app: &App) -> bool {
        self.same_profile(app)
            && app.model.borrow().current_id() == Some(self.chat)
            && self.topic == app.current_topic()
            && self.target == app.current_topic_target()
    }

    fn current(&self, app: &App) -> bool {
        !app.locked.get()
            && !app.model.borrow().stream
            && self.same_place(app)
            && app.ui.borrow().scheduled_token == self.epoch
            && app.schedule_allowed()
    }

    fn contains(&self, m: &Value) -> bool {
        num(&m["chat_id"]) == Some(self.chat)
            && num(&m["id"]).is_some_and(text_data::scheduled_server_id)
            && m["scheduling_state"].is_object()
            && text_data::in_topic(&self.target, m)
    }
}

fn when(state: &Value) -> String {
    use crate::date_data::{DateEntity, Precision, Style};
    match state["@type"].as_str() {
        Some("messageSchedulingStateSendWhenOnline") => "Когда получатель в сети".into(),
        Some("messageSchedulingStateSendWhenVideoProcessed") => "После обработки видео".into(),
        Some("messageSchedulingStateSendAtDate") => num(&state["send_date"])
            .and_then(|n| i32::try_from(n).ok())
            .and_then(|unix_time| {
                date_ui::formatted(DateEntity {
                    unix_time,
                    style: Style::Absolute {
                        date: Precision::Short,
                        time: Precision::Short,
                        weekday: false,
                    },
                })
            })
            .unwrap_or_else(|| "Время не указано".into()),
        _ => "Условие отправки неизвестно".into(),
    }
}

fn kind(m: &Value) -> &'static str {
    match m["content"]["@type"].as_str() {
        Some("messageText") => "Текст",
        Some("messagePhoto") => "Фото",
        Some("messageDocument") => "Файл",
        Some("messageVideo") => "Видео",
        Some("messageVideoNote") => "Кружок",
        Some("messageVoiceNote") => "Голосовое",
        Some("messageAnimation") => "Анимация",
        Some("messageSticker") => "Стикер",
        Some("messageAudio") => "Аудио",
        Some("messagePoll") => "Опрос",
        Some("messageLocation") => "Место",
        _ => "Сообщение",
    }
}

fn preview(m: &Value) -> String {
    rich::preview_content_for(
        live::number(&m["chat_id"]),
        live::number(&m["sender_id"]["user_id"]),
        &m["content"],
    )
}

#[derive(PartialEq)]
struct Item {
    id: i64,
    state: Value,
    album: Value,
    edited: i64,
    kind: &'static str,
    preview: String,
}
impl Item {
    fn read(scope: &Scope, id: i64, v: &Value) -> Option<Self> {
        (v["@type"] == "message" && scope.contains(v) && num(&v["id"]) == Some(id)).then(|| Self {
            id,
            state: v["scheduling_state"].clone(),
            album: v["media_album_id"].clone(),
            edited: live::number(&v["edit_date"]),
            kind: kind(v),
            preview: preview(v),
        })
    }
}

enum Action {
    Move(Value),
    Now,
    Cancel,
}
impl Action {
    fn result(&self) -> &'static str {
        match self {
            Self::Move(_) => "Время отправки изменено.",
            Self::Now => "Telegram принял команду немедленной отправки.",
            Self::Cancel => "Отложенное сообщение отменено.",
        }
    }

    fn request(&self, item: &Item, props: &Value, now: i64) -> Option<Value> {
        if props["@type"] != "messageProperties" || !text_data::scheduled_server_id(item.id) {
            return None;
        }
        match self {
            Self::Cancel => {
                let all = props["can_be_deleted_for_all_users"] == true;
                if !all && props["can_be_deleted_only_for_self"] != true
                    || !text_data::cancellable_scheduled(item.id, &item.state, now)
                {
                    return None;
                }
                Some(json!({"@type":"deleteMessages","message_ids":[item.id],"revoke":all}))
            }
            Self::Move(_) | Self::Now => {
                if props["can_edit_scheduling_state"] != true {
                    return None;
                }
                let state = match self {
                    Self::Move(state)
                        if num(&state["send_date"]).is_some_and(|t| t > now + 5)
                            && item.state["@type"]
                                != "messageSchedulingStateSendWhenVideoProcessed" =>
                    {
                        state.clone()
                    }
                    Self::Now => Value::Null,
                    _ => return None,
                };
                Some(
                    json!({"@type":"editMessageSchedulingState","message_id":item.id,"scheduling_state":state}),
                )
            }
        }
    }
}

enum Step {
    List,
    Load(i64),
    Properties(Item),
    Verify(Item, Action),
    Recheck(Item, Action),
    Submitted(Action),
}
struct Flight {
    scope: Scope,
    token: u64,
    step: Step,
    sent: Instant,
    reply: Option<Value>,
}

#[derive(Default)]
pub(crate) struct State(Option<Flight>);

impl State {
    fn receive(&mut self, v: &mut Value) {
        let Some(f) = self.0.as_mut() else { return };
        if v["@extra"]["token"].as_u64() != Some(f.token) || f.reply.is_some() {
            return;
        }
        let terminal = matches!(f.step, Step::Submitted(_));
        f.reply = Some(if terminal || v["@type"] == "error" {
            // Only keep the outcome, never the server's diagnostic payload.
            json!({"@type": if v["@type"]=="ok" { "ok" } else { "error" }})
        } else {
            v.take()
        });
    }

    fn take_ready(&mut self, busy: bool) -> Option<Flight> {
        let f = self.0.as_ref()?;
        if busy || (f.reply.is_none() && f.sent.elapsed() < Duration::from_secs(40)) {
            return None;
        }
        self.0.take()
    }

    pub(crate) fn hide(&mut self) {
        if self
            .0
            .as_ref()
            .is_some_and(|f| !matches!(f.step, Step::Submitted(_)))
        {
            self.0 = None;
        }
    }

    pub(crate) fn submitted(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|f| matches!(f.step, Step::Submitted(_)))
    }
}

impl App {
    pub(crate) unsafe fn open_scheduled(&self) {
        if self.busy.get() || self.locked.get() || !self.schedule_allowed() {
            return;
        }
        if self.model.borrow().stream {
            self.alert("Просмотр отложенных сообщений скрыт в режиме трансляции.");
            return;
        }
        if self.resume.borrow().scheduled.0.is_some() {
            self.alert("Дождись ответа Telegram на предыдущую команду.");
            return;
        }
        let Some(profile) = self.profile() else {
            return;
        };
        let Some(chat) = self.model.borrow().current_id() else {
            return;
        };
        let epoch = SERIAL.fetch_add(1, Ordering::Relaxed);
        self.ui.borrow_mut().scheduled_token = epoch;
        let scope = Scope {
            profile: profile.id,
            me: self.model.borrow().me,
            chat,
            topic: self.current_topic(),
            target: self.current_topic_target(),
            epoch,
        };
        self.scheduled_request(
            scope,
            Step::List,
            json!({"@type":"getChatScheduledMessages"}),
        );
    }

    unsafe fn scheduled_request(&self, scope: Scope, step: Step, mut req: Value) {
        if !scope.current(self) || self.resume.borrow().scheduled.0.is_some() {
            return;
        }
        let token = SERIAL.fetch_add(1, Ordering::Relaxed);
        req["chat_id"] = json!(scope.chat);
        req["@extra"] = json!({"op":"scheduled","token":token});
        // Arm the receipt before queueing anything irreversible.
        if SetTimer(self.hwnd, crate::timer_ids::SCHEDULED, 250, None) == 0 || !self.send(req) {
            KillTimer(self.hwnd, crate::timer_ids::SCHEDULED);
            self.schedule_problem(
                &scope,
                matches!(step, Step::List),
                "Команда не передана. Локальная очередь Telegram недоступна.",
            );
            return;
        }
        self.resume.borrow_mut().scheduled.0 = Some(Flight {
            scope,
            token,
            step,
            sent: Instant::now(),
            reply: None,
        });
    }

    unsafe fn schedule_problem(&self, scope: &Scope, list: bool, message: &str) {
        if !list && scope.same_place(self) && self.schedule_allowed() {
            if self.approve(
                "Отложенные сообщения",
                &format!("{message}\nОбновить список без повтора команды?"),
                "Обновить",
            ) && scope.same_place(self)
            {
                self.open_scheduled();
            }
        } else {
            self.alert(message);
        }
    }

    pub(crate) unsafe fn scheduled_event(&self, v: &mut Value) {
        self.resume.borrow_mut().scheduled.receive(v);
        self.scheduled_tick();
    }

    pub(crate) unsafe fn scheduled_tick(&self) {
        let busy =
            self.locked.get() || self.busy.get() || self.saving_ui.get() || self.panel.open();
        let ready = self.resume.borrow_mut().scheduled.take_ready(busy);
        if self.resume.borrow().scheduled.0.is_none() {
            KillTimer(self.hwnd, crate::timer_ids::SCHEDULED);
        }
        let Some(Flight {
            scope, step, reply, ..
        }) = ready
        else {
            return;
        };
        if !scope.same_profile(self) {
            return;
        }
        if let Step::Submitted(action) = step {
            match reply.as_ref().and_then(|v| v["@type"].as_str()) {
                Some("ok") => {
                    self.alert(action.result());
                    if scope.same_place(self) && !self.model.borrow().stream {
                        self.open_scheduled();
                    }
                }
                Some(_) => self.schedule_problem(&scope, false, "Telegram отклонил изменение."),
                None => self.schedule_problem(
                    &scope,
                    false,
                    "Нет подтверждения Telegram. Результат неизвестен.",
                ),
            }
            return;
        }
        if !scope.current(self) {
            if scope.same_place(self) && !self.model.borrow().stream {
                self.schedule_problem(&scope, false, "Расписание изменилось. Команда не передана.");
            }
            return;
        }
        let Some(v) = reply.filter(|v| v["@type"] != "error") else {
            self.schedule_problem(
                &scope,
                matches!(step, Step::List),
                "Не удалось получить подтверждение от Telegram.",
            );
            return;
        };
        match step {
            Step::List => {
                let Some(rows) = v["messages"].as_array() else {
                    self.alert("Telegram не вернул список.");
                    return;
                };
                let rows = rows
                    .iter()
                    .filter(|m| scope.contains(m))
                    .collect::<Vec<_>>();
                if rows.is_empty() {
                    self.alert("Нет отложенных сообщений.");
                    return;
                }
                let items = rows
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        let text = preview(m)
                            .chars()
                            .filter(|ch| !ch.is_control())
                            .take(96)
                            .collect::<String>();
                        (
                            i + 1,
                            format!("{} · {} · {}", when(&m["scheduling_state"]), kind(m), text),
                        )
                    })
                    .collect::<Vec<_>>();
                let n = self.scheduled_menu(&items);
                if let Some(id) = n
                    .checked_sub(1)
                    .and_then(|i| rows.get(i))
                    .and_then(|m| num(&m["id"]))
                {
                    self.scheduled_request(
                        scope,
                        Step::Load(id),
                        json!({"@type":"getMessage","message_id":id}),
                    );
                }
            }
            Step::Load(id) => {
                let Some(item) = Item::read(&scope, id, &v) else {
                    self.schedule_problem(&scope, false, "Сообщение больше не запланировано.");
                    return;
                };
                self.scheduled_request(
                    scope,
                    Step::Properties(item),
                    json!({"@type":"getMessageProperties","message_id":id}),
                );
            }
            Step::Properties(item) => self.scheduled_actions(scope, item, &v),
            Step::Verify(item, action) => {
                if Item::read(&scope, item.id, &v).as_ref() != Some(&item) {
                    self.schedule_problem(
                        &scope,
                        false,
                        "Сообщение или его расписание изменилось.",
                    );
                    return;
                }
                let id = item.id;
                self.scheduled_request(
                    scope,
                    Step::Recheck(item, action),
                    json!({"@type":"getMessageProperties","message_id":id}),
                );
            }
            Step::Recheck(item, action) => {
                let Some(req) = action.request(&item, &v, date_ui::now()) else {
                    self.schedule_problem(&scope, false, "Права или срок отправки изменились.");
                    return;
                };
                self.scheduled_request(scope, Step::Submitted(action), req);
            }
            Step::Submitted(_) => unreachable!(),
        }
    }

    unsafe fn scheduled_menu(&self, items: &[(usize, String)]) -> usize {
        let g = self.geo.get();
        self.busy.set(true);
        let n = popup::show(self.hwnd, items, g.s(g.side + 20), g.s(g.h - 222));
        self.busy.set(self.locked.get());
        n
    }

    unsafe fn scheduled_actions(&self, scope: Scope, item: Item, props: &Value) {
        if props["@type"] != "messageProperties" {
            self.schedule_problem(&scope, false, "Telegram не подтвердил права.");
            return;
        }
        let mut menu = Vec::new();
        if props["can_edit_scheduling_state"] == true {
            if item.state["@type"] != "messageSchedulingStateSendWhenVideoProcessed" {
                menu.push((1, "Перенести время…".into()));
            }
            menu.push((2, "Отправить сейчас".into()));
        }
        if Action::Cancel
            .request(&item, props, date_ui::now())
            .is_some()
        {
            menu.push((3, "Отменить отправку".into()));
        }
        let title = format!("{} · {}", item.kind, when(&item.state));
        let body = if item.preview.trim().is_empty() {
            item.kind
        } else {
            &item.preview
        };
        self.busy.set(true);
        let go = modal::guarded_text(
            self.hwnd,
            &title,
            body,
            if menu.is_empty() {
                "Закрыть"
            } else {
                "Действия"
            },
            &|| scope.current(self),
        );
        self.busy.set(self.locked.get());
        if !go || menu.is_empty() || !scope.current(self) {
            return;
        }
        let (action,label,note) = match self.scheduled_menu(&menu) {
            1 if scope.current(self) => {
                self.busy.set(true);
                let choice = date_ui::choose_schedule(self.hwnd);
                self.busy.set(self.locked.get());
                let Some(t) = choice else { return };
                let Some(state) = text_data::reschedule_state(&item.state,Some(t),date_ui::now()) else {
                    self.alert("Недопустимое новое время."); return;
                };
                let note = format!("Новое время — {}. Это также изменит время альбома или группы пересланных сообщений. Период повторения сохраняется.",when(&state));
                (Action::Move(state),"Перенести",note)
            }
            2 => (Action::Now,"Отправить сейчас","Может быть отправлен весь альбом или группа пересланных сообщений. Повторяющееся расписание будет отменено.".into()),
            3 => (Action::Cancel,"Отменить отправку","Сообщение может успеть отправиться до отмены. Уже доставленное сообщение не удаляется.".into()),
            _ => return,
        };
        if !scope.current(self)
            || !self.approve(label, &format!("{title}\n{note}"), label)
            || !scope.current(self)
        {
            return;
        }
        let id = item.id;
        self.scheduled_request(
            scope,
            Step::Verify(item, action),
            json!({"@type":"getMessage","message_id":id}),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope() -> Scope {
        Scope {
            profile: "a".into(),
            me: 9,
            chat: 7,
            topic: 0,
            target: Value::Null,
            epoch: 10,
        }
    }

    #[test]
    fn terminal_reply_survives_modal_and_is_taken_exactly_once() {
        for ty in ["ok", "error"] {
            let mut s = State(Some(Flight {
                scope: scope(),
                token: 25,
                step: Step::Submitted(Action::Cancel),
                sent: Instant::now(),
                reply: None,
            }));
            let mut reply = json!({"@type":ty,"@extra":{"op":"scheduled","token":25},"message":"never retained"});
            s.receive(&mut reply);
            s.hide();
            assert!(s.submitted() && s.take_ready(true).is_none());
            let f = s.take_ready(false).unwrap();
            assert_eq!(f.reply.unwrap(), json!({"@type":ty}));
            s.receive(&mut reply);
            assert!(s.take_ready(false).is_none());
        }
    }
    #[test]
    fn stale_response_cannot_cross_profiles_or_issue_another_mutation() {
        let mut s = State(Some(Flight {
            scope: scope(),
            token: 88,
            step: Step::Submitted(Action::Now),
            sent: Instant::now(),
            reply: None,
        }));
        s.receive(&mut json!({"@type":"ok","@extra":{"token":87}}));
        assert!(s.take_ready(false).is_none());
        let mut next = State::default();
        next.receive(&mut json!({"@type":"ok","@extra":{"token":88}}));
        assert!(next.take_ready(false).is_none());
    }
    #[test]
    fn video_and_online_differ_and_revocation_stops_final_command() {
        let online = json!({"@type":"messageSchedulingStateSendWhenOnline"});
        let processing = json!({"@type":"messageSchedulingStateSendWhenVideoProcessed"});
        assert_ne!(when(&online), when(&processing));
        let mut v = json!({"@type":"message","id":1028,"chat_id":7,"scheduling_state":online,"content":{"@type":"messageVideo"}});
        let item = Item::read(&scope(), 1028, &v).unwrap();
        let mut rights = json!({"@type":"messageProperties","can_be_deleted_only_for_self":true});
        assert!(Action::Cancel.request(&item, &rights, 1).is_some());
        rights["can_be_deleted_only_for_self"] = json!(false);
        assert!(Action::Cancel.request(&item, &rights, 1).is_none());
        v["edit_date"] = json!(2);
        assert!(Item::read(&scope(), 1028, &v).as_ref() != Some(&item));
    }
}
