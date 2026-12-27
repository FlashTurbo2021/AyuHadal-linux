//! Two owned popups: a dim backdrop and a clipped opaque native media surface.
//! No screenshots or copies of other windows are needed.
use super::*;
use crate::{dialogs::Message, media::Attachment, player::Player, transfers::Goal};
const READY: u32 = WM_APP + 185;
mod controls;
mod draft;
mod layout;
mod pages;
mod paint;
#[cfg(test)]
mod tests;
mod transport;
pub(crate) use layout::Command;
use layout::{contains, px, Layout, Zoom, ORDER};
use pages::Pages;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use Command::*;
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(p: *mut std::ffi::c_void, mode: u32) -> i32;
    fn CoUninitialize();
}
#[derive(Default)]
pub struct Gallery {
    dim: Cell<HWND>,
    win: Cell<HWND>,
    video: Cell<HWND>,
    pub file: Cell<i64>,
    identity: RefCell<Option<(i64, i64, String, bool, bool, u64)>>,
    pub audio: RefCell<crate::audio_ui::Inline>,
    pub voice_rate: Cell<crate::audio_speed::Rate>,
    pub voice_chain: Cell<bool>,
    player: RefCell<Option<Player>>,
    gif: RefCell<Option<crate::gif_player::GifPlayer>>,
    com: Cell<bool>,
    muted: Cell<bool>,
    unopened_note: Cell<Option<(i64, i64)>>,
    transport: transport::Transport,
    error: RefCell<String>,
    original: RefCell<Option<String>>,
    fallback: RefCell<Option<crate::tgs::codec::PlaybackJob>>,
    converted: RefCell<Option<std::sync::Arc<crate::paste::Temporary>>>,
    fallback_tried: Cell<bool>,
    started: Cell<Option<std::time::Instant>>,
    bounds: Cell<[i32; 4]>,
    pages: RefCell<Pages>,
    generation: Cell<u64>,
    status: RefCell<String>,
    layout: Cell<Layout>,
    photo: RefCell<pictures::GalleryImage>,
    zoom: Cell<Zoom>,
    drag: Cell<Option<(i32, i32)>>,
    wheel: Cell<(bool, i32)>,
    focus: Cell<Option<Command>>,
    hover: Cell<Option<Command>>,
    caption: RefCell<paint::CaptionText>,
    expanded: Cell<bool>,
    scroll: Cell<i32>,
    maximum: Cell<i32>,
    backing: RefCell<BackBuffer>,
    position: Cell<Option<(bool, i64)>>,
    screen_status: RefCell<String>,
    announce_status: Cell<bool>,
    thumbnail_pending: Cell<bool>,
}
impl Gallery {
    pub fn owner(&self, parent: HWND) -> HWND {
        if self.win.get().is_null() {
            parent
        } else {
            self.win.get()
        }
    }
    pub unsafe fn repaint(&self) {
        let h = self.win.get();
        if !h.is_null() {
            InvalidateRect(h, null(), 0);
        }
    }
    pub unsafe fn ready(&self) {
        if !self.win.get().is_null() {
            PostMessageW(self.win.get(), READY, 0, 0);
        }
    }
    pub(crate) unsafe fn thumbnail_ready(&self) {
        let h = self.win.get();
        if !h.is_null() && self.thumbnail_pending.replace(false) {
            InvalidateRect(h, &px(geometry(h), self.layout.get().stage), 0);
        }
    }
    unsafe fn close_video(&self) {
        self.clear_scrub();
        self.transport.reset_clock();
        self.player.take();
        self.converted.take();
        self.started.set(None);
        let child = self.video.replace(null_mut());
        if !child.is_null() {
            DestroyWindow(child);
        }
        if self.com.replace(false) {
            CoUninitialize();
        }
    }
    unsafe fn stop(&self) {
        if !self.win.get().is_null() {
            KillTimer(self.win.get(), crate::timer_ids::GALLERY);
        }
        if !self.dim.get().is_null() {
            KillTimer(self.dim.get(), crate::timer_ids::GALLERY);
        }
        self.thumbnail_pending.set(false);
        self.unopened_note.set(None);
        self.gif.take();
        self.fallback.take();
        self.close_video();
        self.transport.resume.set(None);
        self.transport.duration_hint.set(0.);
        self.original.take();
        self.fallback_tried.set(false);
        self.error.borrow_mut().clear();
        self.status.borrow_mut().clear();
        self.screen_status.borrow_mut().clear();
        self.announce_status.set(false);
        self.photo.take();
        self.zoom.set(Zoom::default());
        self.caption.take();
        self.expanded.set(false);
        self.scroll.set(0);
        self.maximum.set(0);
        self.focus.set(None);
        self.hover.set(None);
        self.position.set(None);
        if self.drag.take().is_some() && GetCapture() == self.win.get() {
            ReleaseCapture();
        }
        self.wheel.set((false, 0));
    }
}
fn video_bounds(stage: [i32; 4], media: &Attachment) -> [i32; 4] {
    let [x, y, w, h] = stage;
    let (a, b) = if media.kind == "video_note" {
        (1., 1.)
    } else if media.width > 0 && media.height > 0 {
        (media.width as f64, media.height as f64)
    } else {
        (16., 9.)
    };
    let scale = (w as f64 / a).min(h as f64 / b);
    let (cw, ch) = (
        ((a * scale).round() as i32).max(1),
        ((b * scale).round() as i32).max(1),
    );
    [x + (w - cw) / 2, y + (h - ch) / 2, cw, ch]
}
// DPI rounding can turn a logical square into a one-pixel ellipse. The child
// and its window region must use exactly the same physical dimensions.
fn video_rect(g: Geo, bounds: [i32; 4], round: bool) -> RECT {
    let mut r = px(g, bounds);
    if round {
        let d = (r.right - r.left).min(r.bottom - r.top).max(1);
        r.right = r.left + d;
        r.bottom = r.top + d;
    }
    r
}
unsafe fn clip_video_note(window: HWND, rect: RECT) -> bool {
    let region = CreateEllipticRgn(0, 0, rect.right - rect.left, rect.bottom - rect.top);
    if region.is_null() {
        return false;
    }
    if SetWindowRgn(window, region, 1) == 0 {
        DeleteObject(region);
        return false;
    }
    // USER owns the region until the next resize or DestroyWindow.
    true
}
fn timestamp(t: f64) -> String {
    let secs = t as u64;
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}
unsafe fn geometry(h: HWND) -> Geo {
    let r = client(h);
    Geo::from_pixels(r.right, r.bottom, GetDpiForWindow(h).max(96) as i32)
}
impl App {
    pub unsafe fn hide_gallery(&self) {
        let v = &self.gallery;
        let old = v.file.replace(0);
        v.identity.take();
        v.pages.take();
        if old != 0 {
            self.forget_view(old);
        }
        v.stop();
        let top = v.win.replace(null_mut());
        let back = v.dim.replace(null_mut());
        if !top.is_null() {
            DestroyWindow(top);
        }
        if !back.is_null() {
            DestroyWindow(back);
        }
        v.backing.borrow_mut().release();
    }
    unsafe fn create_gallery(&self) -> bool {
        let v = &self.gallery;
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
        {
            return false;
        }
        let r = info.rcMonitor;
        let class = w!("Hadal.Media");
        let inst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: inst,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return false;
        }
        let make = |owner, ex| {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | ex,
                class,
                w!("Просмотр медиа в Hadal"),
                WS_POPUP | WS_CLIPCHILDREN,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                owner,
                null_mut(),
                inst,
                null(),
            )
        };
        let dim = make(self.hwnd, WS_EX_LAYERED | WS_EX_NOACTIVATE);
        if dim.is_null() {
            return false;
        }
        v.dim.set(dim);
        SetWindowLongPtrW(dim, GWLP_USERDATA, self as *const _ as isize);
        SetLayeredWindowAttributes(
            dim,
            0,
            if crate::visual_system::high_contrast() {
                255
            } else {
                246
            },
            LWA_ALPHA,
        );
        let h = make(dim, 0);
        if h.is_null() {
            self.hide_gallery();
            return false;
        }
        v.win.set(h);
        SetWindowLongPtrW(h, GWLP_USERDATA, self as *const _ as isize);
        true
    }
    pub unsafe fn show_gallery(&self, msg: &Message, media: &Attachment) -> bool {
        if self.locked.get() || self.model.borrow().stream || !self.open_pages(msg) {
            return false;
        }
        self.present_gallery(msg, media)
    }
    /// The caller has released its inline player borrow. Keep the same scope,
    /// transfer and rights checks as opening any attachment from history.
    pub(crate) unsafe fn open_video_note_gallery(&self, msg: &Message, position: f64) -> bool {
        let v = &self.gallery;
        if self.locked.get() || !v.win.get().is_null() {
            return false;
        }
        let Some(media) = msg.attachment.as_ref().filter(|a| a.kind == "video_note") else {
            return false;
        };
        // The inline session can outlive an edit to the history row.
        let current = {
            let m = self.model.borrow();
            if m.stream || m.current_id().unwrap_or_default() != msg.chat_id {
                return false;
            }
            let Some(row) = m.row(msg.id) else {
                return false;
            };
            if row.data.chat_id != msg.chat_id
                || !row
                    .data
                    .attachment
                    .as_ref()
                    .is_some_and(|a| a.kind == "video_note" && a.file.id == media.file.id)
            {
                return false;
            }
            row.data.clone()
        };
        self.attachment_action(&current, Goal::View);
        if self.inspect_gallery(|opened| (opened.chat_id, opened.id) == (msg.chat_id, msg.id))
            != Some(true)
        {
            return false;
        }
        // Goal::View posts READY. Seek only once MF reports a usable duration.
        v.transport
            .resume
            .set((position.is_finite() && position > 0.).then_some(position));
        true
    }
    unsafe fn present_gallery(&self, msg: &Message, media: &Attachment) -> bool {
        let v = &self.gallery;
        if v.win.get().is_null() && !self.create_gallery() {
            v.pages.take();
            self.alert("Не удалось открыть просмотр.");
            return false;
        }
        let old = v.file.replace(media.file.id);
        if old != 0 && old != media.file.id {
            self.forget_view(old);
        }
        let nav = v.focus.get().filter(|c| matches!(c, Previous | Next));
        v.stop();
        if matches!(media.kind.as_str(), "video" | "video_note") {
            v.transport
                .duration_hint
                .set(f64::from(media.duration.max(0)));
            if media.kind == "video_note"
                && !v.pages.borrow().is_draft()
                && !self.inline_note_opened(msg)
            {
                v.unopened_note.set(Some((msg.chat_id, msg.id)));
            }
            self.audio_stop();
        }
        let private = self.model.borrow().selected().is_some_and(|c| c.private);
        v.identity.replace((!v.pages.borrow().is_draft()).then(|| {
            (
                msg.chat_id,
                msg.id,
                media.kind.clone(),
                msg.protected,
                private,
                self.transfer_revision(msg.chat_id, msg.id),
            )
        }));
        v.generation.set(v.generation.get().wrapping_add(1));
        v.caption
            .replace(paint::CaptionText::new(&media.caption, &msg.format));
        self.ui.borrow_mut().zoom = Some(msg.id);
        self.sync_motion();
        self.input_visible();
        let h = v.win.get();
        self.layout_gallery(msg);
        if IsWindowVisible(self.hwnd) != 0 {
            ShowWindow(v.dim.get(), SW_SHOWNA);
            ShowWindow(h, SW_SHOW);
            SetFocus(h);
        }
        v.repaint();
        self.gallery_event_notify(0x8004, None);
        if let Some(command) = nav.filter(|&command| self.gallery_enabled(command)) {
            self.gallery_access(command, false);
        }
        true
    }
    unsafe fn close_from_gallery(&self, restore: bool) {
        let Some(id) = self.ui.borrow().zoom else {
            return;
        };
        let origin = self.gallery.pages.borrow().origin;
        let draft = self.gallery.pages.borrow().is_draft();
        let allowed = self.gallery_message().is_some();
        let restore_id = if origin != 0 { origin } else { id };
        self.ui.borrow_mut().zoom = None;
        self.hide_gallery();
        self.refresh_ui();
        if draft {
            if allowed && restore && self.show_editor() {
                SetFocus(self.editor);
            }
            return;
        }
        self.viewed();
        if allowed && restore {
            crate::accessibility::restore_gallery_focus(self, restore_id);
        }
    }
    pub(crate) unsafe fn gallery_reconcile(&self) {
        if self.gallery.win.get().is_null() {
            return;
        }
        if let Some(export) = self.inspect_gallery(|m| self.gallery_export(m)) {
            self.refresh_gallery_index();
            let v = &self.gallery;
            if v.layout.get().visible(Save) != export {
                if let Some(msg) = self.gallery_message() {
                    if v.focus.get() == Some(Save) {
                        v.focus.set(None);
                    }
                    if v.hover.get() == Some(Save) {
                        v.hover.set(None);
                    }
                    self.layout_gallery(&msg);
                    self.gallery_event_notify(0x8004, None);
                }
            }
            return;
        }
        self.revoke_gallery();
    }
    unsafe fn revoke_gallery(&self) {
        if self.gallery.win.get().is_null() {
            return;
        }
        let file = self.gallery.file.get();
        self.ui.borrow_mut().zoom = None;
        self.gallery.stop();
        ShowWindow(self.gallery.win.get(), SW_HIDE);
        ShowWindow(self.gallery.dim.get(), SW_HIDE);
        if file != 0 {
            self.cancel_gallery_view(file);
        }
        self.hide_gallery();
        self.refresh_ui();
    }
    fn gallery_message(&self) -> Option<Message> {
        self.inspect_gallery(Clone::clone)
    }
    fn inspect_gallery<R>(&self, inspect: impl FnOnce(&Message) -> R) -> Option<R> {
        let v = &self.gallery;
        let id = self.ui.try_borrow().ok()?.zoom?;
        let m = self.model.try_borrow().ok()?;
        let c = m.selected()?;
        let pages = v.pages.try_borrow().ok()?;
        if self.locked.get()
            || m.stream
            || v.win.get().is_null()
            || !pages.scope.as_ref()?.valid(&m, c)
            || self.files.try_borrow().is_err()
        {
            return None;
        }
        let msg = pages.row(c, id)?;
        let media = msg.attachment.as_deref()?;
        if let Some(preview) = pages.draft.as_deref() {
            let ui = self.ui.try_borrow().ok()?;
            if id != 0
                || v.file.get() != 0
                || !preview.valid(&m, &ui.uploads)
                || self
                    .resume
                    .try_borrow()
                    .ok()?
                    .dev_archive
                    .policy
                    .view_denied(msg.chat_id)
            {
                return None;
            }
            return Some(inspect(msg));
        }
        if !self.available_media(msg, c)
            || self
                .resume
                .try_borrow()
                .ok()?
                .dev_archive
                .policy
                .view_denied(msg.chat_id)
            || media.file.id != v.file.get()
        {
            return None;
        }
        let identity = v.identity.try_borrow().ok()?;
        let (chat, mid, kind, protected, private, revision) = identity.as_ref()?;
        if (*chat, *mid, kind.as_str(), *protected, *private, *revision)
            != (
                msg.chat_id,
                msg.id,
                media.kind.as_str(),
                msg.protected,
                c.private,
                self.transfer_revision(msg.chat_id, msg.id),
            )
        {
            return None;
        }
        Some(inspect(msg))
    }
    unsafe fn layout_gallery(&self, msg: &Message) {
        let v = &self.gallery;
        let Some(media) = msg.attachment.as_deref() else {
            return;
        };
        let h = v.win.get();
        if h.is_null() {
            return;
        }
        let g = geometry(h);
        let silent = media.kind == "animation" || media.sticker_webm;
        let error = v.photo.borrow().error().is_some()
            || !v.error.borrow().is_empty() && v.fallback.borrow().is_none();
        let save = self.gallery_export(msg);
        let source =
            !v.pages.borrow().is_draft() && !msg.pending && !msg.failed && !msg.local_deleted;
        let mut l = Layout::new(
            g,
            media.is_video(),
            silent,
            !v.caption.borrow().full.is_empty(),
            v.expanded.get(),
            save,
            source,
            error,
            error,
            crate::visual_system::text_scale(),
        );
        // Keyboard and MSAA queries may precede the next WM_PAINT.
        let maximum = if v.expanded.get() {
            v.caption
                .borrow_mut()
                .prepare(h, &self.fonts.borrow(), g, &mut l)
        } else {
            0
        };
        v.maximum.set(maximum);
        v.scroll.set(v.scroll.get().clamp(0, maximum));
        v.layout.set(l);
        v.bounds.set(video_bounds(l.stage, media));
        if !v.video.get().is_null() {
            let round = media.kind == "video_note";
            let r = video_rect(g, v.bounds.get(), round);
            SetWindowPos(
                v.video.get(),
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if round && !clip_video_note(v.video.get(), r) {
                v.close_video();
                v.error
                    .replace("Не удалось отобразить видеосообщение.".into());
                KillTimer(h, crate::timer_ids::GALLERY);
                self.layout_gallery(msg);
                return;
            } else if let Some(player) = v.player.borrow().as_ref() {
                player.update();
            }
        }
        let region = CreateRectRgn(0, 0, 0, 0);
        if !region.is_null() {
            let add = |r: [i32; 4], radius: i32| {
                let b = px(g, r);
                let extra = if radius == 0 {
                    CreateRectRgnIndirect(&b)
                } else {
                    CreateRoundRectRgn(
                        b.left,
                        b.top,
                        b.right + 1,
                        b.bottom + 1,
                        g.s(radius * 2),
                        g.s(radius * 2),
                    )
                };
                if !extra.is_null() {
                    CombineRgn(region, region, extra, RGN_OR);
                    DeleteObject(extra);
                }
            };
            add(l.stage, 0);
            add([0, 0, g.w + 2, 68], 0);
            add(l.r(Previous), 24);
            add(l.r(Next), 24);
            add(l.panel, 20);
            if SetWindowRgn(h, region, 1) == 0 {
                DeleteObject(region);
            }
        }
        v.repaint();
    }
    fn ordinary_gallery(&self, msg: &Message) -> bool {
        if self.gallery.win.get().is_null()
            || self.ui.borrow().zoom != Some(msg.id)
            || self.locked.get()
            || msg.protected
            || msg.restricted
            || msg.pending
            || msg.failed
            || !msg.archive_safe
            || self.resume.borrow().dev_archive.policy.denied(msg.chat_id)
        {
            return false;
        }
        let m = self.model.borrow();
        m.current_id() == Some(msg.chat_id)
            && !m.stream
            && m.selected()
                .is_some_and(|c| !c.private && c.real.as_ref().is_some_and(|d| d.kind != "secret"))
            && msg
                .attachment
                .as_ref()
                .is_some_and(|a| a.is_video() && !self.files.borrow().secret_excluded(a.file.id))
            && self.media_visible(msg)
    }
    unsafe fn open_gallery_player(&self, path: &str) -> Result<(), String> {
        let Some(round) = self.inspect_gallery(|msg| {
            msg.attachment
                .as_ref()
                .is_some_and(|a| a.kind == "video_note")
        }) else {
            return Err("Доступ к медиа изменился.".into());
        };
        let v = &self.gallery;
        let expected = v.identity.borrow().clone();
        let expected_file = v.file.get();
        v.close_video();
        let h = v.win.get();
        if h.is_null() {
            return Err("Окно просмотра закрыто.".into());
        }
        let b = video_rect(geometry(h), v.bounds.get(), round);
        let child = CreateWindowExW(
            0,
            w!("Hadal.Media"),
            null(),
            WS_CHILD,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            h,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if child.is_null() {
            return Err("Не удалось создать окно видео".into());
        }
        SetWindowLongPtrW(child, GWLP_USERDATA, self as *const _ as isize);
        v.video.set(child);
        if round && !clip_video_note(child, b) {
            v.close_video();
            return Err("Не удалось отобразить видеосообщение.".into());
        }
        v.com.set(CoInitializeEx(null_mut(), 2) >= 0);
        match Player::open(child, std::path::Path::new(path)) {
            Ok(p) => {
                if v.video.get() != child
                    || v.win.get() != h
                    || v.file.get() != expected_file
                    || *v.identity.borrow() != expected
                    || self.gallery_message().is_none()
                {
                    drop(p);
                    if v.video.get() == child
                        && v.win.get() == h
                        && *v.identity.borrow() == expected
                    {
                        v.close_video();
                    }
                    return Err("Доступ к медиа или окно просмотра изменились.".into());
                }
                v.init_sound(&p);
                v.player.replace(Some(p));
                v.started.set(Some(std::time::Instant::now()));
                v.error.borrow_mut().clear();
                ShowWindow(child, SW_SHOWNA);
                v.arm_video(40);
                Ok(())
            }
            Err(e) => {
                if v.video.get() == child && v.win.get() == h && *v.identity.borrow() == expected {
                    v.close_video();
                }
                Err(e)
            }
        }
    }
    unsafe fn gallery_fallback(&self, ordinary: bool, why: String) {
        let v = &self.gallery;
        if !ordinary || v.fallback_tried.replace(true) {
            v.error.replace(why);
            return;
        }
        let Some(path) = v.original.borrow().clone() else {
            v.error.replace(why);
            return;
        };
        v.close_video();
        match crate::tgs::codec::PlaybackJob::start(path, true, ordinary) {
            Ok(job) => {
                v.fallback.replace(Some(job));
                v.error
                    .replace("Подготовка нативного воспроизведения…".into());
                SetTimer(v.win.get(), crate::timer_ids::GALLERY, 200, None);
            }
            Err(e) => {
                v.error.replace(e);
            }
        }
        v.repaint();
    }
    unsafe fn media_ready(&self) {
        let v = &self.gallery;
        if v.pages.borrow().is_draft() {
            return;
        }
        v.repaint();
        let Some(msg) = self.gallery_message() else {
            return;
        };
        let identity = v.identity.borrow().clone();
        let Some(media) = msg.attachment.as_ref() else {
            return;
        };
        if !media.is_video() {
            let h = v.win.get();
            let path = self.files.borrow().latest(&media.file).path.clone();
            v.photo
                .borrow_mut()
                .open(h, &path, px(geometry(h), v.layout.get().stage));
            return;
        }
        if !v.video.get().is_null() || v.gif.borrow().is_some() || v.original.borrow().is_some() {
            return;
        }
        let path = self.files.borrow().latest(&media.file).path.clone();
        if path.is_empty() {
            return;
        }
        v.original.replace(Some(path.clone()));
        if media.kind == "animation" && crate::gif_player::is_gif(&path) {
            match crate::gif_player::GifPlayer::open(
                &path,
                crate::visual_system::motion_enabled(self.preferences.get().effective_motion()),
            ) {
                Ok(player) => {
                    v.gif.replace(Some(player));
                    self.gallery_arm_gif();
                }
                Err(e) => {
                    v.error.replace(e);
                    v.repaint();
                }
            }
            self.layout_gallery(&msg);
            self.gallery_event_notify(0x8004, None);
            return;
        }
        if let Err(err) = self.open_gallery_player(&path) {
            if *v.identity.borrow() == identity && self.gallery_message().is_some() {
                self.gallery_fallback(self.ordinary_gallery(&msg), err);
            }
        }
        if *v.identity.borrow() == identity {
            self.layout_gallery(&msg);
            self.gallery_event_notify(0x8004, None);
        }
    }
    unsafe fn gallery_playback_tick(&self) {
        let v = &self.gallery;
        if self.files.borrow().secret_excluded(v.file.get()) {
            self.dismiss();
            return;
        }
        let converted = v.fallback.borrow().is_some() || v.converted.borrow().is_some();
        let Some(allowed) = self.inspect_gallery(|msg| !converted || self.ordinary_gallery(msg))
        else {
            self.gallery_reconcile();
            return;
        };
        if !allowed {
            v.fallback.take();
            v.close_video();
            v.error.replace("Доступ к медиа изменился.".into());
            KillTimer(v.win.get(), crate::timer_ids::GALLERY);
            v.repaint();
            return;
        }
        let result = v.fallback.borrow().as_ref().and_then(|job| job.poll());
        if let Some(result) = result {
            v.fallback.take();
            match result {
                Ok(file) => {
                    let path = file.0.to_str().unwrap_or_default().to_owned();
                    let identity = v.identity.borrow().clone();
                    match self.open_gallery_player(&path) {
                        Ok(()) => {
                            v.converted.replace(Some(file));
                        }
                        Err(e) => {
                            if *v.identity.borrow() == identity {
                                v.error.replace(e);
                            }
                        }
                    }
                }
                Err(e) => {
                    v.error.replace(e);
                }
            }
            v.repaint();
        }
        let failed = v.player.borrow().as_ref().is_some_and(|p| {
            let (now, len) = p.time();
            let playing = p.playing();
            if len > 0. && len.is_finite() {
                v.finish_resume(p, len);
            } else if playing && now >= 1. {
                // A durationless stream cannot be positioned reliably.
                v.finish_resume(p, 0.);
            }
            if playing && now > 0. {
                if let Some((chat, id)) = v.unopened_note.take() {
                    self.note_opened(chat, id);
                }
            }
            self.video_frame(playing, now, len);
            if playing || now > 0. && len > 0. {
                v.started.set(None);
                false
            } else {
                v.started
                    .get()
                    .is_some_and(|t| t.elapsed() > std::time::Duration::from_secs(8))
            }
        });
        if failed {
            v.close_video();
            let ordinary = self
                .inspect_gallery(|msg| self.ordinary_gallery(msg))
                .unwrap_or(false);
            self.gallery_fallback(ordinary, "Windows не поддерживает видеокодек.".into());
            v.repaint();
        }
        if v.player.borrow().is_none() && v.fallback.borrow().is_none() {
            KillTimer(v.win.get(), crate::timer_ids::GALLERY);
        }
    }
}
unsafe extern "system" fn window(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(h, GWLP_USERDATA) as *const App;
    if raw.is_null() {
        return DefWindowProcW(h, msg, wp, lp);
    }
    let a = &*raw;
    let v = &a.gallery;
    let main = v.win.get();
    match msg {
        WM_GETOBJECT if h == main => {
            return crate::accessibility::gallery_object(a, h, wp, lp)
                .unwrap_or_else(|| DefWindowProcW(h, msg, wp, lp));
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if h == v.dim.get() {
                SetDCBrushColor(dc, rgb(view::theme().wall));
                FillRect(dc, &ps.rcPaint, GetStockObject(DC_BRUSH));
            } else if h == v.video.get() {
                if let Some(p) = v.player.borrow().as_ref() {
                    p.update();
                }
            } else if h == main {
                let g = geometry(h);
                if let Ok(mut backing) = v.backing.try_borrow_mut() {
                    backing.paint(dc, ps.rcPaint, |dc| {
                        a.draw_gallery(&Pen {
                            dc,
                            g,
                            fonts: &a.fonts.borrow(),
                            underlay: None,
                        })
                    });
                }
            }
            EndPaint(h, &ps);
            if h == main {
                a.gallery_notify_changes();
            }
        }
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE
        | WM_MOUSEWHEEL | WM_MOUSELEAVE => a.gallery_mouse(h, msg, wp, lp),
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
            SetCursor(LoadCursorW(null_mut(), a.gallery_cursor(h)));
            return 1;
        }
        READY if h == main => a.media_ready(),
        pictures::READY if h == main => {
            if let Some(msg) = a.gallery_message() {
                let changed = v.photo.borrow_mut().drain();
                if changed {
                    if v.photo.borrow().error().is_some() {
                        a.layout_gallery(&msg);
                    } else {
                        a.invalidate_gallery_stage();
                    }
                    a.gallery_event_notify(0x800a, None);
                }
            } else {
                a.gallery_reconcile();
            }
        }
        WM_TIMER if h == v.dim.get() && wp == crate::timer_ids::GALLERY => {
            a.gallery_deadline();
        }
        WM_TIMER if h == main && wp == crate::timer_ids::GALLERY => {
            if v.gif.borrow().is_some() {
                if v.transport.active() == Some(Position) {
                    return 0;
                }
                if a.inspect_gallery(|_| ()).is_none() {
                    a.gallery_reconcile();
                    return 0;
                }
                let changed = v.gif.borrow_mut().as_mut().is_some_and(|p| p.tick());
                a.gallery_arm_gif();
                if changed {
                    InvalidateRect(h, &px(geometry(h), v.bounds.get()), 0);
                    a.invalidate_gallery_controls();
                }
                return 0;
            }
            let retry = v.layout.get().visible(Retry);
            a.gallery_playback_tick();
            let error = !v.error.borrow().is_empty() && v.fallback.borrow().is_none();
            if retry != error {
                if let Some(msg) = a.gallery_message() {
                    a.layout_gallery(&msg);
                }
            }
        }
        WM_SIZE | WM_DPICHANGED if h == main => {
            if let Some(msg) = a.gallery_message() {
                a.layout_gallery(&msg);
            }
        }
        WM_CLOSE | WM_DISPLAYCHANGE => {
            if !a.busy.get() {
                a.close_from_gallery(true);
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            return DefWindowProcW(h, msg, wp, lp);
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    0
}

#[cfg(test)]
impl App {
    // Hidden test windows don't normally get WM_PAINT. Exercise the same
    // renderer before the first frame and again during playback.
    unsafe fn test_gallery_paint(&self) {
        tests::screenshot(self, "");
    }
    pub unsafe fn test_gallery(&self, video: std::path::PathBuf) {
        use serde_json::json;
        use std::time::{Duration, Instant};
        let h = self.gallery.win.get();
        assert_ne!(IsWindow(h), 0);
        self.test_gallery_paint();
        let mut caption = {
            let mut m = self.model.borrow_mut();
            let photo = m.chats[0]
                .recent
                .iter_mut()
                .find(|r| r.data.id == 10)
                .unwrap()
                .data
                .attachment
                .as_mut()
                .unwrap();
            std::mem::take(&mut photo.caption)
        };
        eprintln!("Paint photo with empty caption");
        self.test_gallery_paint();
        {
            let mut m = self.model.borrow_mut();
            let photo = m.chats[0]
                .recent
                .iter_mut()
                .find(|r| r.data.id == 10)
                .unwrap()
                .data
                .attachment
                .as_mut()
                .unwrap();
            std::mem::swap(&mut photo.caption, &mut caption);
        }
        let mut data=dialogs::message(&json!({"id":80,"chat_id":123,"can_be_saved":true,"content":{"@type":"messageVideo","video":{"width":1280,"height":720,"video":{"id":987,"local":{"is_downloading_completed":true,"path":video}}}}})).unwrap();
        data.chat_id = 0;
        self.model.borrow_mut().chats[0].recent.push(Line {
            data,
            time: "18:08".into(),
            body: "Видео".into(),
        });
        self.gallery_key(h, VK_RIGHT);
        assert_eq!(self.ui.borrow().zoom, Some(80));
        eprintln!("Paint video with empty caption before startup");
        self.test_gallery_paint();
        let start = Instant::now();
        loop {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if self
                .gallery
                .player
                .borrow()
                .as_ref()
                .is_some_and(|p| p.time().1 > 0. && p.playing())
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Failed video playback: {}",
                self.gallery.error.borrow()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
        self.test_gallery_paint();
        let child = self.gallery.video.get();
        assert_ne!(IsWindow(child), 0);
        self.gallery_key(h, VK_SPACE);
        self.gallery_key(h, VK_LEFT);
        assert_eq!(self.ui.borrow().zoom, Some(10));
        assert_eq!(IsWindow(child), 0);
        assert!(self.gallery.player.borrow().is_none());
        self.gallery_key(h, VK_ESCAPE);
        assert_eq!(IsWindow(h), 0);
        assert!(self.show_editor());
        self.model.borrow_mut().chats[0].recent.pop();
        let data = self.model.borrow().row(10).unwrap().data.clone();
        self.attachment_action(&data, Goal::View);
        eprintln!("Gallery photo -> MP4 playback -> photo -> Esc verified.");
    }
}
