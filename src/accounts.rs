use super::*;
use crate::{network::Session, profiles::Profile};
use serde_json::{json, Value};
use crate::account_data::SignIn;
#[path = "account_dialog.rs"]
mod dialog;
pub(crate) use dialog::coordinate_fields;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
impl App {
    pub unsafe fn startup(&self) -> Result<(), String> {
        *self.endpoint.borrow_mut() = Some(
            bridge::listen(self.hwnd as isize, IPC_MESSAGE).map_err(|_| {
                "Hadal уже запущен или локальный канал недоступен. Проверь окно приложения."
                    .to_string()
            })?,
        );
        self.reset_model("", false, false);
        self.apply_settings(profiles::settings());
        if self.privacy_start(){return Ok(());}
        if let Some(id) = profiles::active() {
            if let Some(p) = profiles::list()?.into_iter().find(|p| p.id == id) {
                self.connect(p);
            }
        }
        Ok(())
    }
    pub unsafe fn alert(&self, text: &str) {
        #[cfg(test)] if crate::check::headless_popup_guard(){panic!("Unexpected alert in hidden scenario: {text}");}
        if self.locked.get(){return;}
        let prior = self.busy.replace(true);
        modal::notice(self.hwnd,"Hadal",text);
        self.busy.set(prior || self.locked.get());
    }
    pub fn send(&self, mut v: Value) -> bool {
        if self.account_ui.worker_failed.get(){config::clear_value(&mut v);return false}
        // Secret conversations cannot be reached by the normal composer,
        // history/MCP route, forwarding, draft or media-cache entry points.
        if v["@extra"]["op"]!="secret_chat"&&["chat_id","from_chat_id"].iter().any(|k|crate::secret_data::is_secret(crate::live::number(&v[*k]))){config::clear_value(&mut v);return false;}
        if self.locked.get(){
            let ty=v["@type"].as_str().unwrap_or("");
            // Background account/history reads may finish, but no user action
            // can race an OS session-lock notification.
            let safe_read=(ty.starts_with("get")||ty.starts_with("load"))&&
                !matches!(ty,"getCallbackQueryAnswer"|"getInlineQueryResults"|"getWebPageInstantView"|"getLoginUrl"|"getWebAppLinkUrl"|"getWebAppUrl"|"getMainWebApp");
            let quiet_option=ty=="setOption"&&v["name"]=="notification_group_count_max"&&v["value"]["value"]==0;
            let cancel_typing=ty=="sendChatAction"&&v["action"]["@type"]=="chatActionCancel";
            let cancel_preview=ty=="cancelDownloadFile"&&matches!(v["@extra"]["op"].as_str(),Some("autoload_cancel"|"emoji_sound_cancel"));
            let clean_secret=matches!(ty,"cancelDownloadFile"|"getFile"|"deleteFile")&&v["@extra"]["op"]=="secret_chat"&&matches!(v["@extra"]["action"].as_str(),Some("media_cancel"|"media_cleanup_get"|"media_delete"));
            let close_secret=ty=="closeChat"&&v["@extra"]["op"]=="secret_chat"&&crate::secret_data::is_secret(crate::live::number(&v["chat_id"]));
            let close_miniapp=ty=="closeWebApp"&&crate::live::number(&v["web_app_launch_id"])!=0;
            let end_call=ty=="discardCall"&&crate::live::number(&v["call_id"])>0||ty=="leaveGroupCall"&&crate::live::number(&v["group_call_id"])>0;
            let close_story=ty=="closeStory"&&v["@extra"]["op"]=="story_closed"&&crate::live::number(&v["story_id"])>0;
            let reader_cleanup=matches!(ty,"cancelDownloadFile"|"deleteFile")&&matches!(v["@extra"]["op"].as_str(),Some("reader_media_cancel"|"reader_media_delete"))&&crate::live::number(&v["file_id"])>0;
            if !safe_read&&!quiet_option&&!cancel_typing&&!close_miniapp&&!end_call&&!close_secret&&!close_story&&!reader_cleanup&&!cancel_preview&&!clean_secret{if config::private_request(&v){config::clear_value(&mut v);}return false;}
        }
        if matches!(v["@type"].as_str(),Some("sendMessage"|"sendMessageAlbum"|"forwardMessages"|"sendInlineQueryResultMessage"))
            && self.model.try_borrow().is_ok_and(|m|m.group_state.sender_pending==Some(crate::live::number(&v["chat_id"]))) {return false}
        let session=self.session.borrow();
        if let Some(s)=session.as_ref(){s.send(v)}else{
            if config::private_request(&v){config::clear_value(&mut v);}
            false
        }
    }
    pub fn profile(&self) -> Option<Profile> {
        self.session.borrow().as_ref().map(|s| s.profile.clone())
    }

    pub fn disconnect(&self)->bool {
        // The retiring transfer journal contains UNKNOWN, never an apparent
        // success. Commit that final snapshot before we release the old UI.
        unsafe { self.interrupt_quick_reply(); }
        self.transfer_retire_snapshot();
        if self.resume.borrow().loaded{
            if let Err(e)=unsafe{self.checkpoint()}{unsafe{self.alert(&format!("Не удалось сохранить профиль. Смена/выход отменены: {e}"));}return false}
        }
        crate::startup_timing::clear();crate::ui_bench::live_clear();
        unsafe{KillTimer(self.hwnd,crate::timer_ids::SESSION_RESTORE);KillTimer(self.hwnd,crate::timer_ids::SAVE_ACK);self.reading_reset();}
        self.local_extras.borrow_mut().clear();
        self.story_reset();self.reader_media_disconnect();self.poll_voters_reset();self.checklist_reset();self.article_map_reset();
        self.live_location_retire();
        unsafe{self.secret_reset();}
        self.call_reset_profile();self.miniapp_stop();
        unsafe{self.picker_close();self.audio_stop();}
        self.stickers.borrow_mut().reset_session();
        self.contact_ui.replace(Default::default());unsafe{KillTimer(self.hwnd,contacts::TIMER);self.notice_disconnect();}
        let writer=self.retire_resume_writer();self.resume.replace(Default::default());
        let old=self.session.borrow_mut().take();let mcp_profile=old.as_ref().map(|s|s.profile.clone());
        self.ui.borrow_mut().reaction_sync=Default::default();self.login.set("");self.account_ui.clear();self.done.set(false);self.loading.set(false);self.targets.borrow_mut().clear();
        let mut mcp=std::mem::take(&mut *self.mcp_scope.borrow_mut());mcp.pending_send.take();
        let book=std::mem::take(&mut *self.book.borrow_mut());let network=old.map(|s|s.retire_with_uploads(book));
        let previous=self.retiring.take();
        // Keep the accepted writer and exact MCP journal alive. The same
        // Session::spawn serialization now protects the old disk state too.
        if previous.is_some()||network.is_some()||writer.is_some()||mcp.saving(){
            let parts=std::sync::Arc::new(std::sync::Mutex::new(Some((previous,network,writer,mcp,mcp_profile))));
            let work=parts.clone();let finish=|parts:std::sync::Arc<std::sync::Mutex<Option<(Option<std::thread::JoinHandle<()>>,Option<std::thread::JoinHandle<()>>,Option<crate::resume_writer::Retired>,crate::mcp_state::Session,Option<Profile>)>>>|{
                let Some((previous,network,writer,mut mcp,profile))=parts.lock().unwrap_or_else(|e|e.into_inner()).take()else{return};
                if let Some(t)=previous{let _=t.join();}if let Some(profile)=profile{if mcp.saving(){let _=mcp.flush(&profile);}}drop(mcp);
                if let Some(writer)=writer{writer.finish();}if let Some(t)=network{let _=t.join();}
            };
            match std::thread::Builder::new().name("Hadal profile retirement".into()).spawn(move||finish(work)){Ok(thread)=>{self.retiring.replace(Some(thread));},Err(_)=>{finish(parts);}}
        }
        true
    }
    pub fn show_editor(&self) -> bool {
        let ui = self.ui.borrow();
        !self.record_devices_visible() && !self.resume.borrow().load_failed && !self.locked.get() && !self.panel.open() && !self.contact_is_open()
            && self.model.borrow().can_write()
            && ui.zoom.is_none()
            && ui.recording.is_none()
            && ui.selected.is_empty()
            && ui.forward.is_empty()
    }
    pub(crate) fn search_control_available(&self)->bool{
        let m=self.model.borrow();(m.ready||m.demo)&&!self.locked.get()&&!self.panel.open()&&!(self.contact_is_open()&&self.contact_overlay())
    }
    pub(crate) unsafe fn sync_search_visibility(&self){
        let show=self.search_control_available();
        let style=GetWindowLongPtrW(self.search,GWL_STYLE)as u32;
        if (style&WS_VISIBLE!=0)!=show{ShowWindow(self.search,if show{SW_SHOWNA}else{SW_HIDE});}
        if !show&&GetFocus()==self.search{SetFocus(self.hwnd);}
    }
    pub unsafe fn input_visible(&self) {
        self.sync_search_visibility();
        self.visual_sync_axis();
        let show = self.show_editor();
        if !show && self.picker_open() && !self.pack_view_open() && !self.reaction_picker_open(){self.picker_close();}
        let sending = self.ui.borrow().edit.as_ref().is_some_and(|e| e.sending);
        SendMessageW(
            self.editor,
            windows_sys::Win32::UI::Controls::EM_SETREADONLY,
            sending as usize,
            0,
        );
        if (IsWindowVisible(self.editor) != 0) != show || IsWindowVisible(self.hwnd) == 0 {
            ShowWindow(self.editor, if show { SW_SHOWNA } else { SW_HIDE });
        }
        crate::startup_timing::editor_ready(self);
    }
    pub unsafe fn update_input(&self, text: &[u16]) {
        self.updating.set(true);
        let s = String::from_utf16_lossy(text.strip_suffix(&[0]).unwrap_or(text))
            .replace("\r\n", "\n")
            .replace('\n', "\r\n");
        if rich::is_rich_editor(self.editor){
            use windows::Win32::UI::Controls::RichEdit::*;
            if s.starts_with('{') {
                // Markdown, code and remote drafts can start with a literal RTF signature.
                if !crate::editor_plain::stream_plain(self.editor,&s.replace("\r\n","\n"),false){
                    SetWindowTextW(self.editor,w!(""));
                }
            }else{
                let req=SETTEXTEX{flags:ST_DEFAULT,codepage:1200};
                SendMessageW(self.editor,EM_SETTEXTEX,(&req as *const SETTEXTEX)as usize,wide(&s).as_ptr()as isize);
            }
        }else{SetWindowTextW(self.editor, wide(&s).as_ptr());}
        crate::editor_snapshot::invalidate(self.editor);self.schedule_resize();
        self.updating.set(false);
        self.apply_editor_format();
        self.input_visible();
    }
    pub unsafe fn reset_model(&self, label: &str, bot: bool, demo: bool) {
        self.record_devices_reset();
        self.account_ui.welcome_hot.set(0);
        self.backing.borrow_mut().release();crate::rich_layout::release_text_rasters();
        self.local_extras.borrow_mut().clear();
        self.nav_reset();self.show_topics(false);
        self.loading.set(false);
        self.done.set(false);
        self.panel.reset();
        ShowWindow(self.search, SW_HIDE);
        self.reset_interaction();
        self.files.borrow_mut().pictures.clear();
        self.files.replace(Default::default());
        let wall = self.model.borrow().wallpaper;
        let mut model = if demo {
            Model::new()
        } else {
            Model::login(label, bot, wall)
        };
        model.wallpaper = wall;
        self.model.replace(model);
        self.scroll.set(0);
        SetWindowTextW(self.search, w!(""));
        self.update_input(&[0]);
        self.sync_motion();
        InvalidateRect(self.hwnd, null(), 0);
    }
    pub unsafe fn ensure_api_credentials(&self) -> bool {
        if self.locked.get() { return false; }
        if credentials::exists() { return true; }
        let epoch = self.account_ui.epoch.get();
        let allowed = || !self.locked.get() && self.account_ui.epoch.get() == epoch;
        let prior = self.busy.replace(true);
        let saved = dialog::api(self.hwnd, &allowed);
        self.busy.set(prior || self.locked.get());
        saved && allowed()
    }
    pub unsafe fn connect(&self, p: Profile) {
        if self.ensure_api_credentials() { self.connect_profile(p, None); }
    }

    unsafe fn connect_profile(&self, p: Profile, method: Option<SignIn>) {
        let epoch = self.account_ui.epoch.get();
        if self.locked.get() || !self.leave_for_retire() ||
            self.locked.get() || self.account_ui.epoch.get() != epoch || !self.disconnect() { return; }
        self.reset_model(&p.name, p.bot, false);
        crate::startup_timing::connect();
        if !p.bot{match profiles::qr_proxy_backup(&p,None){Ok(mut backup)=>{if let Some(rows)=backup.as_array_mut(){self.account_ui.qr_restore.replace(std::mem::take(rows));self.account_ui.qr_restore_boot.set(!self.account_ui.qr_restore.borrow().is_empty());}config::clear_value(&mut backup);},Err(e)=>self.alert(&format!("Не удалось прочитать защищённую резервную копию прокси. {e}"))}}
        match Session::spawn(self.hwnd as isize, p, &self.retiring) {
            Ok(session) => {
                self.session.replace(Some(session));
                self.account_ui.first_login.set(method);
            }
            Err(e) => self.alert(&e),
        }
    }
    pub unsafe fn accounts(&self) {
        self.show_settings(settings::ACCOUNTS);
    }
    unsafe fn add_profile(&self, bot: bool) {
        let epoch = self.account_ui.epoch.get();
        let stream = self.model.borrow().stream;
        let allowed = || !self.locked.get() && self.account_ui.epoch.get() == epoch
            && self.model.try_borrow().is_ok_and(|m| m.stream == stream);
        if stream && !self.approve("Добавить профиль во время стрима?",
            "В окне входа будут видны введённое имя и номер телефона или QR-код. В новом профиле режим стрима может быть выключен.",
            "Продолжить") { return; }
        let profiles = match profiles::list() {
            Ok(list) => list,
            Err(e) => { self.alert(&e); return; }
        };
        let prior = self.busy.replace(true);
        let choice = dialog::profile(self.hwnd, bot, &profiles, &allowed);
        self.busy.set(prior || self.locked.get());
        if !allowed() { return; }
        match choice {
            Some(dialog::Answer::ChooseExisting) => self.accounts(),
            Some(dialog::Answer::Existing(profile)) => {
                if self.profile().as_ref() != Some(&profile) || !self.model.borrow().ready {
                    self.connect(profile);
                }
            }
            Some(dialog::Answer::Create(name, method)) => {
                if !self.ensure_api_credentials() || !allowed() { return; }
                match profiles::create(&name, bot) {
                    Ok(p) => self.connect_profile(p, Some(method)),
                    Err(e) => self.alert(&e),
                }
            }
            _ => {}
        }
    }

    unsafe fn logout(&self, bot_choice: impl FnOnce(HWND, &dyn Fn() -> bool) -> Option<bool>) {
        let Some(profile) = self.profile() else { return; };
        let epoch = self.account_ui.epoch.get();
        let allowed = || !self.locked.get() && self.account_ui.epoch.get() == epoch
            && self.model.try_borrow().is_ok_and(|m| m.ready && m.bot == profile.bot)
            && self.session.try_borrow().is_ok_and(|s| s.as_ref().is_some_and(|s| s.profile == profile));
        if !allowed() { return; }
        let delete = if profile.bot {
            let prior = self.busy.replace(true);
            let decision = bot_choice(self.hwnd, &allowed);
            self.busy.set(prior || self.locked.get());
            let Some(delete) = decision else { return; };
            delete
        } else {
            if !self.approve_danger("Выйти из Telegram",
                "Завершить сеанс на этом компьютере? Для открытия профиля потребуется войти заново. Другие устройства останутся подключены.",
                "Выйти") { return; }
            false
        };
        if !allowed() || !self.leave_ready() || !allowed() { return; }
        let Ok(suspended) = self.background_suspend_consent() else {
            self.alert("Не удалось отключить фоновые уведомления этого аккаунта. Повтори выход.");
            return;
        };
        self.call_stop();
        if allowed() && self.send(json!({"@type":"logOut","@extra":"logout"})) {
            self.resume.borrow_mut().delete_bot_on_logout = delete;
            self.targets.borrow_mut().clear();
            let mut m = self.model.borrow_mut();
            m.ready = false;
            m.status = "Выход из Telegram…".into();
            drop(m);
            self.input_visible();
            self.redraw();
        } else if allowed() {
            if suspended && self.background_restore_consent().is_err() {
                self.alert("Команда выхода не отправлена. Включи фоновые уведомления заново в настройках.");
            } else {
                self.alert("Команда выхода не отправлена. Проверь подключение и повтори выход.");
            }
        }
    }

    pub unsafe fn account_action(&self, action: u8) {
        if self.busy.get() || self.locked.get() { return; }
        match action {
            1 | 2 => self.add_profile(action == 2),
            3 => self.accounts(),
            4 | 7 => {
                let epoch = self.account_ui.epoch.get();
                if !self.leave_for_retire() || self.locked.get() || self.account_ui.epoch.get() != epoch {
                    return;
                }
                if !self.disconnect(){return}
                profiles::clear_active();
                self.reset_model("", false, action == 4);
            }
            5 => {
                if !self.login.get().is_empty() {
                    self.enter_auth();
                } else if let Some(p) = self.profile() {
                    self.connect(p);
                }
            }
            6 => { let open={let m=self.model.borrow();m.ready&&!m.bot&&!m.stream};if open{self.open_contacts();}else{self.refresh();} },
            9 => self.cancel_qr_to_phone(),
            8 => self.logout(|owner, allowed| dialog::bot_logout(owner, allowed)),
            crate::welcome::DETAILS => {
                let text = {
                    let m = self.model.borrow();
                    if m.ready || m.demo || m.profile.is_empty() || self.account_ui.qr_active() { return; }
                    crate::welcome::sign_in_status(&m.status, m.stream).to_owned()
                };
                let prior = self.busy.replace(true);
                modal::notice(self.hwnd, "Сведения о входе", &text);
                self.busy.set(prior || self.locked.get());
            }
            _ => {}
        }
    }
    pub unsafe fn enter_auth(&self) {
        let kind = self.login.get();
        if self.locked.get()||kind.is_empty()||self.busy.get(){return;}
        let epoch = self.account_ui.epoch.get();
        let current = || !self.locked.get() && self.login.get() == kind && self.account_ui.epoch.get() == epoch;
        if kind=="qr"{self.request_qr();return;}
        if kind=="phone"&&self.account_ui.qr_restore_failed.get(){
            match self.account_menu(&[(1,"Повторить восстановление прокси".into()),(2,"Настроить прокси вручную".into()),(3,"Продолжить с текущими прокси".into())]){
                1=>{self.account_ui.qr_restore_failed.set(false);self.account_ui.qr_restoring.set(true);self.qr_restore_next();return;},
                2=>{self.proxy_settings();return;},3=>{if !self.approve("Продолжить без оставшихся прокси?","Не все старые записи были восстановлены. Продолжить только с текущими настройками соединения?","Продолжить"){return}self.account_ui.qr_restore_failed.set(false);if let Some(p)=self.profile(){if profiles::qr_proxy_backup(&p,Some(&Value::Null)).is_err(){self.alert("Не удалось удалить резервную копию прокси. Повтори действие.");return}}for mut v in self.account_ui.qr_restore.take(){config::clear_value(&mut v);}if let Some(mut v)=self.account_ui.qr_restore_inflight.take(){config::clear_value(&mut v);}self.account_ui.force_phone.set(true);},_=>return,
            }
        }
        // Consume a new profile's selection once. After cancellation the same
        // profile can use any sign-in method without creating a second one.
        if kind == "phone" && !self.account_ui.force_phone.replace(false) {
            let choice = match self.account_ui.first_login.take() {
                Some(SignIn::Phone) => 1,
                Some(SignIn::Qr) => 2,
                Some(SignIn::Proxy) => 3,
                _ => self.account_menu(&[(1,"Войти по номеру телефона".into()),(2,"Войти через QR-код".into()),(3,"Настроить прокси Telegram".into())]),
            };
            if !current() { return; }
            match choice {
                1 => {}
                2 => { self.request_qr(); return; }
                3 => {
                    self.model.borrow_mut().status = "После настройки прокси нажми «Продолжить вход» и выбери телефон или QR-код.".into();
                    self.redraw();
                    self.proxy_settings();
                    return;
                }
                _ => return,
            }
        }
        if kind == "bot" { self.account_ui.first_login.set(None); }
        if kind=="password" {
            match self.account_menu(&[(1,"Ввести облачный пароль".into()),(2,"Восстановить через резервную почту".into())]){
                1 if current() => {},
                2 if current() => {
                    if let Some(p)=self.profile(){
                        if self.approve("Восстановление пароля","Telegram отправит код на резервную почту, если она была настроена. Продолжить?","Запросить код") && current(){
                            self.account_request(&p,"auth_recovery",json!({"@type":"requestAuthenticationPasswordRecovery"}),false);
                        }
                    }
                    return;
                }
                _=>return,
            }
        }
        if !current() || self.busy.replace(true) {return;}
        let (title,note,secret,max)=match kind{
            "phone"=>("Вход в Telegram","Номер телефона с кодом страны, например +7… Код придёт способом, выбранным Telegram.",false,24),
            "bot"=>("Вход бота","Вставь токен бота из @BotFather. Он будет передан в TDLib на этом компьютере.",true,200),
            "code"=>("Код входа","Введи одноразовый код Telegram. Не отправляй код в переписку или в MCP.",true,64),
            "email"=>("Почта для входа","Telegram запросил почту для подтверждения входа. Укажи адрес.",false,256),
            "emailcode"=>("Код из письма","Введи код, который Telegram прислал на твою почту.",true,64),
            "password"=>("Двухэтапная проверка","Введи облачный пароль Telegram.",true,512),
            _=>{self.busy.set(false);return;}
        };
        let answer = modal::prompt(self.hwnd, title, note, secret, max);
        self.busy.set(self.locked.get());
        let Some(mut text) = answer else {
            return;
        };
        if !current() || text.is_empty() {
            config::wipe(&mut text);
            return;
        }
        if kind == "phone" && !text.trim().starts_with('+') {
            config::wipe(&mut text);
            self.alert("Введи номер с плюсом и кодом страны.");
            return;
        }
        if let Some(v) = network::auth(kind, text) {
            if self.send(v) {
                self.model.borrow_mut().status = "Проверяю данные…".into();
            } else {
                self.alert("Соединение остановлено. Выбери профиль повторно.");
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    pub unsafe fn state(&self, kind: &str) {
        let bot = self.model.borrow().bot;
        let (key, description) = match kind {
            "authorizationStateWaitPhoneNumber" if bot => {
                ("bot", "Нужен токен бота из @BotFather.")
            }
            "authorizationStateWaitPhoneNumber" => ("phone", "Выбери телефон или QR-код. При необходимости сначала настрой прокси."),
            "authorizationStateWaitCode" => ("code", "Telegram ожидает код входа."),
            "authorizationStateWaitPassword" => ("password", "Для входа нужен облачный пароль."),
            "authorizationStateWaitEmailAddress" => {
                ("email", "Для входа нужен адрес электронной почты.")
            }
            "authorizationStateWaitEmailCode" => ("emailcode", "Нужен код из письма Telegram."),
            "authorizationStateReady" => {
                self.login.set("");
                self.model.borrow_mut().status = "Получаю данные аккаунта…".into();
                self.send(json!({"@type":"getMe","@extra":"me"}));
                return;
            }
            "authorizationStateLoggingOut" => {
                self.finish_bot_logout();
                profiles::clear_active();
                ("", "Выход из Telegram…")
            }
            "authorizationStateClosing" => ("", "Закрываю сеанс…"),
            "authorizationStateWaitRegistration" => (
                "",
                "Для нового номера сначала зарегистрируйся в официальном Telegram.",
            ),
            "authorizationStateWaitPremiumPurchase" => (
                "",
                "Telegram запросил дополнительное подтверждение в официальном клиенте.",
            ),
            _ => return,
        };
        if self.model.borrow().ready {
            // The final close or switch waits on the writer. Queue the current
            // draft now so a normal logout needn't rewrite a large archive twice.
            if let Err(e) = self.checkpoint_later() {
                self.alert(&format!("Не удалось сохранить данные профиля. Черновики остаются в окне. {e}"));
            }
            self.model.borrow_mut().ready = false;
            self.input_visible();
        }
        self.model.borrow_mut().status = description.into();
        let prev = self.login.replace(key);
        if !key.is_empty() && key != prev {
            PostMessageW(self.hwnd, network::PROMPT, 0, 0);
        }
    }
}
/// Account-only transient UI state. Never persisted, never exported via MCP.
#[derive(Default)]
pub struct AccountUi {
    epoch: Cell<u64>,
    pub(crate) welcome_hot: Cell<u8>,
    pub qr:RefCell<Option<crate::account_data::QrMatrix>>,
    qr_mode:Cell<bool>,
    pending:Cell<u64>,
    qr_pending:Cell<u64>,
    connection:Cell<&'static str>,
    proxy_anchor:Cell<Option<(i32,i32)>>,
    pub(crate) worker_failed:Cell<bool>,
    auth_recovery_pattern:RefCell<String>,
    force_phone:Cell<bool>,
    first_login: Cell<Option<crate::account_data::SignIn>>,
    qr_switch:Cell<bool>,
    qr_restoring:Cell<bool>,
    qr_restore:RefCell<Vec<Value>>,
    qr_restore_inflight:RefCell<Option<Value>>,
    qr_restore_failed:Cell<bool>,
    qr_restore_boot:Cell<bool>,
    qr_restore_login:Cell<bool>,
}
impl AccountUi {
    pub(crate) fn session_epoch(&self) -> u64 { self.epoch.get() }
    pub fn qr_active(&self)->bool{self.qr_mode.get()}
    pub fn connection(&self)->&'static str{if self.worker_failed.get(){return "Переподключить"}let s=self.connection.get();if s.is_empty(){"Подключение…"}else{s}}
    fn clear(&self){
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.welcome_hot.set(0);
        self.first_login.set(None);
        self.qr.replace(None);self.qr_mode.set(false);self.pending.set(0);self.qr_pending.set(0);self.connection.set("");self.proxy_anchor.set(None);self.worker_failed.set(false);config::wipe(&mut self.auth_recovery_pattern.borrow_mut());self.auth_recovery_pattern.replace(String::new());self.force_phone.set(false);self.qr_switch.set(false);self.qr_restoring.set(false);self.qr_restore_failed.set(false);self.qr_restore_boot.set(false);self.qr_restore_login.set(false);if let Some(mut v)=self.qr_restore_inflight.take(){config::clear_value(&mut v);}for mut v in self.qr_restore.take(){config::clear_value(&mut v);}
    }
}
static ACCOUNT_TOKEN:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
impl App {
    fn account_context(&self,p:&Profile,ready:bool)->bool{
        !self.locked.get()&&self.profile().as_ref()==Some(p)&&{
            let m=self.model.borrow();!m.demo&&!m.stream&&(!ready||(m.ready&&!m.bot))
        }
    }
    unsafe fn account_menu(&self,items:&[(usize,String)])->usize{
        let g=self.geo.get();let old=self.busy.replace(true);
        let ready=self.model.borrow().ready;
        let x=if ready{(g.side+g.w-260)/2}else{(g.w-260)/2};
        let y=if ready{HEAD+20}else{(g.h-144).max(0)/2};
        let i=popup::show(self.hwnd,items,g.s(x),g.s(y));
        self.busy.set(old||self.locked.get());if self.locked.get(){0}else{i}
    }
    unsafe fn account_prompt(&self,p:&Profile,title:&str,hint:&str,secret:bool,max:usize)->Option<String>{
        if !self.account_context(p,false){return None}
        let old=self.busy.replace(true);let answer=modal::prompt(self.hwnd,title,hint,secret,max);
        self.busy.set(old||self.locked.get());
        let mut answer=answer?;
        if !self.account_context(p,false){config::wipe(&mut answer);None}else{Some(answer)}
    }
    unsafe fn account_request(&self,p:&Profile,action:&str,mut req:Value,ready:bool)->bool{
        if !self.account_context(p,ready){config::clear_value(&mut req);return false}
        let busy=if action.starts_with("qr_"){self.account_ui.qr_pending.get()!=0}else{self.account_ui.pending.get()!=0};if busy{config::clear_value(&mut req);self.alert("Дождись предыдущего ответа Telegram.");return false}
        let token=ACCOUNT_TOKEN.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        req["@extra"]=json!({"op":"account_management","action":action,"token":token,"profile":p.id});
        if self.send(req){if action.starts_with("qr_"){self.account_ui.qr_pending.set(token);}else{self.account_ui.pending.set(token);}true}else{self.alert("Не удалось отправить запрос Telegram. Проверь подключение.");false}
    }
    pub unsafe fn proxy_settings(&self){
        let g = self.geo.get();
        let (x,y) = if self.model.borrow().ready {
            (crate::sidebar_layout::RAIL, g.h - 80)
        } else {
            ((g.w - 320) / 2, (g.h - 200) / 2)
        };
        self.proxy_settings_at(x,y);
    }
    pub unsafe fn proxy_settings_at(&self,x:i32,y:i32){
        let Some(p)=self.profile()else{self.alert("Сначала выбери профиль Telegram.");return;};
        if self.account_request(&p,"proxies",json!({"@type":"getProxies"}),false){self.account_ui.proxy_anchor.set(Some((x,y)));}
    }
    pub unsafe fn device_settings(&self){
        let Some(p)=self.profile()else{return};
        self.account_request(&p,"devices",json!({"@type":"getActiveSessions"}),true);
    }
    unsafe fn auth_update(&self,auth:&Value){
        let kind=auth["@type"].as_str().unwrap_or("");if kind=="authorizationStateWaitPassword"{let pattern=crate::account_data::label(&auth["recovery_email_address_pattern"],128);let mut old=self.account_ui.auth_recovery_pattern.replace(pattern);config::wipe(&mut old);}
        // A logout/restart has its own lifecycle. A late QR rotation cannot
        // resurrect the cancelled login window or invalidate the pending logout.
        if self.account_ui.qr_switch.get(){
            if kind=="authorizationStateReady"{self.account_ui.qr.replace(None);self.account_ui.qr_mode.set(false);self.login.set("");self.model.borrow_mut().status="Отменяю только что подтверждённый вход…".into();}
            return;
        }
        if kind=="authorizationStateWaitPhoneNumber"&&self.account_ui.qr_restore_boot.replace(false){
            self.login.set("phone");self.account_ui.qr_restoring.set(true);self.account_ui.qr_restore_login.set(true);self.model.borrow_mut().status="Проверяю сохранённые прокси после прерванного QR-входа…".into();if let Some(p)=self.profile(){if !self.account_request(&p,"qr_reconcile",json!({"@type":"getProxies"}),false){self.account_ui.qr_restoring.set(false);self.account_ui.qr_restore_failed.set(true);}}return;
        }
        if kind=="authorizationStateWaitPhoneNumber"&&self.account_ui.qr_restoring.get(){
            self.login.set("phone");self.model.borrow_mut().status="Восстанавливаю настройки прокси…".into();if self.account_ui.qr_pending.get()==0{self.qr_restore_next();}return;
        }
        self.account_ui.qr_pending.set(0);
        if kind=="authorizationStateWaitOtherDeviceConfirmation"&&!self.model.borrow().bot{
            let matrix=auth["link"].as_str().and_then(crate::account_data::QrMatrix::from_login_link);
            self.account_ui.qr.replace(matrix);self.account_ui.qr_mode.set(true);
            let mut m=self.model.borrow_mut();m.ready=false;m.status="Отсканируй QR-код в Telegram на другом устройстве.".into();drop(m);
            self.login.set("qr");self.input_visible();self.redraw();return;
        }
        self.account_ui.qr_mode.set(false);self.account_ui.qr.replace(None);
        self.state(kind);
        self.redraw();
    }
    unsafe fn request_qr(&self){
        let Some(p)=self.profile()else{return};if self.account_ui.qr_pending.get()!=0{return}
        let action=if self.login.get()=="qr"{"qr_refresh"}else{"qr_request"};
        let req=if action=="qr_refresh"{json!({"@type":"getAuthorizationState"})}else{json!({"@type":"requestQrCodeAuthentication","other_user_ids":[]})};
        if self.account_request(&p,action,req,false){self.model.borrow_mut().status="Запрашиваю QR-код…".into();self.redraw();}
    }
    /// Intercepts account replies so addresses, credentials and QR tokens don't
    /// flow into the normal message model or event/display logging.
    pub unsafe fn account_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");
        if ty=="closed"&&self.account_ui.qr_switch.get(){self.qr_restart_closed();return true}
        if ty=="updateAuthorizationState"{self.auth_update(&v["authorization_state"]);return true}
        if ty=="updateConnectionState"{self.account_ui.connection.set(crate::account_data::connection_label(v["state"]["@type"].as_str().unwrap_or("")));return false}
        let extra=&v["@extra"];if extra["op"]!="account_management"{return false}
        let action=extra["action"].as_str().unwrap_or("");let ready=matches!(action,"devices"|"revoke")||action.starts_with("security_");
        let Some(p)=self.profile()else{return true};
        let pending=if action.starts_with("qr_"){&self.account_ui.qr_pending}else{&self.account_ui.pending};
        if extra["profile"]!=p.id||extra["token"].as_u64()!=Some(pending.get()){return true}
        pending.set(0);
        if action.starts_with("qr_cancel_")||matches!(action,"qr_restore_proxy"|"qr_reconcile"|"qr_restore_edit"|"qr_restore_enable") {self.qr_switch_event(&p,action,v);return true}
        if !self.account_context(&p,ready){return true}
        if action.starts_with("security_")||action.starts_with("auth_recovery"){self.security_event(&p,action,v);return true}
        // Refresh result may arrive while another modal is open. It doesn't
        // open a modal and can safely replace the in-memory QR for this session.
        if action=="qr_refresh"&&ty.starts_with("authorizationState"){self.auth_update(v);return true}
        if ty=="error"{
            let label=match action{"ping"=>"Не удалось проверить прокси.","revoke"=>"Telegram не завершил выбранный сеанс (новому устройству может быть запрещено завершать старые).","qr_request"|"qr_refresh"=>"Telegram не вернул QR-код. Продолжи вход или повтори позже.",_=>"Telegram отклонил запрос настроек аккаунта."};
            if action.starts_with("qr_"){self.model.borrow_mut().status=label.into();self.redraw();}
            if !self.busy.get(){self.alert(label);}return true;
        }
        if self.busy.get(){return true}
        match (action,ty){
            ("devices","sessions")=>self.devices_menu(&p,v),
            ("proxies","addedProxies")=>self.proxies_menu(&p,v),
            ("ping","seconds")=>{
                let time=v["seconds"].as_f64().filter(|n|n.is_finite()&&*n>=0.0).map(|n|format!("Ответ Telegram: {:.0} мс.",n*1000.0));
                self.alert(time.as_deref().unwrap_or("Telegram ответил через этот прокси."));
                if self.account_context(&p,false){self.proxy_settings();}
            }
            ("edit","addedProxy")=>{self.alert("Telegram подтвердил изменение выбранной записи прокси.");if self.account_context(&p,false){self.proxy_settings();}}
            ("add","addedProxy")=>{self.alert("Прокси добавлен в профиль TDLib, но не включён. Можно проверить соединение и затем включить его.");if self.account_context(&p,false){self.proxy_settings();}}
            ("enable"|"disable"|"remove","ok")=>{self.alert(match action{"enable"=>"Telegram подтвердил включение выбранного прокси.","disable"=>"Telegram подтвердил отключение прокси.",_=>"Прокси удалён."});if self.account_context(&p,false){self.proxy_settings();}}
            ("revoke","ok")=>{self.alert("Telegram подтвердил завершение выбранного сеанса.");if self.account_context(&p,true){self.device_settings();}}
            ("qr_request","ok")=>{}, // Telegram will emit/update the authorization state and rotate the token itself.
            _=>self.alert("Неожиданный ответ Telegram. Изменение не подтверждено."),
        }
        true
    }
    unsafe fn devices_menu(&self,p:&Profile,v:&Value){
        use crate::account_data::{label,revoke_request,session_id};
        let Some(sessions)=v["sessions"].as_array()else{return};
        let mut items=Vec::new();for (i,s) in sessions.iter().enumerate(){
            if session_id(s).is_none(){continue;}let device=label(&s["device_model"],64);let app=label(&s["application_name"],64);
            let title=if device.is_empty(){if app.is_empty(){"Устройство".into()}else{app}}else{device};
            let state=if s["is_current"]==true{" · текущий"}else if s["is_unconfirmed"]==true{" · не подтверждён"}else if s["is_password_pending"]==true{" · ожидает пароль"}else{""};
            items.push((3000+i,format!("{title}{state}")));
        }
        if items.is_empty(){self.alert("Telegram не вернул активных устройств.");return}
        let chosen=self.account_menu(&items);if chosen<3000||!self.account_context(p,true){return}
        let Some(s)=sessions.get(chosen-3000)else{return};if session_id(s).is_none(){return}
        let when=|field:&str|crate::date_ui::formatted(crate::date_data::DateEntity{unix_time:s[field].as_i64().unwrap_or(0)as i32,style:crate::date_data::Style::Absolute{date:crate::date_data::Precision::Long,time:crate::date_data::Precision::Short,weekday:false}}).unwrap_or_else(||"неизвестно".into());
        let mut note=format!("Устройство: {}\nПриложение: {} {}\nСистема: {} {}\nВход: {}\nПоследняя активность: {}\nIP: {}\nМестоположение (по IP): {}",
          label(&s["device_model"],128),label(&s["application_name"],128),label(&s["application_version"],64),label(&s["platform"],64),label(&s["system_version"],64),when("log_in_date"),when("last_active_date"),label(&s["ip_address"],128),label(&s["location"],128));
        if s["is_current"]==true {note.push_str("\n\nТекущий сеанс Hadal. Для выхода используй «Выйти из аккаунта».");self.alert(&note);return;}
        if s["is_unconfirmed"]==true {note.push_str("\nСеанс не был подтверждён с другого устройства.");}
        if s["is_password_pending"]==true {note.push_str("\nДвухэтапная проверка не завершена.");}
        let Some(req)=revoke_request(s)else{self.alert(&note);return};
        note.push_str("\n\nЗавершить только этот сеанс Telegram? На этом устройстве потребуется снова войти. Текущий сеанс Hadal останется.");
        if self.approve("Активное устройство",&note,"Завершить сеанс")&&self.account_context(p,true){self.account_request(p,"revoke",req,true);}
    }
    unsafe fn proxies_menu(&self,p:&Profile,v:&Value){
        use crate::account_data::{label,proxy_kind};
        let Some(proxies)=v["proxies"].as_array()else{return};
        let mut items=vec![(1,"Добавить прокси…".into()),(2,format!("Сеть: {} · обновить",self.account_ui.connection()))];if !self.account_ui.qr_restore.borrow().is_empty(){items.push((4,"Восстановить сохранённые прокси после QR-входа…".into()));}
        if proxies.iter().any(|r|r["is_enabled"]==true){items.push((3,"Отключить активный прокси".into()));}
        for (i,r) in proxies.iter().enumerate(){
            if crate::live::number(&r["id"])<=0{continue}
            let q=&r["proxy"];let kind=proxy_kind(q).unwrap_or("Не поддерживается");
            items.push((3000+i,format!("{} · {}:{}{}",kind,label(&q["server"],80),crate::live::number(&q["port"]),if r["is_enabled"]==true{" · включён"}else{""})));
        }
        let g=self.geo.get();let (x,y)=self.account_ui.proxy_anchor.take().unwrap_or((crate::sidebar_layout::RAIL,g.h-80));
        let x=x.clamp(0,g.w.saturating_sub(1).max(0));let y=y.clamp(0,g.h.saturating_sub(1).max(0));
        let old=self.busy.replace(true);let chosen=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(old||self.locked.get());
        if !self.account_context(p,false){return}
        match chosen{
            1=>self.add_proxy(p),
            2=>self.proxy_settings_at(x,y),
            4=>{if self.approve("Восстановить прокси?","Hadal сверит текущий список прокси с зашифрованной резервной копией предыдущего QR-входа и восстановит отсутствующие записи и выбранный активный прокси.","Восстановить"){self.account_ui.qr_restore_login.set(!self.model.borrow().ready);self.account_ui.qr_restoring.set(true);self.account_ui.qr_restore_boot.set(false);self.account_ui.qr_restore_failed.set(false);if !self.account_request(p,"qr_reconcile",json!({"@type":"getProxies"}),false){self.account_ui.qr_restoring.set(false);}}},
            3=>{if self.approve("Отключить прокси?","Hadal переключит соединение на прямое подключение к Telegram в выбранном профиле.","Отключить"){self.account_request(p,"disable",json!({"@type":"disableProxy"}),false);}},
            3000.. =>{
                let Some(row)=proxies.get(chosen-3000)else{return};let id=crate::live::number(&row["id"]);if id<=0||id>i32::MAX as i64{return}
                let q=&row["proxy"];let kind=proxy_kind(q);let name=format!("{} {}:{}",kind.unwrap_or("Прокси"),label(&q["server"],128),crate::live::number(&q["port"]));
                let mut actions=vec![(3,"Удалить прокси…".into())];if kind.is_some(){actions.insert(0,(4,"Изменить прокси…".into()));actions.insert(0,(1,"Проверить соединение".into()));if row["is_enabled"]!=true{actions.insert(1,(2,"Включить".into()));}}
                match self.account_menu(&actions){
                    4 if kind.is_some()=>self.edit_proxy(p,row),
                    1 if kind.is_some()=>{self.account_request(p,"ping",json!({"@type":"pingProxy","proxy":q}),false);},
                    2 if kind.is_some()=>{if self.approve("Включить прокси?",&format!("{name}\nТрафик Telegram этого профиля пойдёт через выбранный сервер. Активным может быть только один прокси."),"Включить"){self.account_request(p,"enable",json!({"@type":"enableProxy","proxy_id":id}),false);}},
                    3=>{if self.approve("Удалить прокси?",&format!("{name}\nУдаляется только этот сервер из профиля TDLib."),"Удалить"){self.account_request(p,"remove",json!({"@type":"removeProxy","proxy_id":id}),false);}},
                    _=>{}
                }
            },_=>{}
        }
    }
    unsafe fn add_proxy(&self,p:&Profile){
        use crate::account_data::{endpoint,proxy_request,valid_secret};
        let choice=self.account_menu(&[(1,"SOCKS5".into()),(2,"HTTP CONNECT".into()),(3,"MTProto".into())]);if choice==0||!self.account_context(p,false){return}
        let Some(host)=self.account_prompt(p,"Прокси · сервер","Домен или IP-адрес. Без протокола, пути или пароля. Используй свой доверенный сервер.",false,253)else{return};
        let Some(port)=self.account_prompt(p,"Прокси · порт","Номер порта, от 1 до 65535.",false,5)else{return};let Some(port)=endpoint(&host,&port)else{self.alert("Проверь адрес и порт прокси.");return;};
        let kind=if choice==3{
            let Some(mut secret)=self.account_prompt(p,"MTProto · секрет","Вставь hex-секрет прокси. Он не выводится в список и не записывается в лог Hadal.",true,512)else{return};secret.make_ascii_lowercase();
            if !valid_secret(&secret){config::wipe(&mut secret);self.alert("Неверный формат MTProto-секрета.");return;}
            let kind=json!({"@type":"proxyTypeMtproto","secret":secret});config::wipe(&mut secret);kind
        }else{
            let with_auth=self.account_menu(&[(1,"Без авторизации прокси".into()),(2,"Имя пользователя и пароль".into())]);if with_auth==0{return}
            let (mut user,mut password)=if with_auth==2{
                let Some(mut user)=self.account_prompt(p,"Прокси · имя пользователя","Имя пользователя на сервере прокси.",true,256)else{return};
                let Some(password)=self.account_prompt(p,"Прокси · пароль","Пароль сервера прокси. Хранится средствами TDLib только в этом профиле.",true,256)else{config::wipe(&mut user);return;};(user,password)
            }else{(String::new(),String::new())};
            let mut kind=json!({"@type":if choice==1{"proxyTypeSocks5"}else{"proxyTypeHttp"},"username":user,"password":password});config::wipe(&mut user);config::wipe(&mut password);if choice==2{kind["http_only"]=json!(false);}kind
        };
        let Some(mut proxy)=proxy_request(&host,port,kind)else{return};
        if self.approve("Сохранить прокси?",&format!("{}:{}\nСервер будет добавлен в выбранный профиль TDLib, без автоматического включения. Пароль не выводится в интерфейс.",host.trim(),port),"Сохранить"){
            self.account_request(p,"add",json!({"@type":"addProxy","proxy":proxy,"enable":false,"comment":""}),false);
        }
        config::clear_value(&mut proxy);
    }
}

#[test]
fn new_profile_method_is_scoped_to_its_session_and_consumed_once() {
    unsafe {
        let _apartment = crate::accessibility::Apartment::new();
        let _graphics = crate::rich_layout::ThreadGraphics;
        let app = crate::create().unwrap();
        for (method, request) in [(SignIn::Qr, "requestQrCodeAuthentication"), (SignIn::Proxy, "getProxies")] {
            let (session, commands, _events) = network::memory_session();
            app.session.replace(Some(session));
            app.reset_model("Тест",false,false);
            app.login.set("phone");
            app.account_ui.first_login.set(Some(method));
            app.enter_auth();
            let rows: Vec<_> = commands.try_iter().collect();
            assert!(rows.iter().any(|v| v["@type"] == request && v["@extra"]["profile"] == "synthetic"));
            assert!(app.account_ui.first_login.get().is_none());
            app.account_ui.first_login.set(Some(SignIn::Qr));
            let epoch = app.account_ui.epoch.get();
            assert!(app.disconnect());
            assert_ne!(app.account_ui.epoch.get(),epoch);
            assert!(app.account_ui.first_login.get().is_none());
        }
        assert_eq!(IsWindowVisible(app.hwnd),0);
        DestroyWindow(app.hwnd);
    }
}
impl App {
    pub unsafe fn security_settings(&self){let Some(p)=self.profile()else{return};self.account_request(&p,"security_state",json!({"@type":"getPasswordState"}),true);}
    unsafe fn confirmed_password(&self,p:&Profile,title:&str)->Option<String>{
        let mut a=self.account_prompt(p,title,"Пароль не записывается в журнал Hadal.",true,512)?;
        if a.is_empty(){config::wipe(&mut a);self.alert("Новый пароль не должен быть пустым.");return None}
        let Some(mut b)=self.account_prompt(p,"Подтвердить новый пароль","Повтори новый облачный пароль.",true,512)else{config::wipe(&mut a);return None};
        let same=a==b;config::wipe(&mut b);if !same{config::wipe(&mut a);self.alert("Пароли не совпадают.");return None}Some(a)
    }
    unsafe fn security_password_change(&self,p:&Profile,has:bool,remove:bool){
        let mut old=if has{let Some(s)=self.account_prompt(p,"Текущий облачный пароль","Введи действующий пароль Telegram.",true,512)else{return};if s.is_empty(){return}s}else{String::new()};
        let mut new=if remove{String::new()}else{let Some(s)=self.confirmed_password(p,"Новый облачный пароль")else{config::wipe(&mut old);return};s};
        let hint=if remove{String::new()}else{let Some(h)=self.account_prompt(p,"Подсказка","Не указывай сам пароль. Можно оставить пустым.",false,200)else{config::wipe(&mut old);config::wipe(&mut new);return};h};
        let choice=if remove{1}else{self.account_menu(&[(1,"Не менять резервную почту".into()),(2,"Задать/сменить резервную почту".into())])};
        let mut email=if choice==2{let Some(s)=self.account_prompt(p,"Резервная почта","На этот адрес Telegram отправит код подтверждения.",false,254)else{config::wipe(&mut old);config::wipe(&mut new);return};Some(s)}else{None};
        let valid=choice!=0&&email.as_deref().is_none_or(crate::account_data::email_valid)&&(!hint.contains(&new)||new.is_empty());
        if valid&&self.account_context(p,true)&&self.approve(if remove{"Удалить двухэтапный пароль?"}else{"Изменить двухэтапный пароль?"},if remove{"Двухэтапная защита аккаунта Telegram будет отключена. Это уменьшает защиту аккаунта."}else{"Изменение применяется только после ответа Telegram и подтверждения резервной почты, если она меняется."},if remove{"Отключить защиту"}else{"Сохранить"}){
            self.account_request(p,"security_changed",crate::account_data::password_change(&old,&new,&hint,email.as_deref()),true);
        }else if !valid&&choice!=0{self.alert("Проверь адрес почты и подсказку: подсказка не должна раскрывать пароль.");}
        config::wipe(&mut old);config::wipe(&mut new);if let Some(e)=email.as_mut(){config::wipe(e);}
    }
    unsafe fn security_email(&self,p:&Profile,remove:bool){
        let Some(mut password)=self.account_prompt(p,"Текущий облачный пароль","Подтверди изменение резервной почты.",true,512)else{return};
        let mut email=if remove{String::new()}else{let Some(s)=self.account_prompt(p,"Новая резервная почта","Telegram отправит на неё код подтверждения.",false,254)else{config::wipe(&mut password);return};s};
        if (remove||crate::account_data::email_valid(&email))&&!password.is_empty()&&self.approve(if remove{"Удалить резервную почту?"}else{"Изменить резервную почту?"},if remove{"Восстановление облачного пароля через почту станет недоступным."}else{"Telegram отправит код; текущая почта не изменится до его подтверждения."},"Продолжить"){
            self.account_request(p,"security_changed",json!({"@type":"setRecoveryEmailAddress","password":password,"new_recovery_email_address":email}),true);
        }else if !remove&&!crate::account_data::email_valid(&email){self.alert("Проверь формат электронной почты.");}
        config::wipe(&mut password);config::wipe(&mut email);
    }
    unsafe fn security_menu(&self,p:&Profile,v:&Value){
        let has=v["has_password"]==true;let email=v["has_recovery_email_address"]==true;let pending=v["recovery_email_address_code_info"].is_object();let reset=crate::live::number(&v["pending_reset_date"]);
        let mut items=vec![(1,if has{"Изменить облачный пароль".into()}else{"Установить облачный пароль".into()})];
        if has{items.push((2,"Отключить двухэтапный пароль…".into()));items.push((3,if email{"Сменить резервную почту".into()}else{"Задать резервную почту".into()}));if email{items.push((4,"Удалить резервную почту…".into()));items.push((8,"Восстановить забытый пароль через почту".into()));}else{items.push((9,"Запросить отложенный сброс пароля…".into()));}}
        if pending{let pattern=crate::account_data::label(&v["recovery_email_address_code_info"]["email_address_pattern"],100);items.push((5,format!("Подтвердить почту {pattern}")));items.push((6,"Повторить отправку кода".into()));items.push((7,"Отменить ожидающее изменение почты".into()));}
        if reset>0{items.push((10,format!("Отменить сброс ({} {})",live::day(reset).map(|(y,m,d)|format!("{d:02}.{m:02}.{y}")).unwrap_or_default(),live::time(reset))));}
        let action=self.account_menu(&items);if !self.account_context(p,true){return}
        match action{
            1=>self.security_password_change(p,has,false),2=>self.security_password_change(p,true,true),3=>self.security_email(p,false),4=>self.security_email(p,true),
            5=>{let Some(mut code)=self.account_prompt(p,"Код подтверждения почты","Введи код из письма Telegram.",true,64)else{return};if !code.trim().is_empty(){self.account_request(p,"security_changed",json!({"@type":"checkRecoveryEmailAddressCode","code":code.trim()}),true);}config::wipe(&mut code);},
            6=>{self.account_request(p,"security_resend",json!({"@type":"resendRecoveryEmailAddressCode"}),true);},
            7=>{if self.approve("Отменить подтверждение?","Ожидающее изменение резервной почты будет отменено.","Отменить"){self.account_request(p,"security_changed",json!({"@type":"cancelRecoveryEmailAddressVerification"}),true);}},
            8=>{if self.approve("Восстановить пароль?","Telegram отправит одноразовый код на существующую резервную почту.","Запросить код"){self.account_request(p,"security_recover",json!({"@type":"requestPasswordRecovery"}),true);}},
            9=>{if self.approve("Запросить сброс пароля?","Telegram может назначить период ожидания. Пароль не будет удалён до подтверждения сервера; защита аккаунта уменьшится при завершении сброса.","Запросить"){self.account_request(p,"security_reset",json!({"@type":"resetPassword"}),true);}},
            10=>{if self.approve("Отменить сброс?","Текущий облачный пароль останется действующим.","Отменить сброс"){self.account_request(p,"security_cancel_reset",json!({"@type":"cancelPasswordReset"}),true);}},_=>{}
        }
    }
    unsafe fn security_recover_code(&self,p:&Profile,auth:bool,pattern:&str){
        let Some(mut code)=self.account_prompt(p,"Код восстановления",&format!("Telegram отправил код на {pattern}. Введи его здесь."),true,64)else{return};
        let Some(mut new)=self.confirmed_password(p,"Новый облачный пароль")else{config::wipe(&mut code);return};
        let Some(hint)=self.account_prompt(p,"Подсказка","Подсказка не должна содержать пароль; можно оставить пустой.",false,200)else{config::wipe(&mut code);config::wipe(&mut new);return};
        if !code.trim().is_empty()&&!hint.contains(&new)&&self.approve("Восстановить пароль?","Новый пароль заменит старый после проверки одноразового кода Telegram.","Восстановить"){
            self.account_request(p,if auth{"auth_recovery_finish"}else{"security_changed"},json!({"@type":if auth{"recoverAuthenticationPassword"}else{"recoverPassword"},"recovery_code":code.trim(),"new_password":new,"new_hint":hint}),!auth);
        }config::wipe(&mut code);config::wipe(&mut new);
    }
    unsafe fn security_event(&self,p:&Profile,action:&str,v:&Value){
        if self.busy.get(){return}
        if v["@type"]=="error"{self.alert(match action{"security_state"=>"Telegram не вернул состояние двухэтапной проверки.",_=>"Telegram отклонил запрос. Проверь пароль, код, ограничения по времени или состояние аккаунта. Изменение не подтверждено."});if action.starts_with("security_")&&action!="security_state"{self.security_settings();}return;}
        match (action,v["@type"].as_str().unwrap_or("")){
            ("security_state","passwordState")=>self.security_menu(p,v),
            ("security_changed"|"security_resend","passwordState")=>{if v["recovery_email_address_code_info"].is_object(){self.alert("Telegram ожидает подтверждение почты. Окончательное изменение ещё не применено.");}else{self.alert("Telegram подтвердил изменение состояния двухэтапной проверки.");}if self.account_context(p,true){self.security_menu(p,v);}},
            ("security_recover","emailAddressAuthenticationCodeInfo")=>self.security_recover_code(p,false,&crate::account_data::label(&v["email_address_pattern"],128)),
            ("auth_recovery","ok") if self.login.get()=="password"=>{let pattern=self.account_ui.auth_recovery_pattern.borrow().clone();self.security_recover_code(p,true,if pattern.is_empty(){"резервную почту"}else{&pattern});},
            ("auth_recovery_finish","ok")=>{},
            ("security_reset","resetPasswordResultOk")=>{self.alert("Telegram подтвердил сброс пароля.");self.security_settings();},
            ("security_reset","resetPasswordResultPending")=>{let at=crate::live::number(&v["pending_reset_date"]);self.alert(&format!("Сброс не завершён. Telegram требует повторного запроса после {} {}.",live::day(at).map(|(y,m,d)|format!("{d:02}.{m:02}.{y}")).unwrap_or_default(),live::time(at)));self.security_settings();},
            ("security_reset","resetPasswordResultDeclined")=>{let at=crate::live::number(&v["retry_date"]);self.alert(&format!("Сброс отклонён. Повтор возможен после {} {}.",live::day(at).map(|(y,m,d)|format!("{d:02}.{m:02}.{y}")).unwrap_or_default(),live::time(at)));},
            ("security_cancel_reset","ok")=>{self.alert("Запрос сброса отменён.");self.security_settings();},
            _=>self.alert("Telegram вернул неожиданное состояние. Проверь настройки повторно."),
        }
    }
    unsafe fn edit_proxy(&self,p:&Profile,row:&Value){
        use crate::account_data::{endpoint,proxy_kind,proxy_request,valid_secret,label};
        let id=live::number(&row["id"]);if id<=0||id>i32::MAX as i64{return}
        let q=&row["proxy"];let Some(old_kind)=proxy_kind(q)else{return};
        let choose=self.account_menu(&[(1,format!("Оставить {old_kind}")),(2,"SOCKS5".into()),(3,"HTTP CONNECT".into()),(4,"MTProto".into())]);if choose==0{return}
        let choice=match choose{1=>match old_kind{"SOCKS5"=>2,"HTTP CONNECT"=>3,_=>4},x=>x};
        let addr=self.account_menu(&[(1,format!("Оставить {}:{}",label(&q["server"],80),live::number(&q["port"]))),(2,"Изменить адрес и порт".into())]);
        let (host,port)=match addr{1=>{let h=q["server"].as_str().unwrap_or_default().to_owned();let Some(n)=endpoint(&h,&live::number(&q["port"]).to_string())else{return};(h,n)},2=>{let Some(h)=self.account_prompt(p,"Прокси · сервер","Домен или IP-адрес",false,253)else{return};let Some(n)=self.account_prompt(p,"Прокси · порт","Число 1–65535",false,5)else{return};let Some(n)=endpoint(&h,&n)else{self.alert("Неверный адрес или порт.");return};(h,n)},_=>return};
        let same=matches!((choice,old_kind),(2,"SOCKS5")|(3,"HTTP CONNECT")|(4,"MTProto"));let mut methods=vec![(2,"Задать новые данные авторизации".into())];if same{methods.insert(0,(1,"Оставить действующие данные (не показывать)".into()));}if choice!=4{methods.push((3,"Без авторизации прокси".into()));}
        let method=self.account_menu(&methods);if method==0{return}
        let mut kind=if method==1&&same{q["type"].clone()}else if choice==4{
            let Some(mut secret)=self.account_prompt(p,"MTProto · секрет","Вставь hex-секрет прокси.",true,512)else{return};secret.make_ascii_lowercase();if !valid_secret(&secret){config::wipe(&mut secret);self.alert("Неверный MTProto-секрет.");return}let v=json!({"@type":"proxyTypeMtproto","secret":secret});config::wipe(&mut secret);v
        }else{let (mut user,mut pass)=if method==3{(String::new(),String::new())}else{let Some(mut u)=self.account_prompt(p,"Имя пользователя прокси","Введи новое имя пользователя.",true,256)else{return};let Some(pw)=self.account_prompt(p,"Пароль прокси","Введи новый пароль.",true,256)else{config::wipe(&mut u);return};(u,pw)};let mut v=json!({"@type":if choice==2{"proxyTypeSocks5"}else{"proxyTypeHttp"},"username":user,"password":pass});if choice==3{v["http_only"]=json!(false);}config::wipe(&mut user);config::wipe(&mut pass);v};
        let Some(mut proxy)=proxy_request(&host,port,kind.clone())else{config::clear_value(&mut kind);return};config::clear_value(&mut kind);
        let comment=match self.account_menu(&[(1,"Оставить комментарий".into()),(2,"Изменить комментарий".into())]){1=>row["comment"].as_str().unwrap_or_default().to_owned(),2=>{let Some(c)=self.account_prompt(p,"Комментарий прокси","Не указывай пароль или секрет.",false,256)else{config::clear_value(&mut proxy);return};c},_=>{config::clear_value(&mut proxy);return}};
        let enabled=row["is_enabled"]==true;
        if self.approve("Изменить выбранный прокси?",&format!("{}:{}\nИзменится только запись #{}. {}",host,port,id,if enabled{"Активное подключение перейдёт на обновлённый адрес."}else{"Прокси останется выключенным."}),"Сохранить"){
            self.account_request(p,"edit",json!({"@type":"editProxy","proxy_id":id,"proxy":proxy,"enable":enabled,"comment":comment}),false);
        }config::clear_value(&mut proxy);
    }
    unsafe fn cancel_qr_to_phone(&self){
        let Some(p)=self.profile()else{return};if self.login.get()!="qr"||self.account_ui.qr_switch.get()||self.account_ui.qr_pending.get()!=0{return}
        if !self.approve("Перейти ко входу по номеру?","TDLib завершит текущую попытку QR-входа и создаст новую попытку с тем же профилем. Сохранённые в Hadal данные остаются. Прокси будут восстановлены. Если QR был подтверждён в этот момент, новый сеанс будет завершён.","Перейти к номеру"){return}
        if self.login.get()=="qr"&&self.account_context(&p,false){self.account_ui.qr_switch.set(true);if !self.account_request(&p,"qr_cancel_snapshot",json!({"@type":"getProxies"}),false){self.account_ui.qr_switch.set(false);}}
    }
    unsafe fn qr_switch_event(&self,p:&Profile,action:&str,v:&Value){
        match (action,v["@type"].as_str().unwrap_or("")){
            ("qr_cancel_snapshot","addedProxies") if self.account_ui.qr_switch.get()&&self.account_context(p,false)=>{
                let mut proxies=v["proxies"].as_array().cloned().unwrap_or_default();
                // Before destroying authorization, make an encrypted atomic
                // snapshot. If it cannot be saved, QR stays unchanged.
                let mut backup=Value::Array(proxies.clone());let saved=profiles::qr_proxy_backup(p,Some(&backup)).is_ok();config::clear_value(&mut backup);if !saved{for v in &mut proxies{config::clear_value(v);}self.account_ui.qr_switch.set(false);self.alert("Не удалось безопасно сохранить резерв прокси. QR-вход не отменён.");return;}
                // Restore disabled entries first and enable the original active entry last.
                proxies.sort_by_key(|r|r["is_enabled"]==true);proxies.reverse();
                for mut old in self.account_ui.qr_restore.replace(proxies){config::clear_value(&mut old);}
                self.account_ui.qr_switch.set(true);self.account_ui.qr.replace(None);self.model.borrow_mut().status="Завершаю попытку QR-входа…".into();self.redraw();
                if !self.account_request(p,"qr_cancel_logout",json!({"@type":"logOut"}),false){self.account_ui.qr_switch.set(false);self.request_qr();}
            },
            ("qr_cancel_logout","ok")=>{},
            ("qr_reconcile","addedProxies")=>{
                let current=v["proxies"].as_array().cloned().unwrap_or_default();let mut saved=self.account_ui.qr_restore.take();let mut todo=Vec::new();for mut row in saved.drain(..){
                    match crate::account_data::proxy_restore(&row,&current){
                        crate::account_data::ProxyRestore::Keep=>{config::clear_value(&mut row);continue},
                        crate::account_data::ProxyRestore::Edit{i,enable}=>{row["restore_id"]=json!(i);row["is_enabled"]=json!(enable);},
                        crate::account_data::ProxyRestore::Add=>{}
                    }todo.push(row);
                }let mut current=current;for row in &mut current{config::clear_value(row);}todo.sort_by_key(|r|r["is_enabled"]==true);todo.reverse();self.account_ui.qr_restore.replace(todo);self.qr_restore_next();
            },
            ("qr_restore_proxy"|"qr_restore_edit","addedProxy")|("qr_restore_enable","ok")=>{if let Some(mut row)=self.account_ui.qr_restore_inflight.take(){config::clear_value(&mut row);}self.qr_restore_next();},
            ("qr_restore_proxy"|"qr_restore_edit"|"qr_restore_enable"|"qr_reconcile","error")=>{if let Some(row)=self.account_ui.qr_restore_inflight.take(){self.account_ui.qr_restore.borrow_mut().push(row);}self.account_ui.qr_restoring.set(false);self.account_ui.qr_restore_failed.set(true);self.account_ui.force_phone.set(true);self.model.borrow_mut().status="Не удалось восстановить прокси. Продолжить вход — повторить или настроить прокси.".into();self.alert("Telegram не восстановил одну из записей прокси. Вход не начат; нажми Продолжить вход, чтобы повторить восстановление.");self.redraw();},
            ("qr_cancel_logout","error")=>{self.account_ui.qr_switch.set(false);let _=profiles::qr_proxy_backup(p,Some(&Value::Null));for mut r in self.account_ui.qr_restore.take(){config::clear_value(&mut r);}self.alert("Не удалось отменить QR-вход. Попробуй снова.");self.request_qr();},
            ("qr_cancel_snapshot","error")=>{self.account_ui.qr_switch.set(false);self.alert("Не удалось получить настройки прокси. QR-вход не отменён.");self.account_request(p,"qr_refresh",json!({"@type":"getAuthorizationState"}),false);},("qr_cancel_snapshot",_)=>{self.account_ui.qr_switch.set(false);if !self.locked.get(){self.account_request(p,"qr_refresh",json!({"@type":"getAuthorizationState"}),false);}},_=>{}
        }
    }
    unsafe fn qr_restart_closed(&self){
        let Some(p)=self.profile()else{return};let rows=self.account_ui.qr_restore.take();
        if !self.disconnect(){return}self.reset_model(&p.name,p.bot,false);
        self.account_ui.qr_restore.replace(rows);self.account_ui.qr_restoring.set(true);self.account_ui.qr_restore_login.set(true);self.account_ui.force_phone.set(true);
        match Session::spawn(self.hwnd as isize,p,&self.retiring){
            Ok(s)=>{self.session.replace(Some(s));},Err(e)=>{self.account_ui.clear();self.alert(&e);}
        }
    }
    unsafe fn qr_restore_next(&self){
        let Some(p)=self.profile()else{return};let next=self.account_ui.qr_restore.borrow_mut().pop();
        if let Some(row)=next{let id=live::number(&row["restore_id"]);let mut req=json!({"@type":if id>0{"editProxy"}else{"addProxy"},"proxy":row["proxy"],"enable":row["is_enabled"]==true,"comment":row["comment"].as_str().unwrap_or_default()});if id>0{req["proxy_id"]=json!(id);}if !self.account_request(&p,if id>0{"qr_restore_edit"}else{"qr_restore_proxy"},req,false){self.account_ui.qr_restore.borrow_mut().push(row);self.account_ui.qr_restoring.set(false);self.account_ui.qr_restore_failed.set(true);return}self.account_ui.qr_restore_inflight.replace(Some(row));}
        else{self.account_ui.qr_restoring.set(false);if profiles::qr_proxy_backup(&p,Some(&Value::Null)).is_err(){self.account_ui.qr_restore_failed.set(true);self.alert("Не удалось удалить резервную копию после восстановления прокси. Проверь профиль.");return;}if self.account_ui.qr_restore_login.replace(false){self.account_ui.force_phone.set(true);self.model.borrow_mut().status="Укажи номер телефона для входа.".into();self.login.set("phone");self.redraw();PostMessageW(self.hwnd,network::PROMPT,0,0);}else{self.alert("Сохранённые прокси восстановлены.");self.proxy_settings();}}
    }
}
