//! The independent native RTC conference transport. All frame crypto is
//! delegated to the authenticated TDLib session and no unencrypted path exists.
use super::*;
use crate::network::CryptoCall;
use std::collections::{BTreeSet,BTreeMap};
use std::sync::atomic::AtomicU64;
const SIZE:&str=include_str!("../native/hadal_e2e.size");
const HASH:&str=include_str!("../native/hadal_e2e.sha256");
const MAX_FRAME:usize=4*1024*1024;

type CryptCb=unsafe extern "C" fn(*mut c_void,i64,u32,*const u8,usize,*mut u8,usize,*mut usize)->i32;
#[repr(C)]struct SsrcMapping{user_id:i64,ssrc:i32}
const _:()={assert!(std::mem::size_of::<SsrcMapping>()==16);assert!(std::mem::offset_of!(SsrcMapping,ssrc)==8);};
#[derive(Copy,Clone)]struct ConferenceApi {
    create:unsafe extern "C" fn(i64,CryptCb,*mut c_void)->Instance,
    destroy:unsafe extern "C" fn(Instance),
    prepare:unsafe extern "C" fn(Instance,ConnCb,FramesCb,EndCb,ParticipantsCb,*mut c_void,*mut *mut c_char)->i32,
    free:unsafe extern "C" fn(*mut c_char),connect:unsafe extern "C" fn(Instance,*const c_char)->i32,
    stream:unsafe extern "C" fn(Instance,i32,Media)->i32,
    mute:unsafe extern "C" fn(Instance,bool,*mut bool)->i32,
    state:unsafe extern "C" fn(Instance,*mut MediaState)->i32,
    time:unsafe extern "C" fn(Instance,i32,*mut u64)->i32,
    video:unsafe extern "C" fn(Instance,i64,*const c_char,*const SsrcGroup,usize,*mut u32)->i32,
    remove:unsafe extern "C" fn(Instance,*const c_char,*mut bool)->i32,
    audio:unsafe extern "C" fn(Instance,*const SsrcMapping,usize)->i32,
}
static API:OnceLock<ConferenceApi>=OnceLock::new();static LOAD:Mutex<()>=Mutex::new(());
fn load()->Result<ConferenceApi,&'static str>{
    let fail="Не удалось проверить нативную E2E-библиотеку Hadal. Незащищённое подключение запрещено.";
    let _guard=LOAD.lock().map_err(|_|fail)?;if let Some(api)=API.get(){return Ok(*api)}
    let path=std::env::current_exe().map_err(|_|fail)?.with_file_name("hadal_e2e.dll");let locks=crate::tgs_worker::lock_dirs(path.parent().ok_or(fail)?).ok_or(fail)?;
    let mut f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).map_err(|_|fail)?;let m=f.metadata().map_err(|_|fail)?;
    if !m.is_file()||m.len()!=SIZE.trim().parse::<u64>().map_err(|_|fail)?||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err(fail)}
    let digest=crate::tgs_worker::hash(&mut f).ok_or(fail)?.iter().map(|b|format!("{b:02x}")).collect::<String>();if digest!=HASH.trim(){return Err(fail)}
    let module=unsafe{if !GetModuleHandleW(windows_sys::core::w!("hadal_e2e.dll")).is_null(){return Err(fail)}LoadLibraryExW(crate::accounts::wide(path.to_str().ok_or(fail)?).as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32)};
    if module.is_null(){return Err(fail)}
    macro_rules! sym {($name:literal,$ty:ty)=>{{let raw=unsafe{GetProcAddress(module,concat!($name,"\0").as_ptr())}.ok_or(fail)?;unsafe{std::mem::transmute::<unsafe extern "system" fn()->isize,$ty>(raw)}}};}
    let a=ConferenceApi{
        create:sym!("hadal_e2e_create",unsafe extern "C" fn(i64,CryptCb,*mut c_void)->Instance),destroy:sym!("hadal_e2e_destroy",unsafe extern "C" fn(Instance)),
        prepare:sym!("hadal_e2e_prepare",unsafe extern "C" fn(Instance,ConnCb,FramesCb,EndCb,ParticipantsCb,*mut c_void,*mut *mut c_char)->i32),free:sym!("hadal_e2e_free_payload",unsafe extern "C" fn(*mut c_char)),
        connect:sym!("hadal_e2e_connect",unsafe extern "C" fn(Instance,*const c_char)->i32),stream:sym!("hadal_e2e_stream",unsafe extern "C" fn(Instance,i32,Media)->i32),
        mute:sym!("hadal_e2e_mute",unsafe extern "C" fn(Instance,bool,*mut bool)->i32),state:sym!("hadal_e2e_state",unsafe extern "C" fn(Instance,*mut MediaState)->i32),time:sym!("hadal_e2e_time",unsafe extern "C" fn(Instance,i32,*mut u64)->i32),
        video:sym!("hadal_e2e_video",unsafe extern "C" fn(Instance,i64,*const c_char,*const SsrcGroup,usize,*mut u32)->i32),remove:sym!("hadal_e2e_remove_video",unsafe extern "C" fn(Instance,*const c_char,*mut bool)->i32),audio:sym!("hadal_e2e_audio",unsafe extern "C" fn(Instance,*const SsrcMapping,usize)->i32),
    };drop(f);drop(locks);let _=API.set(a);Ok(a)
}
struct Roster{call:Option<CryptoCall>,me:i64,members:BTreeSet<i64>,closed:bool}
pub(super) struct Gate{data:Mutex<Roster>,epoch:AtomicU64}
impl Gate{
    pub(super) fn new()->Self{Self{data:Mutex::new(Roster{call:None,me:0,members:BTreeSet::new(),closed:false}),epoch:1.into()}}
    pub(super) fn bind(&self,call:CryptoCall,me:i64,members:BTreeSet<i64>)->bool{let Ok(mut r)=self.data.lock()else{call.cancel();return false};if r.closed||r.call.is_some()||me<=0{call.cancel();return false}r.me=me;r.call=Some(call);r.members=members;self.epoch.fetch_add(1,Ordering::AcqRel);true}
    pub(super) fn roster(&self,members:BTreeSet<i64>)->bool{if let Ok(mut r)=self.data.lock(){if !r.closed&&r.members!=members{r.members=members;self.epoch.fetch_add(1,Ordering::AcqRel);return true}}false}
    fn bound(&self)->bool{self.data.lock().is_ok_and(|r|!r.closed&&r.call.is_some())}
    fn allowed(&self,sender:Option<i64>)->bool{self.data.lock().is_ok_and(|r|!r.closed&&r.call.is_some()&&r.members.contains(&r.me)&&sender.is_none_or(|id|r.members.contains(&id)))}
    fn member(&self,id:i64)->bool{self.allowed(Some(id))}
    pub(super) fn cancel(&self){if let Ok(mut r)=self.data.lock(){r.closed=true;self.epoch.fetch_add(1,Ordering::AcqRel);r.members.clear();if let Some(c)=r.call.take(){c.cancel();}}}
    fn crypt(&self,sender:Option<i64>,prefix:u32,data:&[u8])->Result<Vec<u8>,()>{
        let (c,epoch)={let r=self.data.lock().map_err(|_|())?;if r.closed||!r.members.contains(&r.me)||sender.is_some_and(|id|!r.members.contains(&id)){return Err(())}(r.call.clone().ok_or(())?,self.epoch.load(Ordering::Acquire))};
        let mut result=c.crypt(sender,prefix,data)?;
        if self.epoch.load(Ordering::Acquire)!=epoch||!self.allowed(sender){wipe(&mut result);return Err(())}Ok(result)
    }
}
impl Drop for Gate{fn drop(&mut self){self.cancel();}}
fn wipe(data:&mut [u8]){for b in data{unsafe{std::ptr::write_volatile(b,0)}}}
unsafe extern "C" fn crypt(user:*mut c_void,sender:i64,prefix:u32,data:*const u8,len:usize,out:*mut u8,out_len:usize,written:*mut usize)->i32{
    if written.is_null(){return -1}*written=0;
    if user.is_null()||data.is_null()||out.is_null()||len==0||len>MAX_FRAME||out_len==0||out_len>MAX_FRAME+4096||sender<0||prefix as usize>len||sender>0&&prefix!=0{return -1}
    let gate=&*user.cast::<Gate>();let input=std::slice::from_raw_parts(data,len);let Ok(mut result)=gate.crypt((sender>0).then_some(sender),prefix,input)else{return -1};
    let valid=if sender==0{result.len()>len&&result.len()<=out_len&&result.get(..prefix as usize)==input.get(..prefix as usize)}else{!result.is_empty()&&result.len()<len&&result.len()<=out_len};
    if valid{std::ptr::copy_nonoverlapping(result.as_ptr(),out,result.len());*written=result.len()}wipe(&mut result);if valid{0}else{-1}
}
struct Running{api:ConferenceApi,raw:Instance,gate:Arc<Gate>}
impl Drop for Running{fn drop(&mut self){self.gate.cancel();unsafe{(self.api.destroy)(self.raw);}}}
unsafe fn capture(r:&Running,s:&Sources,frames:&FrameStore)->Result<(),&'static str>{
    if (s.mic_on||s.cam_on)&&!r.gate.allowed(None){return Err("Участие в E2E-конференции не подтверждено.")}
    let mut mic=s.mic.as_ref().filter(|_|s.mic_on).map(audio);if s.mic_on&&mic.is_none(){return Err("Выбранный микрофон недоступен.")}
    let mut cam=s.camera.as_ref().filter(|_|s.cam_on).map(|c|Video{source:4,width:640,height:480,fps:24,input:c.as_ptr().cast_mut(),keep_open:true});if s.cam_on&&cam.is_none(){return Err("Выбранная камера недоступна.")}
    if !s.cam_on{frames.local(false);}let status=ok((r.api.stream)(r.raw,0,Media{mic:mic.as_mut().map_or(null_mut(),|x|x),speaker:null_mut(),camera:cam.as_mut().map_or(null_mut(),|x|x),screen:null_mut()}),"Не удалось изменить устройства защищённой конференции.");if status.is_ok(){frames.local(s.cam_on);}status
}
unsafe fn playback(r:&Running,s:&Sources)->Result<(),&'static str>{
    let mut speaker=audio(&s.speaker);let empty=b"\0";let mut camera=Video{source:6,width:0,height:0,fps:0,input:empty.as_ptr().cast_mut().cast(),keep_open:true};let mut screen=Video{source:6,width:0,height:0,fps:0,input:empty.as_ptr().cast_mut().cast(),keep_open:true};
    ok((r.api.stream)(r.raw,1,Media{mic:&mut speaker,speaker:null_mut(),camera:&mut camera,screen:&mut screen}),"Не удалось открыть устройства E2E-воспроизведения.")
}
unsafe fn update_sources(r:&Running,old:&mut BTreeMap<String,(VideoSource,u32)>,videos:Vec<VideoSource>,audio:Vec<(i64,i32)>,frames:&FrameStore)->Result<Vec<(i64,String,u32)>,&'static str>{
    let fail="Не удалось обновить источники E2E-конференции.";
    let mut mappings=Vec::new();let mut seen=BTreeMap::new();for (id,ssrc) in audio.into_iter().filter(|(id,ssrc)|*id>0&&*ssrc!=0&&r.gate.member(*id)).take(4096){if let Some(prev)=seen.insert(ssrc,id){if prev!=id{return Err(fail)}continue}mappings.push(SsrcMapping{user_id:id,ssrc});}
    ok((r.api.audio)(r.raw,if mappings.is_empty(){null()}else{mappings.as_ptr()},mappings.len()),fail)?;
    let mut wanted=BTreeMap::new();for v in videos.into_iter().filter(|v|v.owner>0&&r.gate.member(v.owner)).take(8){if let Some(old)=wanted.insert(v.endpoint.clone(),v.clone()){if old!=v{return Err(fail)}}}
    let remove=old.keys().filter(|k|wanted.get(*k)!=old.get(*k).map(|(v,_)|v)).cloned().collect::<Vec<_>>();
    for k in remove{let c=CString::new(k.as_str()).map_err(|_|fail)?;let mut out=false;ok((r.api.remove)(r.raw,c.as_ptr(),&mut out),fail)?;if let Some((_,ssrc))=old.remove(&k){frames.remove_ssrc(ssrc)}}
    for (key,v) in wanted {if old.contains_key(&key){continue}let ep=CString::new(key.as_str()).map_err(|_|fail)?;let names=v.groups.iter().map(|(s,_)|CString::new(s.as_str())).collect::<Result<Vec<_>,_>>().map_err(|_|fail)?;let groups=v.groups.iter().zip(names.iter()).map(|((_,ids),n)|SsrcGroup{semantics:n.as_ptr().cast_mut(),ssrcs:ids.as_ptr().cast_mut(),ssrcs_len:ids.len()}).collect::<Vec<_>>();let mut result=0u32;ok((r.api.video)(r.raw,v.owner,ep.as_ptr(),groups.as_ptr(),groups.len(),&mut result),fail)?;if result!=0{old.insert(key,(v,result));}}
    Ok(old.values().map(|(v,ssrc)|(v.owner,v.endpoint.clone(),*ssrc)).collect())
}
pub(super) fn run(peer:i64,gate:Arc<Gate>,stop:Arc<AtomicBool>,commands:mpsc::Receiver<Command>,events:mpsc::SyncSender<Event>,frames:Arc<FrameStore>)->Result<(),&'static str>{unsafe{
    let native=load()?;let cat=catalog()?;events.try_send(Event::Catalog(cat.clone())).map_err(|_|"Конференция отменена.")?;
    let selection=loop{if stop.load(Ordering::Acquire){return Ok(())}match commands.recv_timeout(Duration::from_millis(50)){Ok(Command::Select(s))=>break s,Err(mpsc::RecvTimeoutError::Disconnected)=>return Ok(()),_=>{}}};
    if !cat.contains(&selection,false,true){return Err("Устройства изменились. Выбери их повторно.")}
    let mut sources=Sources::new(&selection,Mode::Conference)?;let callback=Box::new(Callback{peer,events:events.clone(),overflow:AtomicBool::new(false),connected:AtomicBool::new(false),stopped:stop.clone(),frames:frames.clone()});
    let raw=(native.create)(peer,crypt,Arc::as_ptr(&gate).cast_mut().cast());if raw.is_null(){return Err("Не удалось запустить нативную E2E-конференцию.")}
    let r=Running{api:native,raw,gate:gate.clone()};let ptr=(&*callback as *const Callback).cast_mut().cast();let mut payload=null_mut();
    let prepared=(native.prepare)(raw,on_conn,on_frames,on_end,on_participants,ptr,&mut payload);let text=get_text(payload,65536);if !payload.is_null(){(native.free)(payload)}ok(prepared,"Не удалось подготовить зашифрованный RTC-сеанс.")?;
    events.try_send(Event::GroupPrepared(text.ok_or("Не получены параметры E2E-входа.")?)).map_err(|_|"Конференция отменена.")?;
    let mut connected=false;let mut old_sources=BTreeMap::new();let mut mic_since=None;let mut cam_since=None;
    while !stop.load(Ordering::Acquire){if callback.overflow.load(Ordering::Acquire){return Err("Переполнена очередь событий E2E-конференции.")}
        if connected&&!gate.allowed(None)&&(sources.mic_on||sources.cam_on){sources.mic_on=false;sources.cam_on=false;let mut v=false;ok((native.mute)(raw,true,&mut v),"Не удалось остановить микрофон.")?;capture(&r,&sources,&frames)?;callback.event(Event::Muted(true));callback.event(Event::Camera(false));}
        if callback.connected.load(Ordering::Acquire){
            if sources.mic_on{let at=*mic_since.get_or_insert_with(Instant::now);if at.elapsed()>Duration::from_secs(12){let mut elapsed=0;if (native.time)(raw,0,&mut elapsed)!=0||elapsed==0{return Err("Микрофон не передал данные в защищённую конференцию.")}}}else{mic_since=None}
            if sources.cam_on{let at=*cam_since.get_or_insert_with(Instant::now);if at.elapsed()>Duration::from_secs(10)&&!frames.snapshot().iter().any(|(k,_)|k.local){sources.cam_on=false;capture(&r,&sources,&frames)?;callback.event(Event::CameraError("Камера не передала кадры."));cam_since=None;}}else{cam_since=None}
        }
        match commands.recv_timeout(Duration::from_millis(50)){
            Ok(Command::GroupConnect(payload)) if !connected=>{if !gate.bound(){return Err("TDLib не подтвердил отдельный E2E-сеанс.")};let p=CString::new(payload).map_err(|_|"Некорректный E2E-медиапараметр.")?;playback(&r,&sources)?;ok((native.connect)(raw,p.as_ptr()),"Не удалось подключить защищённый RTC; небезопасный транспорт запрещён.")?;connected=true;callback.event(Event::GroupMode(1));},
            Ok(Command::Mute(want)) if connected=>{if !want&&!gate.allowed(None){continue}let mut status=false;if want{ok((native.mute)(raw,true,&mut status),"Не удалось выключить микрофон.")?;sources.mic_on=false;capture(&r,&sources,&frames)?;}else{sources.mic_on=true;capture(&r,&sources,&frames)?;ok((native.mute)(raw,false,&mut status),"Не удалось включить микрофон.")?;}let mut state:MediaState=std::mem::zeroed();ok((native.state)(raw,&mut state),"Не удалось проверить состояние микрофона.")?;callback.event(Event::Muted(state.muted));},
            Ok(Command::Camera(want)) if connected=>{if want&&(!gate.allowed(None)||sources.camera.is_none()){callback.event(Event::CameraError("Камера недоступна или E2E-участие не подтверждено."));continue}sources.cam_on=want;capture(&r,&sources,&frames)?;callback.event(Event::Camera(want));},
            Ok(Command::GroupSources(v,a)) if connected=>{let result=update_sources(&r,&mut old_sources,v,a,&frames)?;callback.event(Event::VideoSources(result));},
            Err(mpsc::RecvTimeoutError::Disconnected)=>break,Err(mpsc::RecvTimeoutError::Timeout)=>{},_=>{}
        }
    }
    frames.local(false);drop(r);drop(callback);Ok(())
}}
