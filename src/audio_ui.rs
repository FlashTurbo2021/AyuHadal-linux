//! One explicit inline audio session. No decoder or audio device opens during
//! history painting. Stops on chat/profile changes.
use super::*;
use crate::audio_speed::Rate;
use crate::tgs::codec::voice;
use crate::{dialogs::Message, media::Attachment, player::Player, transfers::Goal};
use std::time::{Duration, Instant};
pub const AUDIO_TIMER: usize = crate::timer_ids::AUDIO;
static SOUND_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(p: *mut std::ffi::c_void, mode: u32) -> i32;
    fn CoUninitialize();
}
#[derive(Default)]
pub struct Inline {
    requested: Option<(i64, i64)>,
    file: i64,
    revision: u64,
    profile: String,
    initially_ordinary: bool,
    emoji: bool,
    emoji_token: u64,
    emoji_pending: bool,
    emoji_owned: bool,
    emoji_since: Option<Instant>,
    player: Option<Player>,
    round: bool,
    video: Option<crate::clip_player::Clip>,
    drag: Option<([i32; 4], bool, bool)>,
    seek: Option<f64>,
    window: HWND,
    initialized: bool,
    started: Option<Instant>,
    error: String,
    original: Option<String>,
    fallback: Option<crate::tgs::codec::PlaybackJob<voice::Output>>,
    voice_pcm: Option<voice::Cache>,
    converted: Option<std::sync::Arc<crate::paste::Temporary>>,
    fallback_tried: bool,
    opened: bool,
    rate: Rate,
    wanted_rate: Rate,
    resume_seek: Option<(f64, bool)>,
    voice: bool,
}
impl Inline {
    unsafe fn close(&mut self) {
        self.video.take();
        self.fallback.take();
        self.player.take();
        self.converted.take();
        self.voice_pcm.take();
        if !self.window.is_null() {
            DestroyWindow(self.window);
            self.window = null_mut();
        }
        if self.initialized {
            CoUninitialize();
            self.initialized = false;
        }
        self.started = None;
    }
}
impl Inline {
    fn apply_seek(&mut self) {
        if self.drag.is_some() || self.fallback.is_some() {
            return;
        }
        let Some(ratio) = self.seek else { return };
        if let Some(video) = self.video.as_mut() {
            video.seek(ratio);
            self.seek = None;
        } else if let Some(p) = self.player.as_ref() {
            let (_, len) = p.time();
            if len > 0.0 {
                p.seek(ratio * len);
                self.seek = None;
            }
        }
    }
    unsafe fn open_player(
        &mut self,
        owner: HWND,
        open: impl FnOnce(HWND) -> Result<Player, String>,
    ) -> Result<(), String> {
        self.close();
        let child = CreateWindowExW(
            0,
            w!("STATIC"),
            null(),
            WS_CHILD,
            0,
            0,
            1,
            1,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if child.is_null() {
            return Err("Не удалось создать аудиоплеер".into());
        }
        self.window = child;
        self.initialized = CoInitializeEx(null_mut(), 2) >= 0;
        match open(child) {
            Ok(p) => {
                self.player = Some(p);
                self.started = Some(Instant::now());
                self.error.clear();
                Ok(())
            }
            Err(e) => {
                self.close();
                Err(e)
            }
        }
    }
    unsafe fn fallback(&mut self, ordinary: bool, why: String) {
        if self.fallback_tried || !ordinary {
            self.error = why;
            return;
        }
        self.fallback_tried = true;
        let Some(path) = self.original.clone() else {
            self.error = why;
            return;
        };
        self.close();
        let rate = if self.voice { self.wanted_rate } else { Rate::Normal };
        let job = voice::start(path, rate, ordinary, voice::Source::Disk);
        match job {
            Ok(job) => {
                self.fallback = Some(job);
                self.error.clear();
            }
            Err(e) => self.error = e,
        }
    }
}
impl Drop for Inline {
    fn drop(&mut self) {
        unsafe {
            self.close();
        }
    }
}
/// Shared file updates must continue through the rest of the transfer pipeline.
/// Explicit responses are owned by this session, but a stale token cannot
/// begin playback even if the returned file ID happens to match.
fn emoji_event_route(v: &serde_json::Value, pending: bool, token: u64) -> (bool, bool) {
    let op = v["@extra"]["op"].as_str().unwrap_or("");
    let shared = v["@type"] == "updateFile";
    if shared {
        return (pending, false);
    }
    match op {
        "emoji_sound_cancel" => (false, true),
        "emoji_sound" => (
            pending && v["@extra"]["token"].as_u64() == Some(token),
            true,
        ),
        _ => (false, false),
    }
}
#[cfg(test)]
mod emoji_event_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_exact_emoji_reply_is_consumed_and_shared_updates_propagate() {
        let update = json!({"@type":"updateFile","file":{"id":7}});
        assert_eq!(emoji_event_route(&update, true, 9), (true, false));
        assert_eq!(emoji_event_route(&update, false, 9), (false, false));
        let reply = json!({"@type":"file","id":7,"@extra":{"op":"emoji_sound","token":9}});
        assert_eq!(emoji_event_route(&reply, true, 9), (true, true));
        assert_eq!(emoji_event_route(&reply, true, 10), (false, true));
        assert_eq!(emoji_event_route(&reply, false, 9), (false, true));
        assert_eq!(
            emoji_event_route(
                &json!({"@type":"ok","@extra":{"op":"emoji_sound_cancel"}}),
                true,
                9
            ),
            (false, true)
        );
        assert_eq!(
            emoji_event_route(
                &json!({"@type":"file","id":7,"@extra":{"op":"attachment","token":9}}),
                true,
                9
            ),
            (false, false)
        );
    }
}
fn stamp(value: f64) -> String {
    let sec = value.clamp(0., 86400.) as u64;
    format!("{}:{:02}", sec / 60, sec % 60)
}
impl App {
    pub(crate) fn note_speed_available(&self, msg: &Message) -> bool {
        self.ordinary_audio(msg.chat_id, msg.id)
    }
    fn ordinary_audio(&self, chat: i64, id: i64) -> bool {
        if self.locked.get() {
            return false;
        }
        let m = self.model.borrow();
        m.current_id() == Some(chat)
            && !m.stream
            && m.selected()
                .is_some_and(|c| !c.private && c.real.as_ref().is_some_and(|d| d.kind != "secret"))
            && !self.resume.borrow().dev_archive.policy.denied(chat)
            && m.row(id).is_some_and(|r| {
                r.data.chat_id == chat
                    && !r.data.protected
                    && !r.data.restricted
                    && r.data.archive_safe
                    && r.data.attachment.as_ref().is_some_and(|a| {
                        a.inline_playable() && !self.files.borrow().secret_excluded(a.file.id)
                    })
                    && self.media_visible(&r.data)
            })
    }
    pub fn audio_requested(&self, chat: i64, id: i64) -> bool {
        self.gallery.audio.borrow().requested == Some((chat, id))
    }
    fn audio_valid(&self) -> bool {
        let s = self.gallery.audio.borrow();
        let Some((chat, id)) = s.requested else {
            return false;
        };
        if self.locked.get()
            || self.profile().map(|p| p.id).unwrap_or_default() != s.profile
            || self.transfer_revision(chat, id) != s.revision
            || (if s.initially_ordinary {
                self.resume.borrow().dev_archive.policy.denied(chat)
            } else {
                self.resume.borrow().dev_archive.policy.view_denied(chat)
            })
        {
            return false;
        }
        if s.emoji
            && (!self.preferences.get().emoji_sound
                || !crate::visual_system::motion_enabled(self.preferences.get().effective_motion()))
        {
            return false;
        }
        let m = self.model.borrow();
        m.current_id() == Some(chat)
            && !m.stream
            && m.row(id).is_some_and(|r| {
                r.data.chat_id == chat
                    && !r.data.restricted
                    && !r.data.local_deleted
                    && (!s.initially_ordinary || !r.data.protected && r.data.archive_safe)
                    && r.data.attachment.as_ref().is_some_and(|a| {
                        if s.emoji {
                            a.kind == "animated_emoji"
                                && a.emoji_sound.as_ref().is_some_and(|f| {
                                    f.id == s.file && !self.files.borrow().secret_excluded(f.id)
                                })
                        } else {
                            a.file.id == s.file
                                && a.inline_playable()
                                && s.voice == (a.kind == "voice")
                                && s.round == (a.kind == "video_note")
                                && !self.files.borrow().secret_excluded(a.file.id)
                        }
                    })
                    && self.media_visible(&r.data)
            })
    }
    pub(crate) unsafe fn audio_reconcile(&self) {
        if self.gallery.audio.borrow().requested.is_some() && !self.audio_valid() {
            self.audio_stop();
            self.redraw();
        }
    }
    pub(crate) fn audio_waiting(&self, chat: i64, id: i64) -> bool {
        let s = self.gallery.audio.borrow();
        !s.emoji
            && s.requested == Some((chat, id))
            && s.player.is_none()
            && s.video.is_none()
            && s.fallback.is_none()
            && s.error.is_empty()
    }
    pub(crate) unsafe fn audio_fail(&self, chat: i64, id: i64) {
        if !self.audio_requested(chat, id) {
            return;
        }
        let mut state = self.gallery.audio.borrow_mut();
        if (state.round || state.voice) && !state.emoji {
            state.close();
            state.video = None;
            state.fallback = None;
            state.error = "Не удалось загрузить. Нажми для повтора.".into();
            let held = state.drag.take().is_some();
            drop(state);
            if held && GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            KillTimer(self.hwnd, AUDIO_TIMER);
        } else {
            drop(state);
            self.audio_stop();
        }
        self.redraw();
    }
    pub unsafe fn audio_stop(&self) {
        KillTimer(self.hwnd, AUDIO_TIMER);
        let mut old = self.gallery.audio.replace(Inline::default());
        if old.drag.take().is_some() && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        if old.emoji_pending
            && old.emoji_owned
            && self.profile().map(|p| p.id).unwrap_or_default() == old.profile
        {
            let _=self.send(serde_json::json!({"@type":"cancelDownloadFile","file_id":old.file,"only_if_pending":false,"@extra":{"op":"emoji_sound_cancel","token":old.emoji_token}}));
        }
        old.close();
    }
    /// An explicit click on an ordinary animated-emoji message only. No
    /// playback, transfer or decoding during painting or scrolling.
    pub unsafe fn animated_sound(&self, msg: &Message) {
        if !self.preferences.get().emoji_sound
            || !crate::visual_system::motion_enabled(self.preferences.get().effective_motion())
            || self.locked.get()
            || msg.protected
            || msg.restricted
            || !msg.archive_safe
            || !self.media_visible(msg)
            || !self.file_tools_allowed(msg.chat_id)
        {
            return;
        }
        if !self
            .model
            .borrow()
            .current_id()
            .is_some_and(|c| c == msg.chat_id)
            || self.model.borrow().stream
        {
            return;
        }
        let Some(sound) = msg.attachment.as_ref().and_then(|a| a.emoji_sound.as_ref()) else {
            return;
        };
        let sound = self.files.borrow().latest(sound).clone();
        if self.files.borrow().secret_excluded(sound.id) {
            return;
        }
        self.audio_stop();
        let token = SOUND_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        {
            let mut state = self.gallery.audio.borrow_mut();
            state.requested = Some((msg.chat_id, msg.id));
            state.file = sound.id;
            state.revision = self.transfer_revision(msg.chat_id, msg.id);
            state.profile = self.profile().map(|p| p.id).unwrap_or_default();
            state.initially_ordinary = true;
            state.emoji = true;
            state.emoji_token = token;
            state.emoji_since = Some(Instant::now());
        }
        if !self.audio_valid() {
            self.audio_stop();
            return;
        }
        if !sound.path.is_empty()
            && crate::file_tools::fingerprint(&sound.path)
                .is_some_and(|f| f.0 > 0 && f.0 <= 2 * 1024 * 1024)
        {
            self.start_emoji_sound(&sound.path);
        } else {
            {
                let mut state = self.gallery.audio.borrow_mut();
                state.emoji_pending = true;
                state.emoji_owned = !sound.active;
            }
            if !sound.active&&!self.send(serde_json::json!({"@type":"downloadFile","file_id":sound.id,"priority":24,"offset":0,"limit":2*1024*1024,"synchronous":false,"@extra":{"op":"emoji_sound","token":token}})){
                self.audio_stop();self.alert("Не удалось запросить звук эмодзи.");return
            }
        }
        SetTimer(self.hwnd, AUDIO_TIMER, 180, None);
        self.redraw();
    }
    unsafe fn start_emoji_sound(&self, path: &str) {
        if !self.audio_valid() || !self.gallery.audio.borrow().emoji {
            return;
        }
        let mut state = self.gallery.audio.borrow_mut();
        state.emoji_pending = false;
        state.emoji_owned = false;
        state.original = Some(path.into());
        state.fallback_tried = false;
        // Force the sandboxed local audio demux/decoder first. Only its
        // self-contained PCM reaches the native player, never embedded URLs.
        state.fallback(true, "Звук эмодзи не поддерживается.".into());
    }
    pub(crate) unsafe fn emoji_sound_event(&self, v: &serde_json::Value) -> bool {
        let update = v["@type"] == "updateFile";
        let (id, token, pending) = {
            let s = self.gallery.audio.borrow();
            (s.file, s.emoji_token, s.emoji && s.emoji_pending)
        };
        let (process, consume) = emoji_event_route(v, pending, token);
        if !process {
            return consume;
        }
        if !self.audio_valid() {
            self.audio_stop();
            return consume;
        }
        if v["@type"] == "error" {
            self.audio_stop();
            self.alert("Telegram не вернул звук эмодзи.");
            return true;
        }
        let Some(f) =
            crate::media::File::parse(if update { &v["file"] } else { v }).filter(|f| f.id == id)
        else {
            return !update;
        };
        if f.size > 2 * 1024 * 1024 || f.downloaded > 2 * 1024 * 1024 {
            self.audio_stop();
            return consume;
        }
        if !f.path.is_empty() {
            if crate::file_tools::fingerprint(&f.path)
                .is_some_and(|p| p.0 > 0 && p.0 <= 2 * 1024 * 1024)
            {
                self.start_emoji_sound(&f.path);
            } else {
                self.audio_stop();
                self.alert("Файл звука недоступен.");
            }
        } else if !f.active && !update {
            self.audio_stop();
            self.alert("Загрузка звука эмодзи не завершилась.");
        }
        // A shared TDLib updateFile belongs to all listeners, even when
        // this emoji finishes. Only consume an explicitly routed response.
        consume
    }
    // The speed chip cycles in place, keeping the playhead in source time.
    unsafe fn advance_note_rate(&self, msg: &Message) {
        if self.locked.get() || !self.ordinary_audio(msg.chat_id, msg.id) {
            return;
        }
        let rate = self.gallery.voice_rate.get().next();
        self.gallery.voice_rate.set(rate);
        if self.audio_requested(msg.chat_id, msg.id) && self.audio_valid() {
            let mut s = self.gallery.audio.borrow_mut();
            s.wanted_rate = rate;
            if s.round {
                if let Some(video) = s.video.as_mut() {
                    video.rate(rate.factor());
                }
                drop(s);
                self.redraw();
                return;
            }
            if let Some(path) = s.original.clone() {
                let old = s
                    .resume_seek
                    .or_else(|| {
                        s.player.as_ref().map(|p| {
                            let (at, _) = p.time();
                            (at * s.rate.factor(), p.playing())
                        })
                    })
                    .unwrap_or((0., true));
                let source = if s.converted.is_some() {
                    voice::Source::Disk
                } else {
                    voice::Source::Voice(s.voice_pcm.clone())
                };
                let job = voice::start(path, rate, true, source);
                match job {
                    Ok(job) => {
                        if let Some(p) = s.player.as_ref() {
                            if p.playing() {
                                p.toggle();
                            }
                        }
                        s.fallback = Some(job);
                        s.resume_seek = Some(old);
                        s.error.clear();
                        SetTimer(self.hwnd, AUDIO_TIMER, 180, None);
                    }
                    Err(e) => s.error = e,
                }
            }
        }
        self.redraw();
    }

    pub(crate) fn with_note<R>(
        &self,
        msg: &Message,
        item: &Attachment,
        draw: impl FnOnce(crate::note_view::State<'_>) -> R,
    ) -> R {
        let rate = if item.can_have_speech() && self.ordinary_audio(msg.chat_id, msg.id) {
            Some(self.gallery.voice_rate.get().label())
        } else {
            None
        };
        let s = self.gallery.audio.borrow();
        let active = s.requested == Some((msg.chat_id, msg.id)) && s.file == item.file.id;
        let mut state = crate::note_view::State {
            active,
            playing: false,
            loading: false,
            converting: false,
            error: "",
            position: 0.0,
            duration: item.duration as f64,
            rate,
            frame: None,
        };
        if active {
            state.error = &s.error;
            if let Some(video) = &s.video {
                state.playing = video.playing;
                state.frame = video.frame.as_ref();
                state.loading = state.frame.is_none() && state.error.is_empty();
                state.position = video.position;
                if video.duration > 0.0 {
                    state.duration = video.duration
                }
            } else if let Some(player) = s.player.as_ref() {
                let (at, len) = player.time();
                state.position = at * s.rate.factor();
                if len > 0.0 {
                    state.duration = len * s.rate.factor();
                }
                state.playing = player.playing();
            } else {
                state.loading = state.error.is_empty();
            }
            state.converting = s.fallback.is_some();
            if let Some(ratio) = s.seek {
                state.position = ratio * state.duration;
            }
        }
        draw(state)
    }
    unsafe fn note_redraw(&self, id: i64) {
        if let Some([x, y, w, h]) = self.ui.borrow().history.note_rect(id) {
            InvalidateRect(
                self.hwnd,
                &self.geo.get().rect(x - 2, y - 2, w + 4, h + 4),
                0,
            );
        } else if let Some([x, y, w, h]) = self
            .ui
            .borrow()
            .hits
            .iter()
            .find(|h| h.id == id)
            .and_then(|h| h.media)
        {
            InvalidateRect(self.hwnd, &self.geo.get().rect(x, y, w, h), 0);
        }
    }

    pub(crate) unsafe fn note_move(&self, x: i32, y: i32) -> bool {
        let Ok(s) = self.gallery.audio.try_borrow() else {
            return false;
        };
        let Some((rect, round, rate)) = s.drag else {
            return false;
        };
        drop(s);
        if !self.audio_valid() {
            self.audio_stop();
            return true;
        }
        let mut s = self.gallery.audio.borrow_mut();
        let seek = crate::note_view::seek_ratio(rect, x, y, round, rate);
        s.seek = Some(seek);
        let id = s.requested.map(|key| key.1);
        drop(s);
        if let Some(id) = id {
            self.note_redraw(id)
        }
        true
    }
    pub(crate) unsafe fn note_release(&self, lost: bool) -> bool {
        let Ok(mut s) = self.gallery.audio.try_borrow_mut() else {
            return false;
        };
        if s.drag.take().is_none() {
            return false;
        }
        if lost {
            s.seek = None
        }
        drop(s);
        if !lost && GetCapture() == self.hwnd {
            ReleaseCapture();
        }
        if !self.audio_valid() {
            self.audio_stop();
            return true;
        }
        let mut s = self.gallery.audio.borrow_mut();
        s.apply_seek();
        SetTimer(self.hwnd, AUDIO_TIMER, if s.round { 32 } else { 85 }, None);
        let id = s.requested.map(|key| key.1);
        drop(s);
        if let Some(id) = id {
            self.note_redraw(id)
        }
        true
    }
    pub(crate) unsafe fn note_key(&self, key: u16) -> bool {
        if !matches!(key, VK_LEFT | VK_RIGHT | VK_SPACE) || !self.audio_valid() {
            return false;
        }
        let mut s = self.gallery.audio.borrow_mut();
        let Some((_, id)) = s.requested else {
            return false;
        };
        if s.emoji || !s.round && !s.voice {
            return false;
        }
        let delta = if key == VK_LEFT { -5.0 } else { 5.0 };
        if let Some(p) = s.video.as_mut() {
            if key == VK_SPACE {
                p.toggle()
            } else if p.duration > 0.0 {
                p.seek((p.position + delta) / p.duration)
            }
        } else if let Some(p) = s.player.as_ref() {
            let (now, len) = p.time();
            if key == VK_SPACE {
                p.toggle()
            } else if len > 0.0 {
                p.seek((now + delta / s.rate.factor()).clamp(0.0, len))
            }
        } else {
            return false;
        }
        SetTimer(self.hwnd, AUDIO_TIMER, if s.round { 32 } else { 85 }, None);
        drop(s);
        self.note_redraw(id);
        true
    }

    pub unsafe fn audio_action(&self, msg: &Message, rect: [i32; 4], x: i32, y: i32) {
        use crate::note_view::Action;
        let Some(media) = msg.attachment.as_ref().filter(|a| a.inline_playable()) else {
            return;
        };
        if self.locked.get() || self.model.borrow().stream || !self.media_visible(msg) {
            return;
        }
        let round = media.kind == "video_note";
        let rate = media.can_have_speech() && self.ordinary_audio(msg.chat_id, msg.id);
        let action = if media.can_have_speech() {
            crate::note_view::hit(rect, x, y, round, rate)
        } else if x >= rect[0] + 54 && (rect[1] + 16..rect[1] + 39).contains(&y) {
            Action::Seek(
                ((x - rect[0] - 54) as f64 / (rect[2] - 110).max(1) as f64).clamp(0.0, 1.0),
            )
        } else {
            Action::Toggle
        };
        let current = self.audio_requested(msg.chat_id, msg.id);
        if current && !self.audio_valid() {
            self.audio_stop();
            self.redraw();
            return;
        }
        match action {
            Action::None => return,
            Action::Rate => {
                self.advance_note_rate(msg);
                return;
            }
            Action::Expand => {
                let at = if current {
                    self.gallery
                        .audio
                        .borrow()
                        .video
                        .as_ref()
                        .map_or(0.0, |p| p.position)
                } else {
                    0.0
                };
                self.open_video_note_gallery(msg, at);
                return;
            }
            Action::Seek(ratio) => {
                if !current || !self.gallery.audio.borrow().error.is_empty() {
                    self.begin_audio_request(msg);
                }
                if !self.audio_requested(msg.chat_id, msg.id) {
                    return;
                }
                let mut s = self.gallery.audio.borrow_mut();
                s.seek = Some(ratio);
                let capture = media.can_have_speech() && GetKeyState(VK_LBUTTON as i32) < 0;
                if capture {
                    s.drag = Some((rect, round, rate))
                } else {
                    s.apply_seek();
                }
                drop(s);
                SetTimer(self.hwnd, AUDIO_TIMER, if round { 32 } else { 85 }, None);
                if capture {
                    SetCapture(self.hwnd);
                }
                self.note_redraw(msg.id);
                return;
            }
            Action::Toggle => {}
        }
        if current {
            let mut s = self.gallery.audio.borrow_mut();
            if s.error.is_empty() {
                if s.fallback.is_some() || s.video.as_ref().is_some_and(|p| p.frame.is_none()) {
                    drop(s);
                    self.audio_stop();
                    self.redraw();
                    return;
                }
                if let Some(p) = s.video.as_mut() {
                    p.toggle();
                } else if let Some(player) = s.player.as_ref() {
                    player.toggle();
                    s.started = None;
                } else {
                    s.requested = None;
                    drop(s);
                    self.cancel_listen(media.file.id, msg.chat_id, msg.id);
                    self.audio_stop();
                    self.redraw();
                    return;
                }
                SetTimer(self.hwnd, AUDIO_TIMER, if round { 32 } else { 85 }, None);
                drop(s);
                self.note_redraw(msg.id);
                return;
            }
        }
        self.begin_audio_request(msg);
    }
    pub(crate) unsafe fn begin_audio_request(&self, msg: &Message) {
        let Some(media) = msg.attachment.as_ref().filter(|a| a.inline_playable()) else {
            return;
        };
        if self.locked.get() || self.model.borrow().stream || !self.media_visible(msg) {
            return;
        }
        self.audio_stop();
        {
            let mut s = self.gallery.audio.borrow_mut();
            s.requested = Some((msg.chat_id, msg.id));
            s.file = media.file.id;
            s.revision = self.transfer_revision(msg.chat_id, msg.id);
            s.profile = self.profile().map(|p| p.id).unwrap_or_default();
            s.initially_ordinary = self.ordinary_audio(msg.chat_id, msg.id);
            s.voice = media.kind == "voice";
            s.round = media.kind == "video_note";
            s.wanted_rate = if (s.voice || s.round) && s.initially_ordinary {
                self.gallery.voice_rate.get()
            } else {
                Rate::Normal
            };
        }
        SetTimer(self.hwnd, AUDIO_TIMER, 180, None);
        self.attachment_action(msg, Goal::Listen);
        self.redraw();
    }
    pub unsafe fn start_audio(&self, msg: &Message, _media: &Attachment, path: &str) {
        if !self.audio_requested(msg.chat_id, msg.id)
            || !self.audio_valid()
            || self.gallery.audio.borrow().file != _media.file.id
            || !self.media_visible(msg)
        {
            return;
        }
        let ordinary = self.ordinary_audio(msg.chat_id, msg.id);
        let mut s = self.gallery.audio.borrow_mut();
        s.close();
        s.error.clear();
        s.original = Some(path.to_owned());
        s.fallback_tried = false;
        s.opened = false;
        if s.round {
            match crate::clip_player::Clip::open(path.into(), true, None) {
                Ok(mut video) => {
                    video.rate(s.wanted_rate.factor());
                    s.video = Some(video);
                    s.apply_seek();
                }
                Err(e) => s.error = e,
            }
        } else if s.voice
            && ordinary
            && (s.wanted_rate != Rate::Normal
                || std::path::Path::new(path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_none_or(|ext| {
                        ["ogg", "oga", "opus"].iter().any(|e| ext.eq_ignore_ascii_case(e))
                    }))
        {
            match voice::start(path.into(), s.wanted_rate, ordinary, voice::Source::Voice(None)) {
                Ok(job) => s.fallback = Some(job),
                Err(e) => s.error = e,
            }
        } else if let Err(e) = s.open_player(self.hwnd, |hwnd| Player::open(hwnd, path.as_ref())) {
            s.fallback(ordinary, e);
        }
        SetTimer(self.hwnd, AUDIO_TIMER, if s.round { 32 } else { 85 }, None);
        drop(s);
        self.redraw();
    }
    pub unsafe fn audio_tick(&self) {
        let key = self.gallery.audio.borrow().requested;
        let Some((chat, id)) = key else {
            KillTimer(self.hwnd, AUDIO_TIMER);
            return;
        };
        if !self.audio_valid() {
            self.audio_stop();
            self.redraw();
            return;
        }
        let secret = self
            .model
            .borrow()
            .row(id)
            .and_then(|r| r.data.attachment.as_ref())
            .is_some_and(|a| self.files.borrow().secret_excluded(a.file.id));
        if secret {
            self.audio_stop();
            return;
        }
        let emoji = self.gallery.audio.borrow().emoji;
        let ordinary = emoji || self.ordinary_audio(chat, id);
        let mut s = self.gallery.audio.borrow_mut();
        if !ordinary && (s.fallback.is_some() || s.converted.is_some() || s.voice_pcm.is_some()) {
            s.close();
            s.error = "Доступ к медиа изменился.".into();
            KillTimer(self.hwnd, AUDIO_TIMER);
            drop(s);
            self.redraw();
            return;
        }
        if emoji
            && s.emoji_since
                .is_some_and(|t| t.elapsed() > Duration::from_secs(45))
        {
            drop(s);
            self.audio_stop();
            self.redraw();
            return;
        }
        if s.round {
            if let Some(video) = s.video.as_mut() {
                video.poll();
                if let Some(error) = video.error.take() {
                    s.error = error;
                    s.video.take();
                }
            }
            s.apply_seek();
            let open_now = !s.opened && s.video.as_ref().is_some_and(|p| p.started);
            if open_now {
                s.opened = true;
            }
            let update = s.video.as_ref().is_some_and(|v| !v.settled) || s.drag.is_some();
            let delay = if update { 32 } else { 600 };
            drop(s);
            if open_now {
                self.note_opened(chat, id);
            }
            SetTimer(self.hwnd, AUDIO_TIMER, delay, None);
            self.note_redraw(id);
            return;
        }
        let complete = s.fallback.as_ref().and_then(|job| job.poll());
        if let Some(result) = complete {
            s.fallback.take();
            if !ordinary {
                s.close();
                s.error = "Доступ к медиа изменился.".into();
            } else {
                match result {
                    Ok(voice::Output::Memory { original, playable }) => {
                        match s.open_player(self.hwnd, |hwnd| Player::open_wav(hwnd, &playable)) {
                            Ok(()) => {
                                s.voice_pcm = Some(original);
                                s.rate = s.wanted_rate;
                            }
                            Err(e) => s.fallback(ordinary, e),
                        }
                    }
                    Ok(voice::Output::File(tmp)) => {
                        match s.open_player(self.hwnd, |hwnd| Player::open(hwnd, &tmp.0)) {
                            Ok(()) => {
                                s.converted = Some(tmp);
                                s.fallback_tried = true;
                                s.rate = s.wanted_rate;
                            }
                            Err(e) => s.error = e,
                        }
                    }
                    Err(e) => {
                        s.error = e;
                        s.wanted_rate = s.rate;
                        s.resume_seek = None;
                        if s.voice {
                            self.gallery.voice_rate.set(s.rate);
                        }
                    }
                }
            }
        }
        if let Some((at, play)) = s.resume_seek {
            if let Some(player) = s.player.as_ref() {
                let (_, len) = player.time();
                if len > 0. && s.fallback.is_none() {
                    player.seek((at / s.rate.factor()).min(len));
                    if !play && player.playing() {
                        player.toggle();
                    }
                    s.resume_seek = None;
                }
            }
        }
        s.apply_seek();
        let next_voice = s.voice
            && s.drag.is_none()
            && !emoji
            && s.fallback.is_none()
            && s.resume_seek.is_none()
            && self.gallery.voice_chain.get()
            && s.player.as_ref().is_some_and(|p| {
                let (at, len) = p.time();
                len > 0. && !p.playing() && s.started.is_none() && at >= len - 0.15
            });
        if next_voice {
            drop(s);
            let next = {
                let m = self.model.borrow();
                m.selected()
                    .and_then(|c| {
                        c.recent
                            .iter()
                            .skip_while(|r| r.data.id != id)
                            .skip(1)
                            .find(|r| {
                                r.data
                                    .attachment
                                    .as_ref()
                                    .is_some_and(|a| a.kind == "voice")
                                    && !r.data.local_deleted
                                    && !r.data.protected
                                    && !r.data.restricted
                                    && r.data.archive_safe
                            })
                    })
                    .map(|r| r.data.clone())
            };
            self.audio_stop();
            if let Some(msg) = next.filter(|m| self.ordinary_audio(m.chat_id, m.id)) {
                if let Some(a) = msg.attachment.as_ref() {
                    let mut s = self.gallery.audio.borrow_mut();
                    s.requested = Some((msg.chat_id, msg.id));
                    s.file = a.file.id;
                    s.profile = self.profile().map(|p| p.id).unwrap_or_default();
                    s.revision = self.transfer_revision(msg.chat_id, msg.id);
                    s.initially_ordinary = true;
                    s.voice = true;
                    s.wanted_rate = self.gallery.voice_rate.get();
                    drop(s);
                    SetTimer(self.hwnd, AUDIO_TIMER, 180, None);
                    self.attachment_action(&msg, Goal::Listen);
                }
            }
            self.redraw();
            return;
        }
        let failed = if let Some(player) = s.player.as_ref() {
            let (now, len) = player.time();
            if player.playing() || now > 0. && len > 0. {
                s.started = None;
                false
            } else {
                s.started
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(8))
            }
        } else {
            false
        };
        if failed {
            s.close();
            s.fallback(ordinary, "Windows не поддерживает аудиокодек.".into());
        }
        let open_now = s.voice
            && !emoji
            && !s.opened
            && s.player
                .as_ref()
                .is_some_and(|p| p.playing() && p.time().0 > 0.0);
        if open_now {
            s.opened = true;
        }
        if emoji
            && (s.error.len() > 0
                || s.player.as_ref().is_some_and(|p| {
                    let (now, len) = p.time();
                    !p.playing() && s.started.is_none() && len > 0. && now >= len - 0.15
                }))
        {
            let error = s.error.clone();
            drop(s);
            self.audio_stop();
            if !error.is_empty() {
                self.alert(&error);
            }
            self.redraw();
            return;
        }
        // Continue checking media permissions while idle without polling
        // the native player or repainting at playback frequency.
        let running = s.fallback.is_some()
            || s.started.is_some()
            || s.drag.is_some()
            || s.player.as_ref().is_some_and(|p| p.playing());
        SetTimer(self.hwnd, AUDIO_TIMER, if running { 85 } else { 600 }, None);
        drop(s);
        if open_now {
            self.note_opened(chat, id);
        }
        self.note_redraw(id);
    }
    pub(crate) fn inline_note_opened(&self, msg: &Message) -> bool {
        let s = self.gallery.audio.borrow();
        s.opened
            && s.requested == Some((msg.chat_id, msg.id))
            && msg
                .attachment
                .as_ref()
                .is_some_and(|item| item.file.id == s.file)
    }
    pub(crate) fn note_opened(&self, chat: i64, id: i64) {
        let m = self.model.borrow();
        if self.locked.get()
            || m.stream
            || m.demo
            || m.bot
            || m.current_id() != Some(chat)
            || id <= 0
            || self.reading_hidden(&m, chat)
            || !m.row(id).is_some_and(|r| {
                r.data.chat_id == chat
                    && !r.data.out
                    && !r.data.local_deleted
                    && !r.data.restricted
                    && r.data
                        .attachment
                        .as_ref()
                        .is_some_and(|a| a.can_have_speech())
            })
        {
            return;
        }
        drop(m);
        self.send(serde_json::json!({"@type":"openMessageContent","chat_id":chat,"message_id":id,"@extra":{"op":"audio_open","chat":chat}}));
    }
    pub unsafe fn draw_audio(
        &self,
        p: &Pen,
        msg: &Message,
        item: &Attachment,
        [x, y, w, h]: [i32; 4],
        bg: u32,
    ) {
        if item.kind == "voice" {
            self.with_note(msg, item, |s| {
                crate::note_view::paint_voice(p, item, [x, y, w, h], bg, s)
            });
            return;
        }
        let (playing, time, duration, error, loading, converting) = {
            let s = self.gallery.audio.borrow();
            if s.requested == Some((msg.chat_id, msg.id)) {
                let (now, len) = s.player.as_ref().map(|p| p.time()).unwrap_or_default();
                let (now, len) = (now * s.rate.factor(), len * s.rate.factor());
                (
                    s.player.as_ref().is_some_and(|p| p.playing()),
                    now,
                    if len > 0. { len } else { item.duration as f64 },
                    s.error.clone(),
                    s.player.is_none() && s.error.is_empty(),
                    s.fallback.is_some(),
                )
            } else {
                (false, 0., item.duration as f64, String::new(), false, false)
            }
        };
        let t = view::theme();
        p.pill(x + 4, y + 4, 44, 44, 22, t.accent, bg);
        p.text(
            x + 4,
            y + 4,
            44,
            44,
            if playing {
                "\u{e769}"
            } else if loading {
                "×"
            } else {
                "\u{e768}"
            },
            ICON,
            t.base,
            DT_CENTER,
        );
        let left = x + 54;
        let room = (w - 62).max(1);
        p.text(
            left,
            y + 1,
            room,
            18,
            if !error.is_empty() {
                &error
            } else if converting {
                "Нативный декодер…"
            } else if loading {
                "Загрузка…"
            } else {
                &item.name
            },
            SUB,
            t.ink,
            DT_LEFT,
        );
        let seek_w = (room - 48).max(1);
        let done = if duration > 0. {
            (seek_w as f64 * time / duration).clamp(0., seek_w as f64) as i32
        } else {
            0
        };
        if item.waveform.is_empty() {
            p.pill(left, y + 25, seek_w, 5, 2, t.line, bg);
            if done > 0 {
                p.pill(left, y + 25, done, 5, 2, t.accent, t.line);
            }
        } else {
            let count = (seek_w / 3).max(1).min(item.waveform.len() as i32);
            for i in 0..count {
                let a = i as usize * item.waveform.len() / count as usize;
                let b = ((i + 1) as usize * item.waveform.len() / count as usize)
                    .max(a + 1)
                    .min(item.waveform.len());
                let peak = item.waveform[a..b].iter().copied().max().unwrap_or(0) as i32;
                let bar = 2 + peak * 16 / 31;
                let px = i * seek_w / count;
                let bw = ((i + 1) * seek_w / count - px - 1).max(1);
                p.pill(
                    left + px,
                    y + 27 - bar / 2,
                    bw,
                    bar,
                    1,
                    if px < done { t.accent } else { t.line },
                    bg,
                );
            }
        }
        p.text(
            left + seek_w + 3,
            y + 17,
            45,
            21,
            &stamp(if playing || time > 0. { time } else { duration }),
            SMALL,
            t.secondary,
            DT_RIGHT,
        );
        let footer_room = room;
        let clock = format!("{} / {}", stamp(time), stamp(duration));
        let hint = if converting {
            "Нажми, чтобы отменить подготовку"
        } else if loading {
            "Нажми, чтобы отменить загрузку"
        } else if duration > 0. {
            &clock
        } else {
            "Длительность неизвестна"
        };
        p.text(
            left,
            y + h - 17,
            footer_room,
            16,
            hint,
            SMALL,
            t.secondary,
            DT_LEFT,
        );
    }
}
