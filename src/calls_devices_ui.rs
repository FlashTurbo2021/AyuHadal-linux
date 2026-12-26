//! Runtime device menus only. Enumeration and switching still take place
//! through the existing worker. Refresh never selects or enables an input.
use super::*;
use calls_worker::DeviceInfo;

const DEVICE: usize = 3000;
const REFRESH: usize = 10;
const BACK: usize = 11;
const KINDS: [(usize, DeviceKind, &str); 3] = [
    (1, DeviceKind::Microphone, "Микрофон"),
    (2, DeviceKind::Speaker, "Динамики"),
    (3, DeviceKind::Camera, "Камера"),
];

fn missing(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Microphone => "Микрофон не найден",
        DeviceKind::Camera => "Камера не найдена",
        DeviceKind::Speaker => "Динамики не найдены",
    }
}

fn name(d: &DeviceInfo) -> String {
    let name = notice_data::safe_text(&d.name, 100);
    if name.trim().is_empty() {
        "Устройство без названия".into()
    } else {
        name
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Availability {
    #[default]
    Unknown,
    Present,
    Empty,
    Disconnected,
}
fn availability(c: &Catalog, devices: &Selection, kind: DeviceKind) -> Availability {
    let rows = c.devices(kind);
    if rows.is_empty() {
        Availability::Empty
    } else if devices
        .chosen(kind)
        .is_some_and(|old| !rows.iter().any(|d| d.meta == old.meta))
    {
        Availability::Disconnected
    } else {
        Availability::Present
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Catalog(u64, Option<DeviceKind>),
    Switch(u64, DeviceKind),
}
impl Request {
    fn serial(self) -> u64 {
        match self {
            Self::Catalog(n, _) | Self::Switch(n, _) => n,
        }
    }
}
#[derive(Default)]
pub(super) struct Devices {
    pub(super) pending: Option<Request>,
    inputs: [Availability; 2],
    unavailable: Option<(DeviceKind, Availability)>,
    pub(super) mic_pending: bool,
    pub(super) camera_pending: bool,
}
impl Devices {
    pub(super) fn observe(&mut self, c: &Catalog, devices: &Selection) {
        self.inputs =
            [DeviceKind::Microphone, DeviceKind::Camera].map(|kind| availability(c, devices, kind));
        if let Some((kind, _)) = self.unavailable {
            let state = availability(c, devices, kind);
            self.unavailable = (state != Availability::Present).then_some((kind, state));
        }
    }

    fn reason(&self, kind: DeviceKind, selected: bool) -> Option<&'static str> {
        let mic = kind == DeviceKind::Microphone;
        if matches!(self.pending,Some(Request::Switch(_,k)) if k==kind) {
            return Some(if mic {
                "Микрофон\nСмена входа"
            } else {
                "Камера\nСмена входа"
            });
        }
        match self.inputs[usize::from(!mic)] {
            Availability::Empty => Some(if mic {
                "Микрофон\nНе найден"
            } else {
                "Камера\nНе найдена"
            }),
            Availability::Disconnected => Some(if mic {
                "Микрофон\nНедоступен"
            } else {
                "Камера\nНедоступна"
            }),
            _ if !selected => Some(if mic {
                "Микрофон\nНе выбран"
            } else {
                "Камера\nНе выбрана"
            }),
            _ => None,
        }
    }
}

impl Active {
    pub(super) fn receive_only(&self) -> bool {
        matches!(&self.target,Target::Room(r) if r.mode>=2||r.live_story)
    }
    // A user who is already transmitting can always stop, even if a refresh
    // has just reported their input missing or the room permissions changed.
    pub(super) fn input_reason(&self, kind: DeviceKind) -> Option<&'static str> {
        let mic = kind == DeviceKind::Microphone;
        let room = match &self.target {
            Target::Room(r) => Some(r),
            _ => None,
        };
        if mic {
            if self.device_ui.mic_pending || room.is_some_and(|r| r.mute_pending.is_some()) {
                return Some("Микрофон\nПереключение");
            }
            if !self.muted {
                return None;
            }
            if room.is_some_and(|r| !r.can_unmute()) {
                return Some("Микрофон\nНет прав");
            }
        } else {
            if self.device_ui.camera_pending || room.is_some_and(|r| r.camera_pending.is_some()) {
                return Some("Камера\nПереключение");
            }
            if self.camera {
                return None;
            }
            if room.is_some_and(|r| !r.can_video()) {
                return Some("Камера\nНет прав");
            }
            if room.is_none() && self.share.is_some() {
                return Some("Камера\nПоказ экрана");
            }
        }
        self.device_ui
            .reason(kind, self.devices.chosen(kind).is_some())
    }
    pub(super) fn needs_input(&self) -> bool {
        !self.receive_only()
            && [DeviceKind::Camera, DeviceKind::Microphone]
                .into_iter()
                .any(|k| {
                    let reason = self.device_ui.reason(k, self.devices.chosen(k).is_some());
                    reason.is_some() && self.input_reason(k) == reason
                })
    }

    pub(super) fn detail_line(&self) -> String {
        match self.device_ui.unavailable {
            Some((kind, Availability::Empty)) => {
                format!("{}. Обнови список устройств.", missing(kind))
            }
            Some((_, Availability::Disconnected)) => {
                "Устройство отключено. Выбери другое в меню устройств.".into()
            }
            _ => self.note.clone(),
        }
    }

    fn catalog_request(&mut self, kind: Option<DeviceKind>) -> Command {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        self.device_ui.pending = Some(Request::Catalog(serial, kind));
        Command::RuntimeDevices(serial)
    }

    fn send_device_request(&mut self, request: Command) {
        if self.worker.as_ref().is_none_or(|w| !w.send(request)) {
            self.device_ui.pending = None;
            self.device_ui.unavailable = None;
            self.note = "Устройства недоступны. Проверь соединение.".into();
        }
    }

    fn answer(&mut self, catalog: &Catalog, kind: DeviceKind, answer: usize) -> Option<Command> {
        let Some(Request::Catalog(serial, _)) = self.device_ui.pending else {
            return None;
        };
        self.device_ui.pending = None;
        if self.phase != Phase::Connected || self.receive_only() && kind != DeviceKind::Speaker {
            return None;
        }
        if answer == REFRESH {
            return Some(self.catalog_request(Some(kind)));
        }
        let choice = answer
            .checked_sub(DEVICE)
            .and_then(|i| catalog.devices(kind).get(i));
        if let Some(device) = choice {
            self.device_ui.pending = Some(Request::Switch(serial, kind));
            return Some(Command::SwitchDevice(serial, kind, device.clone()));
        }
        let state = availability(catalog, &self.devices, kind);
        if state != Availability::Present {
            self.device_ui.unavailable = Some((kind, state));
        }
        None
    }
    pub(super) fn changed_device(&mut self, serial: u64, devices: &Selection) -> bool {
        let Some(Request::Switch(n, kind)) = self.device_ui.pending else {
            return false;
        };
        if self.phase != Phase::Connected || n != serial {
            return false;
        }
        self.device_ui.pending = None;
        match kind {
            DeviceKind::Microphone => self.device_ui.inputs[0] = Availability::Present,
            DeviceKind::Camera => self.device_ui.inputs[1] = Availability::Present,
            DeviceKind::Speaker => {}
        }
        self.devices = devices.clone();
        self.device_ui.unavailable = None;
        let label = devices.chosen(kind).map(name).unwrap_or_default();
        self.note = format!("Выбрано устройство · {label}");
        true
    }
    // The local state update never starts capture or sends a command.
    pub(super) fn apply_indicators(&mut self, event: &Event) -> bool {
        match event {
            Event::DeviceChanged(serial, devices) => return self.changed_device(*serial, devices),
            Event::DeviceError(serial, reason) => {
                if !self
                    .device_ui
                    .pending
                    .is_some_and(|op| op.serial() == *serial)
                {
                    return false;
                }
                self.device_ui.pending = None;
                self.device_ui.unavailable = None;
                self.note = (*reason).into();
            }
            Event::Muted(muted) => {
                self.device_ui.mic_pending = false;
                self.muted = *muted;
            }
            Event::Camera(on) => {
                self.device_ui.camera_pending = false;
                self.camera = *on;
                if *on {
                    self.note.clear();
                }
            }
            Event::CameraError(msg) => {
                self.device_ui.camera_pending = false;
                self.camera = false;
                if self.group() || self.share.is_none() {
                    self.device_ui.inputs[1] = Availability::Disconnected;
                }
                self.note = (*msg).into();
            }
            Event::ShareActive(serial) => {
                let Some(x) = self
                    .share
                    .as_mut()
                    .filter(|s| s.serial == *serial && !s.stopping)
                else {
                    return false;
                };
                x.active = true;
                self.note.clear();
            }
            Event::ShareStopped(serial, error) => {
                let Some(x) = self.share.as_mut().filter(|s| s.serial == *serial) else {
                    return false;
                };
                x.stopping = true;
                x.active = false;
                x.native_done = true;
                x.stop.store(true, Ordering::Release);
                x.guard.take();
                self.note = error.unwrap_or("Демонстрация остановлена.").into();
            }
            _ => return false,
        }
        true
    }
}

fn kind_menu(c: &Catalog, devices: &Selection, receive_only: bool) -> Vec<(usize, String)> {
    KINDS
        .into_iter()
        .filter(|(_, kind, _)| !receive_only || *kind == DeviceKind::Speaker)
        .map(|(id, kind, label)| {
            let current = devices
                .chosen(kind)
                .map(name)
                .unwrap_or_else(|| "Не выбрано".into());
            let title = match availability(c, devices, kind) {
                Availability::Disconnected => format!("{label} · устройство отключено"),
                Availability::Empty => missing(kind).to_owned(),
                _ => label.to_owned(),
            };
            (id, format!("{title}\n{current}"))
        })
        .collect()
}
fn options(c: &Catalog, devices: &Selection, kind: DeviceKind) -> Vec<(usize, String)> {
    let selected = devices.chosen(kind);
    let status = match availability(c, devices, kind) {
        Availability::Empty => missing(kind),
        Availability::Disconnected => "Выбранное устройство отключено",
        _ => "",
    };
    let mut items = Vec::new();
    if !status.is_empty() {
        let current = selected
            .map(|d| format!("\nВыбрано · {}", name(d)))
            .unwrap_or_default();
        items.push((REFRESH, format!("{status}{current}\nОбновить список")));
    }
    items.extend(c.devices(kind).iter().enumerate().map(|(i, d)| {
        let prefix = if selected.is_some_and(|old| old.meta == d.meta) {
            "✓ Выбрано · "
        } else {
            ""
        };
        (DEVICE + i, format!("{prefix}{}", name(d)))
    }));
    if status.is_empty() {
        items.push((0, String::new()));
        items.push((REFRESH, "Обновить список".into()));
    }
    items.push((BACK, "Все устройства".into()));
    items
}

impl App {
    pub(super) unsafe fn runtime_devices(&self) {
        if !self.call_allowed() {
            return;
        }
        let mut s = self.calls.borrow_mut();
        let Some(a) = s.call.as_mut() else { return };
        if a.phase == Phase::Connected && a.device_ui.pending.is_none() {
            let request = a.catalog_request(None);
            a.send_device_request(request);
        }
    }

    // Only the currently visible call may consume a reply. All IDs, permissions
    // and the selected kind are checked again after each modal menu.
    pub(super) unsafe fn runtime_device_choice(&self, serial: u64, catalog: Catalog) {
        if !self.call_allowed() {
            return;
        }
        let profile = self.profile();
        let (token, devices, mut kind) =
            {
                let mut s = self.calls.borrow_mut();
                let Some(a) = s.call.as_mut().filter(|a| {
                    a.phase == Phase::Connected && profile.as_ref() == Some(&a.profile)
                }) else {
                    return;
                };
                let Some(Request::Catalog(n, kind)) = a.device_ui.pending else {
                    return;
                };
                if n != serial {
                    return;
                }
                a.device_ui.observe(&catalog, &a.devices);
                (a.token, a.devices.clone(), kind)
            };
        let current = |a: &Active| {
            a.token == token
                && a.phase == Phase::Connected
                && profile.as_ref() == Some(&a.profile)
                && matches!(a.device_ui.pending,Some(Request::Catalog(n,_)) if serial==n)
        };
        loop {
            if !self.call_allowed() || self.profile() != profile {
                return;
            }
            let receive_only = {
                let s = self.calls.borrow();
                let Some(a) = s.call.as_ref().filter(|a| current(a)) else {
                    return;
                };
                a.receive_only()
            };
            if receive_only && kind != Some(DeviceKind::Speaker) {
                kind = None;
            }
            if kind.is_none() {
                let choice = self.popup_call(&kind_menu(&catalog, &devices, receive_only));
                kind = KINDS
                    .iter()
                    .find(|(id, _, _)| *id == choice)
                    .map(|(_, k, _)| *k);
                if kind.is_some() {
                    continue;
                }
            }
            let answer = kind.map_or(0, |k| self.popup_call(&options(&catalog, &devices, k)));
            if !self.call_allowed() || self.profile() != profile {
                return;
            }
            let mut s = self.calls.borrow_mut();
            let Some(a) = s.call.as_mut().filter(|a| current(a)) else {
                return;
            };
            let Some(k) = kind else {
                a.device_ui.pending = None;
                return;
            };
            if answer == BACK {
                kind = None;
                continue;
            }
            if let Some(request) = a.answer(&catalog, k, answer) {
                a.send_device_request(request);
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeviceKind::*;

    fn fake(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.to_string(),
            meta: format!("test-{name}"),
        }
    }
    fn fixture(group: bool) -> Active {
        let target = if group {
            let mut r = Room::new(-42);
            r.mode = 1;
            r.id = Some(1);
            r.info =
                json!({"can_enable_video":true,"mute_new_participants":false,"is_joined":true});
            Target::Room(r)
        } else {
            Target::Peer(Peer {
                user: 202,
                id: Some(2),
                outgoing: true,
                video: false,
                signaling: VecDeque::new(),
                emojis: vec![],
            })
        };
        let mut a = Active::new(
            profiles::Profile {
                id: "synthetic".into(),
                name: "Тест".into(),
                bot: false,
            },
            target,
            Phase::Connected,
        );
        a.devices = Selection {
            microphone: Some(fake("Гарнитура")),
            speaker: Some(fake("Наушники")),
            camera: Some(fake("Камера USB")),
        };
        a.connected = Some(Instant::now());
        a
    }

    #[test]
    fn refresh_returns_to_missing_camera_without_starting_it() {
        let mut a = fixture(false);
        let mut c = Catalog::default();
        let old = a.devices.clone();
        let Command::RuntimeDevices(first) = a.catalog_request(None) else {
            panic!()
        };
        a.device_ui.observe(&c, &a.devices);
        let rows = options(&c, &a.devices, Camera);
        assert_eq!(rows[0].0, REFRESH);
        for label in ["Камера не найдена", "Камера USB", "Обновить список"]
        {
            assert!(rows[0].1.contains(label));
        }
        assert_eq!(a.input_reason(Camera), Some("Камера\nНе найдена"));
        let Some(Command::RuntimeDevices(next)) = a.answer(&c, Camera, REFRESH) else {
            panic!()
        };
        assert_ne!(next, first);
        assert_eq!(
            a.device_ui.pending,
            Some(Request::Catalog(next, Some(Camera)))
        );
        assert!(!a.apply_indicators(&Event::DeviceError(first, "Устаревший ответ")));
        assert_eq!(a.devices, old);
        c.cameras.push(fake("Встроенная"));
        a.device_ui.observe(&c, &a.devices);
        assert!(options(&c, &a.devices, Camera)
            .iter()
            .any(|(i, l)| *i == DEVICE && l == "Встроенная"));
        assert!(a.input_reason(Camera).is_some());
        assert!(!a.camera);
        let Some(Command::SwitchDevice(id, Camera, device)) = a.answer(&c, Camera, DEVICE) else {
            panic!()
        };
        let replacement = Selection {
            camera: Some(device),
            ..old.clone()
        };
        assert!(!a.apply_indicators(&Event::DeviceChanged(first, replacement.clone())));
        assert_eq!(a.devices, old);
        assert!(a.apply_indicators(&Event::DeviceChanged(id, replacement.clone())));
        assert_eq!(a.devices, replacement);
        assert!(!a.camera && !a.muted && a.input_reason(Camera).is_none());
        assert!(a.worker.is_none());
    }

    #[test]
    fn cancelling_empty_list_keeps_reason_and_receive_only_has_no_inputs() {
        let mut a = fixture(true);
        let c = Catalog::default();
        for kind in [Speaker, Camera, Microphone] {
            let _ = a.catalog_request(Some(kind));
            assert!(a.answer(&c, kind, 0).is_none());
            assert!(a.detail_line().starts_with(missing(kind)));
            assert!(a.device_ui.pending.is_none());
        }
        let all = Catalog {
            cameras: vec![fake("Камера USB")],
            microphones: vec![fake("Гарнитура")],
            speakers: vec![fake("Наушники")],
        };
        a.device_ui.observe(&all, &a.devices);
        assert!(a.detail_line().is_empty());
        let Target::Room(room) = &mut a.target else {
            panic!()
        };
        room.mode = 2;
        let rows = kind_menu(&c, &a.devices, a.receive_only());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, 2);
        let _ = a.catalog_request(Some(Camera));
        assert!(a.answer(&c, Camera, REFRESH).is_none());
        assert!(!a.camera && a.muted);
    }

    #[test]
    fn no_rights_missing_selection_and_in_progress_are_distinct() {
        let mut a = fixture(true);
        let Target::Room(room) = &mut a.target else {
            panic!()
        };
        room.info = json!({"can_enable_video":false,"mute_new_participants":true});
        assert_eq!(a.input_reason(Microphone), Some("Микрофон\nНет прав"));
        assert_eq!(a.input_reason(Camera), Some("Камера\nНет прав"));
        let Target::Room(room) = &mut a.target else {
            panic!()
        };
        room.camera_pending = Some(true);
        room.mute_pending = Some(false);
        assert_eq!(a.input_reason(Microphone), Some("Микрофон\nПереключение"));
        assert_eq!(a.input_reason(Camera), Some("Камера\nПереключение"));
        let mut a = fixture(false);
        a.muted = true;
        a.devices = Selection::default();
        assert_eq!(a.input_reason(Camera), Some("Камера\nНе выбрана"));
        assert_eq!(a.input_reason(Microphone), Some("Микрофон\nНе выбран"));
        assert!(a.needs_input());
    }

    #[test]
    fn synthetic_private_and_room_media_indicators_follow_acknowledgements() {
        for group in [false, true] {
            let mut a = fixture(group);
            let local = |screen| calls_worker::FrameKey {
                local: true,
                screen,
                ssrc: 0,
            };
            assert!(a.apply_indicators(&Event::Muted(true)));
            assert!(a.status_line().contains("Микрофон выключен"));
            let replacement = Selection {
                microphone: Some(fake("Гарнитура 2")),
                ..a.devices.clone()
            };
            a.device_ui.pending = Some(Request::Switch(5, Microphone));
            assert!(a.input_reason(Microphone).is_some());
            assert!(a.apply_indicators(&Event::DeviceChanged(5, replacement.clone())));
            assert!(a.muted && !a.camera);
            assert_eq!(a.devices, replacement);
            a.device_ui.pending = Some(Request::Switch(6, Speaker));
            assert!(a.apply_indicators(&Event::DeviceError(6, "Выход недоступен")));
            assert_eq!(a.devices, replacement);
            assert_eq!(a.note, "Выход недоступен");
            assert!(a.apply_indicators(&Event::Muted(false)));
            assert!(!a.status_line().contains("Микрофон выключен"));
            assert!(a.apply_indicators(&Event::Camera(true)));
            assert!(a.preview_allowed(&local(false)));
            a.share = Some(ScreenShare::new(8, None));
            if !group {
                assert!(a.apply_indicators(&Event::Camera(false)));
            }
            assert!(!a.preview_allowed(&local(true)));
            assert!(!a.apply_indicators(&Event::ShareActive(7)));
            assert!(a.apply_indicators(&Event::ShareActive(8)));
            assert!(a.status_line().contains("Экран передаётся"));
            assert!(a.preview_allowed(&local(true)));
            assert_eq!(a.preview_allowed(&local(false)), group);
            assert!(!a.apply_indicators(&Event::ShareStopped(7, None)));
            App::request_share_stop(&mut a);
            assert!(!a.preview_allowed(&local(true)));
            assert!(!a.apply_indicators(&Event::ShareActive(8)));
            assert!(a.status_line().contains("Остановка показа"));
            assert!(a.apply_indicators(&Event::ShareStopped(8, None)));
            assert!(a.share.as_ref().is_some_and(ScreenShare::finished));
            assert!(!a.preview_allowed(&local(true)));
            assert_eq!(a.camera, group);
            assert!(a.apply_indicators(&Event::CameraError("Камера отключена")));
            assert!(!a.preview_allowed(&local(false)));
            assert!(!a.muted && a.worker.is_none());
        }
    }
}
