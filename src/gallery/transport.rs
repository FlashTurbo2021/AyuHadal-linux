//! Native playback controls. The pointer tracks every move, while expensive
//! decoder seeks are coalesced and the final pointer position always wins.
use super::*;
use std::time::{Duration, Instant};

const SCRUB_INTERVAL: Duration = Duration::from_millis(100);
const VOLUME_STEP: i32 = 5;

#[derive(Clone, Copy)]
struct Scrub {
    command: Command,
    ratio: f64,
    playing: bool,
    position: f64,
    length: f64,
    preview: (Instant, f64),
    original_volume: (Option<f32>, bool),
}

#[derive(Default)]
pub(super) struct Transport {
    // Last nonzero level survives mute, navigation and decoder replacement.
    level: Cell<Option<f32>>,
    pub resume: Cell<Option<f64>>,
    pub duration_hint: Cell<f64>,
    pub hover: Cell<Option<f64>>,
    drag: Cell<Option<Scrub>>,
    period: Cell<u32>,
    sample: Cell<Option<(bool, f64, f64)>>,
    frame: Cell<Option<(bool, i64, i64, i32)>>,
}

fn clock_period(playing: bool, length: f64, width: i32) -> u32 {
    if !playing || length <= 0. {
        return 200;
    }
    // Scale progress updates to the rail. Keep checking access when paused.
    (length * 1000. / f64::from(width.max(1)))
        .round()
        .clamp(40., 200.) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_follows_visible_progress_and_bounds_idle_work() {
        assert_eq!(clock_period(true, 7., 700), 40);
        assert_eq!(clock_period(true, 60., 600), 100);
        assert_eq!(clock_period(true, 7200., 500), 200);
        assert_eq!(clock_period(false, 7., 700), 200);
        assert_eq!(clock_period(true, 0., 0), 200);
        assert_eq!(timestamp(3661.95), "1:01:01");
    }
}

impl Transport {
    pub fn reset_clock(&self) {
        self.hover.set(None);
        self.period.set(0);
        self.invalidate_sample();
    }
    pub fn invalidate_sample(&self) {
        self.sample.set(None);
        self.frame.set(None);
    }
    pub fn seek_target(&self, playing: bool, target: f64, length: f64) {
        self.sample
            .set(Some((playing && target < length, target, length)));
        self.frame.set(None);
    }
    pub fn active(&self) -> Option<Command> {
        self.drag.get().map(|s| s.command)
    }
    pub fn preview(&self) -> Option<(bool, f64, f64)> {
        self.drag
            .get()
            .filter(|s| s.command == Position)
            .map(|s| (s.playing, s.ratio * s.length, s.length))
    }
}

impl Gallery {
    // Both paint and MSAA notifications consume the same sample as the dirty
    // rectangle. Reading MFPlay again during paint can move the thumb beyond it.
    pub(super) fn render_playback(&self) -> (bool, f64, f64) {
        self.transport
            .preview()
            .or_else(|| self.transport.sample.get())
            .unwrap_or_else(|| self.playback())
    }
    pub(super) fn level(&self) -> f32 {
        if self.muted.get() {
            0.
        } else {
            self.transport.level.get().unwrap_or(1.)
        }
    }
    pub(super) fn level_label(&self) -> String {
        format!("{}%", (self.level() * 100.).round() as i32)
    }
    pub(super) fn apply_mute(&self, player: &Player) {
        // The native tests exercise the real volume API with a silent track.
        // Keep the output muted even when testing the speaker button.
        player.mute(cfg!(test) || self.muted.get() || self.transport.resume.get().is_some());
    }
    pub(super) fn init_sound(&self, player: &Player) {
        self.apply_mute(player);
        if let Some(level) = self.transport.level.get() {
            player.set_volume(level);
        } else {
            let level = player.volume();
            if level.is_finite() && level > 0. {
                self.transport.level.set(Some(level.min(1.)));
            }
        }
    }
    pub(super) fn finish_resume(&self, player: &Player, length: f64) {
        if let Some(position) = self.transport.resume.take() {
            if position < length {
                player.seek(position);
            }
            self.apply_mute(player);
        }
    }
    pub(super) unsafe fn clear_scrub(&self) {
        if self.transport.drag.take().is_some() && GetCapture() == self.win.get() {
            ReleaseCapture();
        }
    }
    pub(super) unsafe fn arm_video(&self, period: u32) {
        if !self.win.get().is_null() && self.transport.period.get() != period {
            if SetTimer(self.win.get(), crate::timer_ids::GALLERY, period, None) != 0 {
                self.transport.period.set(period);
            }
        }
    }
}

impl App {
    pub(super) unsafe fn video_frame(&self, playing: bool, position: f64, total: f64) {
        let v = &self.gallery;
        let l = v.layout.get();
        let (left, cy, width) = l.rail(Position);
        if v.transport.active() == Some(Position) {
            self.flush_scrub();
            return;
        }
        v.arm_video(clock_period(playing, total, width));
        let position = position.clamp(0., total.max(0.));
        v.transport.sample.set(Some((playing, position, total)));
        let pixels = (position / total.max(0.001) * f64::from(width)).round() as i32;
        let frame = (playing, position as i64, total as i64, pixels);
        let old = v.transport.frame.replace(Some(frame));
        if old == Some(frame) {
            return;
        }
        if let Some((_, _, _, prev)) = old.filter(|o| o.2 == frame.2) {
            if prev != pixels {
                let x = left + prev.min(pixels) - 8;
                let w = (prev - pixels).abs() + 16;
                InvalidateRect(
                    v.win.get(),
                    &geometry(v.win.get()).rect(x, cy - 8, w, 16),
                    0,
                );
            }
        } else {
            self.invalidate_gallery_button(Position);
        }
        if old.is_none_or(|o| o.0 != frame.0) {
            self.invalidate_gallery_button(Play);
        }
        if old.is_none_or(|o| o.1 != frame.1 || o.2 != frame.2) {
            InvalidateRect(v.win.get(), &px(geometry(v.win.get()), l.value), 0);
        }
    }
    pub(super) unsafe fn change_volume(&self, steps: i32) {
        let now = (self.gallery.level() * 100.).round() as i32;
        self.set_gallery_volume(now + steps * VOLUME_STEP);
    }
    pub(super) unsafe fn set_gallery_volume(&self, percent: i32) {
        let v = &self.gallery;
        let percent = percent.clamp(0, 100);
        let muted = percent == 0;
        let level = percent as f32 / 100.;
        if !self.gallery_enabled(Volume) || level == v.level() {
            return;
        }
        let changed = v
            .player
            .borrow()
            .as_ref()
            .is_some_and(|player| muted || player.set_volume(level));
        if !changed {
            self.gallery_status("Не удалось изменить громкость");
            return;
        }
        if !muted {
            v.transport.level.set(Some(level));
        }
        if v.muted.replace(muted) != muted {
            if let Some(player) = v.player.borrow().as_ref() {
                v.apply_mute(player);
            }
            self.invalidate_gallery_button(Sound);
            self.gallery_event_notify(0x800a, Some(Sound));
        }
        self.invalidate_gallery_button(Volume);
        if v.transport.active() != Some(Volume) {
            self.gallery_event_notify(0x800e, Some(Volume));
        }
    }
    pub(super) unsafe fn toggle_gallery_sound(&self) {
        let v = &self.gallery;
        let value = v.transport.level.get().unwrap_or(1.);
        self.set_gallery_volume(if v.muted.get() {
            (value * 100.).round().max(1.) as i32
        } else {
            0
        });
    }
    pub(super) unsafe fn start_scrub(&self, c: Command, x: i32) {
        let v = &self.gallery;
        let h = v.win.get();
        if !self.gallery_enabled(c) || !matches!(c, Position | Volume) {
            return;
        }
        let (playing, position, length) = v.playback();
        let visible = IsWindowVisible(h) != 0;
        if visible {
            SetCapture(h);
        }
        if visible && GetCapture() != h {
            let ratio = v.layout.get().ratio(c, geometry(h), x);
            if c == Position {
                self.gallery_seek(Some(ratio), 0.);
            } else {
                self.set_gallery_volume((ratio * 100.).round() as i32);
            }
            return;
        }
        v.transport.drag.set(Some(Scrub {
            command: c,
            ratio: -1.,
            playing,
            position,
            length,
            // A short click needs a single final seek, never two competing
            // requests while MFPlay is still processing the pause.
            preview: (Instant::now(), position),
            original_volume: (v.transport.level.get(), v.muted.get()),
        }));
        if c == Position {
            if let Some(p) = v.player.borrow().as_ref() {
                if playing {
                    p.set_playing(false);
                }
                v.transport.resume.set(None);
                v.apply_mute(p);
                v.started.set(None);
                v.arm_video(SCRUB_INTERVAL.as_millis() as u32);
            } else {
                KillTimer(h, crate::timer_ids::GALLERY);
            }
        }
        self.scrub_to(x);
        self.invalidate_gallery_button(c);
    }
    unsafe fn preview_seek(&self, target: f64) {
        let v = &self.gallery;
        if let Some(p) = v.player.borrow().as_ref() {
            p.seek(target);
        } else if let Some(gif) = v.gif.borrow_mut().as_mut() {
            gif.seek(target.round() as u32);
            self.invalidate_gallery_stage();
        }
    }
    pub(super) unsafe fn scrub_to(&self, x: i32) {
        let v = &self.gallery;
        let Some(mut drag) = v.transport.drag.get() else {
            return;
        };
        let g = geometry(v.win.get());
        let l = v.layout.get();
        let ratio = l.ratio(drag.command, g, x);
        if drag.ratio == ratio {
            return;
        }
        drag.ratio = ratio;
        if drag.command == Volume {
            v.transport.drag.set(Some(drag));
            self.set_gallery_volume((ratio * 100.).round() as i32);
            return;
        }
        v.transport.drag.set(Some(drag));
        self.flush_scrub();
        self.invalidate_gallery_button(Position);
        InvalidateRect(v.win.get(), &px(g, l.value), 0);
    }
    unsafe fn flush_scrub(&self) {
        let v = &self.gallery;
        let Some(mut drag) = v.transport.drag.get() else {
            return;
        };
        if drag.command != Position || drag.ratio < 0. {
            return;
        }
        let target = drag.ratio * drag.length;
        let (last, old) = drag.preview;
        let changed = if v.gif.borrow().is_some() {
            target.round() != old.round()
        } else {
            target != old && last.elapsed() >= SCRUB_INTERVAL
        };
        if changed {
            drag.preview = (Instant::now(), target);
            v.transport.drag.set(Some(drag));
            self.preview_seek(target);
        }
    }
    pub(super) unsafe fn finish_scrub(&self, x: Option<i32>) {
        let v = &self.gallery;
        let Some(drag) = v.transport.drag.take() else {
            return;
        };
        let h = v.win.get();
        if GetCapture() == h {
            ReleaseCapture();
        }
        if self.inspect_gallery(|_| ()).is_none() {
            self.gallery_reconcile();
            return;
        }
        let ratio = x.map(|p| v.layout.get().ratio(drag.command, geometry(h), p));
        if drag.command == Position {
            let target = ratio.map_or(drag.position, |r| r * drag.length);
            if drag.preview.1 != target {
                self.preview_seek(target);
            }
            if let Some(p) = v.player.borrow().as_ref() {
                if drag.playing && target < drag.length {
                    p.set_playing(true);
                }
                v.transport.seek_target(drag.playing, target, drag.length);
                v.arm_video(40);
            } else {
                self.gallery_arm_gif();
            }
            self.invalidate_gallery_controls();
        } else if let Some(r) = ratio {
            self.set_gallery_volume((r * 100.).round() as i32);
        } else {
            let (level, muted) = drag.original_volume;
            self.set_gallery_volume(if muted {
                0
            } else {
                (level.unwrap_or(1.) * 100.).round() as i32
            });
            if muted {
                v.transport.level.set(level);
            }
        }
        self.invalidate_gallery_button(drag.command);
        self.gallery_event_notify(0x800e, Some(drag.command));
    }
}
