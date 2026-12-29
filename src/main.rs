#![windows_subsystem = "windows"]
//! Hadal • native desktop client for Telegram.
mod accounts;
mod update_data;
mod update_ui;
mod update_http;
mod release_signature;
mod prerequisites;
mod installer_data;
mod install_integration;
mod autostart;
mod toast_shell;
mod toast_native;
mod mf_lazy;
mod audio_speed;
mod translation;
mod call_history;
mod stats_chart;
mod chat_preview;
mod chat_stats;
mod update_install;
mod runtime_ownership;
mod update_winfile;
mod updater;
mod reaction_sync;
mod reaction_ui;
mod shortcuts;
mod account_data;
mod calls;
mod calls_worker;
mod calls_data;
mod conference_crypto;
mod call_devices;
mod contacts;
mod actions;
mod appearance;
mod visual_system;
mod visual_data;
mod article_media;
mod article_media_data;
mod articles;
use articles::post_body;
mod rich_message;
mod article_compose;
mod editor_plain;
mod markdown_editor;
mod checklist;
mod checklist_data;
mod poll_voters;
mod poll_voters_data;
mod story;
mod story_data;
mod native_reader_media;
mod reader_media_data;
mod astra;
mod bridge;
mod bot_social;
mod bot_fixture;
mod bot_social_data;
mod clip_png;
mod compose_view;
mod composer_geometry;
mod composer;
mod album_ui;
mod config;
mod credentials;
mod demo;
mod date_data;
mod date_ui;
mod draft_data;
mod draft_sync;
mod timer_ids;
mod dev_archive;
mod editor_art;
mod editor_snapshot;
mod archive_data;
mod miniapp;
mod fix_data;
mod spoiler;
mod spoiler_data;
mod dialogs;
mod emoji_art;
mod emoji_tint;
mod emoji_art_data;
mod file_ui;
mod file_tools;
mod file_tools_data;
mod transfer_data;
mod transfer_panel;
mod document_preview;
mod find;
mod folder_edit;
mod folders;
mod folder_icons;
mod bot_search;
mod gallery;
mod gdi;
mod group_data;
mod group_ui;
mod header;
mod history;
mod history_geometry;
mod history_logic;
mod inbox;
mod interaction;
mod links;
mod live;
mod mcp;
mod mcp_scope;
mod mcp_state;
mod work_events;
mod work_ui;
mod ui_bench;
mod startup_timing;
mod media;
mod autoload;
mod autoload_data;
mod media_input;
mod audio_ui;
mod clip_frame;
mod clip_player;
mod note_view;
mod speech_ui;
mod record_ui;
mod video_circle;
mod gif_player;
mod media_card;
mod live_location;
mod live_location_data;
mod modal;
mod model;
mod motion;
mod navigation;
mod nav_data;
mod wake_data;
mod local_extras_data;
mod local_extras;
mod local_export;
mod palette;
mod history_scroll;
mod network;
mod notice;
mod notice_data;
mod background_notice;
mod preview_privacy;
mod tray;
mod tray_policy;
mod options;
mod paste;
mod code_extras;
mod code_extras_data;
mod pictures;
mod player;
mod popup;
mod profiles;
mod hotkey_data;
mod hotkey_ui;
mod prefs_bundle;
mod prefs_ui;
mod privacy;
mod reading;
mod chat_tabs;
mod chat_tabs_data;
mod reading_extras;
mod reading_extras_data;
mod receipts;
mod resume;
mod resume_writer;
mod resume_data;
mod rich;
mod accessibility;
mod rich_layout;
mod rich_semantics;
mod route;
mod selection;
mod service_messages;
mod settings;
mod social;
mod sticker_data;
mod stickers;
mod picker_layout;
mod td;
mod text_data;
mod scheduled;
mod text_ui;
mod message_viewers;
mod pinned_ui;
mod saved_tags;
mod quote_ui;
mod recovery_reply;
mod history_dates;
mod tgs;
mod tgs_data;
mod tgs_worker;
mod topics;
mod transfers;
mod unread;
mod sidebar_layout;
mod view;
mod wall;
mod welcome;
mod unique_data;
mod unique_ui;
mod secret_chat;
mod secret_data;

use gdi::*;
use model::*;
use std::{
    cell::{Cell, RefCell},
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
        UI::{
            Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const RESIZE_INPUT: u32 = WM_APP + 188;
const IPC_MESSAGE: u32 = WM_APP + 130;
const FIND: usize = 101;
const TYPE: usize = 102;
const STYLE: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;

struct App {
    reading: RefCell<reading_extras::State>,
    updater: RefCell<updater::State>,
    account_ui: accounts::AccountUi,
    secret: RefCell<secret_chat::State>,
    calls: RefCell<calls::State>,
    contact_ui: RefCell<contacts::State>,
    checklist_state:RefCell<checklist::State>,
    poll_voters_state:RefCell<poll_voters::State>,
    story_state:RefCell<story::State>,
    reader_media_state:RefCell<native_reader_media::State>,
    article_map:RefCell<Option<articles::MapRequest>>,
    article_cache:RefCell<Option<articles::PageCache>>,
    miniapp: RefCell<miniapp::State>,
    banner: notice::Banner,
    background: RefCell<background_notice::State>,
    nav: navigation::Nav,
    gallery: gallery::Gallery,
    panel: settings::Panel,
    preferences: Cell<profiles::Settings>,
    ui: RefCell<interaction::State>,
    files: RefCell<transfers::Files>,
    live_location:RefCell<live_location::State>,
    stickers: RefCell<stickers::State>,
    session: RefCell<Option<network::Session>>,
    retiring: RefCell<Option<std::thread::JoinHandle<()>>>,
    session_ending: Cell<bool>,
    endpoint: RefCell<Option<std::sync::mpsc::Receiver<bridge::Pending>>>,
    login: Cell<&'static str>,
    busy: Cell<bool>,
    saving_ui: Cell<bool>,
    locked: Cell<bool>,
    privacy: privacy::State,
    typing: Cell<Option<std::time::Instant>>,
    book: RefCell<receipts::Book>,
    resume: RefCell<resume::Resume>,
    targets: RefCell<Vec<profiles::Target>>,
    mcp_scope:RefCell<mcp_state::Session>,
    local_extras:RefCell<local_extras::State>,
    updating: Cell<bool>,
    resize_pending:Cell<bool>,
    sidebar_drag:Cell<Option<u16>>,
    record_devices:RefCell<record_ui::Devices>,
    header_hot: Cell<Option<[i32; 4]>>,
    loading: Cell<bool>,
    done: Cell<bool>,
    hwnd: HWND,
    search: HWND,
    editor: HWND,
    model: RefCell<Model>,
    geo: Cell<Geo>,
    fonts: RefCell<Fonts>,
    scroll: Cell<i32>,
    active: Cell<bool>,
    bench_motion: Cell<bool>,
    clock: RefCell<motion::Clock>,
    frame: RefCell<motion::Frame>,
    backing:RefCell<gdi::BackBuffer>,
}

unsafe fn get_text(hwnd:HWND)->String{if editor_snapshot::registered(hwnd){editor_snapshot::read(hwnd).text.clone()}else{get_text_native(hwnd)}}
unsafe fn get_text_native(hwnd: HWND) -> String {
    if rich::is_rich_editor(hwnd){
        use windows::Win32::UI::Controls::RichEdit::*;
        let req=GETTEXTLENGTHEX{flags:GTL_PRECISE|GTL_NUMCHARS|GTL_USECRLF,codepage:1200};
        let len=SendMessageW(hwnd,EM_GETTEXTLENGTHEX,(&req as *const GETTEXTLENGTHEX)as usize,0).max(0)as usize;
        let mut buf=vec![0u16;len.min(text_data::EDITOR_LIMIT.saturating_mul(2)).saturating_add(1)];
        let req=GETTEXTEX{cb:(buf.len()*2)as u32,flags:GT_USECRLF,codepage:1200,..Default::default()};
        let copied=SendMessageW(hwnd,EM_GETTEXTEX,(&req as *const GETTEXTEX)as usize,buf.as_mut_ptr()as isize).max(0)as usize;
        return fix_data::normalize_editor(&String::from_utf16_lossy(&buf[..copied.min(buf.len().saturating_sub(1))]));
    }
    let len=GetWindowTextLengthW(hwnd).max(0)as usize;
    let mut buf=vec![0u16;len.min(text_data::EDITOR_LIMIT.saturating_mul(2)).saturating_add(1)];
    let copied=GetWindowTextW(hwnd,buf.as_mut_ptr(),buf.len()as i32).max(0)as usize;
    fix_data::normalize_editor(&String::from_utf16_lossy(&buf[..copied.min(buf.len().saturating_sub(1))]))
}

/// RichEdit counts CR as one code unit; fallback EDIT has CRLF pairs.
unsafe fn editor_end(hwnd:HWND){let n=if rich::is_rich_editor(hwnd){get_text(hwnd).encode_utf16().count()}else{GetWindowTextLengthW(hwnd).max(0)as usize};SendMessageW(hwnd,EM_SETSEL,n,n as isize);}

// Native EDIT draws its cue in the system gray. Restore readable contrast
// on the dark surface. Input, text selection and IME remain native.
unsafe fn field_visual_position(hwnd:HWND)->(u32,u32,isize){let(mut a,mut b)=(0u32,0u32);SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);(a,b,SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE,0,0))}
unsafe extern "system" fn field_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    hint: usize,
) -> isize {
    if msg==WM_NCDESTROY{accessibility::clear_native(hwnd);editor_snapshot::unregister(hwnd);}
    let mutating=id==TYPE&&(matches!(msg,WM_SETTEXT|WM_CHAR|WM_PASTE|WM_CUT|WM_CLEAR|WM_UNDO|WM_IME_COMPOSITION|windows_sys::Win32::UI::Controls::EM_REPLACESEL|windows::Win32::UI::Controls::RichEdit::EM_SETTEXTEX|windows::Win32::UI::Controls::RichEdit::EM_REDO)||msg==WM_KEYDOWN&&wp as u16==VK_DELETE);
    if mutating{editor_snapshot::begin_mutation(hwnd,msg,wp);}
    if msg == WM_PASTE && id == TYPE && GetFocus() == hwnd {
        let ptr = GetWindowLongPtrW(GetParent(hwnd), GWLP_USERDATA) as *const App;
        if !ptr.is_null() && (*ptr).paste_attachment() {
            editor_snapshot::end_mutation(hwnd);return 0;
        }
    }
    if matches!(msg,WM_CONTEXTMENU|WM_RBUTTONUP) && id==TYPE {
        let ptr=GetWindowLongPtrW(GetParent(hwnd),GWLP_USERDATA) as *const App;
        if !ptr.is_null(){let pos=if msg==WM_RBUTTONUP{let mut p=POINT{x:lp as i16 as i32,y:(lp>>16)as i16 as i32};ClientToScreen(hwnd,&mut p);((p.x as u16 as usize)|((p.y as u16 as usize)<<16))as isize}else{lp};(*ptr).editor_context(pos);return 0;}
    }
    if msg==WM_IME_STARTCOMPOSITION{hotkey_ui::composition(hwnd,true);}
    if matches!(msg,WM_IME_ENDCOMPOSITION|WM_KILLFOCUS|WM_NCDESTROY){hotkey_ui::composition(hwnd,false);}
    let before=if id==TYPE&&matches!(msg,WM_KEYUP|WM_CHAR|WM_LBUTTONUP|WM_MOUSEWHEEL){Some(field_visual_position(hwnd))}else{None};
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if mutating{editor_snapshot::end_mutation(hwnd);}
    if id == TYPE && msg == WM_SETFOCUS {
        SendMessageW(hwnd, windows_sys::Win32::UI::Controls::EM_SCROLLCARET, 0, 0);
    }
    if id==TYPE&&matches!(msg,WM_PAINT|WM_PRINTCLIENT)&&GetWindowTextLengthW(hwnd)>0{
        let ptr=GetWindowLongPtrW(GetParent(hwnd),GWLP_USERDATA)as *const App;
        if !ptr.is_null(){let own=msg==WM_PAINT;let dc=if own{GetDC(hwnd)}else{wp as HDC};if !dc.is_null(){if own{HideCaret(hwnd);}editor_art::draw(hwnd,dc,&*ptr);if own{ShowCaret(hwnd);ReleaseDC(hwnd,dc);}}}
    }
    if id==TYPE&&msg==WM_PAINT{ui_bench::editor_painted();}
    if id==TYPE&&(matches!(msg,WM_IME_ENDCOMPOSITION|WM_SETFOCUS|WM_KILLFOCUS)||before.is_some_and(|v|v!=field_visual_position(hwnd))){InvalidateRect(hwnd,null(),0);}
    if matches!(msg, WM_PRINTCLIENT | WM_PAINT) && GetWindowTextLengthW(hwnd) == 0 {
        let ptr = GetWindowLongPtrW(GetParent(hwnd), GWLP_USERDATA) as *const App;
        if !ptr.is_null() {
            let a = &*ptr;
            let t = view::theme();
            let own = msg == WM_PAINT && wp == 0;
            let dc = if own { GetDC(hwnd) } else { wp as HDC };
            if dc.is_null() {
                return result;
            }
            let saved = SaveDC(dc);
            let mut r = client(hwnd);
            if own {
                HideCaret(hwnd);
            }
            SetDCBrushColor(dc, rgb(if id==TYPE { t.base } else { t.field }));
            FillRect(dc, &r, GetStockObject(DC_BRUSH));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, rgb(t.soft));
            SelectObject(dc, a.fonts.borrow().0[BODY]);
            DrawTextW(
                dc,
                if id == FIND && crate::sidebar_layout::short_search(a.geo.get(), a.nav.open.get()) {
                    w!("Поиск")
                } else if id == FIND && a.nav.open.get() {
                    w!("Поиск по темам")
                } else if id==TYPE && a.model.try_borrow().is_ok_and(|m|
                    m.selected().and_then(|c|c.forum.scope.as_ref()).is_some_and(|s|s.discussion())) {
                    w!("Комментарий…")
                } else {
                    hint as *const u16
                },
                -1,
                &mut r,
                DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            RestoreDC(dc, saved);
            if own {
                ShowCaret(hwnd);
                ReleaseDC(hwnd, dc);
            }
        }
    }
    result
}

unsafe fn edit(parent: HWND, id: usize, label: *const u16, max: usize) -> HWND {
    static RICH:std::sync::OnceLock<bool>=std::sync::OnceLock::new();
    let mut rich=id==TYPE&&*RICH.get_or_init(||!windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(w!("Msftedit.dll"),null_mut(),windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32).is_null());
    let create=|class| CreateWindowExW(
        0,
        class,
        null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | if id == TYPE {
                WS_VSCROLL | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32
            } else {
                ES_AUTOHSCROLL as u32
            },
        0,
        0,
        1,
        1,
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    let mut field=create(if rich{w!("RICHEDIT50W")}else{w!("EDIT")});
    if field.is_null()&&rich{rich=false;field=create(w!("EDIT"));}
    if !field.is_null() {
        SendMessageW(field, EM_SETLIMITTEXT, max, 0);
        if rich {
            use windows::Win32::UI::Controls::RichEdit::*;
            SendMessageW(field,EM_EXLIMITTEXT,0,max as isize);
            SendMessageW(field,EM_SETEVENTMASK,0,ENM_CHANGE as isize);
            SendMessageW(field,EM_HIDESELECTION,0,0);
            SendMessageW(field,EM_SETTYPOGRAPHYOPTIONS,TO_ADVANCEDTYPOGRAPHY as usize,TO_ADVANCEDTYPOGRAPHY as isize);
            SendMessageW(field,EM_SETBKGNDCOLOR,0,rgb(view::theme().base) as isize);
            SendMessageW(field,EM_SETTEXTMODE,TM_RICHTEXT.0 as usize,0);
        }
        SendMessageW(
            field,
            EM_SETMARGINS,
            (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
            0,
        );
        SendMessageW(field, EM_SETCUEBANNER, 1, label as isize);
        SetWindowSubclass(field, Some(field_proc), id, label as usize);if id==TYPE{editor_snapshot::register(field);}
        accessibility::name_native(field,label);
    }
    field
}

unsafe fn client(hwnd: HWND) -> RECT {
    let mut rc = zeroed();
    GetClientRect(hwnd, &mut rc);
    rc
}

impl App {
    pub(crate) unsafe fn schedule_resize(&self){if !self.resize_pending.replace(true){if PostMessageW(self.hwnd,RESIZE_INPUT,0,0)==0{self.resize_pending.set(false);}else{ui_bench::resize_post();}}}
    fn visual_channel_width(&self)->i32{
        let Ok(model)=self.model.try_borrow()else{return self.geo.get().channel_width};
        let p=self.preferences.get();let selected=model.selected();
        crate::composer_geometry::reading_width(selected.is_some(),selected.and_then(|c|c.real.as_ref()).is_some_and(|d|d.kind=="channel"),p.wide_channel,p.center_chats)
    }
    unsafe fn visual_sync_axis(&self){
        if self.geo.get().channel_width!=self.visual_channel_width(){self.relayout();}
    }
    unsafe fn relayout(&self) {
        let r = client(self.hwnd);
        if r.bottom == 0 || r.right == 0 {
            return;
        }
        self.nav_preserve_anchor();
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        let mut g = Geo::from_pixels(r.right, r.bottom, dpi);
        g.extra = self.geo.get().extra;
        g.counter = self.geo.get().counter;
        g.side=crate::visual_data::sidebar(g.w,self.preferences.get().sidebar_width);
        g.channel_width=self.visual_channel_width();
        self.schedule_resize();
        self.geo.set(g);
        if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.clear_hits();}
        self.model.borrow_mut().clamp_scroll(g.h);
        for (window, rect) in [(self.search, g.search()), (self.editor, compose_view::editor_rect(self.editor, g))] {
            MoveWindow(
                window,
                rect.left,
                rect.top,
                (rect.right - rect.left).max(1),
                rect.bottom - rect.top,
                1,
            );
        }
        if GetFocus() == self.editor && !editor_art::is_composing() {
            SendMessageW(self.editor, windows_sys::Win32::UI::Controls::EM_SCROLLCARET, 0, 0);
        }
        self.picker_layout_search();
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn update_fonts(&self) {
        crate::visual_system::set_text_scale(self.preferences.get().text_scale);
        crate::visual_system::set_compact_density(self.preferences.get().compact_density);
        let new = Fonts::new(GetDpiForWindow(self.hwnd).max(96) as i32);
        SendMessageW(self.editor, WM_SETFONT, new.0[BODY] as usize, 1);
        SendMessageW(self.search, WM_SETFONT, new.0[BODY] as usize, 1);
        self.fonts.replace(new);
        self.picker_update_font();
        self.apply_editor_format();
    }
    fn sidebar_split_hit(&self,x:i32,y:i32)->bool{let g=self.geo.get();!self.panel.open()&&!self.locked.get()&&!self.contact_is_open()&&!self.picker_open()&&self.model.try_borrow().is_ok_and(|m|m.ready||m.demo)&&y>=100&&y<g.h&&(g.side-4..=g.side+4).contains(&x)}
    unsafe fn sidebar_press(&self,x:i32,y:i32)->bool{if !self.sidebar_split_hit(x,y){return false}self.sidebar_drag.set(Some(self.preferences.get().sidebar_width));SetCapture(self.hwnd);true}
    unsafe fn sidebar_move(&self,x:i32)->bool{if self.sidebar_drag.get().is_none(){return false}let g=self.geo.get();let width=crate::visual_data::sidebar(g.w,x.clamp(180,600)as u16)as u16;if width!=g.side as u16{let mut p=self.preferences.get();p.sidebar_width=width;self.preferences.set(p);self.relayout();}true}
    unsafe fn sidebar_release(&self)->bool{let Some(old)=self.sidebar_drag.replace(None)else{return false};if GetCapture()==self.hwnd{ReleaseCapture();}let mut p=self.preferences.get();if let Err(e)=profiles::save_settings(p){p.sidebar_width=old;self.preferences.set(p);self.relayout();self.alert(&e);}true}
    unsafe fn sidebar_reset(&self,x:i32,y:i32)->bool{if !self.sidebar_split_hit(x,y){return false}let mut p=self.preferences.get();p.sidebar_width=0;if let Err(e)=profiles::save_settings(p){self.alert(&e)}else{self.preferences.set(p);self.relayout();}true}
    unsafe fn select(&self, idx: usize) {
        // A chat in the sidebar is the group itself. Comments are a separate
        // destination even if this group's last visible row was in a thread.
        let group = self.model.borrow().chats.get(idx)
            .is_some_and(|c| c.forum.scope.as_ref().is_some_and(|s| s.discussion()));
        self.select_target(idx, group.then_some(0));
    }

    unsafe fn select_target(&self, idx: usize, target: Option<i32>) {
        self.settings_tip_hide();let switching=self.model.borrow().active!=idx;if switching&&!self.attachment_wait(){return}if !switching&&self.ui.borrow().recording.is_some(){return}if switching&&!self.record_before_chat(idx,target){return}
        self.resume.borrow_mut().tab_pending=None;
        if !self.ui.borrow().forward.is_empty() {
            self.forward_to(idx);
            return;
        }
        self.show_topics(false);
        if self.ui.borrow().edit.as_ref().is_some_and(|e| e.sending) {
            return;
        }
        if let Some(key) = target.filter(|key| !switching && *key != self.current_topic()) {
            self.switch_topic(key);
            return;
        }
        // Resolve the destination before loading any draft or issuing openChat.
        // Opening the group first would leak activity for a hidden discussion.
        let destination = if let Some(key) = target.filter(|_| switching) {
            let m = self.model.borrow();
            let Some(chat) = m.chats.get(idx) else { return };
            let scope = if key < 0 {
                let Some(scope) = m.group_state.scopes.get(&key)
                    .filter(|s| chat.real.as_ref().is_some_and(|d| d.id == s.chat))
                else { return };
                Some(scope.clone())
            } else {
                if key > 0 && (!m.is_forum(idx) || !chat.forum.topics.iter().any(|t| t.id == key)) {
                    return;
                }
                None
            };
            Some((key, scope))
        } else {
            None
        };
        if let Err(e) = self.stash() {
            self.alert(&e);
            return;
        }
        let draft = self
            .ui
            .borrow()
            .edit
            .as_ref()
            .map(|e| e.draft.clone())
            .unwrap_or_else(|| get_text(self.editor));
        // Local draft is authoritative during navigation; the remote timer
        // never applies a different chat draft while switching.
        if self.model.borrow().active!=idx{crate::rich_layout::release_text_rasters();self.history_scroll_release();self.nav_leave_current(true);self.nav_cancel_seek();}
        self.reset_interaction();
        let mut m = self.model.borrow_mut();
        let old = m.current_id();
        let selected = m.active;
        if selected != idx && m.chats[idx].position.is_none() {
            m.chats[idx].highlight = 0;
        }
        if selected != idx {
            if let Some(chat) = m.chats.get_mut(selected) {
                chat.position = if self.scroll.get() > 0||chat.newer {
                    chat.visible.get()
                } else {
                    None
                };
                chat.retain_recent_preview();
                chat.loading = false;
                chat.newer = false;
            }
            m.leave_discussion();
        }
        if let Some((key, scope)) = destination {
            if key < 0 {
                m.group_state.scopes.touch(key);
            }
            let chat = &mut m.chats[idx];
            if chat.forum.active != key {
                if !chat.draft.is_empty() {
                    chat.topic_drafts.entry(chat.forum.active).or_default().text =
                        std::mem::take(&mut chat.draft);
                }
                let cached = chat.enter_topic(key, scope);
                let mut ui = self.ui.borrow_mut();
                ui.reply = cached.reply;
                ui.uploads = cached.files;
            } else {
                // Album posts may resolve to the same group thread, with a
                // different origin message for the return link.
                chat.forum.scope = scope;
            }
        }
        m.choose(idx, draft);
        let new = m.current_id();
        m.clamp_scroll(self.geo.get().h);
        let text: Vec<u16> = m.chats[idx].draft.encode_utf16().chain([0]).collect();
        drop(m);
        self.scroll.set(0);
        self.update_input(&text);
        self.recall();
        let _ = self.checkpoint_later();
        self.sync_draft_later();
        if !self.model.borrow().demo {
            self.open_chat_cached(old,new);
        }
        if self.forum_active() {
            self.show_topics(true);
        }
        self.sync_motion();
        if self.model.borrow().can_write() {
            SetFocus(self.editor);
        }
        editor_end(self.editor);
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn local_send(&self) {
        self.submit();
    }
    unsafe fn left_redraw(&self) {
        let g = self.geo.get();
        InvalidateRect(self.hwnd, &g.rect(0, 0, g.side, g.h), 0);
    }
    unsafe fn search_changed(&self) {
        if !self.search_control_available(){return}
        let text=get_text(self.search);
        if !self.nav.open.get()&&self.model.borrow().find.tab_mode{self.tab_search_changed(text.trim());self.left_redraw();return}
        let query = text.trim().to_lowercase();
        if self.nav.open.get() {
            self.nav.query.replace(query);
            self.nav.first.set(0);
            self.left_redraw();
            return;
        }
        let mut m = self.model.borrow_mut();
        m.find.reset();
        m.query = query;
        m.folders.restore_first=None;
        m.first = 0;
        drop(m);
        self.left_redraw();
    }
    unsafe fn click(&self,x:i32,y:i32){
        let g=self.geo.get();self.click_pixel(x,y,g.s(x),g.s(y));
    }
    unsafe fn click_pixel(&self, x: i32, y: i32, px:i32,py:i32) {
        let g = self.geo.get();
        if self.busy.get() {
            return;
        }
        if self.record_devices_visible(){self.record_devices_click(x,y);return}
        if !self.panel.open() && !self.contact_is_open() && self.record_preview_hit(x,y) {
            self.record_click(x,y); return;
        }
        if self.call_control_hit(x,y){self.call_menu();return;}
        if self.transfer_header_click(x,y){return;}
        if self.update_button_hit(x,y){self.update_action();return;}
        if self.panel.open() {
            self.settings_click(self.settings_hit(x, y));
            return;
        }
        if let Some(action) = self.login_hit(x, y) {
            if settings::gear(g, x, y) {
                self.show_settings(self.panel.last_tab());
            } else if action != 0 { self.account_action(action); }
            return;
        }
        if self.picker_click(x, y) { return; }
        if self.contact_click(x,y) {return;}
        if self.chat_tabs_click(x,y){return;}
        if self.reading_filter_click(x,y){return;}
        if self.pinned_click(x,y){return;}
        self.discard_context();
        if x<crate::sidebar_layout::RAIL{
            let action={let m=self.model.borrow();crate::sidebar_layout::hit(g,&m,self.update_button_visible(),x,y)};
            use crate::sidebar_layout::RailAction::*;
            match action{
                Some(Settings)=>self.show_settings(self.panel.last_tab()),
                Some(Folder(id))=>self.switch_folder(id),
                Some(More)=>self.folder_menu(),
                Some(Account)=>self.connection_mode_menu(),
                Some(Update)=>self.update_action(),
                None=>{}
            }
            return;
        }
        if self.search_sidebar_click(x, y) { return }
        let retry_top={let m=self.model.borrow();HEAD+self.pinned_height(&m)+self.chat_tabs_height(&m)+self.reading_filter_height(&m)};
        if crate::composer_geometry::contains(crate::composer_geometry::retry_rect(g.w,g.side,retry_top),x,y)
            && self
                .model
                .borrow()
                .selected()
                .is_some_and(|c| c.retry.is_some())
        {
            if !self.model.borrow().selected().is_some_and(|c| c.loading) {
                self.retry_page();
                InvalidateRect(self.hwnd, &self.history_region(&self.model.borrow()), 0);
            }
            return;
        }
        if x < g.side && y >= self.model.borrow().chat_list_top() && !self.nav.open.get() {
            let action = {
                let m = self.model.borrow();
                m.ready
                    && !m.bot
                    && !m.find.active
                    && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed())
                    && y >= m.more_y(g.h)
            };
            if action {
                if crate::sidebar_layout::global_search(g, &self.model.borrow())
                    .is_some_and(|r| crate::composer_geometry::contains(r, x, y)) {
                    self.search_chats()
                } else {
                    self.load_chats(false);
                }
                return;
            }
        }
        if self.topic_header_hit(x,y) && self.model.borrow().selected().is_some_and(|c|c.forum.scope.is_some()){
            self.scope_back();return;
        }
        if self.header_invoke(x,y) { return }
        if (g.axis().0..g.axis().1).contains(&x) && self.sender_strip()>0 {
            let bands=self.composer_bands(&self.model.borrow());
            if (bands.sender_top..bands.context_top).contains(&y){self.sender_menu();return;}
        }
        if self.nav_click(x, y) {
            return;
        }
        if x < g.side {
            let top = self.model.borrow().chat_list_top();
            if y >= top {
                let m = self.model.borrow();
                let idx = m.filtered().nth(m.first + ((y - top) / crate::model::chat_row_height()) as usize);
                drop(m);
                if let Some(i) = idx {
                    let forwarding=!self.ui.borrow().forward.is_empty();
                    self.select(i);
                    if !forwarding && self.model.borrow().selected().is_some_and(|c|c.forum.scope.is_some()) {self.switch_topic(0);}
                }
            } else if (crate::sidebar_layout::SEARCH_Y..crate::sidebar_layout::SEARCH_Y+crate::sidebar_layout::SEARCH_H).contains(&y) {
                if crate::composer_geometry::contains(crate::sidebar_layout::search_clear(g),x,y){
                    let empty=get_text(self.search).trim().is_empty();
                    if empty && crate::sidebar_layout::search_command(self, &self.model.borrow()) { self.command_palette(""); return; }
                    if !empty{SetWindowTextW(self.search,w!(""));}
                }
                SetFocus(self.search);
            } else if settings::gear(g, x, y) {
                self.show_settings(self.panel.last_tab());
            }
        } else if y < HEAD {
        } else if self.model.borrow().selected().is_none() {
            let action = {
                let m = self.model.borrow();
                welcome::action(g, x, y, !m.profile.is_empty(), m.ready, self.account_ui.qr_active())
            };
            self.account_action(action);
        } else if !self.history_click_pixel(x, y,px,py)
            && self.show_editor()
            && (g.h - 48..g.h - 4).contains(&y)
        {
            if crate::composer_geometry::contains(g.composer().send,x,y) {
                let status = crate::compose_view::Submit::current(self, &self.model.borrow(), &self.ui.borrow());
                if matches!(status, crate::compose_view::Submit::Voice) {
                    self.record_start(crate::media_input::Kind::Voice);
                } else {
                    self.local_send();
                }
            } else if (g.axis().0..g.composer().emoji[0]).contains(&x) {
                SetFocus(self.editor);
            }
        }
    }
    unsafe fn wheel(&self, x: i32, delta: i32) {
        let g = self.geo.get();
        if self.panel.open() {
            self.settings_scroll(delta);
            return;
        }
        if x < g.side {
            if x<crate::sidebar_layout::RAIL { self.scroll_folder_rail(delta);return; }
            if self.nav.open.get() {
                self.topic_scroll(delta);
                return;
            }
            if self.find_wheel(delta) { return }
            let mut m = self.model.borrow_mut();
            let old = m.first;
            m.folders.restore_first=None;
            m.first = (old as i32 - delta.signum()).max(0) as usize;
            m.clamp_scroll(g.h);
            let more = !m.demo
                && m.ready
                && !m.bot
                && !m.folders.load_state().failed()
                && delta < 0
                && m.first + ((g.h - m.chat_list_top()) / crate::model::chat_row_height()).max(1) as usize >= m.filtered().count();
            if old != m.first {
                self.left_redraw();
            }
            drop(m);
            if more {
                self.load_chats(false);
            }
        }else{self.history_scroll_delta(delta);}
    }

    unsafe fn key(&self, key: u16, focus: HWND) -> bool {
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
        let shift = GetKeyState(VK_SHIFT as i32) < 0;
        let alt = GetKeyState(VK_MENU as i32) < 0;
        if self.locked.get(){if key==VK_RETURN{self.unlock_app();}return true}
        // IME candidate navigation and AltGr character entry belong to the
        // native control, not to any user-configurable or legacy shortcut.
        if editor_art::is_composing()||GetKeyState(VK_RMENU as i32)<0||GetKeyState(VK_LWIN as i32)<0||GetKeyState(VK_RWIN as i32)<0{return false}
        if focus!=self.hwnd&&focus!=self.editor&&focus!=self.search&&focus!=self.picker_input(){return false}
        if self.record_devices_visible(){return self.record_devices_key(key,shift);}
        if self.reaction_picker_key(key,ctrl,shift,alt,focus){return true;}
        if accessibility::key(self,key,focus){return true;}
        if !ctrl&&!alt&&!shift&&focus==self.hwnd&&!self.panel.open()&&!self.contact_is_open(){
            if self.record_key(key)||self.note_key(key){return true}
        }
        if key==VK_ESCAPE&&self.reading_escape(){return true;}
        if key == VK_RETURN && ctrl && !shift && !alt && focus == self.search
            && !self.nav.open.get() && self.model.borrow().find.tab_remote_available() {
            self.search_chats();
            return true;
        }
        if focus==self.hwnd && self.settings_key(key,ctrl,shift,alt){return true;}
        if let Some(handled)=self.shortcut_key(key,focus){return handled}
        // Unmapped Alt/system combinations stay with USER32 (Alt+F4, menus).
        if alt{return false}
        if key==VK_RETURN&&!ctrl&&!shift&&!alt&&focus==self.search{let q=get_text(self.search);if let Some(q)=q.trim_start().strip_prefix('>'){self.command_palette(q.trim());return true;}}
        if self.contact_key(key,ctrl){return true;}
        if self.social_key(key,focus){return true}
        if key == VK_ESCAPE && self.picker_open() { self.picker_close(); return true; }
        if self.picker_open() && focus==self.picker_input() {
            if !ctrl && !shift && !alt && self.picker_page_key(key) { return true; }
            if key==VK_RETURN&&!ctrl&&!shift&&!alt{self.picker_search_commit();return true;}
            return false;
        }
        if self.panel.open() {
            match key {
                VK_ESCAPE => self.close_settings(),
                VK_UP | VK_DOWN | VK_TAB => self.panel_next(if key == VK_UP { -1 } else { 1 }),
                VK_PRIOR | VK_NEXT => self.settings_page(if key == VK_PRIOR { 1 } else { -1 }),
                _ => {}
            }
            return true;
        }
        if key==VK_ESCAPE&&self.nav_cancel_seek(){self.redraw();return true}
        if key == VK_ESCAPE
            && !self.model.borrow().find.active
            && self.nav_can_back()
            && !self.ui.borrow().bar()
            && self.ui.borrow().zoom.is_none()
        {self.jump_back();return true;}
        if self.selection_key(key, ctrl&&!shift&&!alt) {return true;}
        if ctrl&&!shift&&!alt&&key==VK_V&&(focus==self.editor||focus==self.hwnd)&&self.paste_attachment(){return true}
        match key {
            VK_ESCAPE if self.nav.open.get() => self.show_topics(false),
            VK_RETURN if !ctrl&&!shift&&!alt&&focus==self.search&&self.nav.open.get()=>self.choose_topic_row(0),
            VK_RETURN if !ctrl&&!shift&&!alt&&focus==self.search=>{
                if self.model.borrow().find.active{self.find_enter()}else{self.search_chats()}
            }
            VK_UP|VK_DOWN if !ctrl&&!shift&&!alt&&focus==self.search&&self.model.borrow().find.active=>self.find_move(if key==VK_UP{-1}else{1}),
            VK_ESCAPE if self.model.borrow().find.active=>{
                self.model.borrow_mut().find.reset();SetWindowTextW(self.search,w!(""));self.left_redraw();
            }
            VK_ESCAPE=>{SetWindowTextW(self.search,w!(""));SetFocus(self.editor);}
            VK_TAB if !ctrl&&!alt&&self.model.borrow().can_write()=>{SetFocus(if focus==self.search{self.editor}else{self.search});}
            VK_PRIOR|VK_NEXT if !ctrl&&!alt&&focus!=self.editor&&focus!=self.search=>self.history_page_step(key==VK_PRIOR),
            VK_HOME if !ctrl&&!alt&&focus!=self.editor&&focus!=self.search=>self.history_scroll_delta(2_000_000),
            VK_END if !ctrl&&!alt&&focus!=self.editor&&focus!=self.search=>self.history_latest(true),
            _=>return false,
        }
        true
    }
    unsafe fn render(&self, dc: HDC, area: RECT) {
        let geo = self.geo.get();
        let _measure=ui_bench::measure(ui_bench::Phase::Render);self.files.borrow_mut().begin_paint(area,dc);
        let draw=|dc| {
            let p = Pen {
                dc,
                g: geo,
                fonts: &self.fonts.borrow(),
                underlay: None,
            };
            if self.locked.get() {privacy::draw(&p);return;}
            if self.panel.open() {
                settings::draw(&p, self);
                if self.record_devices_visible(){self.draw_record_devices(&p);return;}
                self.draw_call_control(&p);
                return;
            }
            if !self.contact_overlay() && self.picker_covers(area) {
                self.draw_picker(&p);
                self.draw_call_control(&p);
                return;
            }
            let model = self.model.borrow();
            if self.contact_is_open() && !model.stream && !self.contact_overlay() {
                if RectVisible(dc,&geo.rect(0,0,geo.side,geo.h))!=0 {view::sidebar(&p,&model,&view::theme(),self);}
                if RectVisible(dc,&geo.rect(geo.side,0,geo.w-geo.side,geo.h))!=0 {self.draw_contacts(&p,&model);}
                self.draw_call_control(&p);
                return;
            }
            let mut frame = self.frame.borrow_mut();
            let swatch = if model.selected().is_some()
                && appearance::wall_visible(model.wallpaper, self.preferences.get())
                && RectVisible(dc, &self.history_region(&model)) != 0
            {
                let prefs = self.preferences.get();
                frame.update_styled(
                    self.history_region(&model),
                    geo.dpi,
                    model.wallpaper,
                    appearance::wall_moves(model.wallpaper, prefs).then(|| self.clock.borrow().time),
                    prefs.personalization(),
                );
                Some(&*frame)
            } else {
                None
            };
            self.scroll
                .set(view::draw(&p, &model, self.scroll.get(), swatch, self));
            if self.record_devices_visible(){self.draw_record_devices(&p);return;}
            if self.contact_overlay(){self.draw_contacts(&p,&model);}else{self.draw_picker(&p);}
            self.draw_call_control(&p);
        };
        if self.locked.get(){self.backing.borrow_mut().release();paint_buffered(dc,area,draw);}else{self.backing.borrow_mut().paint(dc,area,draw);}
        self.files.borrow_mut().end_paint();self.sync_text_effects();
    }
}

// The owner keeps App alive until DestroyWindow returns. Only shared references
// escape here. No mutable borrow is held across reentrant edit notifications.
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        let limits = &mut *(lp as *mut MINMAXINFO);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        limits.ptMinTrackSize = POINT {
            x: scale(710, dpi),
            y: scale(465, dpi),
        };
        return 0;
    }
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let a = &*raw;
    // Handle OS session end before tray/locked routing. Query is reversible
    // and only accepts after the local snapshot has been acknowledged.
    if msg==WM_QUERYENDSESSION{return (!a.saving_ui.get()&&a.checkpoint_session_end().is_ok()) as LRESULT}
    if a.saving_ui.get()&&matches!(msg,WM_CLOSE|WM_COMMAND|WM_LBUTTONDOWN|WM_LBUTTONUP|WM_RBUTTONUP|WM_KEYDOWN|WM_SYSKEYDOWN){return 0}
    if msg==WM_ENDSESSION{
        if wp!=0&&!a.session_ending.replace(true){
            let _=a.checkpoint_session_end();
            a.finish_session_end();
        }
        return 0
    }
    if a.session_ending.get(){return DefWindowProcW(hwnd,msg,wp,lp)}
    if msg==WM_GETOBJECT{if let Some(result)=accessibility::object(a,wp,lp){return result}}
    let g = a.geo.get();
    if a.tray_taskbar_message(msg){return 0}
    if msg==tray::CALLBACK{a.tray_callback(wp,lp);return 0}
    if matches!(msg, WM_CLOSE | WM_DESTROY)
        || msg==WM_SIZE&&wp==SIZE_MINIMIZED as usize || msg==WM_SHOWWINDOW&&wp==0 {
        a.record_devices_close();
        a.record_interrupt();
    }
    if msg==WM_CLOSE&&a.tray_close(){return 0}
    if msg==privacy::SESSION_CHANGE&&wp==privacy::SESSION_LOCK{startup_timing::lock();a.record_devices_reset();a.record_interrupt();a.audio_stop();a.call_stop();a.notice_session_lock(true);a.live_location_stop();a.lock_app();return 0}
    if msg==privacy::SESSION_CHANGE&&wp==8{a.notice_session_lock(false);return 0}
    if a.locked.get() {
        match msg {
            WM_LBUTTONDOWN=>{if a.lock_hit(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32)){a.unlock_app();}return 0},
            WM_RBUTTONUP|WM_MOUSEWHEEL|WM_MOUSEMOVE|WM_LBUTTONUP|WM_LBUTTONDBLCLK|WM_COMMAND=>return 0,
            WM_DROPFILES=>{windows_sys::Win32::UI::Shell::DragFinish(wp as HANDLE);return 0},
            WM_SETFOCUS=>return 0,
            WM_CLOSE => {
                if a.confirm_locked_close() {
                    a.resume.borrow_mut().loaded = false;
                    DestroyWindow(hwnd);
                }
                return 0
            },
            _=>{}
        }
    }
    match msg {
        WM_CLOSE => {
            if a.leave_for_retire() {
                a.transfer_retire_snapshot();
                match a.checkpoint(){Ok(())=>{a.resume.borrow_mut().loaded=false;DestroyWindow(hwnd);},Err(e)=>a.alert(&format!("Закрытие отменено: {e}")),}
            }
        }
        WM_TIMER if wp == timer_ids::UPDATE => a.update_tick(),
        WM_TIMER if wp == timer_ids::LOCAL_STATS => a.local_stats_tick(),
        WM_TIMER if wp == timer_ids::LOCAL_RECENT => a.local_recent_tick(),
        WM_TIMER if wp == timer_ids::ATTACH_PREP => a.attachment_tick(),
        WM_TIMER if wp == timer_ids::AUX_FLUSH => {KillTimer(a.hwnd,timer_ids::AUX_FLUSH);a.persist_aux_now();}
        WM_TIMER if wp == timer_ids::CHECKPOINT => {
            a.dev_archive_verify();
            if a.resume.borrow().loaded {
                let _ = a.checkpoint_later();
            }
        }
        RESIZE_INPUT => {
            a.resize_pending.set(false);            let lines = SendMessageW(
                a.editor,
                windows_sys::Win32::UI::Controls::EM_GETLINECOUNT,
                0,
                0,
            ) as i32;
            let extra = if a.show_editor() {
                (lines.clamp(1,5)-1)*((22*a.preferences.get().text_scale as i32+50)/100)
            } else {
                0
            };
            let counter = crate::compose_view::counter_height(a);
            let extra = extra + counter;
            if extra != g.extra || counter != g.counter {
                a.geo.set(Geo { extra, counter, ..g });
                a.frame.borrow_mut().release();
                a.relayout();
                a.sync_motion();
            }
        }
        WM_DROPFILES => {
            let paths = paste::paths(wp as HANDLE);
            windows_sys::Win32::UI::Shell::DragFinish(wp as HANDLE);
            if !a.busy.get() && !a.panel.open() && a.show_editor() {
                match paths {
                    Ok(v) => a.add_paths(v),
                    Err(e) => a.alert(&e),
                }
            }
        }
        WM_TIMER if wp == timer_ids::TRANSFER_PROGRESS => {
            if !a.busy.get() {
                KillTimer(hwnd, timer_ids::TRANSFER_PROGRESS);
                a.finish_waiting();
            }
        }
        notice::OPEN => a.open_notice(wp),
        notice::DISMISS=>a.dismiss_notice(wp),
        WM_TIMER if wp == contacts::TIMER => a.contact_tick(),
        WM_TIMER if wp == notice::TIMER => a.notice_tick(),
        WM_TIMER if wp == background_notice::TIMER => a.background_tick(),
        WM_TIMER if wp == tray::TIMER => a.tray_tick(),
        resume::SESSION_RESTORE_READY => a.restore_session_tick(),
        WM_TIMER if wp==timer_ids::SESSION_RESTORE=>a.restore_session_tick(),
        WM_TIMER if wp==timer_ids::SAVE_ACK=>a.save_ack_tick(),
        WM_TIMER if wp==timer_ids::RECOVER_FILES=>a.poll_draft_restore(),
        WM_TIMER if wp==timer_ids::SCHEDULED=>a.scheduled_tick(),
        WM_TIMER if wp==timer_ids::QUICK_SAVE=>{
            KillTimer(hwnd,timer_ids::QUICK_SAVE);
            if a.resume.borrow().quick_unseen { let _=a.checkpoint_later(); }
        }
        network::NEW => a.drain(),
        mcp_state::WRITTEN=>a.mcp_writer_event(),
        pictures::READY => {
            let dirty=a.files.borrow_mut().pictures.drain();for r in dirty{InvalidateRect(hwnd,&r,0);}
            if a.files.borrow().pictures.retry_pending(){SetTimer(hwnd,transfers::RETRY_TIMER,2000,None);}
            a.gallery.thumbnail_ready();
        }
        transfers::SAVED => a.saved(),
        interaction::MENU_READY => a.open_menu(),
        WM_TIMER if wp == interaction::MENU_TIMER => a.open_menu(),
        WM_RBUTTONUP if a.record_devices_visible()=>{a.record_devices_close();return 0;}
        WM_RBUTTONUP if !a.panel.open() => {
            let (x, y) = (g.hit_unit(lp as i16 as i32), g.hit_unit((lp >> 16) as i16 as i32));
            if a.login_hit(x,y).is_some() || a.contact_is_open()&&(a.contact_overlay()||x>=g.side){return 0;}
            if a.picker_context(x,y) { return 0; }
            if a.chat_tabs_hit(x,y){return 0;}
            if a.recorder_menu(x,y)||a.send_mode_menu(x,y){return 0;}
            let history_day=a.ui.borrow().day_hits.iter().find(|([l,t,w,h],_)|(*l..*l+*w).contains(&x)&&(*t..*t+*h).contains(&y)).map(|(_,d)|*d);
            if let Some(day)=history_day{a.history_date(day,x,y);return 0;}
            if x < g.side {
                a.chat_menu(x, y);
            } else {
                a.context(x, y);
            }
        }
        network::PROMPT => a.enter_auth(),
        IPC_MESSAGE => a.ipc(),
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            a.render(dc, ps.rcPaint);
            accessibility::paint(a,dc,ps.rcPaint);
            EndPaint(hwnd, &ps);ui_bench::history_painted(a,ps.rcPaint);startup_timing::painted(a,ps.rcPaint);
        }
        WM_PRINTCLIENT => {
            a.render(wp as HDC, client(hwnd));
            accessibility::paint(a,wp as HDC,client(hwnd));
        }
        WM_ERASEBKGND => return 1,
        WM_ACTIVATE => {
            a.active.set((wp & 0xffff) != WA_INACTIVE as usize);
            a.sync_motion();
            if a.active.get() {
                a.notice_client_opened();
                a.viewed();
            } else {
                if let Ok(mut ui)=a.ui.try_borrow_mut(){ui.revealed.clear();}
                a.record_devices_pause();a.notice_hide_quiet();a.redraw();
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SHOWWINDOW => {
            if wp == 0 {
                a.settings_tip_hide();a.backing.borrow_mut().release();crate::rich_layout::release_text_rasters();a.files.borrow_mut().hide_targets();a.hide_gallery();
                a.active.set(false);
                if let Ok(mut ui)=a.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();}
                a.redraw();
            }
            a.sync_motion();
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SIZE => {
            if wp == SIZE_MINIMIZED as usize {
                a.settings_tip_hide();a.backing.borrow_mut().release();crate::rich_layout::release_text_rasters();a.files.borrow_mut().hide_targets();if a.tray_minimize(){return 0}
                a.hide_gallery();a.notice_hide_quiet();
                if let Ok(mut ui)=a.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();}
            }
            if wp != SIZE_MINIMIZED as usize {
                a.relayout();
            }
            a.sync_motion();
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_POWERBROADCAST => {
            visual_system::refresh(a.preferences.get().theme);
            a.titlebar();
            a.frame.borrow_mut().release();
            a.apply_editor_format();
            a.sync_motion();
            a.redraw();
        }
        WM_DPICHANGED => {
            let r = *(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            a.update_fonts();
            a.relayout();
        }
        WM_TIMER if wp==stickers::PICKER_SEARCH_TIMER=>a.picker_search_commit(),
        WM_TIMER if wp==timer_ids::READING_EXTRAS=>a.reading_tick(),
        WM_TIMER if wp==timer_ids::PINNED=>a.pins_tick(),
        WM_TIMER if wp==timer_ids::VIEWERS=>a.message_viewers_tick(),
        WM_TIMER if wp==draft_sync::TIMER=>a.draft_sync_tick(),
        WM_TIMER if wp==transfers::RETRY_TIMER=>a.media_retry_tick(),
        WM_TIMER if wp==miniapp::TIMER=>a.miniapp_tick(),
        WM_TIMER if wp==timer_ids::CALLS=>a.call_tick(),
        WM_COMMAND if (wp & 0xffff) == stickers::PICKER_SEARCH && (wp >> 16) == EN_CHANGE as usize => a.picker_search_changed(),
        WM_COMMAND if (wp & 0xffff) == FIND && (wp >> 16) == EN_MAXTEXT as usize => a.search_limit_warning(),
        WM_COMMAND if (wp & 0xffff) == FIND && (wp >> 16) == EN_CHANGE as usize => {
            a.search_changed()
        }
        WM_COMMAND if (wp & 0xffff) == TYPE && (wp >> 16) == EN_CHANGE as usize => {
            if !a.locked.get(){ui_bench::live_change();}
            editor_snapshot::invalidate(a.editor);a.schedule_resize();
            a.track_text();
            a.bot_text_changed();
            a.typing_event();
            a.sync_draft_later();
            a.contact_draft_changed();
            // repaint only the composer chrome as send state changes.
            InvalidateRect(hwnd,&g.rect(g.side,g.h-BOTTOM-g.extra,g.w-g.side,BOTTOM+g.extra),0);
        }
        WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            let t = view::theme();
            SetTextColor(dc, rgb(t.ink));
            let bg=if lp as HWND==a.editor{t.base}else{t.field};
            SetBkColor(dc, rgb(bg));
            SetDCBrushColor(dc, rgb(bg));
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_KILLFOCUS=>accessibility::blur(a,wp as HWND),
        WM_SETFOCUS => {
            if a.show_editor()&&!accessibility::canvas_focused(a) {
                SetFocus(a.editor);
            }
        }
        WM_LBUTTONDOWN if a.record_devices_visible()=>{a.record_devices_click(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32));return 0},
        WM_LBUTTONDBLCLK if a.record_devices_visible()=>return 0,
        WM_LBUTTONDOWN=>{a.file_tip_hide();a.settings_tip_hide();accessibility::mouse(a);let(x,y)=(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32));if !a.settings_scroll_press(x,y)&&!a.sidebar_press(x,y)&&!a.history_scroll_press(x,y){a.quick_reaction_press(x,y,lp as i16 as i32,(lp>>16)as i16 as i32);a.click_pixel(x,y,lp as i16 as i32,(lp>>16)as i16 as i32);}},
        WM_LBUTTONDBLCLK=>{let(x,y)=(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32));if !a.sidebar_reset(x,y)&&!a.chat_tabs_hit(x,y)&&!a.history_nav_hit(x,y){a.quick_reaction_double(x,y,lp as i16 as i32,(lp>>16)as i16 as i32);}},
        WM_LBUTTONUP|WM_CAPTURECHANGED|WM_CANCELMODE=>{
            let lost=msg!=WM_LBUTTONUP;
            if !lost{
                let (x,y)=(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32));
                if !a.record_move(x,y){a.note_move(x,y);}
            }
            let handled=a.record_release(lost)||a.note_release(lost);
            if msg==WM_CANCELMODE{return DefWindowProcW(hwnd,msg,wp,lp)}
            if handled{return 0}
            if !a.settings_scroll_release()&&!a.sidebar_release()&&!a.history_scroll_release(){a.picker_end_drag();}
        },
        windows_sys::Win32::UI::Controls::WM_MOUSELEAVE=>{a.header_pointer(-1,-1);a.login_hover(-1,-1);a.contact_pointer(-1,-1);a.settings_tip_hide();a.file_tip_hide();}
        WM_MOUSEMOVE => {
            let (x,y)=(g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16) as i16 as i32));
            let mut track=windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT{cbSize:std::mem::size_of::<windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>()as u32,dwFlags:windows_sys::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,hwndTrack:hwnd,dwHoverTime:0};windows_sys::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut track);
            if a.record_devices_visible(){a.record_devices_pointer(x,y);return 0}
            if a.record_move(x,y)||a.note_move(x,y){return 0}
            a.header_pointer(x,y);
            if a.login_hover(x, y) { return 0 }
            if a.settings_scroll_move(y)||a.sidebar_move(x)||a.history_scroll_move(x,y){a.file_tip_hide();a.settings_tip_hide();return 0}
            if a.contact_pointer(x,y) { a.file_tip_hide();return 0; }
            a.file_tip_pointer(x,y);if !(a.contact_is_open()&&(a.contact_overlay()||x>=g.side))&&!a.picker_pointer(x,y){a.pointer(x,y);}
        },
        WM_MOUSEWHEEL => {
            a.file_tip_hide();a.settings_tip_hide();
            let mut pt = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let delta=(wp >> 16) as i16 as i32;
            if a.record_devices_visible(){a.record_devices_scroll(delta);return 0}
            if !a.contact_wheel(g.hit_unit(pt.x),delta) && !a.picker_wheel(g.hit_unit(pt.x),g.hit_unit(pt.y),delta) {a.wheel(g.hit_unit(pt.x),delta);}
        }
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 && wp == hwnd as usize => {
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let (x, y) = (g.hit_unit(pt.x), g.hit_unit(pt.y));
            if a.record_devices_visible(){SetCursor(LoadCursorW(null_mut(),if a.record_devices_hit(x,y){IDC_HAND}else{IDC_ARROW}));return 1}
            if a.sidebar_drag.get().is_some()||a.sidebar_split_hit(x,y){SetCursor(LoadCursorW(null_mut(),IDC_SIZEWE));return 1}
            let hit = if a.contact_is_open() && (a.contact_overlay() || x >= g.side) { a.contact_hit(x,y) }
            else if a.chat_tabs_hit(x,y)||a.reading_filter_hit(x,y)||a.history_nav_hit(x,y)||a.call_control_hit(x,y)||a.update_button_hit(x,y)||a.pinned_hit(x,y){true} else if a.picker_contains(x,y) {true} else if a.panel.open() {
                a.settings_hit(x, y) != 0 || a.settings_scroll_hit(x,y)
            } else if let Some(action) = a.login_hit(x, y) {
                action != 0 || settings::gear(g, x, y)
            } else if (crate::sidebar_layout::RAIL..g.side).contains(&x)
                && !a.nav.open.get() && a.model.borrow().find.active {
                crate::sidebar_layout::aux_hit(a, x, y)
            } else if a.header_hand(&a.model.borrow(),x,y) || a.nav_hit(x, y) {
                true
            } else if x < g.side {
                let top = a.model.borrow().chat_list_top();
                crate::sidebar_layout::aux_hit(a, x, y)
                    || crate::sidebar_layout::hit(g,&a.model.borrow(),a.update_button_visible(),x,y).is_some()
                    || crate::composer_geometry::contains(crate::sidebar_layout::filter_all(),x,y)
                    || crate::composer_geometry::contains(crate::sidebar_layout::filter_unread(g),x,y)
                    || (x>=crate::sidebar_layout::RAIL&&y >= top
                        && ((y - top) / crate::model::chat_row_height())
                            < a.model
                                .borrow()
                                .filtered()
                                .skip(a.model.borrow().first)
                                .count() as i32)
            } else if a.record_preview_hit(x,y) { true
            } else if a.ui.borrow().recording.is_some() && y >= g.h - BOTTOM - g.extra - 48 {
                a.ui.borrow().recording.as_ref().is_some_and(|rec| rec.hit(g, x, y))
            } else {
                ({
                    let m = a.model.borrow();
                    m.selected().is_none()
                        && welcome::action(g, x, y, !m.profile.is_empty(), m.ready, a.account_ui.qr_active()) > 0
                }) || crate::compose_view::pointer_hit(a, x, y)
                    || a.ui.borrow().hit(x, y).is_some_and(|h| h.media.is_some())
                    || a.ui.borrow().unread_hits.iter().any(|(r,_)|(r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y))
                    || a.ui.borrow().article_parts.iter().any(|h| composer_geometry::contains(h.rect,x,y))
                    || a.ui.borrow().article_hits.iter().any(|(r,_)|
                        (r[0]..r[0]+r[2]).contains(&x) && (r[1]..r[1]+r[3]).contains(&y))
                    || a.ui.borrow().link_at_pixels(pt.x,pt.y).is_some()
                    || a.ui.borrow().day_hits.iter().any(|([l,t,w,h],_)|(*l..*l+*w).contains(&x)&&(*t..*t+*h).contains(&y))
                    || a.ui.borrow().origin_hits.iter().any(|([l,t,w,h],_)|(*l..*l+*w).contains(&x)&&(*t..*t+*h).contains(&y))
                    || a.ui.borrow().date_hits.iter().any(|h|(h.rect.left..h.rect.right).contains(&pt.x)&&(h.rect.top..h.rect.bottom).contains(&pt.y))
                    || a.ui.borrow().spoiler_hits.iter().any(|(r,_,_,_)|(r.left..r.right).contains(&pt.x)&&(r.top..r.bottom).contains(&pt.y))
                    || a.ui.borrow().forward_at(x, y).is_some()
            };
            SetCursor(LoadCursorW(
                null_mut(),
                if hit { IDC_HAND } else { IDC_ARROW },
            ));
            return 1;
        }
        WM_TIMER if wp==audio_ui::AUDIO_TIMER=>a.audio_tick(),
        WM_TIMER if wp==speech_ui::TIMER=>a.speech_tick(),
        WM_TIMER if wp==translation::TIMER=>a.translation_tick(),
        WM_TIMER if wp==call_history::TIMER=>a.call_log_tick(),
        WM_TIMER if wp==chat_stats::TIMER=>a.chat_stats_tick(),
        WM_TIMER if wp==autoload::TIMER=>{a.autoload_tick();a.emoji_status_tick();a.viewed();a.reaction_refresh_tick();a.expire_export_batch();a.refresh_topic_order();a.find_tick();a.article_cache_tick();},
        WM_TIMER if wp==live_location::TIMER=>a.live_location_tick(),
        WM_TIMER if wp==timer_ids::RECORD_DEVICES=>a.record_devices_tick(),
        WM_TIMER if wp==record_ui::RECORD_TIMER=>a.record_tick(),
        history_scroll::LAYOUT_READY=>a.history_scroll_finish_pending(),
        WM_TIMER if wp==timer_ids::HISTORY_LAYOUT=>{KillTimer(hwnd,timer_ids::HISTORY_LAYOUT);if !a.locked.get()&&!a.panel.open()&&!a.contact_is_open()&&IsWindowVisible(hwnd)!=0&&IsIconic(hwnd)==0&&a.ui.borrow().history.pending(){let r=a.history_region(&a.model.borrow());InvalidateRect(hwnd,&r,0);}else{a.history_scroll_finish_pending();}}
        WM_TIMER if wp == options::WALL_CLOCK => a.step(),
        WM_TIMER if wp == spoiler::TIMER => a.text_effects_tick(),
        WM_TIMER if wp == tgs::TIMER => a.tgs_tick(),
        tgs::READY => a.tgs_ready(),
        WM_TIMER if wp == timer_ids::HEARTBEAT => {
            a.mcp_tick();
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            a.backing.borrow_mut().release();crate::rich_layout::release_text_rasters();a.hide_notice();a.tray_stop();
            KillTimer(hwnd, timer_ids::UPDATE);
            a.update_stop();
            a.privacy_stop();
            a.hide_gallery();
            a.disconnect();
            a.call_join_retired();
            a.background_join();
            if let Some(thread) = a.retiring.take() {
                let _ = thread.join();
            }
            KillTimer(hwnd, options::WALL_CLOCK);
            RemovePropW(hwnd, w!("HadalFrameCount"));
            PostQuitMessage(0);
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

unsafe fn create() -> Result<Box<App>, u32> {
    let instance = GetModuleHandleW(null());
    let class = w!("HadalNative");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style:CS_DBLCLKS,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(instance, 1usize as _),
        hIconSm: LoadImageW(instance, 1usize as _, IMAGE_ICON, 16, 16, LR_SHARED) as _,
        lpszClassName: class,
        ..zeroed()
    };
    if RegisterClassExW(&wc) == 0 {
        let error=GetLastError();
        // Native test fixtures share this process. Reuse only the class
        // registered here, never a conflicting window procedure.
        #[cfg(test)]
        {
            let mut existing:WNDCLASSEXW=zeroed();existing.cbSize=std::mem::size_of::<WNDCLASSEXW>() as u32;
            if error!=1410||GetClassInfoExW(instance,class,&mut existing)==0||existing.lpfnWndProc.map(|f|f as usize)!=wc.lpfnWndProc.map(|f|f as usize){return Err(error);}
        }
        #[cfg(not(test))]
        return Err(error);
    }
    let dpi = GetDpiForSystem().max(96) as i32;
    let mut work: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as _, 0);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: scale(1100, dpi),
        bottom: scale(725, dpi),
    };
    AdjustWindowRectExForDpi(&mut r, STYLE, 0, 0, dpi as u32);
    let width = (r.right - r.left).min(work.right - work.left);
    let height = (r.bottom - r.top).min(work.bottom - work.top);
    let hwnd = CreateWindowExW(
        0,
        class,
        w!("AyuHadal-linux"),
        STYLE,
        work.left + (work.right - work.left - width) / 2,
        work.top + (work.bottom - work.top - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(GetLastError());
    }
    let search = edit(hwnd, FIND, w!("Поиск чатов"), crate::find::SEARCH_EDIT_LIMIT);
    let editor = edit(hwnd, TYPE, w!("Сообщение…"), text_data::EDITOR_LIMIT);
    if search.is_null() || editor.is_null() {
        let code = GetLastError();
        DestroyWindow(hwnd);
        return Err(code);
    }
    let geo = Geo::from_pixels(width, height, dpi);
    let app = Box::new(App {
        reading: RefCell::default(),
        updater: RefCell::default(),
        contact_ui: RefCell::default(),
        checklist_state:RefCell::default(),
        poll_voters_state:RefCell::default(),
        story_state:RefCell::default(),
        reader_media_state:RefCell::default(),
        article_map:RefCell::default(),
        article_cache:RefCell::default(),
        miniapp: RefCell::default(),
        banner: Default::default(),
        background: Default::default(),
        nav: Default::default(),
        gallery: Default::default(),
        panel: settings::Panel::default(),
        preferences: Cell::default(),
        ui: RefCell::default(),
        files: RefCell::default(),
        live_location:RefCell::default(),
        stickers: RefCell::default(),
        session: RefCell::default(),
        retiring: RefCell::default(),
        session_ending: Cell::new(false),
        endpoint: RefCell::default(),
        login: Cell::new(""),
        account_ui: Default::default(),
        secret: Default::default(),
        calls: RefCell::default(),
        busy: Cell::new(false),
        saving_ui: Cell::new(false),
        locked: Cell::new(false),
        privacy: privacy::State::default(),
        typing: Cell::new(None),
        book: RefCell::default(),
        resume: RefCell::default(),
        targets: RefCell::default(),
        mcp_scope:RefCell::default(),
        local_extras:RefCell::default(),
        updating: Cell::new(false),
        resize_pending:Cell::new(false),
        sidebar_drag:Cell::new(None),
        record_devices:Default::default(),
        header_hot: Cell::new(None),
        loading: Cell::new(false),
        done: Cell::new(false),
        hwnd,
        search,
        editor,
        model: RefCell::new(Model::new()),
        geo: Cell::new(geo),
        fonts: RefCell::new(Fonts::new(dpi)),
        scroll: Cell::new(0),
        active: Cell::new(false),
        clock: RefCell::default(),
        frame: RefCell::default(),
        backing:RefCell::default(),
        bench_motion: Cell::new(false),
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*app as *const App) as isize);
    app.titlebar();
    app.update_fonts();
    app.relayout();
    Ok(app)
}

// Paint both real Windows EDITs to a memory surface in the hidden test.
unsafe fn offscreen(a: &App, inspect: impl FnOnce(HDC, i32, i32)) {
    let rc = client(a.hwnd);
    let dc = GetDC(a.hwnd);
    let mem = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, rc.right, rc.bottom);
    let old = SelectObject(mem, bitmap);
    a.render(mem, rc);
    let g = a.geo.get();
    for (field, rect) in [(a.search, g.search()), (a.editor, compose_view::editor_rect(a.editor, g))] {
        if a.panel.open() || (field == a.editor && !a.show_editor()) || (field==a.search&&!a.search_control_available()) {
            continue;
        }
        let saved = SaveDC(mem);
        SetViewportOrgEx(mem, rect.left, rect.top, null_mut());
        SendMessageW(
            field,
            WM_PRINTCLIENT,
            mem as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        RestoreDC(mem, saved);
    }
    if a.picker_open() { a.print_picker_input(mem); }
    GdiFlush();
    inspect(mem, rc.right, rc.bottom);
    SelectObject(mem, old);
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(a.hwnd, dc);
}

/// A shortcut launched while Hadal is hidden should focus that exact local
/// instance instead of creating another account session. The existing pipe
/// checks logon SID, terminal session and canonical executable path both ways.
fn activate_existing_window()->bool{bridge::request(&serde_json::json!({"op":"activate_existing_window","version":1})).is_ok_and(|v|v["activated"]==true)}
fn main() {
    let process_started=std::time::Instant::now();
    unsafe {
        let arg = std::env::args_os().nth(1).unwrap_or_default();
        if arg=="--toast-uri"{
            let Some(uri)=std::env::args().nth(2)else{return};let (token,op)=if let Some(token)=toast_shell::token(&uri){(token,"open_notice_token")}else if let Some(token)=toast_shell::reply_token(&uri){(token,"reply_notice_token")}else{return};
            if bridge::request(&serde_json::json!({"op":op,"version":1,"token":token})).is_ok(){return}
            // A stale center entry from a crashed process can only open the
            // normal client; its session-only token cannot navigate or send.
        }
        if arg=="--startup-timing"{startup_timing::begin(process_started);}
        if arg == "--tgs-worker" {
            std::process::exit(if tgs_worker::run().is_ok(){0}else{2});
        }
        if arg == "--article-webp-worker" {
            std::process::exit(if articles::webp_anim::worker().is_ok(){0}else{2});
        }
        if arg == "--runtime-probe" {
            let healthy=prerequisites::vc_ready()&&std::env::current_exe().ok().and_then(|p|td::probe(&p.with_file_name("tdjson.dll")).ok()).is_some();
            std::process::exit(if healthy{0}else{2});
        }
        if arg == "--update-worker" { std::process::exit(update_install::worker()); }
        if arg == "--update-recover" { std::process::exit(update_install::recovery()); }
        if arg == "--mcp" {
            mcp::run();
            return;
        }
        if arg == "--provision" {
            std::process::exit(credentials::provision_from_stdin().err().unwrap_or(0) as i32);
        }
        if arg == "--check-config" {
            let valid = credentials::read().is_ok_and(|c| c.api_id > 0 && c.api_hash().len() == 32);
            std::process::exit(if valid { 0 } else { 1 });
        }
        let _accessibility_apartment=accessibility::Apartment::new();let _thread_graphics=rich_layout::ThreadGraphics;
        if arg=="--ui-bench"{let args=std::env::args_os().skip(2).collect::<Vec<_>>();if args.len()<3||args.len()>5{std::process::exit(2)}let path=std::path::PathBuf::from(&args[0]);let scenario=args[1].to_string_lossy();let mode=args[2].to_string_lossy();let width=args.get(3).and_then(|x|x.to_string_lossy().parse::<i32>().ok()).unwrap_or(1100);let height=args.get(4).and_then(|x|x.to_string_lossy().parse::<i32>().ok()).unwrap_or(725);let result=ui_bench::run(&path,&scenario,&mode,width,height);rich_layout::release_thread_graphics();std::process::exit(if result.is_ok(){0}else{2});}
        let start_in_tray=arg=="--start-in-tray";let auto_started=start_in_tray||arg=="--start-visible";
        let hidden = arg == "--bench" || arg == "--motion-bench" || arg == "--ipc-check";
        let updating_from = if arg == "--update-post" {std::env::args_os().nth(2)} else {None};
        if arg == "--update-post" && updating_from.is_none() {std::process::exit(2);}
        if !hidden&&updating_from.is_none()&&if auto_started{bridge::request(&serde_json::json!({"op":"existing_window","version":1})).is_ok_and(|v|v["running"]==true)}else{activate_existing_window()}{return}
        // Serialize ordinary startup against native installation/removal.
        let startup_operation=if !hidden&&updating_from.is_none(){
            let op=std::env::current_exe().ok().and_then(|p|p.parent().map(|p|p.to_owned())).ok_or_else(||"Не найден путь Hadal.".to_owned()).and_then(|p|runtime_ownership::Operation::acquire(&p));
            match op{Ok(v)=>Some(v),Err(e)=>{MessageBoxW(null_mut(),accounts::wide(&e).as_ptr(),w!("Hadal"),MB_ICONWARNING);return}}
        }else{None};
        if !hidden&&updating_from.is_none(){
            if std::env::current_exe().ok().and_then(|p|p.parent().map(|p|p.join(".hadal-installer-transaction.json"))).is_some_and(|p|std::fs::symlink_metadata(p).is_ok()){
                MessageBoxW(null_mut(),w!("Обнаружена незавершённая установка. Запусти HadalInstaller и выбери «Восстановить»."),w!("Hadal"),MB_ICONWARNING);return
            }
        }
        if !hidden && updating_from.is_none() && !update_install::preflight(){return;}
        // Separate profile-data deletion uses the same user-local guard. Keep
        // it for the whole authenticated UI lifetime, including tray hiding.
        let _profile_operation=if !hidden{
            let op=std::env::var_os("LOCALAPPDATA").map(|p|std::path::PathBuf::from(p).join("Hadal")).ok_or_else(||"Не найдена папка профилей.".to_owned()).and_then(|p|runtime_ownership::Operation::acquire(&p));
            match op{Ok(v)=>Some(v),Err(e)=>{MessageBoxW(null_mut(),accounts::wide(&e).as_ptr(),w!("Hadal"),MB_ICONWARNING);return}}
        }else{None};
        if !hidden{let id=accounts::wide(toast_shell::APP_ID);let _=windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::PCWSTR(id.as_ptr()));}
        let a = create().unwrap_or_else(|_| {
            if !hidden {
                MessageBoxW(
                    null_mut(),
                    w!("Не удалось создать окно."),
                    w!("Hadal"),
                    MB_ICONERROR,
                );
            }
            std::process::exit(1)
        });
        startup_timing::created();
        if hidden {
            if arg == "--ipc-check" {
                *a.endpoint.borrow_mut() = bridge::listen(a.hwnd as isize, IPC_MESSAGE).ok();
                a.reset_model("", false, false);
            }
            a.bench_motion.set(arg == "--motion-bench");
            a.sync_motion();
            offscreen(&a, |_, _, _| {});
            SetPropW(a.hwnd, w!("HadalFrameCount"), 1usize as HANDLE);
            SetTimer(a.hwnd, timer_ids::HEARTBEAT, 90_000, None);
        } else {
            if let Some(stage)=updating_from.as_deref(){let health=std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|td::probe(&p.with_file_name("tdjson.dll"))).and_then(|_|update_install::post_start(stage));if health.is_err(){DestroyWindow(a.hwnd);return;}}
            if let Err(e) = a.startup() {
                // Cover a simultaneous first launch: its listener may have
                // appeared between the preflight activation and create().
                if updating_from.is_none()&&if auto_started{bridge::request(&serde_json::json!({"op":"existing_window","version":1})).is_ok_and(|v|v["running"]==true)}else{activate_existing_window()}{DestroyWindow(a.hwnd);return}
                let msg: Vec<u16> = e.encode_utf16().chain([0]).collect();
                MessageBoxW(a.hwnd, msg.as_ptr(), w!("Hadal"), MB_ICONWARNING);
                DestroyWindow(a.hwnd);
                return;
            }
            SetTimer(a.hwnd, timer_ids::CHECKPOINT, 60000, None);
            SetTimer(a.hwnd,autoload::TIMER,1000,None);
            windows_sys::Win32::UI::Shell::DragAcceptFiles(a.hwnd, 1);
            if !start_in_tray||!a.tray_autostart_hide(){ShowWindow(a.hwnd, SW_SHOWNORMAL);}
            a.sync_motion();
            UpdateWindow(a.hwnd);
            startup_timing::shown();
            if updating_from.is_some(){if let Err(e)=update_install::repair_start_menu(){a.alert(&format!("Hadal обновлён, но ярлык в меню «Пуск» не создан: {e}"));}}
            a.update_start();
        }
        drop(startup_operation);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // USER32 emits WM_SYSKEYDOWN for Alt combinations; keep Alt+F4
            // and other native system shortcuts outside application routing.
            let nav_alt=msg.message==WM_SYSKEYDOWN&&a.shortcut_syskey(msg.wParam as u16,msg.hwnd);
            if (msg.message==WM_KEYDOWN||nav_alt)&&(msg.lParam as usize&(1usize<<30))!=0&&a.shortcut_repeat_blocked(msg.wParam as u16,msg.hwnd){continue}
            if (msg.message == WM_KEYDOWN||nav_alt)
                && !a.reading_aux_window(msg.hwnd)
                && (a.gallery_key(msg.hwnd, msg.wParam as u16)
                    || a.key(msg.wParam as u16, msg.hwnd))
            {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(a.hwnd) != 0 {
            DestroyWindow(a.hwnd);
        }
    }
}

#[cfg(test)]
mod check;
