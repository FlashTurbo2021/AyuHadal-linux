//! Read-only server-paged call journal. No second database or background poll.
//! Redial is an explicit action and reuses the ordinary call consent flow.
use super::*;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
static TOKEN: AtomicU64 = AtomicU64::new(1);
pub const TIMER: usize = crate::timer_ids::CALL_HISTORY;
#[derive(Clone, Debug, Eq, PartialEq)]
struct Row {
    chat: i64,
    id: i64,
    date: i64,
    out: bool,
    video: bool,
    group: bool,
    missed: bool,
    duration: i64,
}
fn parse(v: &Value) -> Option<Row> {
    if !crate::archive_data::message_allowed(v) {
        return None;
    }
    let chat = live::number(&v["chat_id"]);
    let id = live::number(&v["id"]);
    let c = &v["content"];
    let (group, missed) = match c["@type"].as_str()? {
        "messageCall" => (
            false,
            matches!(
                c["discard_reason"]["@type"].as_str(),
                Some("callDiscardReasonMissed" | "callDiscardReasonDeclined")
            ),
        ),
        "messageGroupCall" => (true, c["was_missed"] == true),
        "messageVideoChatStarted" | "messageVideoChatEnded" | "messageVideoChatScheduled" => (true, false),
        _ => return None,
    };
    (chat != 0 && id > 0).then_some(Row {
        chat,
        id,
        date: live::number(&v["date"]),
        out: v["is_outgoing"] == true,
        video: c["is_video"] == true,
        group,
        missed,
        duration: live::number(&c["duration"]).clamp(0, 86400),
    })
}
// Keep the window of *previous* opaque offsets bounded. Its size must never
// constrain forward travel. No messages or contact names live in this cache.
const BACK_WINDOW: usize = 64;
#[derive(Default)]
struct Cursor {
    offset: String,
    previous: VecDeque<String>,
    index: u64,
}
#[derive(Clone, Copy)]
enum Move {
    Stay,
    First,
    Newer,
    Older,
}
impl Cursor {
    fn can_continue(&self, next: &str) -> bool {
        !next.is_empty()
            && next.len() <= 4096
            && next != self.offset
            && !self.previous.iter().any(|old| old == next)
    }
    // Commit only a page that arrived under its own token and profile. A failed
    // request leaves the previous page and filter available on the next visit.
    fn commit(&mut self, movement: Move, offset: &str) {
        match movement {
            Move::Stay => {}
            Move::First => *self = Self::default(),
            Move::Newer => {
                if let Some(old) = self.previous.pop_back() {
                    self.offset = old;
                    self.index = self.index.saturating_sub(1);
                }
            }
            Move::Older => {
                if self.previous.len() == BACK_WINDOW {
                    self.previous.pop_front();
                }
                self.previous
                    .push_back(std::mem::replace(&mut self.offset, offset.to_owned()));
                self.index = self.index.saturating_add(1);
            }
        }
    }
}
struct Pending {
    profile: String,
    token: u64,
    offset: String,
    missed: bool,
    phase: u8,
    row: Option<Row>,
    redial: bool,
    movement: Move,
    at: Instant,
}
#[derive(Default)]
pub struct State {
    pending: Option<Pending>,
    profile: String,
    missed: bool,
    pages: [Cursor; 2],
}
impl State {
    fn page(
        &mut self,
        profile: String,
        filter: Option<bool>,
        movement: Move,
        next: Option<&str>,
    ) -> Option<Pending> {
        if self.profile != profile {
            *self = Self {
                profile: profile.clone(),
                ..Self::default()
            };
        }
        let missed = filter.unwrap_or(self.missed);
        let page = &self.pages[missed as usize];
        let offset = match movement {
            Move::Stay => page.offset.clone(),
            Move::First => String::new(),
            Move::Newer => page.previous.back()?.clone(),
            Move::Older => next.filter(|s| page.can_continue(s))?.to_owned(),
        };
        Some(Pending {
            profile,
            token: 0,
            offset,
            missed,
            phase: 0,
            row: None,
            redial: false,
            movement,
            at: Instant::now(),
        })
    }
}
fn call_kind(row: &Row) -> &'static str {
    match (row.group, row.missed, row.out, row.video) {
        (true, true, ..) => "Пропущенный групповой звонок",
        (true, ..) => "Групповой звонок",
        (_, true, false, true) => "Пропущенный видеозвонок",
        (_, true, false, false) => "Пропущенный звонок",
        (_, true, true, true) => "Исходящий видеозвонок без ответа",
        (_, true, true, false) => "Исходящий звонок без ответа",
        (_, _, true, true) => "Исходящий видеозвонок",
        (_, _, true, false) => "Исходящий звонок",
        (_, _, _, true) => "Входящий видеозвонок",
        _ => "Входящий звонок",
    }
}
impl App {
    fn call_log_profile(&self) -> Option<String> {
        let m = self.model.borrow();
        if self.locked.get() || self.banner.session_locked.get() || !m.ready || m.demo || m.bot || m.stream {
            return None;
        }
        self.profile().map(|p| p.id)
    }
    pub unsafe fn call_log_open(&self) {
        self.call_log_page(None, Move::Stay, None);
    }
    unsafe fn call_log_page(&self, filter: Option<bool>, movement: Move, next: Option<&str>) {
        let Some(profile) = self.call_log_profile() else {
            return;
        };
        let pending = self.calls.borrow_mut().log.page(profile, filter, movement, next);
        let Some(p) = pending else { return };
        let request = json!({"@type":"searchCallMessages","offset":p.offset,"limit":20,"only_missed":p.missed});
        self.call_log_request(p, 0, request)
    }
    unsafe fn call_log_request(&self, mut p: Pending, phase: u8, mut request: Value) {
        if self.call_log_profile().as_ref() != Some(&p.profile) {
            return;
        }
        p.token = TOKEN.fetch_add(1, Ordering::Relaxed);
        p.phase = phase;
        p.at = Instant::now();
        request["@extra"] = json!({"op":"call_log","token":p.token,"phase":phase});
        if self.send(request) {
            self.calls.borrow_mut().log.pending = Some(p);
            SetTimer(self.hwnd, TIMER, 1000, None);
        } else {
            self.alert("Не удалось запросить журнал звонков.");
        }
    }
    pub unsafe fn call_log_tick(&self) {
        let profile = self.call_log_profile();
        if self
            .calls
            .borrow()
            .log
            .pending
            .as_ref()
            .is_some_and(|p| profile.as_ref() == Some(&p.profile) && p.at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        let pending = self.calls.borrow_mut().log.pending.take();
        KillTimer(self.hwnd, TIMER);
        if pending.is_some_and(|p| profile.as_ref() == Some(&p.profile)) {
            self.alert("Telegram не ответил на запрос журнала звонков.");
        }
    }
    pub unsafe fn call_log_event(&self, v: &Value) -> bool {
        let ex = &v["@extra"];
        if ex["op"] != "call_log" {
            return false;
        }
        let mut p = {
            let mut state = self.calls.borrow_mut();
            let pending = &mut state.log.pending;
            if !pending.as_ref().is_some_and(|p| {
                ex["token"].as_u64() == Some(p.token) && ex["phase"].as_u64() == Some(u64::from(p.phase))
            }) {
                return true;
            }
            pending.take().unwrap()
        };
        KillTimer(self.hwnd, TIMER);
        if self.call_log_profile().as_ref() != Some(&p.profile) {
            return true;
        }
        if v["@type"] == "error" {
            if p.phase == 0 && !p.offset.is_empty() && matches!(p.movement, Move::Stay) {
                // A server cursor may expire. Only an explicit choice goes
                // back to the beginning, still under the same filter.
                let menu = [
                    (1, "Страница недоступна\nОткрыть начало журнала".into()),
                    (2, "Закрыть".into()),
                ];
                let g = self.geo.get();
                let prev = self.busy.replace(true);
                let action = popup::show(self.hwnd, &menu, g.s((g.w - 320).max(g.side + 15)), g.s(HEAD + 4));
                self.busy.set(prev || self.locked.get());
                if action == 1 && self.call_log_profile().as_ref() == Some(&p.profile) {
                    self.call_log_page(Some(p.missed), Move::First, None);
                }
                return true;
            }
            self.alert(&format!(
                "Telegram: {}",
                v["message"].as_str().unwrap_or("Журнал недоступен")
            ));
            return true;
        }
        match p.phase {
            0 if v["@type"] == "foundMessages" => {
                let mut seen = std::collections::BTreeSet::new();
                let rows = v["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(parse)
                    .filter(|r| {
                        seen.insert((r.chat, r.id)) && !self.resume.borrow().dev_archive.policy.denied(r.chat)
                    })
                    .take(20)
                    .collect::<Vec<_>>();
                let (index, back, next) = {
                    let mut state = self.calls.borrow_mut();
                    let log = &mut state.log;
                    log.missed = p.missed;
                    let cursor = &mut log.pages[p.missed as usize];
                    cursor.commit(p.movement, &p.offset);
                    (
                        cursor.index,
                        !cursor.previous.is_empty(),
                        v["next_offset"].as_str().filter(|s| cursor.can_continue(s)),
                    )
                };
                let filter = if p.missed {
                    "Пропущенные"
                } else {
                    "Все звонки"
                };
                let change = if p.missed {
                    "Показать все звонки"
                } else {
                    "Только пропущенные"
                };
                let mut items = vec![(
                    1,
                    format!("{filter} · страница {}\n{change}", index.saturating_add(1)),
                )];
                if next.is_some() {
                    items.push((3, format!("Более ранние · страница {}", index.saturating_add(2))));
                }
                if back {
                    items.push((2, format!("Более новые · страница {index}")));
                }
                if index > 1 {
                    items.push((5, "К началу журнала".into()));
                }
                items.push((0, String::new()));
                {
                    let m = self.model.borrow();
                    for (i, row) in rows.iter().enumerate() {
                        let name = m
                            .ids
                            .get(&row.chat)
                            .and_then(|i| m.chats.get(*i))
                            .map(|c| c.name.clone())
                            .or_else(|| m.users.get(&row.chat).cloned())
                            .unwrap_or_else(|| "Чат Telegram".into());
                        let time = crate::date_ui::formatted(crate::date_data::DateEntity {
                            unix_time: row.date.clamp(1, i32::MAX as i64) as i32,
                            style: crate::date_data::Style::Absolute {
                                date: crate::date_data::Precision::Short,
                                time: crate::date_data::Precision::Short,
                                weekday: false,
                            },
                        })
                        .unwrap_or_else(|| crate::live::time(row.date));
                        let duration = if row.duration > 0 {
                            format!(" · {}:{:02}", row.duration / 60, row.duration % 60)
                        } else {
                            String::new()
                        };
                        items.push((
                            100 + i,
                            format!(
                                "{} · {time}\n{}{duration}",
                                crate::notice_data::safe_text(&name, 40),
                                call_kind(row)
                            ),
                        ));
                    }
                }
                if rows.is_empty() {
                    items.push((4, "На этой странице нет доступных звонков".into()));
                }
                let g = self.geo.get();
                let prev = self.busy.replace(true);
                let n = popup::show(
                    self.hwnd,
                    &items,
                    g.s((g.w - 420).max(g.side + 15)),
                    g.s(HEAD + 4),
                );
                self.busy.set(prev || self.locked.get());
                if self.call_log_profile().as_ref() != Some(&p.profile) {
                    return true;
                }
                match n {
                    1 => self.call_log_page(Some(!p.missed), Move::Stay, None),
                    2 => self.call_log_page(Some(p.missed), Move::Newer, None),
                    3 => self.call_log_page(Some(p.missed), Move::Older, next),
                    5 => self.call_log_page(Some(p.missed), Move::First, None),
                    100.. => {
                        if let Some(row) = rows.get(n - 100).cloned() {
                            let mut choices = vec![(1, "Открыть сообщение".into())];
                            if !row.group && row.chat > 0 {
                                choices.push((2, "Позвонить снова…".into()));
                            }
                            choices.push((3, "Назад к журналу".into()));
                            let prev = self.busy.replace(true);
                            let action = popup::show(
                                self.hwnd,
                                &choices,
                                g.s((g.w - 290).max(g.side + 15)),
                                g.s(HEAD + 4),
                            );
                            self.busy.set(prev || self.locked.get());
                            if self.call_log_profile().as_ref() != Some(&p.profile) {
                                return true;
                            }
                            if action == 3 {
                                self.call_log_page(Some(p.missed), Move::Stay, None);
                            }
                            if matches!(action, 1 | 2) {
                                p.redial = action == 2;
                                let (chat, id) = (row.chat, row.id);
                                p.row = Some(row);
                                self.call_log_request(
                                    p,
                                    1,
                                    json!({"@type":"getMessage","chat_id":chat,"message_id":id}),
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            1 if v["@type"] == "message" => {
                let Some(row) = p.row.as_ref() else { return true };
                if parse(v).as_ref() != Some(row) || self.resume.borrow().dev_archive.policy.denied(row.chat) {
                    self.alert("Telegram не подтвердил запись звонка.");
                    return true;
                }
                if p.redial {
                    let chat = row.chat;
                    self.call_log_request(p, 2, json!({"@type":"getChat","chat_id":chat}));
                } else {
                    self.jump(row.chat, row.id, true);
                }
            }
            2 if v["@type"] == "chat" => {
                let Some(row) = p.row.as_ref() else { return true };
                let user = live::number(&v["type"]["user_id"]);
                if row.group
                    || live::number(&v["id"]) != row.chat
                    || v["type"]["@type"] != "chatTypePrivate"
                    || user <= 0
                    || user != row.chat
                    || v["has_protected_content"] != false
                    || !v["block_list"].is_null()
                {
                    self.alert("Этот контакт больше недоступен для звонка.");
                    return true;
                }
                {
                    let mut m = self.model.borrow_mut();
                    m.chat_update(v);
                }
                if row.video {
                    self.start_video_call(user);
                } else {
                    self.start_voice_call(user);
                }
            }
            _ => self.alert("Telegram не подтвердил запрос журнала."),
        }
        true
    }
    pub fn call_log_reset(&self) {
        self.calls.borrow_mut().log = State::default();
        unsafe {
            KillTimer(self.hwnd, TIMER);
        }
    }
}
#[cfg(test)]
mod journal_tests {
    use super::*;
    #[test]
    fn cursors_are_bounded_and_do_not_leak_between_filters_or_profiles() {
        let mut state = State::default();
        let profile = "local".to_string();
        let _ = state.page(profile.clone(), None, Move::Stay, None);
        for i in 1..=200 {
            let p = state
                .page(profile.clone(), Some(true), Move::Older, Some(&i.to_string()))
                .unwrap();
            state.missed = p.missed;
            state.pages[1].commit(p.movement, &p.offset);
        }
        assert_eq!(state.pages[1].previous.len(), BACK_WINDOW);
        assert!(state
            .page(profile.clone(), None, Move::Older, Some("199"))
            .is_none());
        assert!(state
            .page(profile.clone(), None, Move::Older, Some("200"))
            .is_none());
        assert!(state
            .page(profile.clone(), None, Move::Older, Some(&"x".repeat(4097)))
            .is_none());
        let failed = state
            .page(profile.clone(), None, Move::Older, Some("201"))
            .unwrap();
        assert_eq!(failed.offset, "201");
        assert_eq!(
            state
                .page(profile.clone(), None, Move::Stay, None)
                .unwrap()
                .offset,
            "200"
        );
        assert_eq!(
            state
                .page(profile.clone(), Some(false), Move::Stay, None)
                .unwrap()
                .offset,
            ""
        );
        let p = state.page(profile, None, Move::Newer, None).unwrap();
        assert_eq!(p.offset, "199");
        state.pages[1].commit(p.movement, &p.offset);
        assert_eq!(state.pages[1].index, 199);
        let p = state.page("other".into(), None, Move::Stay, None).unwrap();
        assert_eq!(p.offset, "");
        assert!(!p.missed);
        assert!(state.pages[1].previous.is_empty());
    }

    #[test]
    fn missed_labels_survive_group_and_video_variants() {
        let mut row = Row {
            chat: 1,
            id: 2,
            date: 3,
            out: false,
            video: true,
            group: false,
            missed: true,
            duration: 0,
        };
        assert_eq!(call_kind(&row), "Пропущенный видеозвонок");
        row.group = true;
        assert_eq!(call_kind(&row), "Пропущенный групповой звонок");
    }

    #[test]
    #[ignore = "requires hidden Windows GUI fixture in a separate process"]
    fn continue_missed_calls_past_page_65_and_reopen_in_place() {
        unsafe {
            let app = crate::create().unwrap();
            let (session, requests, _events) = crate::network::memory_session();
            app.session.replace(Some(session));
            {
                let mut m = app.model.borrow_mut();
                m.ready = true;
                m.connected = true;
                m.me = 101;
                m.bot = false;
                m.demo = false;
                m.stream = false;
            }
            let response = |req: &Value, offset: String, choice: usize| {
                let row = json!({"chat_id":42,"id":2,"date":100,"can_be_saved":true,"is_outgoing":false,"content":{"@type":"messageCall","discard_reason":{"@type":"callDiscardReasonMissed"},"duration":0,"is_video":true}});
                popup::choose_for_test(choice);
                assert!(app.call_log_event(&json!({"@type":"foundMessages","@extra":req["@extra"],"messages":[row],"next_offset":offset})));
            };
            app.call_log_open();
            let first = requests.try_recv().unwrap();
            assert_eq!(first["only_missed"], false);
            response(&first, "next".into(), 1);
            for i in 0..=70 {
                let req = requests.try_recv().unwrap();
                assert_eq!(req["@type"], "searchCallMessages");
                assert_eq!(req["offset"], if i == 0 { String::new() } else { i.to_string() });
                assert_eq!(req["only_missed"], true);
                response(&req, (i + 1).to_string(), if i < 70 { 3 } else { 0 });
            }
            assert!(requests.try_recv().is_err());
            app.call_log_open();
            let reopen = requests.try_recv().unwrap();
            assert_eq!(reopen["offset"], "70");
            assert_eq!(reopen["only_missed"], true);
            response(&reopen, "71".into(), 2);
            let previous = requests.try_recv().unwrap();
            assert_eq!(previous["offset"], "69");
            response(&previous, "70".into(), 1);
            let all = requests.try_recv().unwrap();
            assert_eq!(all["only_missed"], false);
            assert_eq!(all["offset"], "");
            response(&all, "next".into(), 1);
            let again = requests.try_recv().unwrap();
            assert_eq!(again["offset"], "69");
            assert_eq!(again["only_missed"], true);
            popup::choose_for_test(1);
            assert!(app.call_log_event(&json!({"@type":"error","@extra":again["@extra"]})));
            let reset = requests.try_recv().unwrap();
            assert_eq!(reset["only_missed"], true);
            assert_eq!(reset["offset"], "");
            response(&reset, "fresh".into(), 0);
            app.call_log_reset();
            assert_eq!(IsWindowVisible(app.hwnd), 0);
            assert_ne!(DestroyWindow(app.hwnd), 0);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_call_rows_require_access_and_direction() {
        let mut v = json!({"chat_id":42,"id":2,"date":100,"can_be_saved":true,"is_outgoing":false,"content":{"@type":"messageCall","discard_reason":{"@type":"callDiscardReasonMissed"},"duration":0,"is_video":true}});
        let r = parse(&v).unwrap();
        assert!(r.missed && !r.out && r.video && !r.group);
        v["can_be_saved"] = json!(false);
        assert!(parse(&v).is_none());
    }
}
