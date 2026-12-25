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
}
impl Drop for Recorder{fn drop(&mut self){let _=self.commands.try_send(Command::Cancel);self.preview.take();}}
impl Recorder{
    pub fn status(&self)->(String,&'static str,&'static str){
        let kind=if self.kind==Kind::Voice{"Голосовое"}else{"Видеосообщение"};
        match &self.phase{
            Phase::Waiting=>(format!("{kind} · разрешение устройства"),"","Отмена"),
            Phase::Recording(start)=>(format!("{kind} · запись {:02}:{:02}",start.elapsed().as_secs()/60,start.elapsed().as_secs()%60),"Стоп","Отмена"),
            Phase::Finishing=>("Завершение и обработка записи…".into(),"","Отмена"),
            Phase::Ready(u)=>(format!("{kind} · {} с · готово к отправке",u.info.duration),if self.preview.is_some(){"Закрыть"}else{"Просмотр"},"Отправить"),
            Phase::Error(e)=>(e.clone(),"","Закрыть"),
        }
    }
    pub unsafe fn paint(&self,p:&Pen,t:&view::Theme,y:i32){
        let (title,first,second)=self.status();
        let g=p.g;
        p.fill(g.side,y,g.w-g.side+2,48,t.base);p.fill(g.side,y,g.w-g.side+2,1,t.line);
        let x=g.side+12;
        p.text(x,y+3,g.w-x-218,42,&title,SUB,t.ink,DT_LEFT);
        if !first.is_empty(){p.pill(g.w-206,y+8,92,32,8,t.field,t.base);p.text(g.w-206,y+8,92,32,first,SUB,t.ink,DT_CENTER);}
        p.pill(g.w-108,y+8,74,32,8,t.picked,t.base);p.text(g.w-108,y+8,74,32,second,SUB,t.ink,DT_CENTER);
        p.text(g.w-32,y,32,48,"×",TITLE,t.secondary,DT_CENTER);
    }
}
impl App{
    pub unsafe fn attach_actions(&self,x:i32,y:i32){
        let current=self.model.borrow().current_id();let profile=self.profile();let topic=self.current_topic();
        let g=self.geo.get();
        let mut items=vec![(1,"Файл / фото / видео".into()),(6,"Боты, опросы и игровые эмодзи…".into())];
        {
            let m=self.model.borrow();
            if m.can_media(Kind::Voice){items.push((2,"Записать голосовое".into()));}
            if m.can_media(Kind::VideoNote){items.push((3,"Записать видеосообщение".into()));}
            if m.may_send(m.active){items.extend([(4,"Отправить свой контакт…".into()),(5,"Отправить координаты…".into())]);}
            if self.live_location_active(){items.push((7,"Остановить живую геопозицию".into()));}
            else if m.ready&&!m.bot&&!m.stream&&m.may_send(m.active){items.push((7,"Поделиться живой геопозицией…".into()));}

        }
        if self.recent_attachments_available(){items.push((8,"Прикрепить ещё раз…".into()));}
        if self.resume.borrow().missing_count()>0{items.push((91,"Повторить восстановление недоступных вложений".into()));items.push((92,"Удалить недоступные вложения…".into()));}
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
            91=>self.retry_missing_draft_files(),92=>self.discard_missing_draft_files(),
            _=>{}
        }
    }
    pub unsafe fn record_start(&self,kind:Kind){
        if !self.attachment_wait(){return}
        let (chat,allowed)={let m=self.model.borrow();(m.current_id(),m.can_media(kind))};
        let Some(chat)=chat.filter(|_|allowed) else{self.alert("Запись в этом чате недоступна.");return};
        let topic=self.current_topic();let profile=self.profile();
        {
            let ui=self.ui.borrow();
            if ui.recording.is_some()||ui.edit.is_some()||!ui.uploads.is_empty()||!ui.selected.is_empty()||!ui.forward.is_empty(){return}
        }
        let message=if kind==Kind::Voice{"Включить микрофон для записи? Пока не нажмёшь «Отправить», файл остаётся на компьютере."}
        else{"Включить камеру и микрофон для записи до 58 секунд? После записи будет подготовлено круговое видео; файл остаётся на компьютере."};
        if !self.approve("Начать запись",message,"Записать")||self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic||!self.model.borrow().can_media(kind)||self.ui.borrow().recording.is_some(){return}
        let (tx,rx)=mpsc::sync_channel(2);let (etx,erx)=mpsc::sync_channel(3);
        let thread=std::thread::Builder::new().name("hadal-capture".into()).spawn(move||{
            let result=run(kind,rx,etx.clone());
            let _=etx.send(match result{Ok(Some(file))=>Event::Ready(file),Ok(None)=>Event::Cancelled,Err(e)=>Event::Error(e)});
        });
        if thread.is_err(){self.alert("Не удалось запустить запись.");return}
        self.ui.borrow_mut().recording=Some(Recorder{serial:NEXT_RECORDER.fetch_add(1,std::sync::atomic::Ordering::Relaxed),chat,topic,kind,commands:tx,events:erx,phase:Phase::Waiting,preview:None});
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
        while let Ok(event)=r.events.try_recv(){
            match event{
                Event::Started=>r.phase=Phase::Recording(Instant::now()),
                Event::Ready(file)=>r.phase=Phase::Ready(file),
                Event::Error(e)=>r.phase=Phase::Error(e),
                Event::Cancelled=>{drop(ui);self.record_cancel();return}
            }
        }
        if matches!(r.phase,Phase::Recording(t) if t.elapsed()>=Duration::from_secs(if r.kind==Kind::VideoNote{58}else{300})){r.phase=Phase::Finishing;}
        let closed=if r.preview.as_ref().is_some_and(|p|IsWindow(p.window)==0){r.preview.take()}else{None};
        let done=matches!(r.phase,Phase::Ready(_)|Phase::Error(_))&&r.preview.is_none();
        drop(ui);drop(closed);
        if done{KillTimer(self.hwnd,RECORD_TIMER);}
        self.redraw();
    }
    pub unsafe fn record_click(&self,x:i32)->bool{
        if self.ui.borrow().recording.is_none(){return false}
        let g=self.geo.get();
        if x>=g.w-32{self.record_cancel();return true}
        let first=(g.w-206..g.w-114).contains(&x);
        let second=(g.w-108..g.w-34).contains(&x);
        let action={
            let ui=self.ui.borrow();let r=ui.recording.as_ref().unwrap();
            match (&r.phase,first,second){
                (Phase::Recording(_),true,_)=>1,
                (Phase::Ready(_),true,_)=>2,
                (Phase::Ready(_),_,true)=>3,
                (_,_,true)=>4,
                _=>0,
            }
        };
        match action{
            1=>{
                let mut ui=self.ui.borrow_mut();let r=ui.recording.as_mut().unwrap();
                if r.commands.try_send(Command::Stop).is_ok(){r.phase=Phase::Finishing;}
            }
            2=>self.record_preview(),
            3=>self.record_send(),
            4=>self.record_cancel(),
            _=>{}
        }
        self.redraw();true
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
        if file.kind==Kind::VideoNote && !self.approve("Отправить видеосообщение?","Проверь подготовленное видео и получателя. Вне круга кадр закрыт чёрной маской.","Отправить"){return}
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
