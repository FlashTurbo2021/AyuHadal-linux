//! Recognition is a per-message TDLib action. Only Telegram's message model
//! owns the transcript. UI state stores disclosure, in-flight jobs and safe
//! error descriptions, never a second transcript or a persistent copy.
use super::*;
use crate::{
    dialogs::Message,
    media::{Attachment, Speech},
};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static TOKEN: AtomicU64 = AtomicU64::new(1);
pub const TIMER: usize = crate::timer_ids::SPEECH;
const MAX: usize = 128;
const OFFLINE: &str = "Нет связи с Telegram. Повторите попытку.";
const TIMEOUT: &str = "Telegram не ответил вовремя. Повторите попытку.";

// A message can be edited while properties or recognition are in flight.
// Never apply that answer to its replacement, even in the same conversation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key {
    chat: i64,
    id: i64,
    file: i64,
    video: bool,
}
impl Key {
    fn new(msg: &Message) -> Option<Self> {
        let item = msg.attachment.as_deref().filter(|a| a.can_have_speech())?;
        Some(Self {
            chat: msg.chat_id,
            id: msg.id,
            file: item.file.id,
            video: item.kind == "video_note",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Check,
    Recognize,
    Refresh,
}

impl Step {
    fn op(self) -> &'static str {
        match self {
            Self::Check => "speech_props",
            Self::Recognize => "speech_request",
            Self::Refresh => "speech_refresh",
        }
    }
    fn method(self) -> &'static str {
        match self {
            Self::Check => "getMessageProperties",
            Self::Recognize => "recognizeSpeech",
            Self::Refresh => "getMessage",
        }
    }
    fn timeout(self) -> Duration {
        Duration::from_secs(if self == Self::Recognize { 120 } else { 20 })
    }
}

enum Work {
    Waiting {
        step: Step,
        token: u64,
        since: Instant,
    },
    Error(String),
}
#[derive(Default)]
struct Trial {
    max_duration: i64,
    weekly: i64,
    left: i64,
    reset: i64,
}
impl Trial {
    fn denied(&self) -> String {
        if self.weekly <= 0 {
            return "Telegram не разрешил расшифровку этого сообщения.".into();
        }
        let limit = if self.max_duration > 0 {
            format!(" до {} с", self.max_duration)
        } else {
            String::new()
        };
        let reset = if self.reset > 0 && self.left == 0 {
            format!(
                " Квота обновится {}.",
                date_data::relative(self.reset.min(i32::MAX as i64) as i32, date_ui::now())
            )
        } else {
            String::new()
        };
        format!(
            "Telegram не разрешил расшифровку. Осталось {} из {} попыток{}.{reset}",
            self.left, self.weekly, limit
        )
    }
}

#[derive(Default)]
pub struct State {
    trial: Trial,
    scope: Option<(i64, i32)>,
    work: HashMap<Key, Work>,
    expanded: VecDeque<Key>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Button {
    Start,
    Show,
    Collapse,
    Checking,
    Running,
    Partial,
    HidePartial,
    Refreshing,
    Refresh,
    Retry,
}
impl Button {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "Расшифровать речь",
            Self::Show => "Показать расшифровку",
            Self::Collapse => "Свернуть расшифровку",
            Self::Checking => "Проверка доступа в Telegram…",
            Self::Running => "Идёт расшифровка…",
            Self::Partial => "Показать частичную расшифровку",
            Self::HidePartial => "Идёт расшифровка. Свернуть текст",
            Self::Refreshing => "Обновление расшифровки…",
            Self::Refresh => "Обновить расшифровку",
            Self::Retry => "Повторить расшифровку",
        }
    }
}

pub(crate) struct View<'a> {
    pub button: Button,
    pub text: Option<Cow<'a, str>>,
}

impl State {
    pub(crate) fn bind(&mut self, scope: Option<(i64, i32)>) -> bool {
        if self.scope != scope {
            self.scope = scope;
            self.expanded.clear();
            // The properties answer cannot authorize recognition once the
            // user has left this dialog. A later TDLib content update still
            // belongs to the message, but will not reopen its transcript.
            self.work.clear();
            return true;
        }
        false
    }

    fn set_open(&mut self, key: Key, open: bool) {
        self.expanded.retain(|k| *k != key);
        if open {
            if self.expanded.len() >= MAX {
                self.expanded.pop_front();
            }
            self.expanded.push_back(key);
        }
    }

    fn view<'a>(&self, key: Key, speech: &'a Speech) -> View<'a> {
        let open = self.expanded.contains(&key);
        let work = self.work.get(&key);
        let partial = match speech {
            Speech::Pending(s) if !s.trim().is_empty() => Some(s.as_str()),
            _ => None,
        };
        let (button, text) = match (speech, work) {
            (Speech::Text(s), _) => {
                let text = if s.trim().is_empty() {
                    "В этом сообщении речь не найдена."
                } else {
                    s.as_str()
                };
                (
                    if open { Button::Collapse } else { Button::Show },
                    Some(text),
                )
            }
            (
                _,
                Some(Work::Waiting {
                    step: Step::Check, ..
                }),
            ) => (Button::Checking, None),
            (
                _,
                Some(Work::Waiting {
                    step: Step::Refresh,
                    ..
                }),
            ) => (Button::Refreshing, partial),
            (_, Some(Work::Waiting { .. })) => {
                let button = if partial.is_none() {
                    Button::Running
                } else if open {
                    Button::HidePartial
                } else {
                    Button::Partial
                };
                (button, partial)
            }
            (_, Some(Work::Error(e))) => {
                let button = if matches!(speech, Speech::Pending(_)) {
                    Button::Refresh
                } else {
                    Button::Retry
                };
                return View {
                    button,
                    text: open.then(|| {
                        Cow::Owned(match partial {
                            Some(part) => format!("{part}\n\n{e}"),
                            None => e.clone(),
                        })
                    }),
                };
            }
            (Speech::Pending(_), None) => (
                if partial.is_some() && !open {
                    Button::Partial
                } else {
                    Button::Refresh
                },
                partial,
            ),
            (Speech::Error(e), None) => (Button::Retry, Some(e.as_str())),
            (Speech::None, None) => (Button::Start, None),
        };
        View {
            button,
            text: text.filter(|_| open).map(Cow::Borrowed),
        }
    }

    // Only an explicit press starts recognition. Opening existing text is
    // local. A stale partial result only needs a getMessage read.
    fn press(&mut self, key: Key, speech: &Speech) -> Option<Step> {
        match self.view(key, speech).button {
            Button::Collapse | Button::HidePartial => {
                self.set_open(key, false);
                None
            }
            Button::Show => {
                self.set_open(key, true);
                None
            }
            Button::Checking | Button::Running | Button::Refreshing => None,
            Button::Partial if matches!(self.work.get(&key), Some(Work::Waiting { .. })) => {
                self.set_open(key, true);
                None
            }
            button => {
                self.set_open(key, true);
                self.work.remove(&key);
                while self.work.len() >= MAX {
                    let Some(old) = self
                        .work
                        .iter()
                        .find_map(|(k, w)| matches!(w, Work::Error(_)).then_some(*k))
                    else {
                        self.work.insert(
                            key,
                            Work::Error("Слишком много запросов. Повторите чуть позже.".into()),
                        );
                        return None;
                    };
                    self.work.remove(&old);
                }
                Some(if matches!(button, Button::Partial | Button::Refresh) {
                    Step::Refresh
                } else {
                    Step::Check
                })
            }
        }
    }

    fn waiting(&self, key: Key, op: &str, token: u64) -> bool {
        matches!(self.work.get(&key),Some(Work::Waiting{step,token:t,..}) if *t==token && step.op()==op)
    }

    fn overdue(&self, now: Instant) -> Vec<(Key, Step)> {
        self.work
            .iter()
            .filter_map(|(k, w)| match w {
                Work::Waiting { step, since, .. }
                    if now.saturating_duration_since(*since) >= step.timeout() =>
                {
                    Some((*k, *step))
                }
                _ => None,
            })
            .collect()
    }
}

fn num(v: &Value) -> i64 {
    live::number(v)
}
fn safe(msg: &Message) -> bool {
    msg.id > 0
        && msg.chat_id != 0
        && !msg.local_deleted
        && !msg.protected
        && !msg.restricted
        && !msg.failed
        && !msg.pending
        && msg
            .attachment
            .as_deref()
            .is_some_and(Attachment::can_have_speech)
}
pub fn visible(msg: &Message, chat: &model::Chat, stream: bool, demo: bool, bot: bool) -> bool {
    !stream
        && !demo
        && !bot
        && !chat.private
        && chat.real.as_ref().is_some_and(|d| d.kind != "secret")
        && safe(msg)
}
fn allowed(v: &Value) -> bool {
    v["@type"] == "messageProperties"
        && v["can_recognize_speech"] == true
        && v["can_be_saved"] == true
        && v["has_protected_content_by_current_user"] != true
        && v["has_protected_content_by_other_user"] != true
}

impl App {
    fn speech_current<R>(&self, key: Key, read: impl FnOnce(&Speech) -> R) -> Option<R> {
        if self.locked.get() {
            return None;
        }
        let m = self.model.borrow();
        if !m.ready || m.current_id() != Some(key.chat) {
            return None;
        }
        let msg = &m.row(key.id)?.data;
        if Key::new(msg) != Some(key)
            || !visible(msg, m.selected()?, m.stream, m.demo, m.bot)
            || !self.media_visible(msg)
        {
            return None;
        }
        Some(read(&msg.attachment.as_deref()?.speech))
    }

    pub(crate) fn speech_view<'a>(&self, msg: &'a Message) -> Option<View<'a>> {
        let key = Key::new(msg)?;
        Some(
            self.files
                .borrow()
                .speech
                .view(key, &msg.attachment.as_deref()?.speech),
        )
    }

    pub fn speech_menu_label(&self, msg: &Message) -> Option<String> {
        let key = Key::new(msg)?;
        self.speech_current(key, |speech| {
            self.files
                .borrow()
                .speech
                .view(key, speech)
                .button
                .label()
                .into()
        })
    }

    pub(crate) fn speech_accessible_label(&self, msg: &Message) -> Option<String> {
        let key = Key::new(msg)?;
        self.speech_current(key, |speech| {
            let v = self.files.borrow().speech.view(key, speech);
            match v.text {
                Some(s) => format!("{}. {s}", v.button.label()),
                None => v.button.label().to_owned(),
            }
        })
    }

    fn speech_anchor(&self, key: Key) {
        self.nav_preserve_anchor();
        let m = self.model.borrow();
        if m.current_id() != Some(key.chat) {
            return;
        }
        let Some(chat) = m.selected() else { return };
        let mut ui = self.ui.borrow_mut();
        if let Some((button, _)) = ui.speech_hits.iter().find(|(_, id)| *id == key.id).copied() {
            if let Some(anchor) =
                ui.history
                    .speech_anchor(key.id, button[1], self.scroll.get() <= 0)
            {
                chat.anchor.set(Some(anchor));
            }
        } else if let Some(hit) = ui.hits.iter().find(|h| h.id == key.id && h.media.is_none()) {
            // A keyboard or context-menu collapse is also available while
            // reading far below the player. A large negative offset inside
            // that text no longer describes the shorter, folded message.
            if !self.files.borrow().speech.expanded.contains(&key) {
                chat.anchor.set(Some((key.id, hit.rect[1])));
            }
        }
    }

    unsafe fn speech_send(&self, key: Key, step: Step) {
        let token = TOKEN.fetch_add(1, Ordering::Relaxed);
        self.files.borrow_mut().speech.work.insert(
            key,
            Work::Waiting {
                step,
                token,
                since: Instant::now(),
            },
        );
        let query = json!({"@type":step.method(),"chat_id":key.chat,"message_id":key.id,
            "@extra":{"op":step.op(),"chat":key.chat,"id":key.id,"file":key.file,"video":key.video,"token":token}});
        if self.send(query) {
            SetTimer(self.hwnd, TIMER, 1000, None);
        } else {
            self.files
                .borrow_mut()
                .speech
                .work
                .insert(key, Work::Error(OFFLINE.into()));
        }
    }

    pub unsafe fn speech_action(&self, msg: &Message) {
        let Some(key) = Key::new(msg) else { return };
        let Some(scope) = self
            .model
            .borrow()
            .selected()
            .map(|c| (key.chat, c.forum.active))
        else {
            return;
        };
        let Some(step) = self.speech_current(key, |s| {
            let mut f = self.files.borrow_mut();
            f.speech.bind(Some(scope));
            f.speech.press(key, s)
        }) else {
            return;
        };
        self.speech_anchor(key);
        if let Some(step) = step {
            self.speech_send(key, step);
        }
        self.redraw();
    }

    // getMessage can return a newer transcript without a matching
    // updateMessageContent. Apply only this field to the same live file.
    fn speech_refresh_result(&self, key: Key, v: &Value) -> Result<(), String> {
        let mut incoming = dialogs::message(v)
            .filter(|m| safe(m) && Key::new(m) == Some(key))
            .ok_or("Telegram пока не вернул результат.")?;
        let speech = std::mem::take(&mut incoming.attachment.as_mut().unwrap().speech);
        if matches!(&speech, Speech::None) {
            return Err("Telegram пока не вернул результат.".into());
        }
        let pending = matches!(&speech, Speech::Pending(_));
        let mut m = self.model.borrow_mut();
        let Some(i) = m.ids.get(&key.chat).copied() else {
            return Ok(());
        };
        let Some(row) = m.chats[i].recent.iter_mut().find(|r| r.data.id == key.id) else {
            return Ok(());
        };
        if !safe(&row.data) || Key::new(&row.data) != Some(key) {
            return Ok(());
        }
        let current = &mut row.data.attachment.as_mut().unwrap().speech;
        if !matches!(current, Speech::Text(_)) && *current != speech {
            *current = speech;
            m.history_version = m.history_version.wrapping_add(1);
        }
        if pending {
            Err("Telegram ещё обрабатывает запись. Обновите текст чуть позже.".into())
        } else {
            Ok(())
        }
    }

    pub unsafe fn speech_event(&self, v: &Value) -> bool {
        let typ = v["@type"].as_str().unwrap_or("");
        if typ == "updateSpeechRecognitionTrial" {
            self.files.borrow_mut().speech.trial = Trial {
                max_duration: num(&v["max_media_duration"]).max(0),
                weekly: num(&v["weekly_count"]).max(0),
                left: num(&v["left_count"]).max(0),
                reset: num(&v["next_reset_date"]),
            };
            return true;
        }
        if typ == "updateMessageContent" {
            let (chat, id) = (num(&v["chat_id"]), num(&v["message_id"]));
            let key = {
                let f = self.files.borrow();
                f.speech
                    .work
                    .keys()
                    .chain(f.speech.expanded.iter())
                    .find(|k| k.chat == chat && k.id == id)
                    .copied()
            };
            if let Some(key) = key {
                let item = Attachment::parse(&v["new_content"]);
                if let Some(item) = item.filter(|a| {
                    a.can_have_speech()
                        && a.file.id == key.file
                        && (a.kind == "video_note") == key.video
                }) {
                    if matches!(item.speech, Speech::Text(_) | Speech::Error(_)) {
                        self.files.borrow_mut().speech.work.remove(&key);
                    }
                    if self.files.borrow().speech.expanded.contains(&key) {
                        self.speech_anchor(key);
                    }
                } else {
                    let mut files = self.files.borrow_mut();
                    files.speech.work.remove(&key);
                    files.speech.set_open(key, false);
                }
            }
            // Let the regular update path own message data and layout version.
            return false;
        }
        let ex = &v["@extra"];
        let op = ex["op"].as_str().unwrap_or("");
        if !matches!(op, "speech_props" | "speech_request" | "speech_refresh") {
            return false;
        }
        let key = Key {
            chat: num(&ex["chat"]),
            id: num(&ex["id"]),
            file: num(&ex["file"]),
            video: ex["video"] == true,
        };
        let token = ex["token"].as_u64().unwrap_or_default();
        if !self.files.borrow().speech.waiting(key, op, token) {
            return true;
        }
        let eligible = self.speech_current(key, |s| !matches!(s, Speech::Text(_)));
        if eligible != Some(true) {
            let mut f = self.files.borrow_mut();
            f.speech.work.remove(&key);
            if eligible.is_none() {
                f.speech.set_open(key, false);
            }
            return true;
        }
        if op == "speech_request" && typ == "ok" {
            // Accepted, but not completed. Keep the timer and partial result.
            return true;
        }
        self.speech_anchor(key);
        let result = if typ == "error" {
            Err(crate::media::speech_error(v))
        } else if op == "speech_props" {
            if allowed(v) {
                let step = if self.speech_current(key, |s| matches!(s, Speech::Pending(_)))
                    == Some(true)
                {
                    Step::Refresh
                } else {
                    Step::Recognize
                };
                self.speech_send(key, step);
                self.redraw();
                return true;
            }
            Err(self.files.borrow().speech.trial.denied())
        } else if op == "speech_refresh" && typ == "message" {
            self.speech_refresh_result(key, v)
        } else {
            Err("Telegram пока не вернул результат.".into())
        };
        {
            let mut files = self.files.borrow_mut();
            match result {
                Ok(()) => {
                    files.speech.work.remove(&key);
                }
                Err(e) => {
                    files.speech.work.insert(key, Work::Error(e));
                }
            }
        }
        self.redraw();
        true
    }

    pub unsafe fn speech_tick(&self) {
        let overdue = self.files.borrow().speech.overdue(Instant::now());
        for &(key, step) in &overdue {
            if self.speech_current(key, |_| ()).is_none() {
                let mut files = self.files.borrow_mut();
                files.speech.work.remove(&key);
                files.speech.set_open(key, false);
                continue;
            }
            self.speech_anchor(key);
            if step == Step::Recognize {
                self.speech_send(key, Step::Refresh);
            } else {
                self.files
                    .borrow_mut()
                    .speech
                    .work
                    .insert(key, Work::Error(TIMEOUT.into()));
            }
        }
        if !self
            .files
            .borrow()
            .speech
            .work
            .values()
            .any(|w| matches!(w, Work::Waiting { .. }))
        {
            KillTimer(self.hwnd, TIMER);
        }
        if !overdue.is_empty() {
            self.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key {
            chat: 710,
            id: 202,
            file: 5202,
            video: false,
        }
    }

    impl State {
        // Simulate only the correlated TDLib reply. No account, client or
        // transport is created in the hidden-window tests.
        pub(crate) fn test_speech_wait(&mut self, msg: &Message, op: &str, age: u64) -> Value {
            let key = Key::new(msg).unwrap();
            let step = [Step::Check, Step::Recognize, Step::Refresh]
                .into_iter()
                .find(|step| step.op() == op)
                .unwrap();
            let token = TOKEN.fetch_add(1, Ordering::Relaxed);
            self.set_open(key, true);
            self.work.insert(
                key,
                Work::Waiting {
                    step,
                    token,
                    since: Instant::now() - Duration::from_secs(age),
                },
            );
            json!({"op":op,"token":token,"chat":key.chat,"id":key.id,"file":key.file,"video":key.video})
        }
    }

    #[test]
    fn full_and_partial_results_toggle_locally_and_never_repeat_recognition() {
        let mut state = State::default();
        let k = key();
        assert_eq!(state.press(k, &Speech::None), Some(Step::Check));
        state.work.insert(
            k,
            Work::Waiting {
                step: Step::Check,
                token: 5,
                since: Instant::now(),
            },
        );
        assert_eq!(state.press(k, &Speech::None), None);
        assert_eq!(state.view(k, &Speech::None).button, Button::Checking);
        state.work.insert(
            k,
            Work::Waiting {
                step: Step::Recognize,
                token: 6,
                since: Instant::now(),
            },
        );
        let pending = Speech::Pending("Первые слова".into());
        assert_eq!(
            state.view(k, &pending).text.as_deref(),
            Some("Первые слова")
        );
        assert_eq!(state.press(k, &pending), None);
        assert!(state.view(k, &pending).text.is_none());
        assert_eq!(state.press(k, &pending), None);
        let original = format!("{}\nПоследняя строка", "Длинная фраза. ".repeat(2000));
        let full = Speech::Text(original.clone());
        assert_eq!(
            state.view(k, &full).text.as_deref(),
            Some(original.as_str())
        );
        assert_eq!(state.press(k, &full), None);
        assert!(state.view(k, &full).text.is_none());
        assert_eq!(state.press(k, &full), None);
        assert_eq!(state.view(k, &full).button, Button::Collapse);
    }

    #[test]
    fn permission_errors_retries_and_late_answers_are_scoped_to_the_live_file() {
        let mut state = State::default();
        state.bind(Some((710, 0)));
        let k = key();
        let mut msg = Message {
            id: k.id,
            chat_id: k.chat,
            attachment: Some(Box::new(Attachment {
                kind: "voice".into(),
                ..Default::default()
            })),
            ..Default::default()
        };
        msg.attachment.as_mut().unwrap().file.id = k.file;
        assert!(safe(&msg));
        for blocked in [
            Message {
                protected: true,
                ..msg.clone()
            },
            Message {
                restricted: true,
                ..msg.clone()
            },
            Message {
                local_deleted: true,
                ..msg.clone()
            },
            Message {
                pending: true,
                ..msg.clone()
            },
            Message {
                failed: true,
                ..msg.clone()
            },
        ] {
            assert!(!safe(&blocked));
        }
        let props =
            json!({"@type":"messageProperties","can_be_saved":true,"can_recognize_speech":true});
        assert!(allowed(&props));
        for (flag, value) in [
            ("can_be_saved", false),
            ("can_recognize_speech", false),
            ("has_protected_content_by_current_user", true),
            ("has_protected_content_by_other_user", true),
        ] {
            let mut denied = props.clone();
            denied[flag] = json!(value);
            assert!(!allowed(&denied));
        }
        let extra = state.test_speech_wait(&msg, "speech_props", 21);
        let token = extra["token"].as_u64().unwrap();
        assert!(state.waiting(k, "speech_props", token));
        assert!(!state.waiting(k, "speech_request", token));
        assert!(!state.waiting(Key { file: 99, ..k }, "speech_props", token));
        assert_eq!(state.overdue(Instant::now()), vec![(k, Step::Check)]);
        state.work.insert(k, Work::Error(TIMEOUT.into()));
        assert_eq!(state.view(k, &Speech::None).text.as_deref(), Some(TIMEOUT));
        assert_eq!(state.press(k, &Speech::None), Some(Step::Check));
        state.test_speech_wait(&msg, "speech_props", 0);
        assert!(!state.waiting(k, "speech_props", token));
        state.bind(Some((711, 0)));
        assert!(state.work.is_empty() && state.expanded.is_empty());
        state.bind(Some((710, 0)));
        assert!(state
            .view(k, &Speech::Text("закрытый текст".into()))
            .text
            .is_none());
    }

    #[test]
    fn stale_partial_result_keeps_text_and_retries_only_the_read() {
        let mut state = State::default();
        let speech = Speech::Pending("До встречи.".into());
        let k = key();
        assert_eq!(state.press(k, &speech), Some(Step::Refresh));
        state.work.insert(
            k,
            Work::Waiting {
                step: Step::Refresh,
                token: 7,
                since: Instant::now(),
            },
        );
        assert_eq!(state.press(k, &speech), None);
        state.work.insert(k, Work::Error(TIMEOUT.into()));
        let v = state.view(k, &speech);
        assert_eq!(v.button, Button::Refresh);
        let text = v.text.unwrap();
        assert!(text.contains("До встречи.") && text.contains(TIMEOUT));
        assert_eq!(state.press(k, &speech), Some(Step::Refresh));
    }
}
