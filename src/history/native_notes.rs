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

#[test]
#[ignore = "synthetic transcripts, no session, transport, microphone or playback"]
fn native_inline_transcription() {
    use crate::{media::Speech, speech_ui::Button};
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let image = Landscape::create();
        let a = channel_fixture();
        scene(&a, &image, None);
        assert!(a.session.borrow().is_none());
        a.input_visible();
        let msg = |id: i64| a.model.borrow().row(id).unwrap().data.clone();
        let set = |id: i64, speech: Speech| {
            let mut m = a.model.borrow_mut();
            let i = m.ids[&710];
            let row = m.chats[i]
                .recent
                .iter_mut()
                .find(|r| r.data.id == id)
                .unwrap();
            row.data.attachment.as_mut().unwrap().speech = speech;
            m.history_version = m.history_version.wrapping_add(1);
        };
        let voice_text = "Успела! Я у старой пристани. Возьми термос, здесь уже прохладно.";
        let video_text = "Смотри, как свет ложится на воду. Видишь лодку у берега? Я рядом.";
        set(VOICE, Speech::Text(voice_text.into()));
        set(VIDEO, Speech::Text(video_text.into()));
        size(&a, 1100, 950, 0, 100, 1, false);
        settle_pictures(&a, 1);
        let click = |id: i64| {
            let (button, player) = {
                let ui = a.ui.borrow();
                let b = ui.speech_hits.iter().find(|(_, i)| *i == id).unwrap().0;
                (b, ui.history.note_rect(id).unwrap())
            };
            let (x, y) = center(button);
            assert_eq!(button[1], player[1] + player[3]);
            assert_eq!(
                note_view::hit(player, x, y, id == VIDEO, true),
                Action::None
            );
            a.click(x, y);
            settle(&a);
            assert!(!a.audio_requested(710, id));
        };
        for (id, original) in [(VOICE, voice_text), (VIDEO, video_text)] {
            let before = a.ui.borrow().history.rows[&id].h;
            assert_eq!(a.speech_view(&msg(id)).unwrap().button, Button::Show);
            assert!(!a
                .speech_accessible_label(&msg(id))
                .unwrap()
                .contains(original));
            click(id);
            {
                let ui = a.ui.borrow();
                let row = &ui.history.rows[&id];
                assert!(row.h > before && row.transcript.is_some() && !row.speech_inline);
                let hit = ui.hits.iter().find(|h| h.id == id).unwrap();
                let [x, y, w, h] = hit.media.unwrap();
                let body_y = y + h + 6;
                assert!(crate::composer_geometry::contains(
                    hit.rect,
                    x + w / 2,
                    body_y
                ));
                assert!(!crate::composer_geometry::contains(
                    hit.media.unwrap(),
                    x + w / 2,
                    body_y
                ));
                assert!(ui.speech_hits.iter().any(|(_, i)| *i == id));
            }
            let name = a.speech_accessible_label(&msg(id)).unwrap();
            assert!(name.contains(original) && name.contains("Свернуть"));
            click(id);
            assert_eq!(a.ui.borrow().history.rows[&id].h, before);
            click(id);
        }
        crate::check::frame(&a, "conversation-transcript");
        let line_height = a.ui.borrow().history.rows[&VOICE].h;
        // A corrected result can have exactly the same byte count.
        let corrected = voice_text.replace(' ', "\n");
        assert_eq!(voice_text.len(), corrected.len());
        set(VOICE, Speech::Text(corrected));
        settle(&a);
        assert!(a.ui.borrow().history.rows[&VOICE].h > line_height);
        set(VOICE, Speech::Text(voice_text.into()));
        settle(&a);
        assert_eq!(a.ui.borrow().history.rows[&VOICE].h, line_height);
        size(&a, 710, 1010, 308, 130, 2, false);
        let builds = a.ui.borrow().history.test_plan_builds();
        crate::check::frame(&a, "conversation-transcript-narrow-130");
        assert_eq!(a.ui.borrow().history.test_plan_builds(), builds);
        size(&a, 1100, 930, 0, 100, 1, false);
        a.scroll.set(0);
        settle(&a);
        let wait = |op: &str, age: u64| {
            a.files
                .borrow_mut()
                .speech
                .test_speech_wait(&msg(REPLY), op, age)
        };
        let extra = wait("speech_request", 0);
        assert!(a.speech_event(&json!({"@type":"ok","@extra":extra})));
        let mut content = voice(5207, 8, 2);
        content["voice_note"]["speech_recognition_result"] = json!({
            "@type":"speechRecognitionResultPending","partial_text":"Нашла тебя! Сейчас подойду"});
        let update = json!({"@type":"updateMessageContent","chat_id":710,"message_id":REPLY,"new_content":content});
        assert!(!a.speech_event(&update));
        a.model.borrow_mut().handle(&update);
        settle(&a);
        assert_eq!(
            a.speech_view(&msg(REPLY)).unwrap().button,
            Button::HidePartial
        );
        crate::check::frame(&a, "conversation-transcript-pending");
        set(REPLY, Speech::None);
        let extra = wait("speech_props", 0);
        assert!(
            a.speech_event(&json!({"@type":"messageProperties","can_be_saved":true,
            "can_recognize_speech":false,"@extra":extra}))
        );
        settle(&a);
        assert_eq!(a.speech_view(&msg(REPLY)).unwrap().button, Button::Retry);
        assert!(a.ui.borrow().history.rows[&REPLY].transcript.is_some());
        crate::check::frame(&a, "conversation-transcript-error");
        click(REPLY);
        assert!(a
            .speech_accessible_label(&msg(REPLY))
            .unwrap()
            .contains("Нет связи"));
        let late = wait("speech_props", 21);
        a.speech_tick();
        assert!(
            a.speech_event(&json!({"@type":"messageProperties","can_be_saved":true,
            "can_recognize_speech":true,"@extra":late}))
        );
        assert!(a
            .speech_accessible_label(&msg(REPLY))
            .unwrap()
            .contains("не ответил"));
        set(
            REPLY,
            Speech::Pending("Мы остановились у старой пристани.".into()),
        );
        let extra = wait("speech_refresh", 0);
        a.scroll.set(0);
        a.redraw();
        settle(&a);
        assert!(a.ui.borrow().history.rows[&REPLY].transcript.is_some());
        let long=format!("{}\nПоследняя строка.","Мы остановились у старой пристани. С воды дует прохладный ветер, но солнце ещё греет. ".repeat(205));
        let mut refreshed = message(REPLY);
        refreshed["@extra"] = extra;
        refreshed["content"] = voice(5207, 8, 2);
        refreshed["content"]["voice_note"]["speech_recognition_result"] = json!({
            "@type":"speechRecognitionResultText","text":long});
        let version = a.model.borrow().history_version;
        assert!(a.speech_event(&refreshed));
        assert_ne!(a.model.borrow().history_version, version);
        settle(&a);
        assert_eq!(
            a.speech_view(&msg(REPLY)).unwrap().text.as_deref(),
            Some(long.as_str())
        );
        assert!(a.ui.borrow().history.rows[&REPLY].h > a.geo.get().h);
        assert!(a.ui.borrow().speech_hits.iter().any(|(_, id)| *id == REPLY));
        crate::check::frame(&a, "conversation-transcript-long");
        a.scroll.set(0);
        settle(&a);
        let visible_top =
            a.ui.borrow()
                .hits
                .iter()
                .find(|h| h.id == REPLY && h.media.is_none())
                .expect("scrolled beyond playback")
                .rect[1];
        assert!(a.ui.borrow().history.note_rect(REPLY).is_none());
        a.speech_action(&msg(REPLY));
        assert_eq!(
            a.model.borrow().selected().unwrap().anchor.get(),
            Some((REPLY, visible_top))
        );
        settle(&a);
        assert!(a.ui.borrow().history.rows[&REPLY].transcript.is_none());
        assert!(a.ui.borrow().history.note_rect(REPLY).is_some());
        a.model.borrow_mut().stream = true;
        settle(&a);
        assert!(a.ui.borrow().speech_hits.is_empty());
        assert!(a
            .ui
            .borrow()
            .history
            .rows
            .values()
            .all(|r| r.transcript.is_none()));
        assert!(a.speech_accessible_label(&msg(VOICE)).is_none());
        a.model.borrow_mut().stream = false;
        settle(&a);
        assert_eq!(a.speech_view(&msg(VOICE)).unwrap().button, Button::Show);
        set(REPLY, Speech::None);
        let old_msg = msg(REPLY);
        let old_extra = wait("speech_props", 0);
        let choose = |id: i64| {
            let mut m = a.model.borrow_mut();
            let index = m.ids[&id];
            m.choose(index, String::new());
            drop(m);
            settle(&a);
        };
        choose(post_fixture::CHAT);
        assert!(a.speech_accessible_label(&old_msg).is_none());
        choose(710);
        assert!(
            a.speech_event(&json!({"@type":"messageProperties","can_be_saved":true,
            "can_recognize_speech":true,"@extra":old_extra}))
        );
        assert_eq!(a.speech_view(&msg(REPLY)).unwrap().button, Button::Start);
        assert!(a.session.borrow().is_none() && !a.busy.get());
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        a.files.borrow_mut().pictures.clear();
        DestroyWindow(a.hwnd);
    }
}
