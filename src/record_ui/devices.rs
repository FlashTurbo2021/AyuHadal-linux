//! The device sheet is painted by the main window. Listing devices never
//! activates a sensor. A preview has its own cancellable session and no file.
use super::{
    capture::{Apartment, Mode},
    *,
};
use crate::composer_geometry::contains;
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver};
const TIMER: usize = crate::timer_ids::RECORD_DEVICES;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Choice {
    pub mic: String,
    pub camera: String,
    chain: bool,
}
impl Choice {
    fn parse(v: &Value) -> Option<Self> {
        if v.is_null() {
            return Some(Self::default());
        }
        let field = |k: &str| {
            v[k].as_str()
                .filter(|s| s.len() <= 12288 && !s.contains('\0'))
                .map(str::to_string)
        };
        Some(Self {
            mic: field("mic")?,
            camera: field("camera")?,
            chain: v["chain"].as_bool()?,
        })
    }
    fn save(&self) -> Result<(), String> {
        profiles::recording_preferences(Some(
            &json!({"mic":self.mic,"camera":self.camera,"chain":self.chain}),
        ))
        .map(|_| ())
    }
    fn id(&self, video: bool) -> &str {
        if video {
            &self.camera
        } else {
            &self.mic
        }
    }
}
pub(super) struct Device {
    pub id: String,
    name: String,
}
impl Device {
    pub fn new(id: String, name: String, fallback: &str, i: usize) -> Option<Self> {
        if id.is_empty() || id.len() > 12288 || id.contains('\0') {
            return None;
        }
        let mut name = name
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect::<String>();
        if name.trim().is_empty() {
            name = format!("{fallback} {}", i + 1)
        }
        Some(Self { id, name })
    }
}
type Catalog = [Result<Vec<Device>, String>; 2];
fn enumerate() -> Receiver<Catalog> {
    let (tx, rx) = mpsc::sync_channel(1);
    let _ = std::thread::Builder::new()
        .name("hadal-inputs".into())
        .spawn(move || {
            let Ok(_com) = Apartment::enter() else { return };
            let _ = tx.send([voice::microphones(), source::cameras()]);
        });
    rx
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Close,
    Refresh,
    Pick(bool),
    Select(usize),
    Preview(bool),
    Chain,
    Start(Kind),
}
type Rect = [i32; 4];
type Item = (Action, Rect, String, bool);
struct Sheet {
    settings: bool,
    chat: Option<i64>,
    topic: i32,
    options: [bool; 3],
    loading: Option<Receiver<Catalog>>,
    items: [Vec<Device>; 2],
    list: Option<bool>,
    first: usize,
    hover: Option<Action>,
    focus: Option<Action>,
    run: Option<(bool, Capture)>,
    frame: Option<Frame>,
    level: u8,
    status: String,
}
#[derive(Default)]
pub(crate) struct Devices {
    choice: Option<Choice>,
    sheet: Option<Sheet>,
}
const MODES: [Kind; 3] = [Kind::Voice, Kind::VideoNote, Kind::Video];
impl Sheet {
    fn stop(&mut self) {
        self.run = None;
        self.frame = None;
        self.level = 0;
        self.status.clear();
    }
    fn area(&self, g: Geo) -> Rect {
        let (l, r) = if self.settings { (0, g.w) } else { g.axis() };
        let width = (r - l - 14).clamp(280, 418);
        let h = (if self.list.is_some() {
            366
        } else {
            if self.settings {
                308
            } else {
                362
            }
        })
        .min(g.h - 14);
        if self.settings {
            [(g.w - width) / 2, (g.h - h) / 2, width, h]
        } else {
            [r - width - 7, g.h - h - 8, width, h]
        }
    }
    fn slots(&self, g: Geo) -> usize {
        ((self.area(g)[3] - 92) / 44).max(1) as usize
    }
    fn name(&self, choice: &Choice, video: bool) -> String {
        let id = choice.id(video);
        if id.is_empty() {
            return if video {
                "Автовыбор камеры"
            } else {
                "По умолчанию в Windows"
            }
            .into();
        }
        self.items[video as usize]
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| {
                if self.loading.is_some() {
                    "Поиск устройства…"
                } else {
                    "Устройство отключено"
                }
                .into()
            })
    }
    fn rows(&self, g: Geo, choice: &Choice) -> Vec<Item> {
        use Action::*;
        let [x, y, w, h] = self.area(g);
        let mut rows = vec![
            (Close, [x + w - 49, y + 5, 42, 42], "Закрыть".into(), false),
            (
                Refresh,
                [x + w - 92, y + 5, 42, 42],
                "Обновить список".into(),
                false,
            ),
        ];
        if let Some(video) = self.list {
            let devices = &self.items[video as usize];
            for i in (self.first..=devices.len()).take(self.slots(g)) {
                let (name, id) = if i == 0 {
                    (
                        if video {
                            "Автовыбор камеры"
                        } else {
                            "По умолчанию в Windows"
                        },
                        "",
                    )
                } else {
                    (devices[i - 1].name.as_str(), devices[i - 1].id.as_str())
                };
                rows.push((
                    Select(i),
                    [x + 10, y + 54 + 44 * (i - self.first) as i32, w - 20, 42],
                    name.into(),
                    choice.id(video) == id,
                ));
            }
            return rows;
        }
        let base = y + 53;
        for (i, video) in [false, true].into_iter().enumerate() {
            let top = base + 58 * i as i32;
            let name = self.name(choice, video);
            rows.push((Pick(video), [x + 10, top, w - 80, 54], name, false));
            let on = self.run.as_ref().is_some_and(|(v, _)| *v == video);
            rows.push((
                Preview(video),
                [x + w - 62, top + 3, 50, 48],
                if on {
                    "Остановить"
                } else if video {
                    "Предпросмотр камеры"
                } else {
                    "Проверить микрофон"
                }
                .into(),
                on,
            ));
        }
        rows.push((
            Chain,
            [
                x + 10,
                y + h - if self.settings { 55 } else { 109 },
                w - 20,
                44,
            ],
            "Голосовые подряд".into(),
            choice.chain,
        ));
        if !self.settings {
            let count = self.options.iter().filter(|v| **v).count().max(1) as i32;
            let bw = (w - 20) / count;
            let mut k = 0;
            for (i, kind) in MODES.into_iter().enumerate() {
                if self.options[i] {
                    rows.push((
                        Start(kind),
                        [x + 10 + k * bw, y + h - 57, bw - 4, 44],
                        ["Голосовое", "Кружок", "Видео"][i].into(),
                        false,
                    ));
                    k += 1
                }
            }
        }
        rows
    }
    fn poll(&mut self) -> bool {
        let mut change = false;
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(items) => {
                    self.loading = None;
                    if self.run.is_none() {
                        self.status.clear();
                    }
                    for (n, result) in items.into_iter().enumerate() {
                        match result {
                            Ok(list) => self.items[n] = list,
                            Err(e) if self.run.is_none() => self.status = e,
                            _ => {}
                        }
                    }
                    self.first = 0;
                    change = true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.status = "Не удалось получить список устройств".into();
                    change = true;
                }
                _ => {}
            }
        }
        let Some((video, run)) = &self.run else {
            return change;
        };
        run.sample(|s| {
            if let Some(f) = s.frame.take() {
                self.frame = Some(Frame::new(f));
            }
            if s.length > 0 {
                self.level = s.peaks[s.length - 1]
            }
        });
        let mut end = None;
        while end.is_none() {
            match run.events.try_recv() {
                Ok(Event::Started) => {
                    self.status = if *video {
                        "Камера включена"
                    } else {
                        "Скажи что-нибудь"
                    }
                    .into()
                }
                Ok(Event::Error(e)) => end = Some(e),
                Ok(Event::Cancelled) | Err(TryRecvError::Disconnected) => end = Some(String::new()),
                Err(TryRecvError::Empty) => break,
                _ => {}
            }
        }
        if let Some(note) = end {
            self.stop();
            self.status = note;
        }
        true
    }
}

impl App {
    pub(super) fn record_choice(&self) -> Result<Choice, String> {
        let mut state = self.record_devices.borrow_mut();
        if let Some(c) = &state.choice {
            return Ok(c.clone());
        }
        let c = Choice::parse(&profiles::recording_preferences(None)?)
            .ok_or("Выбери устройства записи заново.")?;
        self.gallery.voice_chain.set(c.chain);
        state.choice = Some(c.clone());
        Ok(c)
    }
    pub(crate) fn record_devices_visible(&self) -> bool {
        self.record_devices
            .try_borrow()
            .is_ok_and(|s| s.sheet.is_some())
    }
    pub(crate) unsafe fn record_devices_open(&self) {
        let settings = self.panel.open();
        if self.locked.get()
            || self.ui.borrow().recording.is_some()
            || !settings && !self.recorder_available()
        {
            return;
        }
        self.discard_context();
        self.settings_tip_hide();
        self.picker_close();
        let choice = self.record_choice();
        let m = self.model.borrow();
        let sheet = Sheet {
            settings,
            chat: m.current_id(),
            topic: self.current_topic(),
            options: MODES.map(|k| m.can_media(k)),
            loading: Some(enumerate()),
            items: Default::default(),
            list: None,
            first: 0,
            hover: None,
            focus: None,
            run: None,
            frame: None,
            level: 0,
            status: if choice.is_err() {
                "Выбери устройства заново."
            } else {
                "Поиск устройств…"
            }
            .into(),
        };
        drop(m);
        self.record_devices.borrow_mut().sheet = Some(sheet);
        self.input_visible();
        SetFocus(self.hwnd);
        SetTimer(self.hwnd, TIMER, 60, None);
        self.redraw();
    }
    pub(crate) unsafe fn record_devices_reset(&self) {
        KillTimer(self.hwnd, TIMER);
        if let Ok(mut state) = self.record_devices.try_borrow_mut() {
            state.sheet = None;
        }
    }
    pub(crate) unsafe fn record_devices_close(&self) {
        if !self.record_devices_visible() {
            return;
        }
        self.record_devices_reset();
        self.input_visible();
        self.redraw();
    }
    pub(crate) unsafe fn record_devices_pause(&self) {
        if let Ok(mut state) = self.record_devices.try_borrow_mut() {
            if let Some(s) = state.sheet.as_mut().filter(|s| s.run.is_some()) {
                s.stop();
            }
        }
    }
    pub(crate) unsafe fn record_devices_tick(&self) {
        let mut d = self.record_devices.borrow_mut();
        let Some(s) = d.sheet.as_mut() else {
            KillTimer(self.hwnd, TIMER);
            return;
        };
        if self.locked.get()
            || self.panel.open() != s.settings
            || self.model.borrow().current_id() != s.chat
            || self.current_topic() != s.topic
            || self.model.borrow().stream && s.run.is_some()
        {
            drop(d);
            self.record_devices_close();
            return;
        }
        let g = self.geo.get();
        if s.poll() {
            let [x, y, w, h] = s.area(g);
            InvalidateRect(self.hwnd, &g.rect(x, y, w, h), 0);
        }
        if s.loading.is_none() && s.run.is_none() {
            KillTimer(self.hwnd, TIMER);
        }
    }
    fn device_rows(&self) -> Vec<Item> {
        let Ok(state) = self.record_devices.try_borrow() else {
            return vec![];
        };
        let Some(s) = state.sheet.as_ref() else {
            return vec![];
        };
        s.rows(self.geo.get(), &state.choice.clone().unwrap_or_default())
    }
    fn record_device_at(&self, x: i32, y: i32) -> Option<Action> {
        self.device_rows()
            .into_iter()
            .find(|(_, r, ..)| contains(*r, x, y))
            .map(|r| r.0)
    }
    pub(crate) fn record_devices_hit(&self, x: i32, y: i32) -> bool {
        self.record_device_at(x, y).is_some()
    }
    pub(crate) fn accessible_record_devices(&self) -> Vec<(String, String, Rect, bool)> {
        self.device_rows()
            .into_iter()
            .map(|(a, r, label, on)| {
                let text = match a {
                    Action::Pick(false) => format!("Микрофон · {label}"),
                    Action::Pick(true) => format!("Камера · {label}"),
                    Action::Start(_) => format!("Записать · {label}"),
                    _ => label,
                };
                (format!("input:{a:?}"), text, r, on)
            })
            .collect()
    }
    pub(crate) unsafe fn record_devices_pointer(&self, x: i32, y: i32) {
        let hit = self.record_device_at(x, y);
        if let Some(s) = self.record_devices.borrow_mut().sheet.as_mut() {
            if hit != s.hover {
                s.hover = hit;
                s.focus = None;
                self.redraw();
            }
        }
    }
    pub(crate) unsafe fn record_devices_scroll(&self, delta: i32) {
        let mut state = self.record_devices.borrow_mut();
        let Some(s) = state.sheet.as_mut() else {
            return;
        };
        if let Some(video) = s.list {
            let max = (s.items[video as usize].len() + 1).saturating_sub(s.slots(self.geo.get()));
            s.first = s
                .first
                .saturating_add_signed(-delta.signum() as isize)
                .min(max);
            s.focus = None;
            s.hover = None;
            self.redraw();
        }
    }
    pub(crate) unsafe fn record_devices_key(&self, key: u16, shift: bool) -> bool {
        if key == VK_ESCAPE {
            self.device_action(Action::Close);
            return true;
        }
        let rows = self.device_rows();
        if rows.is_empty() {
            return true;
        }
        let mut d = self.record_devices.borrow_mut();
        let Some(s) = d.sheet.as_mut() else {
            return false;
        };
        let n = rows.iter().position(|v| Some(v.0) == s.focus);
        match key {
            VK_SPACE | VK_RETURN => {
                if let Some(i) = n {
                    drop(d);
                    self.device_action(rows[i].0)
                }
            }
            VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => {
                let back = matches!(key, VK_LEFT | VK_UP) || key == VK_TAB && shift;
                if let (Some(video), Some(Action::Select(i))) = (s.list, s.focus) {
                    let count = s.items[video as usize].len();
                    if back && i == s.first && i > 0
                        || !back && i + 1 == s.first + s.slots(self.geo.get()) && i < count
                    {
                        let step = if back { -1 } else { 1 };
                        s.first = s.first.saturating_add_signed(step);
                        s.focus = Some(Action::Select(i.saturating_add_signed(step)));
                        self.redraw();
                        return true;
                    }
                }
                let i = n.map_or(2, |i| {
                    if back {
                        (i + rows.len() - 1) % rows.len()
                    } else {
                        (i + 1) % rows.len()
                    }
                });
                s.focus = Some(rows[i.min(rows.len() - 1)].0);
                s.hover = None;
                self.redraw();
            }
            _ => {}
        }
        true
    }
    pub(crate) unsafe fn record_devices_click(&self, x: i32, y: i32) {
        if let Some(a) = self.record_device_at(x, y) {
            self.device_action(a);
        } else if !self
            .record_devices
            .borrow()
            .sheet
            .as_ref()
            .is_some_and(|s| contains(s.area(self.geo.get()), x, y))
        {
            self.record_devices_close();
        }
    }
    unsafe fn device_action(&self, a: Action) {
        if self.locked.get() || self.busy.get() {
            return;
        }
        let mut d = self.record_devices.borrow_mut();
        let mut choice = d.choice.clone().unwrap_or_default();
        let Some(s) = d.sheet.as_mut() else { return };
        s.hover = None;
        s.focus = None;
        match a {
            Action::Close if s.list.is_some() => {
                s.list = None;
                s.first = 0;
            }
            Action::Close => {
                drop(d);
                self.record_devices_close();
                return;
            }
            Action::Start(kind) => {
                let valid = !s.settings
                    && self.model.borrow().current_id() == s.chat
                    && self.current_topic() == s.topic;
                drop(d);
                self.record_devices_close();
                if valid {
                    self.start_capture(kind, false)
                }
                return;
            }
            Action::Pick(video) => {
                s.stop();
                s.list = Some(video);
                s.first = 0;
            }
            Action::Refresh => {
                s.stop();
                s.loading = Some(enumerate());
                s.status = "Поиск устройств…".into();
                SetTimer(self.hwnd, TIMER, 60, None);
            }
            Action::Preview(video) => {
                let stop = s.run.as_ref().is_some_and(|(v, _)| *v == video);
                s.stop();
                if !stop && !self.model.borrow().stream {
                    let (run, session) =
                        Capture::channel(NEXT_RECORDER.fetch_add(1, Ordering::Relaxed));
                    let mode = if video { Mode::Camera } else { Mode::Meter };
                    match run.start(session, mode, choice) {
                        Ok(()) => {
                            s.status = "Подключение…".into();
                            s.run = Some((video, run));
                            SetTimer(self.hwnd, TIMER, 52, None);
                        }
                        Err(e) => s.status = e,
                    }
                }
            }
            Action::Chain | Action::Select(_) => {
                if let Action::Select(i) = a {
                    let Some(video) = s.list.take() else { return };
                    let list = &s.items[video as usize];
                    let id = if i == 0 {
                        String::new()
                    } else if let Some(v) = list.get(i - 1) {
                        v.id.clone()
                    } else {
                        return;
                    };
                    if video {
                        choice.camera = id
                    } else {
                        choice.mic = id
                    }
                } else {
                    choice.chain = !choice.chain;
                }
                if choice.save().is_err() {
                    s.status = "Не удалось сохранить выбор.".into();
                } else {
                    s.status.clear();
                    self.gallery.voice_chain.set(choice.chain);
                    d.choice = Some(choice);
                }
            }
        }
        drop(d);
        self.redraw();
    }

    pub(crate) unsafe fn draw_record_devices(&self, p: &Pen) {
        let state = self.record_devices.borrow();
        let Some(s) = state.sheet.as_ref() else {
            return;
        };
        let t = view::theme();
        let [x, y, w, h] = s.area(p.g);
        p.pill(x - 1, y - 1, w + 2, h + 2, 21, t.line, t.base);
        p.pill(x, y, w, h, 20, t.base, t.line);
        let title = match s.list {
            Some(true) => "Камера",
            Some(false) => "Микрофон",
            None => "Запись",
        };
        p.text(x + 18, y + 4, w - 112, 44, title, NAME, t.ink, DT_LEFT);
        for (action, [l, top, width, height], label, checked) in self.device_rows() {
            let hover = s.focus.or(s.hover) == Some(action);
            let fill = if hover || checked && !matches!(action, Action::Chain) {
                t.picked
            } else if matches!(action, Action::Refresh | Action::Close) {
                t.base
            } else {
                t.field
            };
            p.pill(l, top, width, height, 14, fill, t.base);
            match action {
                Action::Pick(video) => {
                    p.text(
                        l + 13,
                        top + 3,
                        width - 34,
                        21,
                        if video {
                            "Камера"
                        } else {
                            "Микрофон"
                        },
                        SMALL,
                        t.secondary,
                        DT_LEFT,
                    );
                    p.text(
                        l + 13,
                        top + 22,
                        width - 39,
                        27,
                        &label,
                        BOLD,
                        t.ink,
                        DT_LEFT,
                    );
                    p.text(
                        l + width - 30,
                        top,
                        24,
                        height,
                        "\u{e76c}",
                        TINY_ICON,
                        t.secondary,
                        DT_CENTER,
                    );
                }
                Action::Chain => {
                    p.text(
                        l + 12,
                        top,
                        width - 66,
                        height,
                        &label,
                        BOLD,
                        t.ink,
                        DT_LEFT,
                    );
                    p.pill(
                        l + width - 50,
                        top + 11,
                        38,
                        22,
                        11,
                        if checked { t.accent } else { t.line },
                        fill,
                    );
                    p.pill(
                        l + width - if checked { 31 } else { 47 },
                        top + 14,
                        16,
                        16,
                        8,
                        if checked { t.on_accent } else { t.secondary },
                        if checked { t.accent } else { t.line },
                    );
                }
                Action::Select(_) => {
                    p.text(
                        l + 12,
                        top,
                        width - 45,
                        height,
                        &label,
                        BOLD,
                        t.ink,
                        DT_LEFT,
                    );
                    if checked {
                        p.text(
                            l + width - 34,
                            top,
                            26,
                            height,
                            "\u{e73e}",
                            TINY_ICON,
                            t.accent,
                            DT_CENTER,
                        );
                    }
                }
                Action::Start(_) => p.text(
                    l + 2,
                    top,
                    width - 4,
                    height,
                    &label,
                    if width < 106 { SMALL } else { BOLD },
                    t.accent,
                    DT_CENTER,
                ),
                _ => {
                    let icon = match action {
                        Action::Refresh => "\u{e72c}",
                        Action::Close if s.list.is_some() => "\u{e72b}",
                        Action::Close => "\u{e711}",
                        _ if checked => "\u{e71a}",
                        Action::Preview(false) => "\u{e720}",
                        _ => "\u{e714}",
                    };
                    p.text(
                        l,
                        top,
                        width,
                        height,
                        icon,
                        ICON,
                        if checked { t.danger } else { t.accent },
                        DT_CENTER,
                    );
                }
            }
        }
        if let Some(video) = s.list {
            let n = s.items[video as usize].len() + 1;
            let text = if !s.status.is_empty() {
                s.status.clone()
            } else if n > s.slots(p.g) {
                format!("{}–{} из {n}", s.first + 1, (s.first + s.slots(p.g)).min(n))
            } else {
                "Выбор сохраняется на этом ПК".into()
            };
            p.text(
                x + 16,
                y + h - 37,
                w - 32,
                32,
                &text,
                SUB,
                t.secondary,
                DT_LEFT,
            );
            return;
        }
        let top = y + 172;
        let space = h - if s.settings { 231 } else { 285 };
        if let Some(frame) = s.frame.as_ref() {
            let fw = (space * frame.width() / frame.height()).min(w / 2);
            let fh = (fw * frame.height() / frame.width()).min(space);
            frame.paint(p, [x + 12, top + (space - fh) / 2, fw, fh], false);
            p.text(
                x + fw + 20,
                top,
                w - fw - 28,
                space,
                "Предпросмотр",
                SUB,
                t.accent,
                DT_CENTER,
            );
        } else if s.run.as_ref().is_some_and(|(video, _)| !*video) {
            p.text(
                x + 14,
                top,
                w - 28,
                space / 2,
                &s.status,
                SUB,
                t.secondary,
                DT_LEFT,
            );
            p.pill(x + 14, top + space / 2 + 6, w - 28, 7, 3, t.line, t.base);
            let current = (w - 28) * s.level as i32 / 31;
            if current > 4 {
                p.pill(x + 14, top + space / 2 + 6, current, 7, 3, t.accent, t.line);
            }
        } else if s.status.is_empty() {
            p.text(
                x + 16,
                top,
                w - 32,
                space / 2,
                "Микрофон показывает уровень звука.",
                SUB,
                t.secondary,
                DT_LEFT,
            );
            p.text(
                x + 16,
                top + space / 2 - 5,
                w - 32,
                space / 2,
                "Камера включает предпросмотр.",
                SUB,
                t.secondary,
                DT_LEFT,
            );
        } else {
            p.text(
                x + 14,
                top,
                w - 28,
                space,
                &s.status,
                SUB,
                t.secondary,
                DT_CENTER,
            );
        }
    }
}
