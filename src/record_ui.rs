//! Explicit capture session, isolated in a WinRT MTA worker. The UI never waits
//! for permission prompts, encoding or devices. No path is sent until the user
//! presses Send on a completed local preview.
use super::*;
use crate::{interaction::Upload,media_input::{self,Kind},paste::Temporary,player::Player};
use std::sync::{Arc,mpsc::{self,Receiver,SyncSender,TryRecvError}};
use std::time::{Duration,Instant};
use std::path::Path;
use windows::{
    core::{HSTRING,Interface},
    Media::{Capture::{MediaCapture,MediaCaptureInitializationSettings,StreamingCaptureMode},
        MediaProperties::{MediaEncodingProfile,AudioEncodingQuality,VideoEncodingQuality}},
    Storage::{StorageFile,IStorageFile},
    Win32::System::WinRT::{RoInitialize,RoUninitialize,RO_INIT_MULTITHREADED},
};
pub const RECORD_TIMER:usize=crate::timer_ids::RECORD;
enum Command{Stop,Cancel}
enum Event{Started,Ready(Upload),Error(String),Cancelled}
struct Apartment;
impl Drop for Apartment{fn drop(&mut self){unsafe{RoUninitialize();}}}
struct Device(MediaCapture);
impl Drop for Device{fn drop(&mut self){let _=self.0.Close();}}
fn err(e:windows::core::Error)->String{
    format!("Windows: {}. Проверь разрешения микрофона/камеры и доступность устройства.",e.code())
}
fn make_temp(kind:Kind)->Result<Arc<Temporary>,String>{
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dir=std::env::temp_dir().join(format!("Hadal-record-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).map_err(|_|"Не удалось создать временную папку записи.")?;
    let ext=if kind==Kind::Voice{"m4a"}else{"mp4"};
    let temp=Arc::new(Temporary(dir.join(format!("Hadal-{stamp}.{ext}"))));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&temp.0)
        .map_err(|_|"Не удалось создать временный файл записи.")?;
    Ok(temp)
}
fn run(kind:Kind,commands:Receiver<Command>,events:SyncSender<Event>)->Result<Option<Upload>,String>{
    unsafe{RoInitialize(RO_INIT_MULTITHREADED).map_err(err)?;}
    let _apartment=Apartment;
    let mut temp=make_temp(kind)?;
    let mut path=temp.0.to_str().ok_or("Недопустимый путь записи.")?.to_owned();
    let capture=Device(MediaCapture::new().map_err(err)?);
    let settings=MediaCaptureInitializationSettings::new().map_err(err)?;
    let video=kind==Kind::VideoNote;
    settings.SetStreamingCaptureMode(if video{StreamingCaptureMode::AudioAndVideo}else{StreamingCaptureMode::Audio}).map_err(err)?;
    capture.0.InitializeWithSettingsAsync(&settings).and_then(|op|op.get()).map_err(err)?;
    // A user may cancel while Windows shows permission/device UI. Never start
    // recording after dismissal or owner destruction.
    if !matches!(commands.try_recv(),Err(TryRecvError::Empty)){return Ok(None)}
    let profile=if video{MediaEncodingProfile::CreateMp4(VideoEncodingQuality::Vga)}else{MediaEncodingProfile::CreateM4a(AudioEncodingQuality::Medium)}.map_err(err)?;
    if video{
        let v=profile.Video().map_err(err)?;
        // Capture the standard supported VGA profile and crop centrally in MF.
        // Asking a camera for a square native mode is not reliable.
        v.SetBitrate(1_000_000).map_err(err)?;
        profile.SetVideo(&v).map_err(err)?;
    }
    let audio=profile.Audio().map_err(err)?;
    audio.SetChannelCount(1).map_err(err)?;
    audio.SetBitrate(96_000).map_err(err)?;
    profile.SetAudio(&audio).map_err(err)?;
    let file=StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_str())).and_then(|op|op.get()).map_err(err)?;
    if !matches!(commands.try_recv(),Err(TryRecvError::Empty)){return Ok(None)}
    let file=file.cast::<IStorageFile>().map_err(err)?;
    capture.0.StartRecordToStorageFileAsync(&profile,&file).and_then(|op|op.get()).map_err(err)?;
    let started=Instant::now();
    if events.send(Event::Started).is_err(){
        let _=capture.0.StopRecordAsync().and_then(|op|op.get());return Ok(None)
    }
    let limit=Duration::from_secs(if video{58}else{300});
    let cancel=match commands.recv_timeout(limit){
        Ok(Command::Cancel)|Err(mpsc::RecvTimeoutError::Disconnected)=>true,
        Ok(Command::Stop)|Err(mpsc::RecvTimeoutError::Timeout)=>false,
    };
    capture.0.StopRecordAsync().and_then(|op|op.get()).map_err(err)?;
    drop(capture);
    if cancel{return Ok(None)}
    let metadata=temp.0.metadata().map_err(|_|"Запись недоступна.")?;
    if metadata.len()==0||metadata.len()>32*1024*1024{return Err("Запись пустая или слишком большая.".into())}
    let mut info=media_input::probe_mp4(&path).ok_or("Windows создала неподдерживаемый медиафайл.")?;
    if info.duration==0{info.duration=started.elapsed().as_secs().max(1).min(300) as i32;}
    if video{
        if !info.h264||!(1..=1280).contains(&info.width)||!(1..=1280).contains(&info.height)||info.duration>60{
            return Err("Windows должна записать H.264 MP4 до 60 секунд. Файл не отправлен.".into())
        }
    }
    if video {
        // Re-encode every frame with a black mask beyond the visible circle.
        // Never send the raw square captured by the camera.
        let masked=make_temp(kind)?;
        let dest=masked.0.to_str().ok_or("Недопустимый путь записи.")?.to_owned();
        let _=std::fs::remove_file(&masked.0);
        let result=crate::video_circle::mask(&path,&dest,||matches!(commands.try_recv(),Ok(Command::Cancel)|Err(TryRecvError::Disconnected)));
        match result{
            Ok(true)=>{},
            Ok(false)=>return Ok(None),
            Err(e)=>return Err(format!("Не удалось безопасно подготовить круговое видео: {e}")),
        }
        let masked_info=media_input::probe_mp4(&dest).ok_or("Круговое видео не прошло проверку.")?;
        if !masked_info.h264||masked_info.width!=masked_info.height||masked_info.width!=((info.width.min(info.height).min(640))/2*2)||masked_info.duration>60||
            !std::fs::metadata(&dest).is_ok_and(|m|m.len()>0&&m.len()<=32*1024*1024){return Err("Круговое видео не прошло проверку.".into())}
        info=masked_info;
        temp=masked;path=dest;
    }
    if !video{let stop=std::sync::atomic::AtomicBool::new(false);let peaks=std::thread::scope(|scope|{let (tx,rx)=std::sync::mpsc::sync_channel(1);let stop_ref=&stop;let path=&path;scope.spawn(move||{let result=crate::tgs::codec::playback_copy(path,false,true,stop_ref).ok().and_then(|pcm|crate::media_input::waveform_pcm_wav(&pcm.0));let _=tx.send(result);});loop{match rx.recv_timeout(Duration::from_millis(50)){Ok(v)=>break v,Err(mpsc::RecvTimeoutError::Disconnected)=>break None,Err(mpsc::RecvTimeoutError::Timeout)=>if matches!(commands.try_recv(),Ok(Command::Cancel)|Err(TryRecvError::Disconnected)){stop.store(true,std::sync::atomic::Ordering::Release);}}}});if stop.load(std::sync::atomic::Ordering::Acquire){return Ok(None)}info.waveform=peaks;}
    let name=temp.0.file_name().unwrap_or_default().to_string_lossy().to_string();
    let lock=crate::file_tools::LockedFile::capture_temp(&path,temp.clone())?;
    Ok(Some(Upload{path,name,photo:true,can_photo:true,kind,info,spoiler:false,strip_metadata:false,conversion:None,caption:None,temp:Some(temp),recent_lock:Some(lock),recent_digest:None}))
}
struct LocalPreview{player:Option<Player>,window:HWND,com:bool}
impl Drop for LocalPreview{
    fn drop(&mut self){unsafe{
        self.player.take();
        if !self.window.is_null()&&IsWindow(self.window)!=0{DestroyWindow(self.window);}
        if self.com{CoUninitialize();}
    }}
}
#[link(name="ole32")]
extern "system"{
    fn CoInitializeEx(p:*mut std::ffi::c_void,mode:u32)->i32;
    fn CoUninitialize();
}
unsafe extern "system" fn preview_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const App;
    match msg{
        WM_PAINT|WM_SIZE=>{
            if msg==WM_PAINT{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let _=dc;EndPaint(hwnd,&ps);}
            if !ptr.is_null(){
                if let Ok(ui)=(*ptr).ui.try_borrow(){
                    if let Some(player)=ui.recording.as_ref().and_then(|r|r.preview.as_ref()).and_then(|p|p.player.as_ref()){player.update();}
                }
            }
            0
        }
        WM_CLOSE=>{if !ptr.is_null(){if let Ok(mut ui)=(*ptr).ui.try_borrow_mut(){let old=ui.recording.as_mut().and_then(|r|if r.preview.as_ref().is_some_and(|p|p.window==hwnd){r.preview.take()}else{None});drop(ui);if old.is_none(){
            // The COM factory may pump messages before the player is
            // installed. Mark this pending HWND cancelled, but leave its
            // lifetime to the opener's RAII guard, after player shutdown.
            SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);ShowWindow(hwnd,SW_HIDE);
        }drop(old);(*ptr).redraw();}else{PostMessageW(hwnd,WM_CLOSE,0,0);}}0}
        WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);DefWindowProcW(hwnd,msg,wp,lp)}
        _=>DefWindowProcW(hwnd,msg,wp,lp),
    }
}
enum Phase{Waiting,Recording(Instant),Finishing,Ready(Upload),Error(String)}
static NEXT_RECORDER:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
pub struct Recorder{
    serial:u64,chat:i64,topic:i32,kind:Kind,
    commands:SyncSender<Command>,events:Receiver<Event>,
    phase:Phase,preview:Option<LocalPreview>,
    shown_ready: std::cell::Cell<bool>,
}
impl Drop for Recorder{fn drop(&mut self){let _=self.commands.try_send(Command::Cancel);self.preview.take();}}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RecordAction { Cancel, Stop, Preview, Send, Close }

#[derive(Clone, Copy)]
pub(crate) struct RecordButton {
    pub rect: [i32; 4],
    pub label: &'static str,
    pub action: RecordAction,
}

fn record_band(g: Geo) -> (i32, i32) {
    let width = (g.w - g.side - 16).clamp(0, 504);
    (g.side + (g.w - g.side - width) / 2, width)
}

fn controls(g: Geo, phase: &Phase, preview: bool) -> [Option<RecordButton>; 4] {
    use RecordAction::*;
    // Use the entire chat width even in compact, centred channels. The send
    // slot is never reused, including while the encoder is still running.
    let (x, width) = record_band(g);
    let third = (width - 12).max(0) / 3;
    let button = |i, label, action| Some(RecordButton {
        label, action, rect: [x + i * (third + 6), g.h - 44, third, 36],
    });
    let middle = match phase {
        Phase::Recording(_) => button(1, "Стоп", Stop),
        Phase::Ready(file) => button(1, if preview { "Закрыть" }
            else if file.kind == Kind::Voice { "Слушать" } else { "Просмотр" }, Preview),
        _ => None,
    };
    let send = if matches!(phase, Phase::Ready(_)) { button(2, "Отправить", Send) } else { None };
    let close = RecordButton {
        rect: [x + width - 44, g.h - BOTTOM - g.extra - 44, 44, 44],
        label: "Закрыть запись", action: Close,
    };
    [button(0, "Отмена", Cancel), middle, send, Some(close)]
}

impl Recorder {
    fn status(&self) -> (&str, String) {
        let kind = if self.kind == Kind::Voice { "Голосовое" } else { "Видеосообщение" };
        match &self.phase {
            Phase::Waiting => (kind, "Жду разрешения на запись…".into()),
            Phase::Recording(start) => {
                let elapsed = start.elapsed().as_secs();
                (kind, format!("Запись · {:02}:{:02}", elapsed / 60, elapsed % 60))
            }
            Phase::Finishing => (kind, "Обработка записи…".into()),
            Phase::Ready(u) => (kind, format!("Готово к отправке · {} с", u.info.duration)),
            Phase::Error(e) => ("Ошибка записи", e.clone()),
        }
    }

    fn buttons(&self, g: Geo) -> impl Iterator<Item = RecordButton> {
        controls(g, &self.phase, self.preview.is_some()).into_iter().flatten()
    }

    pub(crate) fn hit(&self, g: Geo, x: i32, y: i32) -> bool {
        self.buttons(g).any(|b| crate::composer_geometry::contains(b.rect, x, y))
    }

    pub(crate) fn accessible(&self, g: Geo) -> impl Iterator<Item = (String, String, [i32; 4])> + '_ {
        let (kind, status) = self.status();
        self.buttons(g).map(move |b| {
            let key = format!("record:{:?}:{}", b.action, self.serial);
            let name = format!("{}. {kind}. {status}", b.label);
            (key, name, b.rect)
        })
    }

    pub unsafe fn paint(&self, p: &Pen, t: &view::Theme, y: i32) {
        let (kind, status) = self.status();
        let g = p.g;
        let (x, width) = record_band(g);
        let live = matches!(self.phase, Phase::Recording(_));
        let error = matches!(self.phase, Phase::Error(_));
        let ink = if live || error { t.danger } else { t.accent };
        let icon = if error { "\u{e783}" } else if self.kind == Kind::Voice { "\u{e720}" } else { "\u{e714}" };
        p.pill(x, y + 4, width, 44, 22, t.base, t.wall);
        p.text(x, y + 4, 44, 44, icon, ICON, ink, DT_CENTER);
        p.text(x + 44, y + 5, width - 88, 22, kind, BOLD, ink, DT_LEFT);
        p.text(x + 44, y + 26, width - 88, 22, &status, SUB, t.secondary, DT_LEFT);
        for b in self.buttons(g) {
            let [x, y, w, h] = b.rect;
            if b.action == RecordAction::Close {
                p.text(x, y, w, h, "\u{e711}", TINY_ICON, t.secondary, DT_CENTER);
            } else {
                let (bg, ink) = match b.action {
                    RecordAction::Send => (t.accent, t.on_accent),
                    RecordAction::Stop => (visual_system::tone::DANGER_CONTAINER, t.danger),
                    RecordAction::Preview => (t.picked, t.accent),
                    _ => (t.field, t.ink),
                };
                p.pill(x, y, w, h, h / 2, bg, t.wall);
                p.text(x, y, w, h, b.label, SUB, ink, DT_CENTER);
            }
        }
        self.shown_ready.set(matches!(self.phase, Phase::Ready(_)));
    }
}
impl App{
    fn recorder_available(&self) -> bool {
        let ui = self.ui.borrow();
        let resume = self.resume.borrow();
        self.show_editor() && ui.edit.is_none() && ui.uploads.is_empty()
            && !self.attachment_pending() && !resume.restoring_files() && resume.missing_count() == 0
    }

    pub unsafe fn attach_actions(&self,x:i32,y:i32){
        let current=self.model.borrow().current_id();let profile=self.profile();let topic=self.current_topic();
        let g=self.geo.get();
        let mut items = Vec::with_capacity(11);
        if self.resume.borrow().missing_count() > 0 {
            items.extend([(90, "Недоступные вложения…".into()), (0, String::new())]);
        }
        items.push((1, "Фото, видео или файл…".into()));
        if self.recent_attachments_available() {
            items.push((8, "Прикрепить ещё раз…".into()));
        }
        {
            let m=self.model.borrow();
            let record = current.is_some() && self.recorder_available();
            if record && (m.can_media(Kind::Voice) || m.can_media(Kind::VideoNote)) {
                items.push((0, String::new()));
                if m.can_media(Kind::Voice) { items.push((2, "Записать голосовое…".into())); }
                if m.can_media(Kind::VideoNote) { items.push((3, "Записать видеосообщение…".into())); }
            }
            items.extend([(0, String::new()), (6, "Боты, опросы и игровые эмодзи…".into())]);
            if m.may_send(m.active){items.extend([(4,"Отправить свой контакт…".into()),(5,"Отправить координаты…".into())]);}
            if self.live_location_active(){items.push((7,"Остановить живую геопозицию".into()));}
            else if m.ready&&!m.bot&&!m.stream&&m.may_send(m.active){items.push((7,"Поделиться живой геопозицией…".into()));}
        }
        self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(self.locked.get());
        if self.locked.get()||self.profile()!=profile||self.current_topic()!=topic||self.model.borrow().current_id()!=current{return}
        match n{
            1=>self.pick_file(),
            2=>self.record_start(Kind::Voice),
            3=>self.record_start(Kind::VideoNote),
            4=>self.share_own_contact(),
            5=>self.share_static_location(),
            6=>self.social_composer_menu(),
            7=>self.share_live_location(),
            8=>self.recent_attachments(),
            90 => self.missing_draft_menu(),
            _=>{}
        }
    }
    pub unsafe fn record_start(&self,kind:Kind){
        if !self.attachment_wait(){return}
        let (chat,allowed)={let m=self.model.borrow();(m.current_id(),m.can_media(kind))};
        let Some(chat)=chat.filter(|_|allowed) else{self.alert("Запись в этом чате недоступна.");return};
        let topic=self.current_topic();let profile=self.profile();
        if !self.recorder_available() { return }
        let message=if kind==Kind::Voice{"Включить микрофон для записи до 5 минут? Файл останется на компьютере, пока ты не нажмёшь «Отправить»."}
        else{"Включить камеру и микрофон для записи до 58 секунд? Круговое видео останется на компьютере, пока ты не нажмёшь «Отправить»."};
        // The confirmation pumps window messages. Recheck the composer and
        // destination before creating either the worker or a capture device.
        if !self.approve("Начать запись",message,"Записать") || !self.recorder_available()
            || self.profile()!=profile || self.model.borrow().current_id()!=Some(chat)
            || self.current_topic()!=topic || !self.model.borrow().can_media(kind) { return }
        let (tx,rx)=mpsc::sync_channel(2);let (etx,erx)=mpsc::sync_channel(3);
        let thread=std::thread::Builder::new().name("hadal-capture".into()).spawn(move||{
            let result=run(kind,rx,etx.clone());
            let _=etx.send(match result{Ok(Some(file))=>Event::Ready(file),Ok(None)=>Event::Cancelled,Err(e)=>Event::Error(e)});
        });
        if thread.is_err(){self.alert("Не удалось запустить запись.");return}
        self.ui.borrow_mut().recording=Some(Recorder{serial:NEXT_RECORDER.fetch_add(1,std::sync::atomic::Ordering::Relaxed),chat,topic,kind,commands:tx,events:erx,phase:Phase::Waiting,preview:None,shown_ready:std::cell::Cell::new(false)});
        SetTimer(self.hwnd,RECORD_TIMER,160,None);
        self.refresh_ui();
    }
    pub unsafe fn record_confirm_leave(&self)->bool{
        let (serial,state)={let ui=self.ui.borrow();let Some(r)=ui.recording.as_ref()else{return true};(r.serial,match r.phase{Phase::Recording(_)=>1,Phase::Ready(_)=>2,_=>0})};
        let same_recording=||!self.locked.get()&&self.ui.borrow().recording.as_ref().is_some_and(|r|r.serial==serial);
        let mut options=vec![(1,"Остаться в чате".into()),(2,"Удалить запись и продолжить".into())];if state==1{options.push((3,"Остановить запись и остаться".into()));}if state==2{options.push((4,"Сохранить в черновике и продолжить".into()));}
        let g=self.geo.get();self.busy.set(true);let choice=popup::show(self.hwnd,&options,g.s(g.side+20),g.s(g.h-100));self.busy.set(self.locked.get());if !same_recording(){return false}
        match choice{2=>{if !self.approve("Удалить запись?","Неотправленная запись будет удалена.","Удалить")||!same_recording(){return false}self.record_cancel();true},3=>{if let Some(r)=self.ui.borrow_mut().recording.as_mut(){if matches!(r.phase,Phase::Recording(_))&&r.commands.try_send(Command::Stop).is_ok(){r.phase=Phase::Finishing;}}self.redraw();false},4=>{let file={let ui=self.ui.borrow();ui.recording.as_ref().and_then(|r|if let Phase::Ready(f)=&r.phase{Some(f.clone())}else{None})};let Some(file)=file else{return false};if let Err(e)=self.check_temp_budget(std::slice::from_ref(&file)){self.alert(&e);return false}self.ui.borrow_mut().uploads.push(file);self.record_cancel();if let Err(e)=self.stash(){self.alert(&e);return false}true},_=>false}
    }
    pub unsafe fn record_cancel(&self){
        let old=self.ui.borrow_mut().recording.take();
        drop(old);KillTimer(self.hwnd,RECORD_TIMER);self.refresh_ui();
    }
    pub unsafe fn record_tick(&self){
        let current=self.model.borrow().current_id();
        let topic=self.current_topic();
        let mut ui=self.ui.borrow_mut();
        let Some(r)=ui.recording.as_mut()else{KillTimer(self.hwnd,RECORD_TIMER);return};
        if current!=Some(r.chat)||topic!=r.topic{
            drop(ui);self.record_cancel();return
        }
        let mut announce = false;
        while let Ok(event)=r.events.try_recv(){
            match event{
                Event::Started=>r.phase=Phase::Recording(Instant::now()),
                Event::Ready(file)=>{r.phase=Phase::Ready(file);announce=true;},
                Event::Error(e)=>r.phase=Phase::Error(e),
                Event::Cancelled=>{drop(ui);self.record_cancel();return}
            }
        }
        if matches!(r.phase,Phase::Recording(t) if t.elapsed()>=Duration::from_secs(if r.kind==Kind::VideoNote{58}else{300})){r.phase=Phase::Finishing;}
        let closed=if r.preview.as_ref().is_some_and(|p|IsWindow(p.window)==0){r.preview.take()}else{None};
        let done=matches!(r.phase,Phase::Ready(_)|Phase::Error(_))&&r.preview.is_none();
        drop(ui);drop(closed);
        if done{KillTimer(self.hwnd,RECORD_TIMER);}
        if announce { crate::accessibility::record_ready(self); }
        self.redraw();
    }
    pub unsafe fn record_request_close(&self) {
        let ready = self.ui.borrow().recording.as_ref()
            .is_some_and(|r| matches!(r.phase, Phase::Ready(_)));
        if ready { self.record_confirm_leave(); } else { self.record_cancel(); }
    }

    pub unsafe fn record_click(&self, x: i32, y: i32) {
        let action = {
            let ui = self.ui.borrow();
            let Some(r) = ui.recording.as_ref() else { return };
            let button = r.buttons(self.geo.get()).find(|b| crate::composer_geometry::contains(b.rect, x, y));
            button.filter(|b| b.action != RecordAction::Send || r.shown_ready.get()).map(|b| b.action)
        };
        match action {
            Some(RecordAction::Stop) => {
                if let Some(r) = self.ui.borrow_mut().recording.as_mut() {
                    if r.commands.try_send(Command::Stop).is_ok() { r.phase = Phase::Finishing; }
                }
            }
            Some(RecordAction::Preview) => self.record_preview(),
            Some(RecordAction::Send) => self.record_send(),
            Some(RecordAction::Cancel | RecordAction::Close) => self.record_request_close(),
            None => return,
        }
        self.redraw();
    }
    unsafe fn record_preview(&self){
        let profile=self.profile();
        let (path,video,serial,chat,topic)={
            let mut ui=self.ui.borrow_mut();let Some(r)=ui.recording.as_mut()else{return};
            if let Some(preview)=r.preview.take(){drop(ui);drop(preview);return}
            let Phase::Ready(f)=&r.phase else{return};
            (f.path.clone(),r.kind==Kind::VideoNote,r.serial,r.chat,r.topic)
        };
        let title=if video{w!("Hadal · просмотр видеосообщения")}else{w!("Hadal · звучание записи")};
        let class=w!("Hadal.RecordPreview");
        let inst=GetModuleHandleW(null());
        let wc=WNDCLASSW{lpfnWndProc:Some(preview_proc),hInstance:inst,lpszClassName:class,hCursor:LoadCursorW(null_mut(),IDC_ARROW),..zeroed()};
        if RegisterClassW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{self.alert("Не удалось открыть preview.");return}
        let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,class,title,WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_VISIBLE,
            CW_USEDEFAULT,CW_USEDEFAULT,if video{480}else{320},if video{520}else{96},self.hwnd,null_mut(),GetModuleHandleW(null()),null());
        if hwnd.is_null(){self.alert("Не удалось открыть preview.");return}
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,self as *const _ as isize);
        let com=CoInitializeEx(null_mut(),2)>=0;
        match Player::open(hwnd,Path::new(&path)){
            Ok(player)=>{
                let valid=!self.locked.get()&&self.profile()==profile&&self.model.borrow().current_id()==Some(chat)&&self.current_topic()==topic&&IsWindow(hwnd)!=0&&GetWindowLongPtrW(hwnd,GWLP_USERDATA)==self as *const _ as isize;
                let mut preview=Some(LocalPreview{player:Some(player),window:hwnd,com});
                if valid{
                    let mut ui=self.ui.borrow_mut();
                    if let Some(r)=ui.recording.as_mut().filter(|r|r.serial==serial&&r.chat==chat&&r.topic==topic&&r.preview.is_none()&&matches!(&r.phase,Phase::Ready(f) if f.path==path)){
                        r.preview=preview.take();SetTimer(self.hwnd,RECORD_TIMER,160,None);
                    }
                }
                // Failed scope or a close during creation: shutdown the
                // player before destroying HWND/COM, outside RefCell borrow.
                drop(preview);
            }
            Err(e)=>{
                drop(LocalPreview{player:None,window:hwnd,com});
                self.alert(&e);
            }
        }
    }
    unsafe fn record_send(&self){
        let profile=self.profile();let (file,chat,topic,reply,serial)={
            let ui=self.ui.borrow();let Some(r)=ui.recording.as_ref()else{return};
            let Phase::Ready(file)=&r.phase else{return};
            (file.clone(),r.chat,r.topic,ui.reply,r.serial)
        };
        if self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic||!self.model.borrow().can_media(file.kind){return}
        if let Err(e)=self.check_temp_budget(std::slice::from_ref(&file)){self.alert(&e);return}
        // A video note is a local square MP4; keep default private until the user
        // approves the exact recipient and full frame.
        let destination = || {
            let m = self.model.borrow();
            let c = m.selected()?;
            if m.stream {
                return Some("Профиль, чат и тема скрыты в режиме стрима.".to_owned());
            }
            let mut s = format!("Профиль — {}\nЧат — {}", m.profile, c.name);
            if topic > 0 {
                let name = c.forum.topics.iter().find(|t| t.id == topic)
                    .map(|t| t.name.as_str()).unwrap_or("Тема");
                s.push_str(&format!("\n{name} · №{topic}"));
            }
            if let Some(sender) = self.sender_label(&m) {
                s.push('\n');
                s.push_str(&sender);
            }
            Some(s)
        };
        if file.kind == Kind::VideoNote {
            let Some(target) = destination() else { return };
            let detail = format!("{target}\n\nВне круга кадр закрыт чёрной маской.");
            if !self.approve("Отправить видеосообщение?", &detail, "Отправить")
                || destination().as_ref() != Some(&target) { return }
        }
        if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic||!self.model.borrow().can_media(file.kind)||{
            let ui=self.ui.borrow();ui.reply!=reply||ui.recording.as_ref().is_none_or(|r|r.serial!=serial||!matches!(&r.phase,Phase::Ready(f) if f.path==file.path))
        }{return}
        if let Err(e)=file.verify_bytes(){self.alert(&e);return}
        let seq={let mut book=self.book.borrow_mut();match book.allocate_upload(chat,file.clone(),"",reply){
            Ok(n)=>{book.set_topic(n,topic);n},Err(e)=>{drop(book);self.alert(&e);return}
        }};
        let mut req=media_input::request(chat,&file.path,"",file.kind,file.info,false,seq,reply.unwrap_or(0));
        req["@extra"]["upload"]=serde_json::json!(true);
        self.bind_topic(&mut req);if let Some(id)=reply{self.bind_reply(&mut req,id);}
        self.apply_send_mode(&mut req);
        if !self.send_mode_valid()||!self.send(req){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен. Запись оставлена локально.");return}
        self.ui.borrow_mut().reply=None;
        self.record_cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Phase {
        Phase::Ready(Upload {
            path: String::new(), name: "test.ogg".into(), photo: true, can_photo: true,
            kind: Kind::Voice, info: media_input::Info { duration: 22, ..Default::default() },
            spoiler: false, strip_metadata: false, conversion: None, caption: None,
            temp: None, recent_lock: None, recent_digest: None,
        })
    }

    #[test]
    fn processing_cannot_turn_cancel_or_stop_into_send() {
        for dpi in [96, 120, 144, 168, 192] {
            for w in [710, 900, 1180, 1440, 1920] {
                for side in [248, 308, w - 360] {
                    let g = Geo { w, h: 465, side, dpi, extra: 0, counter: 0, channel_width: 590 };
                    let cancel = controls(g, &Phase::Finishing, false)[0].unwrap();
                    let done = controls(g, &ready(), false);
                    assert_eq!(done[0].unwrap().rect, cancel.rect);
                    assert_eq!(done[0].unwrap().action, RecordAction::Cancel);
                    for state in [Phase::Waiting, Phase::Finishing, Phase::Recording(Instant::now())] {
                        for b in controls(g, &state, false).into_iter().flatten() {
                            assert_ne!(b.action, RecordAction::Send);
                            let [x, y, w, h] = b.rect;
                            for p in [[x, y], [x + w - 1, y + h - 1]] {
                                assert!(!crate::composer_geometry::contains(done[2].unwrap().rect, p[0], p[1]));
                            }
                        }
                    }
                    assert!(done[2].unwrap().rect[2] >= 110);
                }
            }
        }
    }

    #[test]
    #[ignore = "native Win32 layout test, no microphone, camera, Telegram or network"]
    fn native_recording_controls_are_reachable() {
        unsafe {
            let _com = accessibility::Apartment::new();
            let _graphics = rich_layout::ThreadGraphics;
            let a = create().unwrap();
            a.reset_model("", false, true);
            let mut prefs = a.preferences.get();
            prefs.text_scale = 130;
            prefs.sidebar_width = 248;
            a.preferences.set(prefs);
            visual_system::refresh(prefs.theme);
            let dpi = a.geo.get().dpi;
            a.fonts.replace(Fonts::new(dpi));
            let (mut width, mut height) = (710, 465);
            for _ in 0..2 {
                SetWindowPos(a.hwnd, null_mut(), 0, 0, scale(width, dpi), scale(height, dpi), SWP_NOMOVE | SWP_NOZORDER);
                a.relayout();
                width += 710 - a.geo.get().w;
                height += 465 - a.geo.get().h;
            }
            SetWindowTextW(a.editor, w!("Черновик"));
            let (tx, _commands) = mpsc::sync_channel(2);
            let (_events, rx) = mpsc::sync_channel(3);
            let mut r = Recorder {
                serial: 42, chat: 1, topic: 0, kind: Kind::Voice, commands: tx, events: rx,
                phase: Phase::Recording(Instant::now() - Duration::from_secs(22)),
                preview: None, shown_ready: std::cell::Cell::new(false),
            };
            for (name, state) in [("voice-recording", None), ("voice-processing", Some(Phase::Finishing)),
                ("voice-ready", Some(ready()))] {
                if let Some(state) = state { r.phase = state; }
                a.ui.borrow_mut().recording = Some(r);
                a.refresh_ui();
                assert!(!a.show_editor());
                crate::check::frame(&a, name);
                r = a.ui.borrow_mut().recording.take().unwrap();
                let send = r.accessible(a.geo.get()).any(|(key, _, _)| key.starts_with("record:Send:"));
                assert_eq!(send, name == "voice-ready");
                assert_eq!(send, r.shown_ready.get());
            }
            assert_eq!(get_text(a.editor), "Черновик");
            DestroyWindow(a.hwnd);
        }
    }
}
