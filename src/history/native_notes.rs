//! Hidden windows use simulated TDLib updates. The rendering test supplies
//! samples to the painter, the playback test uses local silent media.
use super::*;
use crate::{
    clip_frame::Frame,
    history::post_fixture::{self, Landscape},
    note_view::{self, Action, State},
};

const VOICE: i64 = 202;
const VIDEO: i64 = 204;
const REPLY: i64 = 207;

fn voice(id: i64, duration: i32, shape: u32) -> Value {
    let samples = std::array::from_fn(|i| {
        let u = i as u32 + shape;
        let phrase = [2, 10, 19, 25, 30, 18, 14, 6, 9, 23, 19, 13, 7, 3, 1][(u / 2 % 15) as usize];
        (phrase * ((u * 17 + 31) % 16 + 16) / 31) as u8
    });
    let wave = crate::calls_data::b64_encode(&crate::media::pack_waveform(&samples));
    json!({"@type":"messageVoiceNote","voice_note":{"@type":"voiceNote","duration":duration,"waveform":wave,
        "voice":{"@type":"file","id":id,"size":104096}}})
}

fn scene(a: &App, image: &Landscape, files: Option<(&str, &str)>) {
    post_fixture::conversation(a, image);
    let mut m = a.model.borrow_mut();
    m.handle(&json!({"@type":"chat","id":710,"title":"Аня Соколова",
        "type":{"@type":"chatTypePrivate","user_id":710},
        "positions":[{"list":crate::folders::list(0),"order":"1000"}]}));
    m.sort_live();
    let i = m.ids[&710];
    m.choose(i, String::new());
    let cover = image.photo(5204, "")["photo"]["sizes"][0]["photo"].clone();
    let video = json!({"@type":"messageVideoNote","video_note":{"@type":"videoNote",
        "duration":19,"length":384,"video":{"@type":"file","id":5205,"size":1280030},
        "thumbnail":{"@type":"thumbnail","file":cover,"width":384,"height":384}}});
    for (id, mut content) in [
        (
            201,
            json!({"@type":"messageText","text":{"text":"Успела к закату?"}}),
        ),
        (VOICE, voice(5202, 19, 9)),
        (VIDEO, video),
        (
            205,
            json!({"@type":"messageText","text":{"text":"Как красиво! Я уже у моста."}}),
        ),
        (REPLY, voice(5207, 8, 2)),
    ] {
        if let Some((voice, video)) = files {
            let item = match id {
                VOICE => Some(("voice_note", "voice", voice, 4)),
                VIDEO => Some(("video_note", "video", video, 7)),
                _ => None,
            };
            if let Some((kind, field, path, seconds)) = item {
                let bytes = std::fs::metadata(path).unwrap().len();
                content[kind]["duration"] = json!(seconds);
                content[kind][field]["size"] = json!(bytes);
                content[kind][field]["local"] =
                    json!({"is_downloading_completed":true,"path":path,"downloaded_size":bytes});
            }
        }
        let mut v = message(id);
        v["date"] = json!(1797931700 + 15 * (id - 201));
        v["content"] = content;
        m.handle(&json!({"@type":"updateNewMessage","message":v}));
    }
}

fn sample() -> Frame {
    let mut bgra = Vec::with_capacity(640 * 384 * 4);
    for y in 0..384 {
        for x in 0..640 {
            let pixel = post_fixture::pixel(60 + x * 1050 / 640, 30 + y * 530 / 384);
            let dusk = crate::spoiler_data::mix(pixel, 0x522060, 75);
            bgra.extend(dusk.to_le_bytes());
        }
    }
    Frame::bgra(640, 384, bgra).unwrap()
}

fn state() -> State<'static> {
    State {
        active: true,
        playing: true,
        loading: false,
        converting: false,
        error: "",
        position: 8.2,
        duration: 19.,
        rate: None,
        frame: None,
    }
}

fn center([x, y, w, h]: BoxDip) -> (i32, i32) {
    (x + w / 2, y + h / 2)
}

fn verify(a: &App) -> u64 {
    let ui = a.ui.borrow();
    for id in [VOICE, VIDEO, REPLY] {
        let row = &ui.history.rows[&id];
        let player = ui.history.note_rect(id).unwrap();
        let video = id == VIDEO;
        assert!(row.speech_inline && row.speech_h > 0);
        assert_eq!(row.round_video, video);
        let hit = ui.hits.iter().find(|h| h.id == id).unwrap();
        let [x, y, w, h] = hit.media.unwrap();
        assert_eq!([x, y, w, h - row.speech_h], player);
        if video {
            assert_eq!(player[2], player[3]);
            assert_eq!(player[2], 224);
        } else {
            assert!(row.h <= 98);
        }
        let transcript = ui.speech_hits.iter().find(|(_, msg)| *msg == id).unwrap().0;
        assert_eq!(transcript[1], player[1] + player[3]);
        let (sx, sy) = center(transcript);
        assert!(crate::composer_geometry::contains(
            hit.media.unwrap(),
            sx,
            sy
        ));
        let speed = a.note_speed_available(&a.model.borrow().row(id).unwrap().data);
        assert_eq!(note_view::hit(player, sx, sy, video, speed), Action::None);
        let c = note_view::controls(player, video, speed);
        let (tx, ty) = center(c.toggle);
        assert_eq!(ui.hit(tx, ty).unwrap().id, id);
        assert_eq!(note_view::hit(player, tx, ty, video, speed), Action::Toggle);
        assert_eq!(c.rate.is_some(), speed);
        assert_eq!(c.expand.is_some(), video);
        for (button, action) in [(c.rate, Action::Rate), (c.expand, Action::Expand)] {
            if let Some(button) = button {
                let (ax, ay) = center(button);
                assert_eq!(note_view::hit(player, ax, ay, video, speed), action);
            }
        }
    }
    ui.history.test_plan_builds()
}

unsafe fn overlay(a: &App, dc: HDC, frame: &Frame, video: bool, errors: bool) {
    SetBkMode(dc, TRANSPARENT as i32);
    let g = a.geo.get();
    let t = crate::view::theme();
    let p = Pen {
        dc,
        g,
        fonts: &a.fonts.borrow(),
        underlay: None,
    };
    let m = a.model.borrow();
    let ui = a.ui.borrow();
    if video {
        let rect = ui.history.note_rect(VIDEO).unwrap();
        let item = m.row(VIDEO).unwrap().data.attachment.as_deref().unwrap();
        let [x, y, w, h] = rect;
        let outside = GetPixel(dc, g.s(x + 4), g.s(y + 4));
        let initial = GetPixel(dc, g.s(x + w / 2), g.s(y + h / 2));
        note_view::paint_video(
            &p,
            a,
            item,
            rect,
            t.wall,
            State {
                frame: Some(frame),
                rate: a
                    .note_speed_available(&m.row(VIDEO).unwrap().data)
                    .then_some("1×"),
                ..state()
            },
        );
        assert_eq!(outside, GetPixel(dc, g.s(x + 4), g.s(y + 4)));
        assert_ne!(initial, GetPixel(dc, g.s(x + w / 2), g.s(y + h / 2)));
        // 8.2 / 19 has passed the right side, but not the left.
        let played = GetPixel(dc, g.s(x + w - 3), g.s(y + h / 2));
        let rest = GetPixel(dc, g.s(x + 2), g.s(y + h / 2));
        assert_ne!(played, rest);
        return;
    }
    for id in [VOICE, REPLY] {
        let msg = &m.row(id).unwrap().data;
        let item = msg.attachment.as_deref().unwrap();
        let rect = ui.history.note_rect(id).unwrap();
        let [x, y, w, h] = rect;
        let bg = if msg.out { t.own } else { t.bubble };
        let rate = Some(if msg.out { "1×" } else { "1,5×" });
        let s = match (id, errors) {
            (VOICE, false) => State { rate, ..state() },
            (REPLY, false) => continue,
            (VOICE, true) => State {
                playing: false,
                position: 0.,
                loading: true,
                rate,
                ..state()
            },
            _ => State {
                playing: false,
                position: 0.,
                duration: 8.,
                error: "Ошибка чтения",
                rate,
                ..state()
            },
        };
        p.fill(x, y, w, h, bg);
        note_view::paint_voice(&p, item, rect, bg, s);
    }
}

#[test]
#[ignore = "hidden native voice and video note controls with synthetic waveform and BGRA frames"]
fn native_voice_and_round_video() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let image = Landscape::create();
        let frame = sample();
        let a = channel_fixture();
        scene(&a, &image, None);
        a.input_visible();
        for (w, h, side, scale, theme, suffix) in [
            (1100, 775, 0, 100, 1, ""),
            (710, 875, 308, 130, 2, "-narrow-130"),
        ] {
            size(&a, w, h, side, scale, theme, false);
            settle_pictures(&a, 1);
            let builds = verify(&a);
            crate::check::frame(&a, &format!("conversation-notes{suffix}"));
            for (name, video, errors) in [
                ("voice", false, false),
                ("round-video", true, false),
                ("note-status", false, true),
            ] {
                crate::check::frame_with(&a, &format!("conversation-{name}{suffix}"), |dc| {
                    overlay(&a, dc, &frame, video, errors)
                });
            }
            assert_eq!(verify(&a), builds);
        }
        size(&a, 710, 465, 308, 130, 2, false);
        a.scroll.set(0);
        settle(&a);
        {
            let ui = a.ui.borrow();
            let full = ui.history.note_rect(VIDEO).expect("partly visible circle");
            let clipped = ui
                .hits
                .iter()
                .find(|hit| hit.id == VIDEO)
                .unwrap()
                .media
                .unwrap();
            assert!(full[1] < clipped[1]);
            let (x, y) = center(full);
            assert_eq!(note_view::hit(full, x, y, true, false), Action::Toggle);
        }
        a.model.borrow_mut().stream = true;
        settle(&a);
        {
            let ui = a.ui.borrow();
            assert!(ui.history.notes.is_empty() && ui.speech_hits.is_empty());
        }
        assert!(a.session.borrow().is_none());
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.files.borrow_mut().pictures.clear();
        DestroyWindow(a.hwnd);
    }
}

#[test]
#[ignore = "isolated window, synthetic silent Ogg and square MP4"]
fn native_inline_media_controls_and_revocation() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let image = Landscape::create();
        let audio = crate::record_ui::test_voice_file(4);
        let video = std::path::PathBuf::from(std::env::var_os("HADAL_TEST_FRAMES").unwrap())
            .join("gallery-native-note.mp4");
        let a = channel_fixture();
        scene(&a, &image, Some((&audio.path, video.to_str().unwrap())));
        a.input_visible();
        size(&a, 1100, 775, 0, 100, 1, false);
        settle_pictures(&a, 1);
        let wait = |id: i64, playing: bool, seek: Option<f64>| {
            let start = Instant::now();
            let msg = a.model.borrow().row(id).unwrap().data.clone();
            loop {
                let mut event: MSG = std::mem::zeroed();
                while PeekMessageW(&mut event, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&event);
                    DispatchMessageW(&event);
                }
                a.audio_tick();
                let ready = a.with_note(&msg, msg.attachment.as_ref().unwrap(), |s| {
                    assert!(
                        s.active && s.error.is_empty(),
                        "{id} active={} error={}",
                        s.active,
                        s.error
                    );
                    assert!(
                        start.elapsed() < Duration::from_secs(10),
                        "id {id} expected playing={playing} seek={seek:?}, playing {} at {} / {} frame {}",
                        s.playing,
                        s.position,
                        s.duration,
                        s.frame.is_some()
                    );
                    !s.loading
                        && !s.converting
                        && s.playing == playing
                        && s.position > 0.08
                        && (id != VIDEO || s.frame.is_some())
                        && seek.is_none_or(|t| (s.position - t).abs() < 0.3)
                });
                if ready {
                    break;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
        };
        for (id, round, mid) in [(VOICE, false, 2.), (VIDEO, true, 3.5)] {
            let rect = a.ui.borrow().history.note_rect(id).unwrap();
            let msg = a.model.borrow().row(id).unwrap().data.clone();
            let c = note_view::controls(rect, round, a.note_speed_available(&msg));
            let (x, y) = center(c.toggle);
            a.click(x, y);
            wait(id, true, None);
            assert!(a.key(VK_SPACE, a.hwnd));
            wait(id, false, None);
            let (x, y) = if round {
                (rect[0] + rect[2] / 2, rect[1] + rect[3] - 4)
            } else {
                center(c.seek)
            };
            // A queued redraw must not change hit targets before the next paint.
            a.redraw();
            let live_rect = a.ui.borrow().history.note_rect(id).unwrap();
            assert_eq!(rect, live_rect, "layout shifted during playback");
            assert!(
                matches!(note_view::hit(rect,x,y,round,c.rate.is_some()),Action::Seek(v) if (v-0.5).abs()<0.03)
            );
            a.click(x, y);
            wait(id, false, Some(mid));
            assert!(a.key(VK_SPACE, a.hwnd));
            wait(id, true, None);
            crate::check::frame(
                &a,
                if round {
                    "inline-video-playing"
                } else {
                    "inline-voice-playing"
                },
            );
        }
        assert!(!a.audio_requested(710, VOICE));
        a.model.borrow_mut().stream = true;
        a.audio_reconcile();
        assert!(!a.audio_requested(710, VIDEO));
        assert!(a.session.borrow().is_none());
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.files.borrow_mut().pictures.clear();
        DestroyWindow(a.hwnd);
    }
}
