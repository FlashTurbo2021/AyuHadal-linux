//! Windows integration smoke test. Never displays the window or accesses the network.
use super::*;
#[allow(dead_code)]
#[path = "../build.rs"]
mod app_icon;

#[link(name = "user32")]
extern "system" {
    fn GetGuiResources(process: HANDLE, flags: u32) -> u32;
}

unsafe fn gdi_count() -> u32 {
    // Pseudo handle for the current process.
    GetGuiResources(-1isize as HANDLE, 0)
}

unsafe fn frame(a: &App, name: &str) {
    offscreen(a, |dc, w, h| {
        let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") else {
            return;
        };
        if name == "Hadal-Menu" {
            popup::draw_for_test(dc, a.geo.get().dpi, 766, 175);
        }
        let pic = GetCurrentObject(dc, OBJ_BITMAP as u32);
        let mut info: BITMAPINFO = zeroed();
        let size = (w * h * 4) as u32;
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = vec![0u8; size as usize];
        let temp = CreateCompatibleBitmap(dc, 1, 1);
        SelectObject(dc, temp);
        let rows = GetDIBits(
            dc,
            pic,
            0,
            h as u32,
            bits.as_mut_ptr() as _,
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(dc, pic);
        DeleteObject(temp);
        assert_eq!(rows, h);
        let mut out = Vec::new();
        out.extend(*b"BM");
        out.extend((54 + size).to_le_bytes());
        out.extend([0; 4]);
        out.extend(54u32.to_le_bytes());
        out.extend(40u32.to_le_bytes());
        out.extend(w.to_le_bytes());
        out.extend(h.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend([0; 16]);
        out.extend(bits);
        std::fs::write(
            std::path::PathBuf::from(dir).join(format!("{name}.bmp")),
            out,
        )
        .unwrap();
    });
}

#[test]
fn win32_scenario() {
    unsafe {
        let _apartment=accessibility::Apartment::new();let _graphics=rich_layout::ThreadGraphics;
        let a = create().unwrap();
        assert_ne!(GetClassLongPtrW(a.hwnd, GCLP_HICON), 0);
        assert!(!a.fonts.borrow().0.iter().any(|f| f.is_null()));
        let dc = GetDC(a.hwnd);
        let old_font = SelectObject(dc, a.fonts.borrow().0[BODY]);
        let mut face = [0u16; 64];
        GetTextFaceW(dc, face.len() as i32, face.as_mut_ptr());
        eprintln!(
            "Text face: {}",
            String::from_utf16_lossy(&face).trim_matches('\0')
        );
        SelectObject(dc, old_font);
        ReleaseDC(a.hwnd, dc);

        a.reset_model("", false, false);
        frame(&a, "hadal-login");
        assert!(a.model.borrow().selected().is_none());
        a.reset_model("Тестовый профиль", false, false);
        {
            let mut m = a.model.borrow_mut();
            m.ready = true;
            m.me = 11;
            m.status = "В сети".into();
            m.handle(&serde_json::json!({"@type":"updateNewChat","chat":{"id":100,"type":{"@type":"chatTypePrivate","user_id":100},"title":"Тестовый диалог","positions":[{"list":{"@type":"chatListMain"},"order":"95"}]}}));
            m.handle(&serde_json::json!({"@type":"updateNewMessage","message":{"id":1,"chat_id":100,"date":1700000000,"content":{"@type":"messageText","text":{"text":"Проверка отображения длинного сообщения и переноса строк в тёмной теме"}}}}));
            m.sort_live();
        }
        a.select(0);
        assert!(a.model.borrow().can_write());
        crate::hotkey_ui::verify_dispatch(&a);
        // Real RichEdit control, not a string-only fixture. Keep Unicode and
        // all line breaks while switching chats and recalling the old draft.
        let note="Первая 😀\n\nТретья 👩‍💻";
        a.update_input(&accounts::wide(note));
        assert_eq!(get_text(a.editor),note);
        assert!(SendMessageW(a.editor,windows_sys::Win32::UI::Controls::EM_GETLINECOUNT,0,0)>=3);
        rich::verify_format_menu(&a);
        let first=a.model.borrow().active;
        let second={let mut m=a.model.borrow_mut();m.handle(&serde_json::json!({"@type":"updateNewChat","chat":{"id":200,"type":{"@type":"chatTypePrivate","user_id":200},"title":"Другой диалог","positions":[{"list":{"@type":"chatListMain"},"order":"94"}]}}));m.ids[&200]};
        a.model.borrow_mut().sort_live();
        accessibility::verify_provider(&a,second);
        a.select(second);a.update_input(&accounts::wide("Второй\nчерновик"));
        a.select(first);assert_eq!(get_text(a.editor),note);
        a.select(second);assert_eq!(get_text(a.editor),"Второй\nчерновик");a.select(first);
        // Two chats may have the same message ID. The local Dev archive
        // must never associate previous text or a deletion with the other.
        {let mut r=a.resume.borrow_mut();r.loaded=true;r.dev_archive.deleted=true;r.dev_archive.edited=true;}
        for chat in [100,200]{a.dev_archive_event(&serde_json::json!({"@type":"chat","id":chat,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0}));a.dev_archive_event(&serde_json::json!({"@type":"updateNewMessage","message":{"id":42,"chat_id":chat,"date":1700000000,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":format!("Тест {chat}")}}}}));}
        a.dev_archive_event(&serde_json::json!({"@type":"updateMessageContent","chat_id":100,"message_id":42,"new_content":{"@type":"messageText","text":{"text":"Правка"}}}));
        a.dev_archive_event(&serde_json::json!({"@type":"updateMessageEdited","chat_id":100,"message_id":42,"edit_date":1700000010}));
        a.dev_archive_event(&serde_json::json!({"@type":"updateDeleteMessages","chat_id":200,"message_ids":[42],"is_permanent":true,"from_cache":false}));
        let packet=a.resume.borrow().dev_archive.packet();assert_eq!(packet["rows"][0]["previous"],"Тест 100");assert_eq!(packet["rows"][1]["previous"],"Тест 200");
        a.dev_archive_event(&serde_json::json!({"@type":"updateChatMessageAutoDeleteTime","chat_id":100,"message_auto_delete_time":30}));
        assert_eq!(a.resume.borrow().dev_archive.packet()["rows"].as_array().unwrap().len(),1);
        // Three ordinary messages; edit the middle twice, including a pure
        // formatting change, then delete it. Its copy is local only, ordered
        // by original date/ID, no cache-eviction or duplicate row on restart.
        a.dev_archive_event(&serde_json::json!({"@type":"updateChatMessageAutoDeleteTime","chat_id":100,"message_auto_delete_time":0}));
        for (mid,body) in [(10,"Первая"),(20,"Середина"),(30,"Третья")]{let v=serde_json::json!({"@type":"updateNewMessage","message":{"id":mid,"chat_id":100,"date":1700000020+mid,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":body}}}});a.dev_archive_event(&v);a.model.borrow_mut().handle(&v);}
        let meta=|ts|serde_json::json!({"@type":"updateMessageEdited","chat_id":100,"message_id":20,"edit_date":ts});
        let content=|bold:bool|serde_json::json!({"@type":"updateMessageContent","chat_id":100,"message_id":20,"new_content":{"@type":"messageText","text":{"text":"Вторая версия","entities":if bold{serde_json::json!([{"offset":0,"length":6,"type":{"@type":"textEntityTypeBold"}}])}else{serde_json::json!([])}}}});
        for e in [meta(1700000100),content(false),content(true),meta(1700000101)]{a.dev_archive_event(&e);a.model.borrow_mut().handle(&e);}
        {let r=a.resume.borrow();let versions=r.dev_archive.edit_versions(100,20);assert_eq!(versions.len(),2);assert_eq!(versions[0]["previous"],"Середина");assert_eq!(versions[1]["previous"],"Вторая версия");assert!(versions[1]["styles_changed"]==true);}
        let cache=serde_json::json!({"@type":"updateDeleteMessages","chat_id":100,"message_ids":[20],"is_permanent":false,"from_cache":true});a.dev_archive_event(&cache);
        let deletion=serde_json::json!({"@type":"updateDeleteMessages","chat_id":100,"message_ids":[20],"is_permanent":true,"from_cache":false});a.dev_archive_event(&deletion);a.model.borrow_mut().handle(&deletion);
        {let r=a.resume.borrow();let m=a.model.borrow();let c=&m.chats[m.ids[&100]];let ghosts=r.dev_archive.deleted_lines(c,m.me);assert_eq!(ghosts.iter().filter(|l|l.data.id==20).count(),1);let ghost=ghosts.iter().find(|l|l.data.id==20).unwrap();assert_eq!(ghost.body,"Вторая версия");assert!(ghost.data.local_deleted);assert!(c.recent.iter().all(|l|l.data.id!=20));let mut restored=crate::dev_archive::State::load(&r.dev_archive.packet());restored.policy.event(&serde_json::json!({"@type":"chat","id":100,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0}));assert_eq!(restored.deleted_lines(c,m.me).iter().filter(|l|l.data.id==20).count(),1);}
        // Keep the color-compositing assertion independent of an account.
        let dc=GetDC(a.hwnd);let mem=CreateCompatibleDC(dc);let bmp=CreateCompatibleBitmap(dc,24,24);let old=SelectObject(mem,bmp);let rect=RECT{left:0,top:0,right:24,bottom:24};FillRect(mem,&rect,GetStockObject(BLACK_BRUSH));assert!(crate::gdi::paint_faded(mem,rect,|d|{FillRect(d,&rect,GetStockObject(WHITE_BRUSH));}));let p=GetPixel(mem,12,12);for shift in [0,8,16]{assert!((126..=129).contains(&((p>>shift)&255)));}SelectObject(mem,old);DeleteObject(bmp);DeleteDC(mem);ReleaseDC(a.hwnd,dc);
        frame(&a,"hadal-local-deleted-preview");
        assert!(a.ui.borrow().hits.iter().all(|h|h.id!=20));
        a.resume.replace(Default::default());
        a.update_input(&accounts::wide(""));
        frame(&a, "hadal-test");
        navigation_scenario(&a);
        a.reset_model("", false, true);
        frame(&a, "waves");
        SetWindowTextW(a.editor, w!("Текст до настроек"));
        let g = a.geo.get();
        a.click(g.side - 34, 28);
        assert!(a.panel.open() && !a.show_editor());
        frame(&a, "Hadal-Settings");
        a.click(80, 86 + 2 * 46 + 12);
        frame(&a, "Hadal-Downloads");
        a.click(80, 86 + 4 * 46 + 12);
        frame(&a, "Hadal-About");
        a.key(VK_ESCAPE, a.hwnd);
        assert!(!a.panel.open() && a.show_editor());
        assert_eq!(get_text(a.editor), "Текст до настроек");
        SetWindowTextW(a.editor, w!(""));
        attachment_scenario(&a);
        a.reset_model("", false, true);
        a.test_code_extras();
        check_motion(&a);
        a.clock.borrow_mut().time = 3.0;
        frame(&a, "waves3");
        a.change_wall();
        frame(&a, "stars");
        a.change_wall();
        frame(&a, "plain");
        assert_eq!(a.model.borrow().wallpaper, 0);
        assert!(a.clock.borrow().last.is_none());
        SetWindowTextW(a.editor, w!("Тест черновика"));
        SetWindowTextW(a.search, w!("сТудИя"));
        assert_eq!(a.model.borrow().filtered().next(), Some(1));
        a.key(VK_RETURN, a.search);
        assert_eq!(a.model.borrow().active, 1);
        assert_eq!(a.model.borrow().chats[1].unread, 0);
        a.key(VK_ESCAPE, a.search);
        assert!(a.model.borrow().query.is_empty());
        a.click(119, TOP + 30);
        assert_eq!(get_text(a.editor), "Тест черновика");
        a.key(VK_RETURN, a.editor);
        assert!(get_text(a.editor).is_empty());
        assert_eq!(
            a.model.borrow().messages(0).next().unwrap().2,
            "Тест черновика"
        );
        a.click(a.geo.get().side - 31, 20);
        assert!(a.panel.open());
        a.close_settings();
        a.change_wall();
        assert_eq!(a.model.borrow().wallpaper, 1);
        frame(&a, "dark");
        let dpi = a.geo.get().dpi;
        SetWindowPos(
            a.hwnd,
            null_mut(),
            0,
            0,
            scale(755, dpi),
            scale(485, dpi),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        SetWindowTextW(
            a.editor,
            w!("Проверяю, как переносится текст на несколько строк в узком окне. Всё хорошо?"),
        );
        let g=a.geo.get();
        let emoji=g.composer().emoji;
        a.click(emoji[0]+emoji[2]/2,emoji[1]+emoji[3]/2);
        assert!(a.picker_open());
        a.click(emoji[0]+emoji[2]/2,emoji[1]+emoji[3]/2);
        assert!(!a.picker_open());
        let send=g.composer().send;
        let draft=get_text(a.editor);
        assert!(!draft.is_empty());
        a.click(send[0]+send[2]/2,send[1]+send[3]/2);
        assert!(get_text(a.editor).is_empty(),"clicking native send must clear the submitted draft");
        assert_eq!(a.model.borrow().selected().unwrap().recent.last().unwrap().data.text,draft);
        frame(&a, "small");
        for _ in 0..15 {
            SetWindowTextW(a.editor, w!("Проверка прокрутки"));
            a.local_send();
        }
        // Cold loaded window: exact geometry only after bounded progressive slices.
        let anchor_id=10060;let anchor_y=HEAD+22;
        {let mut m=a.model.borrow_mut();let i=m.active;let c=&mut m.chats[i];c.recent=(0..135).map(|j|{
            let id=10000+j;let text=match j%3{0=>"Длинная строка 😀 العربية: ссылка https://example.invalid ".repeat(10),1=>"Короткий текст".into(),_=>"Код и форматирование\nfn example() { }\n".repeat(6)};
            model::Line{data:dialogs::Message{id,date:1700000000+j,out:j%2==0,plain:true,text:text.clone(),format:serde_json::json!({"text":text,"entities":[]}),..Default::default()},time:"12:00".into(),body:text}
        }).collect();c.anchor.set(Some((anchor_id,anchor_y)));m.history_version=m.history_version.wrapping_add(1);}
        a.redraw();offscreen(&a,|_,_,_|{});
        let(measured,all)=a.ui.borrow().history.test_progress();assert_eq!(all,135);assert!((1..=12).contains(&measured));assert!(a.ui.borrow().history.pending());assert!(a.history_test_track().is_none());
        for _ in 0..135{if !a.ui.borrow().history.pending(){break}let before=a.ui.borrow().history.test_progress().0;assert!(a.history_test_track().is_none());offscreen(&a,|_,_,_|{});let after=a.ui.borrow().history.test_progress().0;assert!((before+1..=before+12).contains(&after));}
        assert!(!a.ui.borrow().history.pending());assert_eq!(a.ui.borrow().history.test_progress(),(135,135));
        let origin=a.composer_bands(&a.model.borrow()).sender_top-21;let top=a.ui.borrow().history.test_anchor_top(anchor_id).expect("measured anchor");assert_eq!(origin+a.scroll.get()-top,anchor_y);
        a.wheel(a.geo.get().w,420);offscreen(&a,|_,_,_|{});assert!(a.scroll.get()>0);
        a.wheel(a.geo.get().w,2_000_000);offscreen(&a,|_,_,_|{});assert!(a.scroll.get()<2_000_000);
        // Exercise the actual pointer dispatch, not a standalone geometry helper.
        let jump=a.history_jump_rect().expect("jump-to-latest must render when scrolled");
        let g=a.geo.get();
        let click_lp=|x:i32,y:i32|((g.s(y) as u16 as u32)<<16|g.s(x) as u16 as u32)as isize;
        let before_scroll=a.scroll.get();
        let (thumb_top,thumb_h)=a.history_test_thumb();
        let [tx,ty,tw,th]=a.history_test_track().expect("loaded scrollbar");
        let (press_x,press_y)=(tx+tw/2,thumb_top+thumb_h/2);
        let lp=click_lp(press_x,press_y);
        assert_eq!((g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32)),(press_x,press_y));
        eprintln!("[scroll native] ready hit={} window_visible={} capture_before={:?} track={:?} thumb={:?} point={:?} scroll={} busy={} panel={} picker={} contact={} locked={} zoom={} forward={}",
            a.history_nav_hit(press_x,press_y),IsWindowVisible(a.hwnd),GetCapture(),[tx,ty,tw,th],(thumb_top,thumb_h),(press_x,press_y),before_scroll,a.busy.get(),a.panel.open(),a.picker_open(),a.contact_is_open(),a.locked.get(),a.ui.borrow().zoom.is_some(),!a.ui.borrow().forward.is_empty());
        assert!(a.history_nav_hit(press_x,press_y),"thumb center must be an actual history hit");
        SendMessageW(a.hwnd,WM_LBUTTONDOWN,0,lp);
        eprintln!("[scroll native] dragging={} capture_after={:?}",a.history_scroll_dragging(),GetCapture());
        assert!(a.history_scroll_dragging());
        if IsWindowVisible(a.hwnd)==0{assert_ne!(GetCapture(),a.hwnd,"hidden fixture must not capture another user's pointer");}
        SendMessageW(a.hwnd,WM_MOUSEMOVE,1,click_lp(tx+tw/2,ty+th-2));
        SendMessageW(a.hwnd,WM_LBUTTONUP,0,click_lp(tx+tw/2,ty+th-2));
        assert!(!a.history_scroll_dragging());
        assert!(a.scroll.get()<before_scroll);
        a.history_scroll_to(before_scroll,true);
        offscreen(&a,|_,_,_|{});
        SendMessageW(a.hwnd,WM_LBUTTONDOWN,0,click_lp(tx+tw/2,ty+th-3));
        SendMessageW(a.hwnd,WM_LBUTTONUP,0,click_lp(tx+tw/2,ty+th-3));
        assert!(a.scroll.get()<before_scroll);
        offscreen(&a,|_,_,_|{});
        if let Some(r)=a.history_jump_rect(){SendMessageW(a.hwnd,WM_LBUTTONDOWN,0,click_lp(r[0]+r[2]/2,r[1]+r[3]/2));}
        assert_eq!(a.scroll.get(),0);
        offscreen(&a,|_,_,_|{});
        assert!(a.history_jump_rect().is_none());
        assert!(jump[2]>0&&jump[3]>0);
        let(session,commands,_events)=network::memory_session();assert!(a.session.replace(Some(session)).is_none());
        let old_ready={let mut m=a.model.borrow_mut();let old=m.ready;m.ready=true;let i=m.active;let c=&mut m.chats[i];c.has_more=true;for row in &mut c.recent{row.data.chat_id=701;}m.history_version=m.history_version.wrapping_add(1);old};
        a.redraw();offscreen(&a,|_,_,_|{});assert!(a.ui.borrow().history.pending());a.wheel(a.geo.get().w,2_000_000);assert!(a.nav.scroll.borrow().test_deferred());assert!(commands.try_recv().is_err());
        for _ in 0..135{if !a.ui.borrow().history.pending(){break}offscreen(&a,|_,_,_|{});}
        assert!(!a.ui.borrow().history.pending());SendMessageW(a.hwnd,history_scroll::LAYOUT_READY,0,0);let page=commands.try_recv().expect("deferred wheel without additional input");assert_eq!(page["@type"],"getChatHistory");assert_eq!(page["chat_id"],701);assert_eq!(page["from_message_id"],10000);
        SendMessageW(a.hwnd,history_scroll::LAYOUT_READY,0,0);assert!(commands.try_recv().is_err());a.session.borrow_mut().take();{let mut m=a.model.borrow_mut();m.ready=old_ready;let i=m.active;let c=&mut m.chats[i];c.has_more=false;c.loading=false;c.retry=None;}a.history_latest(true);

        a.click(110, 110);
        assert!(a.model.borrow().only_unread);
        a.click(25, TOP + 15);
        assert_eq!(a.model.borrow().active, 3);
        assert_eq!(a.scroll.get(), 0);
        let before = gdi_count();
        let cache_before = rich_layout::retained_test_gdi_objects();
        let cycle=|| {
            for i in 0..300 {
                a.select(i % demo::CHATS.len());
                if i % 10 == 0 { a.change_wall(); }
                offscreen(&a, |_, _, _| {});
            }
        };
        cycle();
        let after = gdi_count();
        let cache_after = rich_layout::retained_test_gdi_objects();
        let sum=|(a,b,c):(u32,u32,u32)|a+b+c;
        println!("GDI across 300 redraws: {before} -> {after}; retained raster/DC/surface {cache_before:?} -> {cache_after:?}");
        assert!(before>0);
        assert!(after.saturating_sub(sum(cache_after))<=before.saturating_sub(sum(cache_before))+2,"unaccounted GDI growth");
        cycle();
        let stable = gdi_count();
        let cache_stable = rich_layout::retained_test_gdi_objects();
        println!("GDI across another 300 redraws: {after} -> {stable}; retained {cache_stable:?}");
        assert!(stable <= after + 2,"GDI must not keep growing after warming");
        assert!(stable.saturating_sub(sum(cache_stable))<=before.saturating_sub(sum(cache_before))+2,"unaccounted GDI growth after warm cycle");
        if std::env::var_os("HADAL_TEST_TRAY").as_deref()==Some(std::ffi::OsStr::new("1")){a.test_tray_roundtrip();}else{assert_ne!(DestroyWindow(a.hwnd), 0);}
    }
}

// Render a short preview only if the optional export path is provided.
// The first two frames exercise the incremental painting path even on CI.
unsafe fn check_motion(a: &App) {
    use std::{
        io::Write,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    let output = std::env::var_os("HADAL_TEST_VIDEO");
    a.bench_motion.set(true);
    a.sync_motion();
    offscreen(a, |dc, w, h| {
        let g = a.geo.get();
        let region = motion::area(g);
        let mut ff = output.map(|file| {
            Command::new("ffmpeg.exe")
                .creation_flags(0x0800_0000)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "bgr0",
                    "-s",
                    &format!("{w}x{h}"),
                    "-framerate",
                    "20",
                    "-i",
                    "pipe:0",
                    "-vf",
                    "pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                    "-an",
                    "-c:v",
                    "libx264",
                    "-threads",
                    "2",
                    "-preset",
                    "fast",
                    "-crf",
                    "14",
                    "-movflags",
                    "+faststart",
                ])
                .arg(file)
                .stdin(Stdio::piped())
                .spawn()
                .expect("ffmpeg")
        });
        let pic = GetCurrentObject(dc, OBJ_BITMAP as u32);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = vec![0u8; (w * h * 4) as usize];
        let temp = CreateCompatibleBitmap(dc, 1, 1);
        let mut previous = Vec::new();
        let fast = region.right - region.left <= 1152 && region.bottom - region.top <= 820;
        for i in 0..if ff.is_some() { 240 } else { 2 } {
            let time = if ff.is_some() {
                i as f32 / 20.
            } else {
                i as f32 * 2.7
            };
            let kind = if i < 145 { 1 } else { 2 };
            a.clock.borrow_mut().time = time;
            if !fast || i == 145 {
                a.model.borrow_mut().wallpaper = kind;
                a.render(dc, client(a.hwnd));
            } else {
                assert!(a.frame.borrow_mut().animate(dc, g, kind, time));
            }
            GdiFlush();
            SelectObject(dc, temp);
            let rows = GetDIBits(
                dc,
                pic,
                0,
                h as u32,
                bits.as_mut_ptr() as _,
                &mut info,
                DIB_RGB_COLORS,
            );
            SelectObject(dc, pic);
            assert_eq!(rows, h);
            if i == 0 {
                previous = bits.clone();
            }
            if i == 1 {
                let changes = previous.iter().zip(&bits).filter(|(p, q)| p != q).count();
                assert!(changes > 200, "wallpaper does not move");
                assert_eq!(
                    &previous[..(w * region.top * 4) as usize],
                    &bits[..(w * region.top * 4) as usize]
                );
            }
            if let Some(process) = ff.as_mut() {
                process.stdin.as_mut().unwrap().write_all(&bits).unwrap();
            }
        }
        DeleteObject(temp);
        if let Some(mut process) = ff.take() {
            drop(process.stdin.take());
            assert!(process.wait().unwrap().success());
        }
    });
    a.bench_motion.set(false);
    a.sync_motion();
    assert!(a.clock.borrow().last.is_none());
    a.model.borrow_mut().wallpaper = 1;
}

/// Optional pre-login smoke test. Requires the pinned runtime and existing
/// Windows API credentials. Never submit phone, code, bot token or messages.
#[test]
#[ignore = "manual pre-authentication test with isolated storage"]
fn preauth_profiles() {
    use std::time::{Duration, Instant};
    let isolated = std::env::var_os("HADAL_TEST_DIR").expect("isolated test directory");
    let test_root = std::path::PathBuf::from(&isolated);
    assert!(test_root.is_absolute() && !test_root.exists());
    std::fs::create_dir(&test_root).unwrap();
    // The test runner launches only this ignored test in a separate process.
    std::env::set_var("LOCALAPPDATA", isolated);
    unsafe {
        let a = create().unwrap();
        let personal = profiles::create("Личный", false).unwrap();
        crate::resume_writer::test_writer_commit(&personal);
        let bot = profiles::create("Бот", true).unwrap();
        a.show_settings(settings::LOOK);
        a.settings_click(302);
        a.settings_click(303);
        a.settings_click(401);
        a.settings_click(402);
        assert_eq!(
            profiles::settings(),
            profiles::Settings {
                wallpaper: 2,
                ctrl_enter: false,
                hotkeys:Default::default(),
                avatars: false,
                thumbnails: false,
                motion: false,emoji_sound:false,compact_density:false,theme:0,text_scale:100,sidebar_width:0,resource_profile:0,build_quiet:false,wide_channel:false,minimize_to_tray:false,close_to_tray:true
            }
        );
        a.show_settings(settings::ACCOUNTS);
        frame(&a, "Hadal-Accounts");
        a.close_settings();
        let routes = [
            profiles::Target {
                chat: 222,
                alias: "Телефон".into(),
            },
            profiles::Target {
                chat: -123456,
                alias: "Канал".into(),
            },
        ];
        assert!(profiles::targets(&personal, 111).unwrap().is_empty());
        profiles::save_targets(&personal, 111, &routes).unwrap();
        assert_eq!(profiles::targets(&personal, 111).unwrap(), routes);
        assert!(profiles::targets(&personal, 999).unwrap().is_empty());
        assert!(profiles::targets(&bot, 111).unwrap().is_empty());
        profiles::save_targets(&personal, 111, &[]).unwrap();
        assert!(profiles::targets(&personal, 111).unwrap().is_empty());
        for p in [&personal, &bot, &personal] {
            a.reset_model(&p.name, p.bot, false);
            let session =
                network::Session::spawn(a.hwnd as isize, p.clone(), &a.retiring).unwrap();
            let start = Instant::now();
            let mut arrived = false;
            while start.elapsed() < Duration::from_secs(14) {
                let Ok(v) = session.receiver.recv_timeout(Duration::from_secs(1)) else {
                    continue;
                };
                assert_ne!(v["@type"], "localError");
                if v["authorization_state"]["@type"] == "authorizationStateWaitPhoneNumber" {
                    a.state("authorizationStateWaitPhoneNumber");
                    assert_eq!(a.login.get(), if p.bot { "bot" } else { "phone" });
                    arrived = true;
                    break;
                }
            }
            a.retiring.replace(Some(session.retire()));
            a.login.set("");
            assert!(arrived, "expected Telegram login stage");
            println!("Isolated profile opened and closed. Bot mode {}", p.bot);
        }
        DestroyWindow(a.hwnd);
    }
}

unsafe fn drain_fixture(a:&App){for _ in 0..16{a.drain();}}

#[test]
fn mcp_approved_second_account_confirms_and_deduplicates() {
    use serde_json::{json, Value};
    use std::sync::mpsc::{sync_channel, TryRecvError};

    // Avoid registering HadalNative twice or affecting the GDI count test.
    // A message-only window satisfies the real IsWindowEnabled check.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!(""),
            0,
            0,
            0,
            1,
            1,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!hwnd.is_null());
        let (session, commands, events) = network::memory_session();
        let (requests, endpoint) = sync_channel(1);
        let mut model = Model::login("Тест", false, 0);
        model.ready = true;
        model.connected = true;
        model.me = 111;
        model.handle(&json!({"@type":"updateNewChat", "chat":{
            "id":222, "type":{"@type":"chatTypePrivate","user_id":222},
            "title":"Другой свой аккаунт",
            "positions":[{"list":{"@type":"chatListMain"},"order":"95"}]
        }}));
        model.sort_live();
        assert!(model.may_send(model.ids[&222]));
        let app = App {
            session_ending:Cell::new(false),
            resize_pending:Cell::new(false),
            sidebar_drag:Cell::new(None),
            reading: RefCell::default(),
            updater: RefCell::default(),
            account_ui: Default::default(),
            secret: Default::default(),
            calls: RefCell::default(),
            miniapp: RefCell::new(Default::default()),
            contact_ui: RefCell::default(),
            checklist_state:RefCell::default(),
            poll_voters_state:RefCell::default(),
            story_state:RefCell::default(),
            reader_media_state:RefCell::default(),
            article_map:RefCell::default(),
            article_cache:RefCell::default(),
            banner: Default::default(),
            nav: Default::default(),
            gallery: Default::default(),
            panel: settings::Panel::default(),
            preferences: Cell::default(),
            ui: RefCell::default(),
            files: RefCell::default(),
            live_location:RefCell::default(),
            stickers: RefCell::default(),
            session: RefCell::new(Some(session)),
            retiring: RefCell::default(),
            session_ending: Cell::new(false),
            endpoint: RefCell::new(Some(endpoint)),
            login: Cell::new(""),
            busy: Cell::default(),
            locked: Cell::default(),
            privacy: privacy::State::default(),
            typing: Cell::default(),
            book: RefCell::default(),
            resume: RefCell::default(),
            targets: RefCell::default(),
            mcp_scope:RefCell::default(),
            local_extras:RefCell::default(),
            updating: Cell::default(),
            loading: Cell::default(),
            done: Cell::default(),
            hwnd,
            search: hwnd,
            editor: hwnd,
            model: RefCell::new(model),
            geo: Cell::new(Geo::from_pixels(800, 600, 96)),
            fonts: RefCell::new(Fonts([null_mut(); 8])),
            scroll: Cell::default(),
            active: Cell::default(),
            bench_motion: Cell::default(),
            clock: RefCell::default(),
            frame: RefCell::default(),
            backing:RefCell::default(),
        };
        // Actual search entry point: pending is not an empty result, and
        // retry reissues exactly the failed source rather than resetting all rows.
        SetWindowTextW(app.search,w!("synthetic search"));app.search_chats();
        let queries=commands.try_iter().collect::<Vec<_>>();assert_eq!(queries.len(),4);
        {let m=app.model.borrow();assert!(m.find.pending());assert_eq!(m.find.status(),"Ищу…");}
        for (i,q) in queries.iter().enumerate(){let v=if i==1{json!({"@type":"error","code":503,"@extra":q["@extra"]})}else{json!({"@type":"chats","chat_ids":[222],"@extra":q["@extra"]})};events.send(v).unwrap();}
        drain_fixture(&app);{let m=app.model.borrow();assert_eq!(m.find.rows.len(),1);assert_eq!(m.find.status(),"Частичные результаты");}
        app.find_more();let req=commands.try_recv().unwrap();assert_eq!(req["@type"],queries[1]["@type"]);assert_ne!(req["@extra"]["request"],queries[1]["@extra"]["request"]);assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        events.send(json!({"@type":"error","code":503,"@extra":queries[1]["@extra"]})).unwrap();events.send(json!({"@type":"chats","chat_ids":[222],"@extra":req["@extra"]})).unwrap();drain_fixture(&app);
        {let m=app.model.borrow();assert!(!m.find.pending()&&!m.find.failed());assert_eq!(m.find.rows.len(),1);}
        app.model.borrow_mut().find.reset();SetWindowTextW(app.search,w!(""));
        // Actual strip hit-testing and account-local pending lookup route.
        // No real Telegram account or DPAPI write is used here.
        {
            let prior=app.model.borrow().active;
            let active=app.model.borrow().ids[&222];app.model.borrow_mut().active=active;
            {let mut r=app.resume.borrow_mut();r.loaded=true;r.tabs.add(crate::chat_tabs_data::Key{chat:222,topic:0});r.tabs.add(crate::chat_tabs_data::Key{chat:333,topic:0});}
            let control={let m=app.model.borrow();assert_eq!(app.chat_tabs_height(&m),36);app.chat_tabs_accessible(&m).into_iter().find(|(key,_,_,_)|key=="tab:333:0").unwrap().2};
            assert!(app.chat_tabs_click(control[0]+2,control[1]+2));
            let req=commands.try_recv().unwrap();assert_eq!(req["@type"],"getChat");assert_eq!(req["chat_id"],333);
            // Normal topic navigation supersedes an old lookup, even when
            // its requested destination cannot itself be opened.
            app.switch_topic(0);
            assert!(app.chat_tabs_event(&json!({"@type":"chat","id":333,"type":{"@type":"chatTypePrivate","user_id":333},"title":"Старый запрос","@extra":req["@extra"]})));
            assert!(!app.model.borrow().ids.contains_key(&333));
            app.locked.set(true);assert_eq!(app.chat_tabs_height(&app.model.borrow()),0);app.locked.set(false);
            {let mut r=app.resume.borrow_mut();r.loaded=false;r.tabs=Default::default();r.tab_pending=None;}
            app.model.borrow_mut().active=prior;
        }
        // The same exact-ID batch entry used by the selection context menu:
        // verify rows and per-message rights, request fresh chat authorization,
        // then cancel when the explicit selection changes before its reply.
        let old_active=app.model.borrow().active;
        let selected=app.model.borrow().ids[&222];
        app.model.borrow_mut().active=selected;
        app.resume.borrow_mut().dev_archive.policy.event(&json!({"@type":"chat","id":222,"type":{"@type":"chatTypePrivate","user_id":222},"has_protected_content":false,"message_auto_delete_time":0}));
        app.ui.borrow_mut().selected.insert(9);
        let destination=std::env::temp_dir().join(format!("Hadal-cancel-export-{}.json",profiles::mcp_nonce().unwrap()));
        let plan=crate::local_export::Plan{profile:"synthetic".into(),me:111,dest:destination.to_string_lossy().into_owned(),format:crate::local_export::Format::Json,group:None,title:String::new(),prepared:None};
        app.request_batch(&[9],crate::selection::Purpose::Export(plan));
        let request=commands.try_recv().unwrap();assert_eq!(request["@type"],"getMessages");assert_eq!(request["message_ids"],json!([9]));
        assert!(app.batch_event(&json!({"@type":"messages","messages":[{"@type":"message","id":9,"chat_id":222,"date":1700000000,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"synthetic export"}}}],"@extra":request["@extra"]})));
        let request=commands.try_recv().unwrap();assert_eq!(request["@type"],"getMessageProperties");assert_eq!(request["message_id"],9);
        assert!(app.batch_event(&json!({"@type":"messageProperties","can_be_saved":true,"@extra":request["@extra"]})));
        let request=commands.try_recv().unwrap();assert_eq!(request["@type"],"getChat");
        app.ui.borrow_mut().selected.clear();
        assert!(app.batch_event(&json!({"@type":"chat","id":222,"type":{"@type":"chatTypePrivate","user_id":222},"has_protected_content":false,"message_auto_delete_time":0,"@extra":request["@extra"]})));
        assert!(app.ui.borrow().batch.is_none());assert!(!destination.exists());assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        app.model.borrow_mut().active=old_active;
        let call = |value: &Value| {
            bridge::memory_call(value.clone(), |pending| {
                assert!(requests.try_send(pending).is_ok());
                app.ipc();
            })
        };
        // The authenticated shortcut control only restores the local window;
        // it is intentionally accepted while locked without unlocking/sending.
        app.locked.set(true);
        assert_eq!(call(&json!({"op":"activate_existing_window","version":1})),json!({"activated":true}));
        assert!(app.locked.get());assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        app.locked.set(false);
        assert_ne!(call(&json!({"op":"activate_existing_window","version":1,"extra":"unexpected"}))["activated"],true);
        // Legacy alias/default paths remain closed even if old permissions exist.
        let old=json!({"name":"hadal_notify","arguments":{"target":"Телефон","key":"synthetic-1","text":"Сборка готова"}});
        assert_eq!(call(&old)["ok"],false);assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        let cap="a".repeat(64);let handle="route_11111111111111111111111111111111";let at=crate::date_ui::now();
        let grant=crate::mcp_scope::Route{handle:handle.into(),alias:"Телефон".into(),integration:"test".into(),chat:222,kind:crate::mcp_scope::Kind::Private(222),topic:0,topic_name:String::new(),chat_name:"Другой свой аккаунт".into(),reply:true,until:at+crate::mcp_scope::SCOPE_TTL,hash:profiles::mcp_hash(&cap).unwrap()};
        app.mcp_scope.replace(crate::mcp_state::Session{profile:"synthetic".into(),me:111,store:Some(crate::mcp_scope::Store{grants:vec![grant],rows:vec![],clock:at,..Default::default()}),memory:true,..Default::default()});
        let notify=json!({"name":"hadal_notify","capability":cap,"arguments":{"route":handle,"key":"synthetic-1","text":"Сборка готова"}});
        let status=json!({"name":"hadal_notification_status","capability":cap,"arguments":{"route":handle,"key":"synthetic-1"}});
        let mut bad=notify.clone();bad["capability"]=json!("b".repeat(64));assert_eq!(call(&bad)["ok"],false);assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        let sent=bridge::memory_call(notify.clone(),|pending|{requests.try_send(pending).ok().unwrap();app.ipc();let check=commands.try_recv().unwrap();assert_eq!(check["@type"],"getChat");assert_eq!(check["chat_id"],222);
            events.send(json!({"@type":"chat","id":222,"type":{"@type":"chatTypePrivate","user_id":222},"has_protected_content":false,"message_auto_delete_time":0,"message_sender_id":null,"block_list":null,"@extra":check["@extra"]})).unwrap();drain_fixture(&app);let check=commands.try_recv().unwrap();assert_eq!(check["@type"],"getUser");assert_eq!(check["user_id"],222);
            events.send(json!({"@type":"user","id":222,"type":{"@type":"userTypeRegular"},"have_access":true,"@extra":check["@extra"]})).unwrap();drain_fixture(&app);});assert_eq!(sent["state"],"queued");
        let request=commands.try_recv().unwrap();assert_eq!(request["@type"],"sendMessage");assert_eq!(request["chat_id"],222);assert_eq!(request["input_message_content"]["text"]["text"],"Астра\n\nСборка готова");assert_eq!(request["@extra"]["op"],"mcp_send");assert!(request["topic_id"].is_null());
        {let session=app.mcp_scope.borrow();let packed=session.store.as_ref().unwrap().encode("synthetic",111);let restart=crate::mcp_scope::Store::decode(&packed,"synthetic",111).unwrap();assert_eq!(restart.find(handle,"synthetic-1").unwrap().status(false,at,false)["state"],"unknown");}
        let mut message=json!({"@type":"message","id":13,"chat_id":222,"date":1700000000,"is_outgoing":true,"content":{"@type":"messageText","text":request["input_message_content"]["text"]},"sending_state":{"@type":"messageSendingStatePending"},"@extra":request["@extra"]});events.send(message.clone()).unwrap();drain_fixture(&app);assert_eq!(call(&status)["state"],"pending");assert_eq!(call(&notify)["duplicate"],true);
        message.as_object_mut().unwrap().remove("@extra");message.as_object_mut().unwrap().remove("sending_state");message["id"]=json!(14);events.send(json!({"@type":"updateMessageSendSucceeded","old_message_id":13,"message":message})).unwrap();drain_fixture(&app);assert_eq!(call(&status)["state"],"sent");assert_eq!(call(&notify)["duplicate"],true);let mut changed=notify.clone();changed["arguments"]["text"]=json!("Другой текст");assert_eq!(call(&changed)["ok"],false);changed=notify.clone();changed["name"]=json!("hadal_ask");assert_eq!(call(&changed)["ok"],false);assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        let ordinary=app.model.borrow().ids[&222];app.model.borrow_mut().choose(ordinary,String::new());
        assert!(app.model.borrow().row(14).is_some());app.model.borrow_mut().bot=true;app.open_chat(Some(123),Some(222));app.load_older();
        assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));assert!(app.model.borrow().selected().unwrap().recent.is_empty());
        {let mut m=app.model.borrow_mut();m.bot=false;m.handle(&message);let c=&mut m.chats[ordinary];c.has_more=true;c.newer=false;c.position=None;c.anchor.set(None);c.visible.set(None);}
        app.scroll.set(0);assert_eq!(app.model.borrow().selected().unwrap().recent.first().unwrap().data.id,14);app.load_history_edge(false);
        let next = commands.try_recv().unwrap();
        assert_eq!(next["@type"], "getChatHistory");
        assert_eq!(next["from_message_id"], 14);
        events.send(json!({"@type":"updateChatReadOutbox","chat_id":222,"last_read_outbox_message_id":14})).unwrap();
        events
            .send(json!({"@type":"error","code":503,"@extra":next["@extra"]}))
            .unwrap();
        drain_fixture(&app);
        assert_eq!(app.model.borrow().chats[0].outbox, 14);
        assert!(app.model.borrow().chats[0].has_more);
        assert!(app.model.borrow().chats[0].retry.is_some());
        events.send(json!({"@type":"updateConnectionState","state":{"@type":"connectionStateConnecting"}})).unwrap();
        events
            .send(json!({"@type":"updateConnectionState","state":{"@type":"connectionStateReady"}}))
            .unwrap();
        drain_fixture(&app);
        let retry = commands.try_recv().unwrap();
        assert_eq!(retry["from_message_id"], next["from_message_id"]);
        assert_eq!(retry["chat_id"], next["chat_id"]);
        assert_ne!(retry["@extra"]["page_token"], next["@extra"]["page_token"]);
        let next = retry;
        events
            .send(json!({"@type":"messages","@extra":next["@extra"],"messages":[message]}))
            .unwrap();
        drain_fixture(&app);
        assert!(!app.model.borrow().chats[0].has_more);
        assert!(app.model.borrow().chats[0].retry.is_none());
        app.ui.borrow_mut().edit = Some(interaction::Edit {
            id: 14,
            caption: false,
            sending: true,
            draft: "Мой текст".to_string(),
        });
        app.ui.borrow_mut().selected.insert(14);
        message["@extra"] = actions::edit(222, 14, "Новый текст", false)["@extra"].clone();
        message["content"]["text"]["text"] = json!("Новый текст");
        events.send(message).unwrap();
        drain_fixture(&app);
        assert!(app.ui.borrow().edit.is_none());
        assert!(app.ui.borrow().selected.contains(&14));
        assert_eq!(get_text(app.editor), "Мой текст");
        assert_eq!(app.model.borrow().row(14).unwrap().data.text, "Новый текст");
        events.send(json!({"@type":"updateDeleteMessages","chat_id":222,"message_ids":[14],"from_cache":false})).unwrap();
        drain_fixture(&app);
        assert!(app.ui.borrow().selected.is_empty());
        events.send(json!({"@type":"updateNewMessage","message":{"id":17,"chat_id":222,"can_be_saved":true,
            "content":{"@type":"messageDocument","document":{"file_name":"Планы.txt","document":{"@type":"file","id":123,"size":128}}}}})).unwrap();
        events.send(json!({"@type":"updateChatPhoto","chat_id":222,"photo":{"small":{"id":555,"size":1024}}})).unwrap();
        drain_fixture(&app);
        assert_eq!(
            app.model
                .borrow()
                .selected()
                .unwrap()
                .photo
                .as_ref()
                .unwrap()
                .id,
            555
        );
        let doc = app.model.borrow().row(17).unwrap().data.clone();
        let file = &doc.attachment.as_ref().unwrap().file;
        app.attachment_action(&doc, transfers::Goal::Fetch);
        let request = commands.try_recv().unwrap();
        assert_eq!(request["@type"], "downloadFile");
        assert_eq!(request["file_id"], 123);
        assert_eq!(app.transfer_state(file), (false, true));
        events.send(json!({"@type":"updateFile","file":{"id":123,"size":128,"local":{"is_downloading_active":true,"downloaded_size":64}}})).unwrap();
        drain_fixture(&app);
        assert!(app.file_status(file).contains("50%"));
        let downloaded=crate::paste::snapshot_named(&[42u8;128],"synthetic.txt").unwrap();
        let path=downloaded.0.to_str().unwrap();
        let complete=json!({"@type":"file","id":123,"size":128,"local":{"is_downloading_completed":true,"path":path,"downloaded_size":128}});
        events.send(json!({"@type":"updateFile","file":complete})).unwrap();
        drain_fixture(&app);
        assert_eq!(app.transfer_state(file), (true, false));
        let verify=commands.try_recv().expect("download completion must verify exact message");
        assert_eq!(verify["@type"],"getMessage");assert_eq!(verify["chat_id"],222);assert_eq!(verify["message_id"],17);assert_eq!(verify["@extra"]["op"],"export");
        events.send(json!({"@type":"message","chat_id":222,"id":17,"can_be_saved":true,"content":{"@type":"messageDocument","document":{"file_name":"Планы.txt","document":complete}},"@extra":verify["@extra"]})).unwrap();drain_fixture(&app);
        assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        app.ui.borrow_mut().reply = Some(17);
        app.test_paste();
        assert!(commands.try_recv().is_err());
        let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
        while app.ui.borrow().uploads.iter().any(|u|u.verify_bytes().is_err())&&std::time::Instant::now()<deadline{std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(app.ui.borrow().uploads.iter().all(|u|u.verify_bytes().is_ok()));
        SetWindowTextW(app.editor, w!("Подпись"));
        app.submit();
        let request = commands.try_recv().unwrap();
        assert_eq!(request["@type"], "sendMessageAlbum");
        assert_eq!(request["chat_id"], 222);
        assert_eq!(request["reply_to"]["message_id"], 17);
        let contents = request["input_message_contents"].as_array().expect("native album contents");
        assert_eq!(contents.len(), 2);
        assert_eq!(contents[0]["caption"]["text"], "Подпись");
        assert_eq!(contents[1]["caption"]["text"], "");
        for (part, name) in contents.iter().zip(["Cargo.toml", "README.md"]) {
            assert_eq!(part["@type"], "inputMessageDocument");
            assert!(part["document"]["document"]["path"].as_str().unwrap().ends_with(name));
        }
        let seqs = request["@extra"]["seqs"].as_array().expect("album tracks both uploads");
        assert_eq!(seqs.len(),2);
        assert_ne!(seqs[0],seqs[1]);
        assert_eq!(commands.try_recv(),Err(TryRecvError::Empty));
        assert!(app.ui.borrow().uploads.is_empty());
        app.session.take().unwrap().retire().join().unwrap();
        assert_ne!(DestroyWindow(hwnd), 0);
    }
}

unsafe fn attachment_scenario(a: &App) {
    use serde_json::json;
    use std::{path::PathBuf, time::Duration};
    let msg = a.model.borrow().chats[0].recent[7].data.clone();
    a.compose_on(&msg, false);
    SetWindowTextW(a.editor, w!("Тестовый ответ"));
    a.submit();
    assert_eq!(
        a.model
            .borrow()
            .row(9)
            .unwrap()
            .data
            .reply
            .as_ref()
            .unwrap()
            .id,
        msg.id
    );
    let row = a.model.borrow().row(9).unwrap().data.clone();
    SetWindowTextW(a.editor, w!("Черновик"));
    a.compose_on(&row, true);
    assert_eq!(get_text(a.editor), "Тестовый ответ");
    SetWindowTextW(a.editor, w!("Новая версия"));
    a.submit();
    assert_eq!(a.model.borrow().row(9).unwrap().data.text, "Новая версия");
    assert_eq!(get_text(a.editor), "Черновик");
    assert!(a.model.borrow().row(9).unwrap().data.edited);
    a.toggle_selection(9);
    a.toggle_selection(8);
    assert!(!a.show_editor());
    assert_eq!(a.ui.borrow().selected.len(), 2);
    a.dismiss();
    assert!(a.show_editor());
    assert_eq!(get_text(a.editor), "Черновик");
    // Real composer Add Paths entry, not direct construction of Upload.
    // Demo chats have no TDLib ID; give this isolated chat a synthetic ID so
    // the actual stash/recall path can be exercised without a real account.
    let demo_index=a.model.borrow().active;
    let original_real=a.model.borrow_mut().chats[demo_index].real.replace(crate::dialogs::Dialog{id:999999,title:"Fixture".into(),kind:"private".into(),unread:0,preview:String::new(),date:0,order:0,can_send:true});
    let base=std::env::temp_dir().join(format!("hadal-add-fixture-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&base).unwrap();let path=base.join("ordinary.txt");std::fs::write(&path,b"AAAA").unwrap();
    let modified=std::fs::metadata(&path).unwrap().modified().unwrap();
    a.add_paths(vec![path.to_string_lossy().into_owned()]);
    let deadline=std::time::Instant::now()+Duration::from_secs(10);
    while a.ui.borrow().uploads.first().and_then(|f|f.recent_lock.as_ref()).and_then(|g|g.digest()).is_none()&&std::time::Instant::now()<deadline{std::thread::sleep(Duration::from_millis(10));}
    assert_eq!(a.ui.borrow().uploads.len(),1);assert!(a.ui.borrow().uploads[0].verify_bytes().is_ok());
    assert!(std::fs::write(&path,b"BBBB").is_err());let weak=std::sync::Arc::downgrade(a.ui.borrow().uploads[0].recent_lock.as_ref().unwrap());a.stash().unwrap();a.ui.borrow_mut().uploads.clear();
    let deadline=std::time::Instant::now()+Duration::from_secs(2);while weak.upgrade().is_some()&&std::time::Instant::now()<deadline{std::thread::sleep(Duration::from_millis(10));}
    std::fs::write(&path,b"BBBB").unwrap();std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(modified)).unwrap();
    a.recall();assert_eq!(a.ui.borrow().uploads.len(),1);assert!(a.ui.borrow().uploads[0].verify_bytes().is_err());
    let expected=a.ui.borrow().uploads[0].recent_digest.unwrap();
    let file=crate::file_tools::LockedFile::open(&path.to_string_lossy()).unwrap();assert_ne!(file.hash(&std::sync::atomic::AtomicBool::new(false)).unwrap(),expected);drop(file);
    a.ui.borrow_mut().uploads.clear();a.stash().unwrap();a.model.borrow_mut().chats[demo_index].real=original_real;std::fs::remove_file(&path).unwrap();std::fs::remove_dir(&base).unwrap();

    let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") else {
        return;
    };
    let path = PathBuf::from(dir)
        .join("waves.bmp")
        .to_str()
        .unwrap()
        .to_owned();
    a.reset_model("", false, true);
    let file = json!({"@type":"file","id":909,"size":3190054,"local":{"is_downloading_completed":true,"path":path}});
    let mut contact = media::File::parse(&file).unwrap();
    let avatar = std::path::Path::new(&path).with_file_name("Hadal-Test-Icon.bmp");
    let mut data = app_icon::tile(64);
    data[8..12].copy_from_slice(&64u32.to_le_bytes());
    let mut bmp = vec![0; 14];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&(54u32 + 64 * 64 * 4).to_le_bytes());
    bmp[10] = 54;
    bmp.extend_from_slice(&data[..40 + 64 * 64 * 4]);
    std::fs::write(&avatar, bmp).unwrap();
    contact.id = 901;
    contact.path = avatar.to_string_lossy().to_string();
    {
        let mut m = a.model.borrow_mut();
        m.chats[0].name = "Hadal · Дизайн".into();
        m.chats[0].letters = "H".into();
        m.chats[0].photo = Some(contact.clone());
        m.chats[0].recent.clear();
        let data=dialogs::message(&json!({"id":10,"chat_id":123,"can_be_saved":true,"content":{"@type":"messagePhoto","photo":{"sizes":[{"width":1100,"height":725,"photo":file}]},"caption":{"text":"Тёмная тема и живые обои в Hadal"}}})).unwrap();
        let mut data = data;
        data.chat_id = 0;
        data.reactions = vec![("🔥".to_owned(), 3, true), ("👍".into(), 2, false)];
        m.chats[0].recent.push(Line {
            data,
            time: "18:05".into(),
            body: "Фото · Тёмная тема и живые обои в Hadal".into(),
        });
    }
    a.model.borrow_mut().push(
        "18:07".into(),
        "Волны оставим. Скинь ещё макет со звёздами.",
    );
    {
        let mut m = a.model.borrow_mut();
        let row = m.chats[0].recent.last_mut().unwrap();
        row.data.reply = Some(actions::Reply {
            id: 10,
            chat: 0,
            quote: String::new(),
            ..Default::default()
        });
        row.data.edited = true;
    }
    offscreen(a, |_, _, _| {});
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(20));
        a.files.borrow_mut().pictures.drain();
    }
    let hit =
        a.ui.borrow()
            .hits
            .iter()
            .find(|h| h.id == 10)
            .copied()
            .unwrap();
    let [x, y, _, _] = hit.media.unwrap();
    popup::choose_for_test(0);
    a.context(x + 5, y + 5);
    frame(a, "Hadal-Menu");
    a.history_click(x + 5, y + 5);
    assert_eq!(a.ui.borrow().zoom, Some(10));
    assert!(!a.show_editor());
    if let Some(video) = std::env::var_os("HADAL_TEST_MP4") {
        a.test_gallery(PathBuf::from(video));
    }
    a.dismiss();
    assert!(a.show_editor());
    a.toggle_selection(10);
    a.toggle_selection(11);
    frame(a, "Hadal-Select");
    a.dismiss();
    popup::choose_for_test(1);
    a.context(x + 5, y + 5);
    assert_eq!(a.ui.borrow().reply, Some(10));
    frame(a, "Hadal-Reply");
    assert!(a.dismiss());
    assert!(!a.ui.borrow().bar());
    group_scenario(a, contact);
}

unsafe fn group_scenario(a: &App, photo: media::File) {
    use serde_json::json;
    a.reset_model("Тестовый профиль", false, false);
    {
        let mut m = a.model.borrow_mut();
        m.ready = true;
        m.connected = true;
        m.me = 22;
        let pic = json!({"id":1543,"size":10000,"local":{"is_downloading_completed":true,"path":photo.path}});
        m.handle(&json!({"@type":"chat","id":-111,"title":"Студия · Чат","type":{"@type":"chatTypeSupergroup","supergroup_id":101},"permissions":{"can_send_basic_messages":true},"positions":[{"list":folders::list(0),"order":"501"}]}));
        m.handle(&json!({"@type":"chat","id":-121,"title":"Hadal","type":{"@type":"chatTypeSupergroup","supergroup_id":102,"is_channel":true},"photo":{"small":pic},"positions":[{"list":folders::list(0),"order":"490"}]}));
        m.handle(
            &json!({"@type":"updateUser","user":{"id":17,"first_name":"Миша","accent_color_id":5}}),
        );
        m.choose(0, String::new());
        let channel = json!({"@type":"messageSenderChat","chat_id":-121});
        let content = json!({"@type":"messagePhoto","photo":{"sizes":[{"width":720,"height":186,"photo":pic}]},"caption":{"text":"Обновили значок приложения"}});
        m.handle(&json!({"@type":"message","id":8,"chat_id":-111,"date":1797931800,"sender_id":{"@type":"messageSenderUser","user_id":17},"reply_to":{"@type":"messageReplyToMessage","chat_id":-111,"message_id":6,"origin":{"@type":"messageOriginChannel","chat_id":-121},"content":content},"content":{"@type":"messageText","text":{"text":"Мне нравится, как выглядит новый значок."}}}));
        m.handle(&json!({"@type":"message","id":9,"chat_id":-111,"date":1798018200,"sender_id":channel,"can_be_saved":true,"is_pinned":true,"interaction_info":{"view_count":19},"content":content}));
        m.handle(&json!({"@type":"message","id":10,"chat_id":-111,"date":1798104600,"sender_id":channel,"can_be_saved":true,"is_pinned":true,"interaction_info":{"view_count":9},"content":{"@type":"messageText","text":{"text":"Документация — https://core.telegram.org/"}}}));
        m.sort_live();
    }
    offscreen(a, |_, _, _| {});
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        a.files.borrow_mut().pictures.drain();
    }
    frame(a, "Hadal-Group");
    let ui = a.ui.borrow();
    assert_eq!(ui.shares.len(), 2);
    assert_eq!(ui.links.first().unwrap().url, "https://core.telegram.org/");
    assert_eq!(ui.hits.len(), 3);
    drop(ui);
    a.reset_model("", false, true);
}

unsafe fn navigation_scenario(a: &App) {
    use serde_json::json;
    let (session, commands, events) = network::memory_session();
    a.session.replace(Some(session));
    events.send(json!({"@type":"updateChatFolders","chat_folders":[{"id":7,"name":{"text":{"text":"Работа"}}}]})).unwrap();
    events
        .send(json!({"@type":"updateSupergroup","supergroup":{"id":21,"is_forum":true,"status":{"@type":"chatMemberStatusMember"}}}))
        .unwrap();
    events.send(json!({"@type":"updateNewChat","chat":{"id":-111,"has_protected_content":false,"title":"Дизайн-студия","type":{"@type":"chatTypeSupergroup","supergroup_id":21,"is_channel":false},"permissions":{"can_send_basic_messages":true,"can_send_documents":true},"positions":[{"list":folders::list(0),"order":"95"},{"list":folders::list(7),"order":"501"}]}})).unwrap();
    events.send(json!({"@type":"updateNewChat","chat":{"id":45,"title":"Старая переписка","type":{"@type":"chatTypePrivate","user_id":45},"positions":[{"list":folders::list(-1),"order":"4"}]}})).unwrap();
    drain_fixture(a);
    let g = a.geo.get();
    a.click(g.side - 41, 118);
    assert_eq!(
        commands
            .try_iter()
            .find(|q| q["@type"] == "loadChats")
            .unwrap()["chat_list"],
        folders::list(-1)
    );
    {let m=a.model.borrow();assert_eq!(m.order.iter().map(|&i|m.chats[i].real.as_ref().unwrap().id).collect::<Vec<_>>(),vec![45]);}
    popup::choose_for_test(301);
    a.chat_menu(40, TOP + 6);
    let restore = commands
        .try_iter()
        .find(|q| q["@type"] == "addChatToList")
        .unwrap();
    assert_eq!(restore["@type"], "addChatToList");
    assert_eq!(restore["chat_list"], folders::list(0));
    popup::choose_for_test(1001);
    a.click(35, 25);
    assert_eq!(
        commands
            .try_iter()
            .find(|q| q["@type"] == "loadChats")
            .unwrap()["chat_list"],
        folders::list(7)
    );
    {let m=a.model.borrow();assert_eq!(m.order.iter().map(|&i|m.chats[i].real.as_ref().unwrap().id).collect::<Vec<_>>(),vec![-111]);}
    a.click(45, TOP + 22);
    assert!(a.nav.open.get());
    let list = commands
        .try_iter()
        .find(|q| q["@type"] == "getForumTopics")
        .unwrap();
    let names = [
        "Общий",
        "Интерфейс",
        "Разработка",
        "Обратная связь",
        "Материалы",
        "Встречи",
    ];
    let rows=names.iter().enumerate().map(|(i,name)| json!({"info":{"chat_id":-111,"forum_topic_id":i+1,"name":name,"is_closed":i==5},"order":100-i,"is_pinned":i==0,"unread_count":if i==2{8}else{0}})).collect::<Vec<_>>();
    events
        .send(json!({"@type":"forumTopics","topics":rows,"@extra":list["@extra"]}))
        .unwrap();
    drain_fixture(a);
    a.click(32, TOP + navigation::TOPIC_ROW + 10);
    let get = commands
        .try_iter()
        .find(|q| q["@type"] == "getForumTopicHistory")
        .unwrap();
    assert_eq!(get["forum_topic_id"], 2);
    a.update_input(&accounts::wide("Черновик темы"));
    a.click(30, TOP + 2 * navigation::TOPIC_ROW + 15);
    assert_eq!(a.current_topic(), 3);
    assert!(get_text(a.editor).is_empty());
    let stale = commands
        .try_iter()
        .find(|q| q["@type"] == "getForumTopicHistory")
        .unwrap();
    a.click(32, TOP + navigation::TOPIC_ROW + 10);
    assert_eq!(get_text(a.editor), "Черновик темы");
    let get = commands
        .try_iter()
        .find(|q| q["@type"] == "getForumTopicHistory")
        .unwrap();
    let msg = |id: i64, body: &str| json!({"id":id,"chat_id":-111,"topic_id":topics::target(id as i32),"date":1700000000,"content":{"@type":"messageText","text":{"text":body}}});
    events
        .send(
            json!({"@type":"messages","messages":[msg(3,"Старая тема")],"@extra":stale["@extra"]}),
        )
        .unwrap();
    events.send(json!({"@type":"messages","messages":[msg(2,"Кто возьмёт макет для мобильной версии?")],"@extra":get["@extra"]})).unwrap();
    drain_fixture(a);
    assert!(a.model.borrow().row(3).is_none());
    assert!(a.model.borrow().row(2).is_some());
    frame(a, "Hadal-Topics");
    a.submit();
    let send = commands
        .try_iter()
        .find(|q| q["@type"] == "sendMessage")
        .unwrap();
    assert_eq!(send["topic_id"], topics::target(2));
    let file=a.prepare_upload(std::env::current_dir().unwrap().join("Cargo.toml").to_string_lossy().into_owned(),None).unwrap();
    let guard=file.recent_lock.as_ref().unwrap();
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
    while guard.digest().is_none()&&std::time::Instant::now()<deadline{std::thread::sleep(std::time::Duration::from_millis(10));}
    assert!(file.verify_bytes().is_ok());
    a.ui.borrow_mut().uploads.push(file);
    a.submit();
    assert_eq!(
        commands
            .try_iter()
            .find(|q| q["@type"] == "sendMessage")
            .unwrap()["topic_id"],
        topics::target(2)
    );
    a.switch_topic(0);commands.try_iter().for_each(drop);
    {let mut m=a.model.borrow_mut();m.handle(&json!({"@type":"message","id":23,"chat_id":-111,"topic_id":topics::target(2),"date":1700000000,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"Исходный ответ"}}}));m.text_limits.text=8;}
    a.ui.borrow_mut().format=serde_json::Value::Null;a.ui.borrow_mut().reply=Some(23);a.update_input(&accounts::wide("abcdefgh ijklmnop qrst"));
    popup::choose_for_test(1);a.submit();let chunks=commands.try_iter().filter(|q|q["@type"]=="sendMessage").collect::<Vec<_>>();
    assert!(chunks.len()>=3);for q in &chunks{assert_eq!(q["topic_id"],topics::target(2));}assert_eq!(chunks[0]["reply_to"]["message_id"],23);assert!(chunks[1]["reply_to"].is_null());
    let seq=chunks[1]["@extra"]["seq"].clone();let mut book=a.book.borrow_mut();book.update(&json!({"@type":"error","@extra":{"op":"send","chat":-111,"seq":seq}}));let failure=book.take_failures();assert_eq!(failure[0].topic,2);assert_eq!(failure[0].format["_hadal_send_route"]["target"],topics::target(2));drop(book);
    a.click(23, 23);
    assert!(!a.nav.open.get());
    frame(a, "Hadal-Folders");
    a.session.take().unwrap().retire().join().unwrap();
    eprintln!("Verified folder and archive navigation, topic drafts, stale history, text and file routing.");
}
