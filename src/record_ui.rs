//! Device capture only starts after a deliberate recorder command. Nothing
//! reaches the send queue until the finished preview has been painted and the
//! user explicitly chooses Send.
use super::*;
use crate::{
    clip_frame::Frame,
    clip_player::Clip,
    interaction::Upload,
    media_input::{self, Info, Kind},
    paste::Temporary,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::TryRecvError,
};
use std::time::{Duration, Instant};
mod capture;
#[path = "record_ui/view.rs"]
mod panel;
mod video;
mod voice;
use capture::{make_temp, upload, Capture, Command, Event, Session};
use panel::Stage;
pub const RECORD_TIMER: usize = crate::timer_ids::RECORD;
const VOICE_SECONDS: u64 = 300;
const VIDEO_SECONDS: u64 = 300;
const HOLD: Duration = Duration::from_millis(260);
static NEXT_RECORDER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RecordAction {
    Cancel,
    Stop,
    Pause,
    Resume,
    Preview,
    Send,
    Close,
    Retry,
    Lock,
    Seek,
}
#[derive(Clone, Copy)]
struct RecordButton {
    rect: [i32; 4],
    label: &'static str,
    action: RecordAction,
}
#[derive(Clone, Copy)]
enum Pointer {
    Hold {
        at: Instant,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Seek([i32; 4]),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Tap,
    Hold,
    Cancel,
    Lock,
}
impl Pointer {
    fn gesture(self) -> Gesture {
        let Self::Hold { at, dx, dy, .. } = self else {
            return Gesture::Tap;
        };
        if dx <= -80 && dx <= dy {
            Gesture::Cancel
        } else if dy <= -72 {
            Gesture::Lock
        } else if at.elapsed() >= HOLD {
            Gesture::Hold
        } else {
            Gesture::Tap
        }
    }
}
enum Phase {
    Waiting,
    Recording,
    Paused,
    Finishing,
    Ready(Upload),
    Error(String),
}
pub struct Recorder {
    serial: u64,
    chat: i64,
    topic: i32,
    kind: Kind,
    capture: Capture,
    phase: Phase,
    elapsed: f64,
    peaks: Vec<u8>,
    frame: Option<Frame>,
    preview: Option<Clip>,
    pointer: Option<Pointer>,
    transitioning: bool,
    notice: &'static str,
    shown_ready: Cell<bool>,
}

impl Recorder {
    fn new(serial: u64, chat: i64, topic: i32, kind: Kind, capture: Capture) -> Self {
        Self {
            serial,
            chat,
            topic,
            kind,
            capture,
            phase: Phase::Waiting,
            elapsed: 0.0,
            peaks: Vec::new(),
            frame: None,
            preview: None,
            pointer: None,
            transitioning: false,
            notice: "",
            shown_ready: Cell::new(false),
        }
    }
    fn active(&self) -> bool {
        matches!(
            self.phase,
            Phase::Waiting | Phase::Recording | Phase::Paused
        )
    }
    fn view(&self) -> panel::State<'_> {
        let (stage, status) = match &self.phase {
            Phase::Waiting => (
                Stage::Waiting,
                if self.kind == Kind::Voice {
                    "Подключаю микрофон…"
                } else {
                    "Подключаю камеру и микрофон…"
                },
            ),
            Phase::Recording => (Stage::Recording, self.notice),
            Phase::Paused => (Stage::Paused, "Пауза"),
            Phase::Finishing => (Stage::Finishing, "Подготовка записи…"),
            Phase::Ready(_) => (Stage::Ready, self.notice),
            Phase::Error(e) => (Stage::Error, e.as_str()),
        };
        let player = self.preview.as_ref();
        let duration = player
            .map(|p| p.duration)
            .filter(|d| *d > 0.0)
            .unwrap_or_else(|| {
                if let Phase::Ready(f) = &self.phase {
                    f.info.duration as f64
                } else {
                    self.elapsed
                }
            });
        let gesture = self.pointer.map_or(Gesture::Tap, Pointer::gesture);
        panel::State {
            kind: self.kind,
            stage,
            status,
            elapsed: self.elapsed,
            limit: match self.kind {
                Kind::Voice => VOICE_SECONDS,
                Kind::VideoNote => 60,
                _ => VIDEO_SECONDS,
            } as f64,
            peaks: &self.peaks,
            frame: player
                .and_then(|p| p.frame.as_ref())
                .or(self.frame.as_ref()),
            playing: player.is_some_and(|p| p.playing),
            position: player.map_or(0.0, |p| p.position),
            duration,
            held: gesture != Gesture::Tap,
            cancel_drag: gesture == Gesture::Cancel,
            lock_drag: gesture == Gesture::Lock,
            can_pause: !self.transitioning,
        }
    }
    fn hit_action(&self, g: Geo, x: i32, y: i32) -> Option<RecordButton> {
        self.view()
            .buttons(g)
            .find(|b| crate::composer_geometry::contains(b.rect, x, y))
            .filter(|b| b.action != RecordAction::Send || self.shown_ready.get())
    }
    pub(crate) fn hit(&self, g: Geo, x: i32, y: i32) -> bool {
        self.hit_action(g, x, y).is_some()
    }
    pub(crate) fn accessible(
        &self,
        g: Geo,
    ) -> impl Iterator<Item = (String, String, [i32; 4])> + '_ {
        let state = self.view();
        let n = state.elapsed as u64;
        let status = state.status;
        state
            .buttons(g)
            .filter(|b| b.action != RecordAction::Send || self.shown_ready.get())
            .map(move |b| {
                let key = format!("record:{:?}:{}", b.action, self.serial);
                let label = format!(
                    "{}. {}. {}. {}:{:02}",
                    b.label,
                    self.kind.label(),
                    status,
                    n / 60,
                    n % 60
                );
                (key, label, b.rect)
            })
    }
    pub unsafe fn paint(&self, p: &Pen, t: &view::Theme, y: i32, top: i32, bottom: i32) {
        let state = self.view();
        state.paint_preview(p, t, top, bottom);
        state.paint(p, t, y);
        self.shown_ready.set(matches!(self.phase, Phase::Ready(_)));
    }
    fn command(&mut self, cmd: Command) {
        if !self.active() || self.transitioning && !matches!(cmd, Command::Stop) {
            return;
        }
        if self.capture.commands.try_send(cmd).is_ok() {
            self.transitioning = true;
            if matches!(cmd, Command::Stop) {
                self.phase = Phase::Finishing;
            }
        }
    }
    fn poll(&mut self) -> (bool, bool) {
        if self.active() {
            self.capture.sample(|s| {
                if s.elapsed > 0.0 {
                    self.elapsed = s.elapsed;
                }
                if let Some(frame) = s.frame.take() {
                    self.frame = Some(Frame::new(frame));
                }
                if s.length > 0 && self.peaks.len() <= 96 {
                    self.peaks.clear();
                    self.peaks.extend_from_slice(&s.peaks[..s.length]);
                }
            });
        }
        let mut announce = false;
        while !matches!(self.phase, Phase::Ready(_) | Phase::Error(_)) {
            let event = match self.capture.events.try_recv() {
                Ok(e) => e,
                Err(TryRecvError::Disconnected) => {
                    Event::Error("Устройство прервало запись.".into())
                }
                Err(TryRecvError::Empty) => break,
            };
            match event {
                Event::Started if matches!(self.phase, Phase::Waiting) => {
                    self.phase = Phase::Recording
                }
                Event::Paused(value) if !matches!(self.phase, Phase::Finishing) => {
                    self.transitioning = false;
                    self.phase = if value {
                        Phase::Paused
                    } else {
                        Phase::Recording
                    };
                }
                Event::Notice(note) => {
                    self.notice = note;
                    if !note.is_empty() {
                        self.frame = None;
                    }
                }
                Event::Processing => self.phase = Phase::Finishing,
                Event::Poster(frame) => self.frame = Some(Frame::new(frame)),
                Event::Ready(file) => {
                    if let Some(w) = file.info.waveform {
                        self.peaks =
                            crate::media::decode_waveform(&crate::calls_data::b64_encode(&w));
                    }
                    self.elapsed = file.info.duration as f64;
                    self.phase = Phase::Ready(file);
                    self.notice = "";
                    announce = true;
                }
                Event::Error(e) => {
                    self.frame = None;
                    self.phase = Phase::Error(e);
                }
                Event::Cancelled => return (false, true),
                _ => {}
            }
        }
        if let Some(p) = self.preview.as_mut() {
            p.poll();
        }
        (announce, false)
    }
}

fn ratio([x, _, w, _]: [i32; 4], at: i32) -> f64 {
    ((at - x) as f64 / (w - 1).max(1) as f64).clamp(0.0, 1.0)
}
impl App {
    pub(crate) fn recorder_available(&self) -> bool {
        let (Ok(ui), Ok(resume), Ok(model)) = (
            self.ui.try_borrow(),
            self.resume.try_borrow(),
            self.model.try_borrow(),
        ) else {
            return false;
        };
        !self.locked.get()
            && !self.busy.get()
            && !self.panel.open()
            && !self.contact_is_open()
            && !model.stream
            && model.ready
            && !model.demo
            && self.show_editor()
            && ui.recording.is_none()
            && ui.edit.is_none()
            && ui.uploads.is_empty()
            && !self.attachment_pending()
            && !resume.restoring_files()
            && resume.missing_count() == 0
    }

    pub unsafe fn attach_actions(&self, x: i32, y: i32) {
        let current = self.model.borrow().current_id();
        let profile = self.profile();
        let topic = self.current_topic();
        let g = self.geo.get();
        let mut items = Vec::with_capacity(11);
        if self.resume.borrow().missing_count() > 0 {
            items.extend([(90, "Недоступные вложения…".into()), (0, String::new())]);
        }
        items.push((1, "Фото, видео или файл…".into()));
        if self.recent_attachments_available() {
            items.push((8, "Прикрепить ещё раз…".into()));
        }
        {
            let m = self.model.borrow();
            let record = current.is_some() && self.recorder_available();
            if record
                && (m.can_media(Kind::Voice)
                    || m.can_media(Kind::VideoNote)
                    || m.can_media(Kind::Video))
            {
                items.push((0, String::new()));
                if m.can_media(Kind::Voice) {
                    items.push((2, "Записать голосовое…".into()));
                }
                if m.can_media(Kind::VideoNote) {
                    items.push((3, "Записать кружок…".into()));
                }
                if m.can_media(Kind::Video) {
                    items.push((9, "Записать видео…".into()));
                }
            }
            items.extend([
                (0, String::new()),
                (6, "Боты, опросы и игровые эмодзи…".into()),
            ]);
            if m.may_send(m.active) {
                items.extend([
                    (4, "Отправить свой контакт…".into()),
                    (5, "Отправить координаты…".into()),
                ]);
            }
            if self.live_location_active() {
                items.push((7, "Остановить живую геопозицию".into()));
            } else if m.ready && !m.bot && !m.stream && m.may_send(m.active) {
                items.push((7, "Поделиться живой геопозицией…".into()));
            }
        }
        self.busy.set(true);
        let n = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(self.locked.get());
        if self.locked.get()
            || self.profile() != profile
            || self.current_topic() != topic
            || self.model.borrow().current_id() != current
        {
            return;
        }
        match n {
            1 => self.pick_file(),
            2 => self.record_start(Kind::Voice),
            3 => self.record_start(Kind::VideoNote),
            4 => self.share_own_contact(),
            5 => self.share_static_location(),
            6 => self.social_composer_menu(),
            7 => self.share_live_location(),
            8 => self.recent_attachments(),
            9 => self.record_start(Kind::Video),
            90 => self.missing_draft_menu(),
            _ => {}
        }
    }

    pub(crate) unsafe fn recorder_menu(&self, x: i32, y: i32) -> bool {
        if self.busy.get() || !self.recorder_available() {
            return false;
        }
        let g = self.geo.get();
        let c = g.composer();
        let voice = crate::composer_geometry::contains(c.send, x, y)
            && matches!(
                crate::compose_view::Submit::current(self, &self.model.borrow(), &self.ui.borrow()),
                crate::compose_view::Submit::Voice
            );
        if !voice
            && !matches!(
                crate::compose_view::tool_at(self, x, y),
                Some(crate::compose_view::Tool::VideoNote | crate::compose_view::Tool::Video)
            )
        {
            return false;
        }
        let (profile, chat, topic) = (
            self.profile(),
            self.model.borrow().current_id(),
            self.current_topic(),
        );
        let kinds = [Kind::Voice, Kind::VideoNote, Kind::Video];
        let labels = [
            "Записать голосовое",
            "Записать кружок",
            "Записать обычное видео",
        ];
        let choices = kinds
            .iter()
            .enumerate()
            .filter(|(_, k)| self.model.borrow().can_media(**k))
            .map(|(i, _)| (i + 1, labels[i].into()))
            .collect::<Vec<_>>();
        self.busy.set(true);
        let picked = popup::show(self.hwnd, &choices, g.s(x), g.s(y));
        self.busy.set(self.locked.get());
        if self.profile() == profile
            && self.model.borrow().current_id() == chat
            && self.current_topic() == topic
        {
            if let Some(kind) = picked.checked_sub(1).and_then(|i| kinds.get(i)) {
                self.record_start(*kind);
            }
        }
        true
    }
    pub unsafe fn record_start(&self, kind: Kind) {
        if !matches!(kind, Kind::Voice | Kind::VideoNote | Kind::Video)
            || !self.attachment_wait()
            || !self.recorder_available()
        {
            return;
        }
        let (chat, allowed, me) = {
            let m = self.model.borrow();
            (m.current_id(), m.can_media(kind), m.me)
        };
        let Some(chat) = chat.filter(|_| allowed) else {
            self.alert("Запись в этом чате недоступна.");
            return;
        };
        let topic = self.current_topic();
        let profile = self.profile();
        let valid = || {
            self.recorder_available()
                && self.profile() == profile
                && self.model.borrow().current_id() == Some(chat)
                && self.model.borrow().me == me
                && self.current_topic() == topic
                && self.model.borrow().can_media(kind)
        };
        let permission = if kind == Kind::Voice { 1 } else { 2 };
        let (owner, previous) = self.record_access.get();
        let granted = if owner == me { previous } else { 0 };
        let ask = granted & permission == 0;
        if ask {
            let question = match kind {
                Kind::Voice => "Включить микрофон для записи голосового сообщения до 5 минут?",
                Kind::VideoNote => "Включить камеру и микрофон для записи кружка до 60 секунд?",
                _ => "Включить камеру и микрофон для записи видео до 5 минут?",
            };
            let detail=format!("{question}\n\nВ этом сеансе следующие записи можно начинать нажатием или удержанием кнопки. Перед отправкой будет предпросмотр.");
            if !self.approve("Начать запись", &detail, "Записать") || !valid() {
                return;
            }
            self.record_access.set((me, granted | permission));
        }
        if !valid() {
            return;
        }
        self.audio_stop();
        let serial = NEXT_RECORDER.fetch_add(1, Ordering::Relaxed);
        let (capture, session) = Capture::channel(serial);
        let mut r = Recorder::new(serial, chat, topic, kind, capture);
        if !ask && GetKeyState(VK_LBUTTON as i32) < 0 {
            let mut cursor = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut cursor) != 0 && ScreenToClient(self.hwnd, &mut cursor) != 0 {
                let g = self.geo.get();
                r.pointer = Some(Pointer::Hold {
                    at: Instant::now(),
                    x: g.hit_unit(cursor.x),
                    y: g.hit_unit(cursor.y),
                    dx: 0,
                    dy: 0,
                });
            }
        }
        let hold = r.pointer.is_some();
        self.ui.borrow_mut().recording = Some(r);
        if hold {
            SetCapture(self.hwnd);
        }
        self.refresh_ui();
        SetFocus(self.hwnd);
        if SetTimer(self.hwnd, RECORD_TIMER, 40, None) == 0 {
            self.record_cancel();
            self.alert("Не удалось запустить таймер записи.");
            return;
        }
        // InitializeWithSettingsAsync can launch a permission prompt. Never
        // hold a UI borrow across the call or start an orphaned device.
        let opening = if kind == Kind::Voice {
            Ok(None)
        } else {
            video::Opening::begin().map(Some)
        };
        let mut ui = self.ui.borrow_mut();
        let Some(r) = ui.recording.as_mut().filter(|r| r.serial == serial) else {
            return;
        };
        if let Err(e) = opening.and_then(|v| r.capture.start(session, kind, v)) {
            r.phase = Phase::Error(e);
        }
    }

    pub unsafe fn record_confirm_leave(&self) -> bool {
        let (serial, state) = {
            let ui = self.ui.borrow();
            let Some(r) = ui.recording.as_ref() else {
                return true;
            };
            (
                r.serial,
                match r.phase {
                    Phase::Recording | Phase::Paused => 1,
                    Phase::Ready(_) => 2,
                    _ => 0,
                },
            )
        };
        let same_recording = || {
            !self.locked.get()
                && self
                    .ui
                    .borrow()
                    .recording
                    .as_ref()
                    .is_some_and(|r| r.serial == serial)
        };
        let mut options = vec![
            (1, "Остаться в чате".into()),
            (2, "Удалить запись и продолжить".into()),
        ];
        if state == 1 {
            options.push((3, "Остановить запись и остаться".into()));
        }
        if state == 2 {
            options.push((4, "Сохранить в черновике и продолжить".into()));
        }
        let g = self.geo.get();
        self.busy.set(true);
        let choice = popup::show(self.hwnd, &options, g.s(g.side + 20), g.s(g.h - 100));
        self.busy.set(self.locked.get());
        if !same_recording() {
            return false;
        }
        match choice {
            2 => {
                if !self.approve(
                    "Удалить запись?",
                    "Неотправленная запись будет удалена.",
                    "Удалить",
                ) || !same_recording()
                {
                    return false;
                }
                self.record_cancel();
                true
            }
            3 => {
                if let Some(r) = self.ui.borrow_mut().recording.as_mut() {
                    r.command(Command::Stop)
                }
                self.redraw();
                false
            }
            4 => {
                let file = {
                    let ui = self.ui.borrow();
                    ui.recording.as_ref().and_then(|r| {
                        if let Phase::Ready(f) = &r.phase {
                            Some(f.clone())
                        } else {
                            None
                        }
                    })
                };
                let Some(file) = file else { return false };
                if let Err(e) = self.check_temp_budget(std::slice::from_ref(&file)) {
                    self.alert(&e);
                    return false;
                }
                self.ui.borrow_mut().uploads.push(file);
                self.record_cancel();
                if let Err(e) = self.stash() {
                    self.alert(&e);
                    return false;
                }
                true
            }
            _ => false,
        }
    }
    pub unsafe fn record_cancel(&self) {
        let old = self.ui.borrow_mut().recording.take();
        let held = old.as_ref().is_some_and(|r| r.pointer.is_some());
        drop(old);
        KillTimer(self.hwnd, RECORD_TIMER);
        if held && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        self.refresh_ui();
    }
    pub(crate) unsafe fn record_interrupt(&self) {
        let Ok(mut ui) = self.ui.try_borrow_mut() else {
            return;
        };
        let Some(r) = ui.recording.as_mut() else {
            return;
        };
        let waiting = matches!(r.phase, Phase::Waiting);
        if r.active() && !waiting {
            r.command(Command::Stop);
        }
        if let Some(player) = r.preview.as_mut() {
            if player.playing {
                player.toggle();
            }
        }
        drop(ui);
        if waiting {
            self.record_cancel();
        }
    }
    fn preview_bounds(&self) -> (i32, i32) {
        let m = self.model.borrow();
        (
            HEAD + self.pinned_height(&m)
                + self.chat_tabs_height(&m)
                + self.reading_filter_height(&m),
            self.composer_bands(&m).sender_top,
        )
    }
    pub(crate) fn remember_record_preview(&self, p: &Pen) {
        let Some(wall) = p.underlay else { return };
        let ui = self.ui.borrow();
        let Some(r) = ui.recording.as_ref() else {
            return;
        };
        let (top, bottom) = self.preview_bounds();
        let Some(rect @ [x, y, w, h]) = r.view().preview_rect(p.g, top, bottom) else {
            return;
        };
        if r.kind == Kind::VideoNote {
            crate::note_view::remember_circle(p, rect);
        } else {
            wall.remember(p.g.rect(x, y, w, h), 0, crate::view::theme().wall);
        }
    }
    pub(crate) fn record_preview_hit(&self, x: i32, y: i32) -> bool {
        let Some(ui) = self.ui.try_borrow().ok() else {
            return false;
        };
        let Some(r) = ui.recording.as_ref() else {
            return false;
        };
        let (top, bottom) = self.preview_bounds();
        r.view().preview_hit(self.geo.get(), top, bottom, x, y)
    }
    pub unsafe fn record_tick(&self) {
        let current = self.model.borrow().current_id();
        let topic = self.current_topic();
        let g = self.geo.get();
        let (top, bottom) = self.preview_bounds();
        let mut ui = self.ui.borrow_mut();
        let Some(r) = ui.recording.as_mut() else {
            KillTimer(self.hwnd, RECORD_TIMER);
            return;
        };
        if self.locked.get()
            || self.model.borrow().stream
            || current != Some(r.chat)
            || topic != r.topic
        {
            drop(ui);
            self.record_cancel();
            return;
        }
        if r.active()
            && (!self.model.borrow().can_media(r.kind)
                || self.panel.open()
                || self.contact_is_open())
        {
            drop(ui);
            self.record_interrupt();
            return;
        }
        let old = r.view().preview_rect(g, top, bottom);
        let (announce, cancelled) = r.poll();
        if cancelled {
            drop(ui);
            self.record_cancel();
            return;
        }
        let release = !r.active() && matches!(r.pointer, Some(Pointer::Hold { .. }));
        if release {
            r.pointer = None;
        }
        let error = r.preview.as_mut().and_then(|p| p.error.take());
        if error.is_some() {
            r.preview = None;
        }
        let done = matches!(r.phase, Phase::Ready(_) | Phase::Error(_))
            && r.preview.as_ref().is_none_or(|p| p.settled)
            && r.pointer.is_none();
        let new = r.view().preview_rect(g, top, bottom);
        let panel = r.view().panel_rect(g);
        drop(ui);
        if release && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        if done {
            KillTimer(self.hwnd, RECORD_TIMER);
        }
        if announce {
            crate::accessibility::record_ready(self);
        }
        for [x, y, w, h] in [old, new.filter(|r| Some(*r) != old), Some(panel)]
            .into_iter()
            .flatten()
        {
            InvalidateRect(self.hwnd, &g.rect(x - 3, y - 3, w + 6, h + 6), 0);
        }
        if let Some(e) = error {
            self.alert(&e);
        }
    }

    pub unsafe fn record_request_close(&self) {
        let ready = self
            .ui
            .borrow()
            .recording
            .as_ref()
            .is_some_and(|r| matches!(r.phase, Phase::Ready(_)));
        if ready {
            self.record_confirm_leave();
        } else {
            self.record_cancel();
        }
    }
    unsafe fn record_preview(&self, seek: Option<f64>) {
        let mut ui = self.ui.borrow_mut();
        let Some(r) = ui.recording.as_mut() else {
            return;
        };
        let Phase::Ready(file) = &r.phase else { return };
        if let Some(p) = r.preview.as_mut() {
            if let Some(ratio) = seek {
                p.seek(ratio)
            } else {
                p.toggle()
            }
        } else {
            match Clip::open(file.path.clone(), r.kind != Kind::Voice, file.temp.clone()) {
                Ok(mut p) => {
                    if let Some(ratio) = seek {
                        p.seek(ratio)
                    }
                    r.preview = Some(p);
                }
                Err(e) => {
                    drop(ui);
                    self.alert(&e);
                    return;
                }
            }
        }
        SetTimer(
            self.hwnd,
            RECORD_TIMER,
            if r.kind == Kind::Voice { 65 } else { 32 },
            None,
        );
    }
    pub unsafe fn record_click(&self, x: i32, y: i32) {
        let (button, kind, serial) = {
            let ui = self.ui.borrow();
            let Some(r) = ui.recording.as_ref() else {
                return;
            };
            (r.hit_action(self.geo.get(), x, y), r.kind, r.serial)
        };
        let Some(b) = button else {
            if self.record_preview_hit(x, y) {
                self.record_preview(None);
            }
            return;
        };
        use RecordAction::*;
        match b.action {
            Stop | Pause | Resume => {
                if let Some(r) = self.ui.borrow_mut().recording.as_mut() {
                    r.command(match b.action {
                        Pause => Command::Pause,
                        Resume => Command::Resume,
                        _ => Command::Stop,
                    });
                }
            }
            Preview => self.record_preview(None),
            Seek => {
                if GetKeyState(VK_LBUTTON as i32) < 0 {
                    if let Some(r) = self.ui.borrow_mut().recording.as_mut() {
                        r.pointer = Some(Pointer::Seek(b.rect));
                    }
                    SetCapture(self.hwnd);
                }
                self.record_preview(Some(ratio(b.rect, x)));
            }
            Retry => {
                self.record_cancel();
                self.record_start(kind);
            }
            Lock => {
                self.record_release(false);
            }
            Send => self.record_send(),
            Cancel
                if self
                    .ui
                    .borrow()
                    .recording
                    .as_ref()
                    .is_some_and(|r| matches!(r.phase, Phase::Ready(_))) =>
            {
                if self.approve("Удалить запись?", "Запись не будет отправлена.", "Удалить")
                    && self
                        .ui
                        .borrow()
                        .recording
                        .as_ref()
                        .is_some_and(|r| r.serial == serial && matches!(r.phase, Phase::Ready(_)))
                {
                    self.record_cancel();
                }
            }
            Cancel | Close => self.record_request_close(),
        }
        self.redraw();
    }
    pub(crate) unsafe fn record_move(&self, x: i32, y: i32) -> bool {
        let Ok(mut ui) = self.ui.try_borrow_mut() else {
            return false;
        };
        let Some(r) = ui.recording.as_mut() else {
            return false;
        };
        match &mut r.pointer {
            Some(Pointer::Hold {
                x: x0,
                y: y0,
                dx,
                dy,
                ..
            }) => {
                *dx = x - *x0;
                *dy = y - *y0;
            }
            Some(Pointer::Seek(rect)) => {
                if let Some(p) = r.preview.as_mut() {
                    p.seek(ratio(*rect, x));
                }
            }
            None => return false,
        }
        true
    }
    pub(crate) unsafe fn record_release(&self, lost: bool) -> bool {
        let Ok(mut ui) = self.ui.try_borrow_mut() else {
            return false;
        };
        let Some(r) = ui.recording.as_mut() else {
            return false;
        };
        let Some(pointer) = r.pointer.take() else {
            return false;
        };
        let mut cancel = false;
        if matches!(pointer, Pointer::Hold { .. }) && r.active() {
            match pointer.gesture() {
                Gesture::Cancel => cancel = true,
                Gesture::Hold if matches!(r.phase, Phase::Waiting) => cancel = true,
                Gesture::Hold => r.command(Command::Stop),
                Gesture::Tap | Gesture::Lock if lost => cancel = true,
                _ => {}
            }
        }
        drop(ui);
        if !lost && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        if cancel {
            self.record_cancel();
        } else {
            self.redraw();
        }
        true
    }

    pub(crate) unsafe fn record_key(&self, key: u16) -> bool {
        let Some(ready) = self
            .ui
            .borrow()
            .recording
            .as_ref()
            .map(|r| matches!(r.phase, Phase::Ready(_)))
        else {
            return false;
        };
        match key {
            VK_ESCAPE => self.record_request_close(),
            VK_SPACE if ready => self.record_preview(None),
            VK_LEFT | VK_RIGHT if ready => {
                let mut ui = self.ui.borrow_mut();
                let Some(r) = ui.recording.as_mut() else {
                    return false;
                };
                if let Some(p) = r.preview.as_mut().filter(|p| p.duration > 0.0) {
                    p.seek((p.position + if key == VK_LEFT { -5.0 } else { 5.0 }) / p.duration);
                    SetTimer(self.hwnd, RECORD_TIMER, 32, None);
                }
            }
            VK_SPACE | VK_RETURN => {
                if let Some(r) = self.ui.borrow_mut().recording.as_mut() {
                    if key == VK_RETURN {
                        if !ready {
                            r.command(Command::Stop)
                        }
                    } else if matches!(r.phase, Phase::Paused) {
                        r.command(Command::Resume)
                    } else if matches!(r.phase, Phase::Recording) {
                        r.command(Command::Pause)
                    }
                }
            }
            _ => return false,
        }
        self.redraw();
        true
    }
    unsafe fn record_send(&self) {
        let profile = self.profile();
        let (file, chat, topic, reply, serial) = {
            let ui = self.ui.borrow();
            let Some(r) = ui.recording.as_ref() else {
                return;
            };
            let Phase::Ready(file) = &r.phase else { return };
            if !r.shown_ready.get() {
                return;
            }
            (file.clone(), r.chat, r.topic, ui.reply, r.serial)
        };
        if self.model.borrow().current_id() != Some(chat)
            || self.current_topic() != topic
            || !self.model.borrow().can_media(file.kind)
        {
            return;
        }
        if let Err(e) = self.check_temp_budget(std::slice::from_ref(&file)) {
            self.alert(&e);
            return;
        }
        // A video note is a local square MP4; keep default private until the user
        // approves the exact recipient and full frame.
        let destination = || {
            let m = self.model.borrow();
            let c = m.selected()?;
            if m.stream {
                return Some("Профиль, чат и тема скрыты в режиме стрима.".to_owned());
            }
            let mut s = format!("Профиль — {}\nЧат — {}", m.profile, c.name);
            if topic > 0 {
                let name = c
                    .forum
                    .topics
                    .iter()
                    .find(|t| t.id == topic)
                    .map(|t| t.name.as_str())
                    .unwrap_or("Тема");
                s.push_str(&format!("\n{name} · №{topic}"));
            }
            if let Some(sender) = self.sender_label(&m) {
                s.push('\n');
                s.push_str(&sender);
            }
            Some(s)
        };
        if matches!(file.kind, Kind::VideoNote | Kind::Video) {
            let Some(target) = destination() else { return };
            let (title, detail) = if file.kind == Kind::VideoNote {
                (
                    "Отправить кружок?",
                    format!("{target}\n\nВне круга кадр закрыт чёрной маской."),
                )
            } else {
                (
                    "Отправить видео?",
                    format!("{target}\n\nБудет отправлен весь прямоугольный кадр."),
                )
            };
            if !self.approve(title, &detail, "Отправить") || destination().as_ref() != Some(&target)
            {
                return;
            }
        }
        if self.locked.get()
            || self.model.borrow().stream
            || self.profile() != profile
            || self.model.borrow().current_id() != Some(chat)
            || self.current_topic() != topic
            || !self.model.borrow().can_media(file.kind)
            || {
                let ui = self.ui.borrow();
                ui.reply != reply
                    || ui.recording.as_ref().is_none_or(|r| {
                        r.serial != serial
                            || !matches!(&r.phase,Phase::Ready(f) if f.path==file.path)
                    })
            }
        {
            return;
        }
        if let Err(e) = file.verify_bytes() {
            self.alert(&e);
            return;
        }
        let seq = {
            let mut book = self.book.borrow_mut();
            match book.allocate_upload(chat, file.clone(), "", reply) {
                Ok(n) => {
                    book.set_topic(n, topic);
                    n
                }
                Err(e) => {
                    drop(book);
                    self.alert(&e);
                    return;
                }
            }
        };
        let mut req = media_input::request(
            chat,
            &file.path,
            "",
            file.kind,
            file.info,
            false,
            seq,
            reply.unwrap_or(0),
        );
        req["@extra"]["upload"] = serde_json::json!(true);
        self.bind_topic(&mut req);
        if let Some(id) = reply {
            self.bind_reply(&mut req, id);
        }
        self.apply_send_mode(&mut req);
        if !self.send_mode_valid() || !self.send(req) {
            self.book.borrow_mut().cancel(seq);
            self.alert("Telegram недоступен. Запись оставлена локально.");
            return;
        }
        self.ui.borrow_mut().reply = None;
        self.record_cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Phase {
        Phase::Ready(Upload {
            path: String::new(),
            name: "test.ogg".into(),
            photo: true,
            can_photo: true,
            kind: Kind::Voice,
            info: media_input::Info {
                duration: 22,
                ..Default::default()
            },
            spoiler: false,
            strip_metadata: false,
            conversion: None,
            caption: None,
            temp: None,
            recent_lock: None,
            recent_digest: None,
        })
    }

    #[test]
    fn processing_cannot_turn_cancel_or_stop_into_send() {
        for dpi in [96, 120, 144, 168, 192] {
            for w in [710, 900, 1180, 1440, 1920] {
                for side in [248, 308, w - 360] {
                    let g = Geo {
                        w,
                        h: 465,
                        side,
                        dpi,
                        extra: 0,
                        counter: 0,
                        channel_width: 590,
                    };
                    let (capture, _peer) = Capture::channel(10);
                    let mut r = Recorder::new(10, 1, 0, Kind::Voice, capture);
                    r.phase = ready();
                    let send = r
                        .view()
                        .buttons(g)
                        .find(|b| b.action == RecordAction::Send)
                        .unwrap()
                        .rect;
                    assert!(send[2] >= 92);
                    assert!(r.hit_action(g, send[0] + 5, send[1] + 5).is_none());
                    r.shown_ready.set(true);
                    assert!(r.hit_action(g, send[0] + 5, send[1] + 5).is_some());
                    for state in [
                        Phase::Waiting,
                        Phase::Finishing,
                        Phase::Recording,
                        Phase::Paused,
                    ] {
                        r.phase = state;
                        for b in r.view().buttons(g) {
                            assert_ne!(b.action, RecordAction::Send);
                            let [x, y, w, h] = b.rect;
                            for p in [[x, y], [x + w - 1, y + h - 1]] {
                                assert!(!crate::composer_geometry::contains(send, p[0], p[1]));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "native Win32 layout test, no microphone, camera, Telegram or network"]
    fn native_recording_controls_are_reachable() {
        unsafe {
            let _com = accessibility::Apartment::new();
            let _graphics = rich_layout::ThreadGraphics;
            let a = create().unwrap();
            a.reset_model("", false, true);
            let mut prefs = a.preferences.get();
            prefs.text_scale = 130;
            prefs.sidebar_width = 248;
            a.preferences.set(prefs);
            visual_system::refresh(prefs.theme);
            let dpi = a.geo.get().dpi;
            a.fonts.replace(Fonts::new(dpi));
            let (mut width, mut height) = (710, 465);
            for _ in 0..2 {
                SetWindowPos(
                    a.hwnd,
                    null_mut(),
                    0,
                    0,
                    scale(width, dpi),
                    scale(height, dpi),
                    SWP_NOMOVE | SWP_NOZORDER,
                );
                a.relayout();
                width += 710 - a.geo.get().w;
                height += 465 - a.geo.get().h;
            }
            SetWindowTextW(a.editor, w!("Черновик"));
            let (capture, _peer) = Capture::channel(42);
            let mut r = Recorder::new(42, 1, 0, Kind::Voice, capture);
            r.phase = Phase::Recording;
            r.elapsed = 22.;
            r.peaks = (0..92).map(|i| (i * 7 % 29 + 1) as u8).collect();
            for (name, state) in [
                ("voice-recording", None),
                ("voice-processing", Some(Phase::Finishing)),
                ("voice-ready", Some(ready())),
            ] {
                if let Some(state) = state {
                    r.phase = state;
                }
                a.ui.borrow_mut().recording = Some(r);
                a.refresh_ui();
                assert!(!a.show_editor());
                crate::check::frame(&a, name);
                r = a.ui.borrow_mut().recording.take().unwrap();
                let send = r
                    .accessible(a.geo.get())
                    .any(|(key, _, _)| key.starts_with("record:Send:"));
                assert_eq!(send, name == "voice-ready");
                assert_eq!(send, r.shown_ready.get());
            }
            for (name, kind) in [
                ("round-recording", Kind::VideoNote),
                ("video-recording", Kind::Video),
            ] {
                r.kind = kind;
                r.phase = Phase::Recording;
                r.shown_ready.set(false);
                let mut pixels = vec![0; 480 * 270 * 4];
                for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
                    let (x, y) = (i % 480, i / 480);
                    p.copy_from_slice(&[
                        (x / 2) as u8,
                        (y * 3 / 4) as u8,
                        (96 + (x + y) % 128) as u8,
                        0,
                    ]);
                }
                r.frame = Frame::bgra(480, 270, pixels);
                a.ui.borrow_mut().recording = Some(r);
                a.refresh_ui();
                crate::check::frame(&a, name);
                r = a.ui.borrow_mut().recording.take().unwrap();
            }
            assert_eq!(get_text(a.editor), "Черновик");
            DestroyWindow(a.hwnd);
        }
    }
}

#[cfg(test)]
pub(crate) fn test_voice_file(seconds: usize) -> Upload {
    voice::silent(seconds)
}
#[cfg(test)]
#[test]
#[ignore = "local synthetic H.264 and AAC, no capture device"]
fn native_round_crop_and_verify() {
    let dir = std::env::var("HADAL_TEST_FRAMES")
        .unwrap()
        .replace('/', "\\");
    let source = format!("{dir}\\gallery-native-fixture.mp4");
    let result = make_temp(Kind::VideoNote).unwrap();
    let dest = result.0.to_str().unwrap();
    std::fs::remove_file(dest).unwrap();
    unsafe {
        windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
        .unwrap();
    }
    let original = crate::video_circle::poster(&source).unwrap();
    assert_eq!(
        (original.0, original.1, original.2.len()),
        (480, 270, 480 * 270 * 4)
    );
    let masked = crate::video_circle::mask(&source, dest, || false);
    let cover = crate::video_circle::poster(dest).unwrap();
    assert_eq!((cover.0, cover.1, cover.2.len()), (270, 270, 270 * 270 * 4));
    assert!(cover.2[..3].iter().all(|v| *v < 24));
    unsafe {
        windows::Win32::System::WinRT::RoUninitialize();
    }
    assert_eq!(masked, Ok(true));
    let info = media_input::probe_mp4(dest).unwrap();
    assert!(info.h264 && info.duration >= 7 && info.duration <= 8);
    assert_eq!((info.width, info.height), (270, 270));
    std::fs::copy(dest, format!("{dir}\\round-after-mask.mp4")).unwrap();
}
