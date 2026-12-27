use super::*;
use crate::accessibility::{self, Action, Node};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Button(Command),
    Pan,
    Backdrop,
    Idle,
}

impl Gallery {
    pub(super) fn playback(&self) -> (bool, f64, f64) {
        if let Some(preview) = self.transport.preview() {
            return preview;
        }
        if let Some(gif) = self.gif.borrow().as_ref() {
            let (at, count) = gif.frames();
            (gif.playing(), at as f64, count.saturating_sub(1) as f64)
        } else if let Some(player) = self.player.borrow().as_ref() {
            let (time, total) = player.time();
            let len = if total.is_finite() { total.max(0.) } else { 0. };
            (
                player.playing(),
                if time.is_finite() {
                    time.clamp(0., len)
                } else {
                    0.
                },
                len,
            )
        } else {
            (false, 0., 0.)
        }
    }
    pub(super) fn play_label(&self) -> String {
        let (_, pos, total) = self.playback();
        self.time_label(pos, total)
    }
    pub(super) fn time_label(&self, pos: f64, total: f64) -> String {
        if self.gif.borrow().is_some() {
            format!("Кадр {} из {}", pos.round() as u32 + 1, total as u32 + 1)
        } else {
            let duration = if total > 0. {
                total
            } else {
                self.transport.duration_hint.get()
            };
            if duration > 0. {
                format!("{} / {}", timestamp(pos), timestamp(duration))
            } else {
                timestamp(pos)
            }
        }
    }
    pub(super) fn scale_label(&self, g: Geo) -> String {
        let Some(size) = self.photo.borrow().dimensions() else {
            return "—".into();
        };
        let scale = self.zoom.get().scale(px(g, self.layout.get().stage), size) * 100.;
        format!("{}%", (scale.round() as i32).max(1))
    }
    fn key(&self, c: Command) -> String {
        format!("media-view:{}:{c:?}", self.generation.get())
    }
    unsafe fn hit(&self, a: &App, h: HWND, g: Geo, pt: POINT) -> Hit {
        if a.busy.get() || a.locked.get() {
            return Hit::Idle;
        }
        if h == self.dim.get() {
            return Hit::Backdrop;
        }
        if h == self.video.get() {
            return if a.gallery_enabled(Play) {
                Hit::Button(Play)
            } else {
                Hit::Idle
            };
        }
        let (x, y) = (g.hit_unit(pt.x), g.hit_unit(pt.y));
        let l = self.layout.get();
        if let Some(c) = l.at(x, y) {
            return if a.gallery_enabled(c) {
                Hit::Button(c)
            } else {
                Hit::Idle
            };
        }
        if contains(l.panel, x, y) || contains(l.error, x, y) || y < 68 {
            return Hit::Idle;
        }
        if self.gif.borrow().is_some() && contains(self.bounds.get(), x, y) {
            return if a.gallery_enabled(Play) {
                Hit::Button(Play)
            } else {
                Hit::Idle
            };
        }
        if let Some(size) = self.photo.borrow().dimensions() {
            let stage = px(g, l.stage);
            let image = self.zoom.get().rect(stage, size);
            if PtInRect(&stage, pt) != 0
                && PtInRect(&image, pt) != 0
                && (image.left < stage.left
                    || image.right > stage.right
                    || image.top < stage.top
                    || image.bottom > stage.bottom)
            {
                return Hit::Pan;
            }
        }
        Hit::Backdrop
    }
}

impl App {
    pub(super) fn gallery_export(&self, msg: &Message) -> bool {
        !msg.protected
            && !msg.restricted
            && !msg.local_deleted
            && !msg.failed
            && !msg.pending
            && self.export_allowed(msg.chat_id)
            && self.model.borrow().selected().is_some_and(|c| !c.private)
            && self.media_visible(msg)
            && msg
                .attachment
                .as_ref()
                .is_some_and(|a| !self.files.borrow().secret_excluded(a.file.id))
    }
    pub(super) unsafe fn gallery_arm_gif(&self) {
        let v = &self.gallery;
        let h = v.win.get();
        if h.is_null() {
            return;
        }
        let gif = v.gif.borrow();
        if let Some(p) = gif.as_ref().filter(|p| p.playing()) {
            SetTimer(h, crate::timer_ids::GALLERY, p.delay(), None);
        } else {
            KillTimer(h, crate::timer_ids::GALLERY);
        }
    }
    pub(super) unsafe fn invalidate_gallery_stage(&self) {
        let v = &self.gallery;
        let h = v.win.get();
        if !h.is_null() {
            InvalidateRect(h, &px(geometry(h), v.layout.get().stage), 0);
        }
    }
    pub(super) unsafe fn invalidate_gallery_controls(&self) {
        let v = &self.gallery;
        let h = v.win.get();
        if h.is_null() {
            return;
        }
        let l = v.layout.get();
        let [x, y, w, b] = l.panel;
        if !l.visible(Play) && !l.visible(Minus) {
            return;
        }
        let start = if l.visible(Play) {
            l.r(Position)[0]
        } else {
            l.r(Minus)[0]
        };
        let height = if l.caption[3] == 0 {
            b
        } else {
            l.caption[1] - y
        };
        InvalidateRect(
            h,
            &geometry(h).rect(start - 4, y, x + w - start + 4, height),
            0,
        );
    }
    pub(super) unsafe fn invalidate_gallery_button(&self, c: Command) {
        let v = &self.gallery;
        let h = v.win.get();
        if !h.is_null() {
            let l = v.layout.get();
            let mut r = l.r(c);
            if c == Volume {
                r[2] += l.level[2];
            }
            InvalidateRect(h, &px(geometry(h), r), 0);
        }
    }
    pub(super) unsafe fn gallery_status(&self, text: &str) {
        let v = &self.gallery;
        let h = v.win.get();
        if h.is_null() {
            return;
        }
        v.status.replace(text.to_owned());
        InvalidateRect(h, &px(geometry(h), v.layout.get().top), 0);
        self.invalidate_gallery_button(Previous);
        self.invalidate_gallery_button(Next);
        self.gallery_event_notify(0x800c, Some(Info));
    }
    fn save_pending(&self) -> bool {
        let v = &self.gallery;
        let identity = v.identity.borrow();
        identity
            .as_ref()
            .is_some_and(|(chat, id, ..)| self.gallery_save_pending(*chat, *id, v.file.get()))
    }
    pub(super) fn gallery_status_text(&self, msg: &Message) -> String {
        let v = &self.gallery;
        if v.pages.borrow().is_draft() && v.status.borrow().is_empty() {
            return "Перед отправкой".into();
        }
        if let Some(a) = msg.attachment.as_ref() {
            if self.save_pending() {
                return if self.transfer_state(&a.file).0 {
                    "Сохраняю файл…".into()
                } else {
                    "Сохраню после загрузки".into()
                };
            }
        }
        if !v.layout.get().visible(Save)
            && !msg.pending
            && !msg.failed
            && v.status.borrow().is_empty()
        {
            return "Только просмотр".into();
        }
        if v.status.borrow().is_empty() && v.pages.borrow().partial() {
            return "В загруженной части чата".to_owned();
        }
        v.status.borrow().clone()
    }
    unsafe fn gallery_save(&self, copy: bool) {
        let Some(msg) = self.gallery_message() else {
            self.gallery_reconcile();
            return;
        };
        if !self.gallery_export(&msg) {
            self.gallery_status("Сохранение недоступно");
            return;
        }
        let Some(a) = msg.attachment.as_ref() else {
            return;
        };
        if copy {
            if a.is_video() {
                self.gallery_status("Можно скопировать только фото");
                return;
            }
            if !self.transfer_state(&a.file).0 {
                self.gallery_status("Фото ещё загружается");
                return;
            }
            self.attachment_action(&msg, Goal::Copy);
        } else if self.model.borrow().demo {
            self.attachment_action(&msg, Goal::Save);
        } else {
            let result = self.request_gallery_save(&msg);
            if self.gallery.file.get() == a.file.id && self.ui.borrow().zoom == Some(msg.id) {
                self.gallery_status(result.err().unwrap_or_default());
            }
        }
    }
    pub(crate) unsafe fn gallery_geo(&self, h: HWND) -> Option<Geo> {
        (!h.is_null() && h == self.gallery.win.get()).then(|| geometry(h))
    }
    pub(crate) unsafe fn gallery_enabled(&self, c: Command) -> bool {
        let v = &self.gallery;
        if self.busy.get()
            || self.locked.get()
            || v.win.get().is_null()
            || !v.layout.get().visible(c)
        {
            return false;
        }
        match c {
            Previous | Next => {
                let Some(id) = self.ui.borrow().zoom else {
                    return false;
                };
                let list = v.pages.borrow();
                !list.waiting() && list.available(id, if c == Previous { -1 } else { 1 })
            }
            Play => {
                v.player.borrow().is_some()
                    || v.gif.borrow().as_ref().is_some_and(|p| p.frames().1 > 1)
            }
            Position => v.playback().2 > 0.,
            Sound | Volume => v.player.borrow().is_some(),
            Original | Fit | Minus | Plus => {
                let Some(size) = v.photo.borrow().dimensions() else {
                    return false;
                };
                let stage = px(geometry(v.win.get()), v.layout.get().stage);
                let scale = v.zoom.get().scale(stage, size);
                match c {
                    Original => (scale - 1.).abs() > 0.00001,
                    Fit | Minus => scale > Zoom::fit(stage, size) + 0.00001,
                    _ => scale < 8.,
                }
            }
            Up => v.scroll.get() > 0,
            Down => v.scroll.get() < v.maximum.get(),
            Source => !v.pages.borrow().waiting(),
            Save => {
                !self.save_pending()
                    && self.inspect_gallery(|m| self.gallery_export(m)) == Some(true)
            }
            Info => false,
            _ => true,
        }
    }
    pub(crate) unsafe fn gallery_access_value(&self, c: Command) -> Option<String> {
        let v = &self.gallery;
        match c {
            Position => Some(v.play_label()),
            Volume => Some(v.level_label()),
            Play => Some(
                if v.playback().0 {
                    "Воспроизводится"
                } else {
                    "Пауза"
                }
                .into(),
            ),
            Sound => Some(
                if v.muted.get() {
                    "Звук выключен"
                } else {
                    "Звук включён"
                }
                .into(),
            ),
            Original | Fit => Some(v.scale_label(geometry(v.win.get()))),
            Caption => Some(v.caption.borrow().full.clone()),
            Info => self.gallery_message().map(|m| self.gallery_status_text(&m)),
            _ => None,
        }
    }
    pub(crate) unsafe fn gallery_nodes(&self, h: HWND) -> Option<Vec<Node>> {
        let g = self.gallery_geo(h)?;
        let msg = self.gallery_message()?;
        let v = &self.gallery;
        if v.player.try_borrow().is_err()
            || v.gif.try_borrow().is_err()
            || v.photo.try_borrow().is_err()
            || v.status.try_borrow().is_err()
            || v.caption.try_borrow().is_err()
        {
            return None;
        }
        let l = v.layout.get();
        let (playing, _, _) = v.playback();
        let mut result = Vec::new();
        for c in ORDER.into_iter().filter(|&c| l.visible(c)) {
            let name = match c {
                Close => "Закрыть просмотр, Esc".to_owned(),
                Previous => "Предыдущее медиа, Стрелка влево".to_owned(),
                Next => "Следующее медиа, Стрелка вправо".to_owned(),
                Play => if playing {
                    "Приостановить, Пробел"
                } else {
                    "Воспроизвести, Пробел"
                }
                .into(),
                Sound => if v.muted.get() {
                    "Включить звук, M"
                } else {
                    "Выключить звук, M"
                }
                .into(),
                Position => format!(
                    "Позиция. {}. Для перемотки используйте стрелки",
                    v.play_label()
                ),
                Volume => format!("Громкость {}. Изменить стрелками", v.level_label()),
                Minus => "Уменьшить фото".into(),
                Plus => "Увеличить фото".into(),
                Original => format!("Исходный размер, 1. Масштаб {}", v.scale_label(g)),
                Fit => "Вписать фото в окно, 0".into(),
                Caption => if v.expanded.get() {
                    "Свернуть подпись"
                } else {
                    "Развернуть подпись"
                }
                .into(),
                Up => "Прокрутить подпись вверх".into(),
                Down => "Прокрутить подпись вниз".into(),
                Source => "К исходному сообщению".into(),
                Save => if self.save_pending() {
                    "Сохранение в очереди"
                } else {
                    "Сохранить как, Ctrl+S"
                }
                .into(),
                Retry => "Открыть файл ещё раз".into(),
                Info => {
                    let (title, author, date) = self.gallery_labels(&msg);
                    let status = self.gallery_status_text(&msg);
                    let detail = self
                        .gallery_stage_label(&msg)
                        .map_or(String::new(), |(label, detail)| {
                            format!("{label}. {detail}")
                        });
                    format!("{title}. {author}. {date}. {status} {detail}")
                }
            };
            let role = match c {
                Info => 0x29,
                Position | Volume => 0x33,
                _ => 0x2b,
            };
            let checked = match c {
                Caption => v.expanded.get(),
                Play => playing,
                Sound => v.muted.get(),
                _ => false,
            };
            result.push(Node::new(
                v.key(c),
                name,
                l.r(c),
                role,
                checked,
                Action::Gallery(c),
            ));
        }
        Some(result)
    }
    pub(crate) unsafe fn gallery_focus_key(&self, h: HWND) -> Option<String> {
        let v = &self.gallery;
        if h != v.win.get() || GetFocus() != h {
            return None;
        }
        v.focus.get().map(|c| v.key(c))
    }
    pub(super) unsafe fn gallery_event_notify(&self, event: u32, command: Option<Command>) {
        let v = &self.gallery;
        let h = v.win.get();
        if h.is_null() {
            return;
        }
        let l = v.layout.get();
        let id = command
            .and_then(|c| {
                ORDER
                    .iter()
                    .copied()
                    .filter(|&cmd| l.visible(cmd))
                    .position(|k| k == c)
            })
            .map_or(0, |i| i as i32 + 1);
        accessibility::popup_event(h, event, id);
    }
    pub(super) unsafe fn gallery_notify_changes(&self) {
        let v = &self.gallery;
        let l = v.layout.get();
        if v.announce_status.replace(false) {
            self.gallery_event_notify(0x800c, Some(Info));
            if l.visible(Save) {
                self.gallery_event_notify(0x800a, Some(Save));
            }
        }
        if !l.visible(Play) {
            return;
        }
        let (playing, pos, _) = v.render_playback();
        let new = (playing, pos as i64);
        let old = v.position.replace(Some(new));
        if old.map(|v| v.0) != Some(playing) {
            self.gallery_event_notify(0x800a, Some(Play));
        }
        if old != Some(new)
            && (v.gif.borrow().is_none() || !playing || old.map(|v| v.0) != Some(playing))
        {
            self.gallery_event_notify(0x800e, Some(Position));
        }
    }
    pub(crate) unsafe fn gallery_access(&self, c: Command, activate: bool) -> bool {
        if self.gallery_message().is_none() || !self.gallery_enabled(c) {
            return false;
        }
        let v = &self.gallery;
        if let Some(old) = v.focus.replace(Some(c)) {
            self.invalidate_gallery_button(old);
        }
        SetFocus(v.win.get());
        self.invalidate_gallery_button(c);
        self.gallery_event_notify(0x8005, Some(c));
        if activate {
            self.gallery_execute(c, None);
        }
        true
    }
    unsafe fn gallery_tab(&self, back: bool) {
        let v = &self.gallery;
        let current = ORDER.iter().position(|&c| Some(c) == v.focus.get());
        for shift in 1..=ORDER.len() {
            let i = if back {
                (current.unwrap_or(0) + ORDER.len() - shift) % ORDER.len()
            } else {
                (current.unwrap_or(ORDER.len() - 1) + shift) % ORDER.len()
            };
            let c = ORDER[i];
            if self.gallery_enabled(c) {
                self.gallery_access(c, false);
                break;
            }
        }
    }
    pub(super) unsafe fn gallery_seek(&self, ratio: Option<f64>, delta: f64) {
        let v = &self.gallery;
        let (playing, pos, total) = v.playback();
        if total <= 0. {
            return;
        }
        let target = ratio.map_or(pos + delta, |r| r * total).clamp(0., total);
        if v.gif.borrow().is_some() {
            if let Some(p) = v.gif.borrow_mut().as_mut() {
                p.seek(target.round() as u32);
            }
            self.gallery_arm_gif();
            self.invalidate_gallery_stage();
        } else if let Some(p) = v.player.borrow().as_ref() {
            if v.transport.resume.take().is_some() {
                v.apply_mute(p);
            }
            p.seek(target);
            v.transport.seek_target(playing, target, total);
            v.arm_video(40);
            v.started.set(None);
        }
        self.invalidate_gallery_controls();
        self.gallery_event_notify(0x800e, Some(Position));
    }
    unsafe fn gallery_zoom(&self, c: Command, anchor: Option<(i32, i32)>) {
        let v = &self.gallery;
        let Some(size) = v.photo.borrow().dimensions() else {
            return;
        };
        let g = geometry(v.win.get());
        let stage = px(g, v.layout.get().stage);
        let zoom = v.zoom.get();
        let current = zoom.scale(stage, size);
        let target = match c {
            Plus => current * 1.25,
            Minus => current / 1.25,
            Original => 1.,
            _ => 0.,
        };
        let center = (
            (stage.left + stage.right) / 2,
            (stage.top + stage.bottom) / 2,
        );
        let at = anchor
            .filter(|&(x, y)| PtInRect(&stage, POINT { x, y }) != 0)
            .unwrap_or(center);
        v.zoom.set(zoom.adjust(stage, size, target, at));
        self.invalidate_gallery_stage();
        self.invalidate_gallery_controls();
        self.gallery_event_notify(0x800e, Some(Original));
    }
    unsafe fn gallery_pan(&self, dx: i32, dy: i32) {
        let v = &self.gallery;
        let Some(size) = v.photo.borrow().dimensions() else {
            return;
        };
        let stage = px(geometry(v.win.get()), v.layout.get().stage);
        let old = v.zoom.get();
        let new = old.shift(stage, size, (dx, dy));
        if old.pan != new.pan {
            v.zoom.set(new);
            self.invalidate_gallery_stage();
        }
    }
    unsafe fn gallery_caption_scroll(&self, lines: i32) {
        let v = &self.gallery;
        let l = v.layout.get();
        let dy = geometry(v.win.get()).s(l.line_height);
        let y = v
            .scroll
            .get()
            .saturating_add(lines.saturating_mul(dy))
            .clamp(0, v.maximum.get());
        if v.scroll.replace(y) != y {
            InvalidateRect(v.win.get(), &px(geometry(v.win.get()), l.panel), 0);
            self.gallery_event_notify(0x800a, Some(Up));
            self.gallery_event_notify(0x800a, Some(Down));
        }
    }
    unsafe fn gallery_execute(&self, c: Command, anchor: Option<(i32, i32)>) {
        let v = &self.gallery;
        if !self.gallery_enabled(c) {
            return;
        }
        match c {
            Close => self.close_from_gallery(true),
            Previous | Next => self.move_gallery(if c == Previous { -1 } else { 1 }),
            Sound => self.toggle_gallery_sound(),
            Play => {
                if v.gif.borrow().is_some() {
                    if let Some(p) = v.gif.borrow_mut().as_mut() {
                        p.toggle();
                    }
                    self.gallery_arm_gif();
                    self.invalidate_gallery_stage();
                } else if let Some(p) = v.player.borrow().as_ref() {
                    p.toggle();
                    v.transport.invalidate_sample();
                    v.started.set(None);
                }
                self.invalidate_gallery_controls();
                self.gallery_event_notify(0x800a, Some(Play));
            }
            Position | Volume => {
                if let Some((x, _)) = anchor {
                    self.start_scrub(c, x);
                }
            }
            Caption => {
                v.expanded.set(!v.expanded.get());
                v.scroll.set(0);
                if let Some(msg) = self.gallery_message() {
                    self.layout_gallery(&msg);
                }
                self.gallery_event_notify(0x8004, None);
                self.gallery_event_notify(0x800a, Some(Caption));
            }
            Up | Down => self.gallery_caption_scroll(if c == Up { -3 } else { 3 }),
            Minus | Plus | Original | Fit => self.gallery_zoom(c, anchor),
            Source => self.gallery_source(),
            Save => self.gallery_save(false),
            Retry => {
                if self.gallery.pages.borrow().is_draft() {
                    self.move_draft_preview(0);
                    return;
                }
                if let Some(msg) = self.gallery_message() {
                    self.attachment_action(&msg, Goal::View);
                }
            }
            Info => {}
        }
    }
    pub unsafe fn gallery_key(&self, h: HWND, key: u16) -> bool {
        let v = &self.gallery;
        if h.is_null()
            || v.win.get().is_null()
            || (h != v.win.get() && h != v.video.get() && h != v.dim.get())
        {
            return false;
        }
        if self.busy.get() {
            return true;
        }
        if self.inspect_gallery(|_| ()).is_none() {
            self.gallery_reconcile();
            return true;
        }
        if v.transport.active().is_some() {
            if key == VK_ESCAPE {
                self.finish_scrub(None);
                self.gallery_hover(None);
            }
            return true;
        }
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        let shift = GetKeyState(VK_SHIFT as i32) < 0;
        let focus = v.focus.get();
        let slider = focus == Some(Position);
        let volume = focus == Some(Volume);
        let caption = v.expanded.get() && matches!(focus, Some(Caption | Up | Down));
        let image = v.photo.borrow().loaded();
        match key {
            VK_ESCAPE => self.close_from_gallery(true),
            VK_TAB => self.gallery_tab(shift),
            VK_S if ctrl => self.gallery_save(false),
            VK_C if ctrl => self.gallery_save(true),
            VK_RETURN | VK_SPACE if focus.is_some() && !slider && !volume => {
                self.gallery_execute(focus.unwrap(), None)
            }
            VK_SPACE | VK_K => self.gallery_execute(Play, None),
            VK_M => self.gallery_execute(Sound, None),
            VK_J | VK_L if !ctrl && self.gallery_enabled(Position) => {
                self.gallery_seek(None, if key == VK_J { -10. } else { 10. });
            }
            VK_OEM_PLUS | VK_ADD if image => self.gallery_zoom(Plus, None),
            VK_OEM_MINUS | VK_SUBTRACT if image => self.gallery_zoom(Minus, None),
            VK_0 | VK_NUMPAD0 if image => self.gallery_zoom(Fit, None),
            VK_1 | VK_NUMPAD1 if image => self.gallery_zoom(Original, None),
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END if caption => {
                let page = (v.layout.get().caption[3] / v.layout.get().line_height - 1).max(1);
                self.gallery_caption_scroll(match key {
                    VK_UP => -1,
                    VK_DOWN => 1,
                    VK_PRIOR => -page,
                    VK_NEXT => page,
                    VK_HOME => i32::MIN,
                    _ => i32::MAX,
                });
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN
                if image && (shift || key == VK_UP || key == VK_DOWN) =>
            {
                let step = geometry(v.win.get()).s(64);
                self.gallery_pan(
                    match key {
                        VK_LEFT => step,
                        VK_RIGHT => -step,
                        _ => 0,
                    },
                    match key {
                        VK_UP => step,
                        VK_DOWN => -step,
                        _ => 0,
                    },
                );
            }
            VK_HOME | VK_END if volume => {
                self.set_gallery_volume(if key == VK_HOME { 0 } else { 100 })
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if volume && !ctrl => {
                self.change_volume(if matches!(key, VK_LEFT | VK_DOWN) {
                    -1
                } else {
                    1
                })
            }
            VK_UP | VK_DOWN if !ctrl && !slider && self.gallery_enabled(Volume) => {
                self.change_volume(if key == VK_DOWN { -1 } else { 1 })
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if ctrl || slider => {
                let seek = if v.gif.borrow().is_some() { 1. } else { 5. };
                self.gallery_seek(
                    None,
                    if matches!(key, VK_LEFT | VK_DOWN) {
                        -seek
                    } else {
                        seek
                    },
                );
            }
            VK_HOME | VK_END if self.gallery_enabled(Position) => {
                self.gallery_seek(Some(if key == VK_HOME { 0. } else { 1. }), 0.)
            }
            VK_LEFT | VK_RIGHT => self.move_gallery(if key == VK_LEFT { -1 } else { 1 }),
            _ => {}
        }
        true
    }
    pub(super) unsafe fn gallery_cursor(&self, h: HWND) -> *const u16 {
        let v = &self.gallery;
        if v.drag.get().is_some() {
            return IDC_SIZEALL;
        }
        if v.transport.active().is_some() {
            return IDC_HAND;
        }
        let mut p: POINT = zeroed();
        if GetCursorPos(&mut p) == 0 || ScreenToClient(h, &mut p) == 0 {
            return IDC_ARROW;
        }
        match v.hit(self, h, geometry(h), p) {
            Hit::Pan => IDC_SIZEALL,
            Hit::Button(_) => IDC_HAND,
            _ => IDC_ARROW,
        }
    }
    unsafe fn gallery_hover(&self, next: Option<Command>) {
        let old = self.gallery.hover.replace(next);
        if old == next {
            return;
        }
        let v = &self.gallery;
        if next != Some(Position) && v.transport.hover.take().is_some() && !v.win.get().is_null() {
            InvalidateRect(
                v.win.get(),
                &px(geometry(v.win.get()), v.layout.get().value),
                0,
            );
        }
        if let Some(c) = old {
            self.invalidate_gallery_button(c);
        }
        if let Some(c) = next {
            self.invalidate_gallery_button(c);
        }
    }
    pub(super) unsafe fn gallery_mouse(&self, h: HWND, msg: u32, wp: usize, lp: isize) {
        let v = &self.gallery;
        if msg == WM_CAPTURECHANGED || msg == WM_CANCELMODE {
            if h == v.win.get() && v.transport.active().is_some() {
                self.finish_scrub(None);
                self.gallery_hover(None);
            }
            if v.drag.take().is_some() {
                if GetCapture() == h {
                    ReleaseCapture();
                }
                self.invalidate_gallery_stage();
            }
            return;
        }
        if msg == WM_LBUTTONUP && v.drag.take().is_some() {
            if GetCapture() == h {
                ReleaseCapture();
            }
            self.invalidate_gallery_stage();
            return;
        }
        if self.busy.get() || v.win.get().is_null() {
            return;
        }
        if msg == WM_MOUSELEAVE {
            self.gallery_hover(None);
            return;
        }
        let mut pt = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        let g = geometry(v.win.get());
        if v.transport.active().is_some() {
            if h == v.win.get() {
                if msg == WM_LBUTTONUP {
                    self.finish_scrub(Some(pt.x));
                    self.gallery_hover(None);
                } else if msg == WM_MOUSEMOVE {
                    if self.inspect_gallery(|_| ()).is_none() {
                        self.gallery_reconcile();
                    } else {
                        self.scrub_to(pt.x);
                    }
                }
            }
            return;
        }
        if msg == WM_MOUSEMOVE {
            if let Some((x, y)) = v.drag.get() {
                self.gallery_pan(pt.x - x, pt.y - y);
                v.drag.set(Some((pt.x, pt.y)));
                return;
            }
            let hovered = match v.hit(self, h, g, pt) {
                Hit::Button(c) if h == v.win.get() => Some(c),
                _ => None,
            };
            if hovered == Some(Position) {
                let l = v.layout.get();
                let ratio = l.ratio(Position, g, pt.x);
                if v.transport.hover.replace(Some(ratio)) != Some(ratio) {
                    self.invalidate_gallery_button(Position);
                    InvalidateRect(h, &px(g, l.value), 0);
                }
            }
            if hovered.is_some() && v.hover.get().is_none() {
                let mut event = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut event);
            }
            self.gallery_hover(hovered);
            return;
        }
        if self.inspect_gallery(|_| ()).is_none() {
            self.gallery_reconcile();
            return;
        }
        if msg == WM_MOUSEWHEEL {
            if v.drag.get().is_some() {
                return;
            }
            let ctrl = (wp & 8) != 0 || GetKeyState(VK_CONTROL as i32) < 0;
            let (last, remainder) = v.wheel.get();
            let delta = ((wp >> 16) as i16 as i32) + if ctrl == last { remainder } else { 0 };
            v.wheel.set((ctrl, delta % 120));
            let steps = delta / 120;
            if steps == 0 {
                return;
            }
            ScreenToClient(v.win.get(), &mut pt);
            let l = v.layout.get();
            let (x, y) = (g.hit_unit(pt.x), g.hit_unit(pt.y));
            let hit = l.at(x, y);
            let over_controls =
                contains(l.panel, x, y) && (!l.visible(Caption) || y < l.r(Caption)[1]);
            if hit == Some(Position) {
                if self.gallery_enabled(Position) {
                    self.gallery_seek(
                        None,
                        f64::from(steps) * if v.gif.borrow().is_some() { 1. } else { 5. },
                    );
                }
            } else if l.visible(Volume) && (over_controls || contains(v.bounds.get(), x, y)) {
                self.change_volume(steps);
            } else if ctrl {
                if v.photo.borrow().loaded() {
                    self.gallery_zoom(if steps > 0 { Plus } else { Minus }, Some((pt.x, pt.y)));
                }
            } else if v.expanded.get()
                && contains(v.layout.get().panel, g.hit_unit(pt.x), g.hit_unit(pt.y))
            {
                self.gallery_caption_scroll(-3 * steps);
            } else {
                self.move_gallery(if steps > 0 { -1 } else { 1 });
            }
            return;
        }
        if msg != WM_LBUTTONDOWN {
            return;
        }
        if let Some(c) = v.focus.take() {
            self.invalidate_gallery_button(c);
        }
        match v.hit(self, h, g, pt) {
            Hit::Button(c) => self.gallery_execute(c, Some((pt.x, pt.y))),
            Hit::Pan => {
                SetCapture(h);
                if GetCapture() == h {
                    v.drag.set(Some((pt.x, pt.y)));
                }
            }
            Hit::Backdrop => self.close_from_gallery(true),
            Hit::Idle => {}
        }
    }
}
