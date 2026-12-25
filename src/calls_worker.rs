//! Optional NTgCalls v3.0.7 Windows C ABI. The UI never waits on the media engine.
//! All audio devices are opened only after the accepted TDLib call is Ready.
use crate::calls_data::{self,Ready,VideoSource,Segment,VideoFrame};
use serde_json::Value;
use std::{ffi::{c_char,c_void,CStr,CString},fs::OpenOptions,os::windows::fs::{MetadataExt,OpenOptionsExt},ptr::{null,null_mut},sync::{Arc,Mutex,OnceLock,atomic::{AtomicBool,AtomicI32,Ordering},mpsc},thread::{self,JoinHandle},time::{Duration,Instant}};
use std::collections::{BTreeMap,BTreeSet};
#[path="calls_worker_conference.rs"] mod conference;
#[path="calls_capture.rs"] pub mod screen;
use windows_sys::Win32::{Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ},System::LibraryLoader::{GetModuleHandleW,GetProcAddress,LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32}};
const SIZE:&str=include_str!("../native/ntgcalls.size");const HASH:&str=include_str!("../native/ntgcalls.sha256");
type Instance=*mut c_void;
#[repr(C)]struct Protocol{min:i32,max:i32,p2p:bool,reflector:bool,versions:*mut *mut c_char,len:usize}
#[repr(C)]struct Audio{source:i32,rate:u32,channels:u8,input:*mut c_char,keep_open:bool}
#[repr(C)]struct Video{source:i32,width:i16,height:i16,fps:u8,input:*mut c_char,keep_open:bool}
#[repr(C)]struct Media{mic:*mut Audio,speaker:*mut Audio,camera:*mut Video,screen:*mut Video}
#[repr(C)]
#[derive(Clone,Copy)]struct FrameData{timestamp:i64,rotation:i32,width:u16,height:u16}
#[repr(C)]struct FfiFrame{ssrc:i64,data:*mut u8,len:usize,frame:FrameData}
#[repr(C)]struct SsrcGroup{semantics:*mut c_char,ssrcs:*mut u32,ssrcs_len:usize}
#[repr(C)]#[derive(Clone,Copy)]struct MediaState{muted:bool,video_paused:bool,video_stopped:bool,presentation_paused:bool,presentation_stopped:bool}
#[repr(C)]#[derive(Clone,Copy)]struct FfiSegment{segment:i64,part:i32,limit:i32,timestamp:i64,quality_update:bool,channel:i32,quality:i32}
#[repr(C)]struct ParticipantRequest{ssrcs:*mut u32,len:usize}

#[repr(C)]struct Device{name:*mut c_char,metadata:*mut c_char}
#[repr(C)]struct Devices{mic:*mut Device,mic_len:usize,speaker:*mut Device,speaker_len:usize,camera:*mut Device,camera_len:usize,screen:*mut Device,screen_len:usize}
#[repr(C)]struct Server{id:u64,ipv4:*mut c_char,ipv6:*mut c_char,port:u16,username:*mut c_char,password:*mut c_char,turn:bool,stun:bool,tcp:bool,tag:*mut u8,tag_len:usize}
#[repr(C)]#[derive(Clone,Copy)] struct Connection{state:i32,kind:i32}
#[repr(C)]struct LogMessage{level:i32,source:i32,file:*const c_char,line:u32,message:*const c_char}
// x64 C ABI sizes verified against official generated v3.0.7 ntgcalls.h.
const _:()={assert!(std::mem::size_of::<Protocol>()==32);assert!(std::mem::size_of::<Audio>()==32);assert!(std::mem::size_of::<Media>()==32);assert!(std::mem::size_of::<Devices>()==64);assert!(std::mem::size_of::<Server>()==72);assert!(std::mem::size_of::<Connection>()==8);assert!(std::mem::size_of::<LogMessage>()==32);assert!(std::mem::offset_of!(Server,tag)==56);assert!(std::mem::offset_of!(Audio,input)==16);assert!(std::mem::offset_of!(Protocol,versions)==16);assert!(std::mem::size_of::<Video>()==32);assert!(std::mem::size_of::<FrameData>()==16);assert!(std::mem::size_of::<FfiFrame>()==40);assert!(std::mem::size_of::<SsrcGroup>()==24);assert!(std::mem::size_of::<FfiSegment>()==40);assert!(std::mem::size_of::<ParticipantRequest>()==16);assert!(std::mem::size_of::<MediaState>()==5);assert!(std::mem::offset_of!(FfiFrame,frame)==24);assert!(std::mem::offset_of!(FfiSegment,channel)==28);};
type SignalCb=unsafe extern "C" fn(Instance,i64,*const u8,usize,*mut c_void);
type ConnCb=unsafe extern "C" fn(Instance,i64,Connection,*mut c_void);
type FramesCb=unsafe extern "C" fn(Instance,i64,i32,i32,*const FfiFrame,usize,*mut c_void);
type SegmentCb=unsafe extern "C" fn(Instance,i64,FfiSegment,*mut c_void);
type TimestampCb=unsafe extern "C" fn(Instance,i64,*mut c_void);
type ParticipantsCb=unsafe extern "C" fn(Instance,i64,ParticipantRequest,*mut c_void);
type EndCb=unsafe extern "C" fn(Instance,i64,i32,i32,*mut c_void);
type LogCb=unsafe extern "C" fn(LogMessage,*mut c_void);
#[derive(Clone,Copy)]struct Api{
    create:unsafe extern "C" fn()->Instance,destroy:unsafe extern "C" fn(Instance),
    p2p:unsafe extern "C" fn(Instance,i64)->i32,
    get_protocol:unsafe extern "C" fn(*mut Protocol)->i32, free_protocol:unsafe extern "C" fn(*mut Protocol),
    get_devices:unsafe extern "C" fn(*mut Devices)->i32,free_devices:unsafe extern "C" fn(*mut Devices),
    set_stream:unsafe extern "C" fn(Instance,i64,i32,Media)->i32,
    skip:unsafe extern "C" fn(Instance,i64,*const u8,usize,bool)->i32,
    connect:unsafe extern "C" fn(Instance,i64,*const Server,usize,*const *const c_char,usize,bool,*const c_char)->i32,
    send_signal:unsafe extern "C" fn(Instance,i64,*const u8,usize)->i32,
    on_signal:unsafe extern "C" fn(Instance,SignalCb,*mut c_void)->i32,
    on_conn:unsafe extern "C" fn(Instance,ConnCb,*mut c_void)->i32,
    set_log:unsafe extern "C" fn(LogCb,*mut c_void),
    mute:unsafe extern "C" fn(Instance,i64,*mut bool)->i32,unmute:unsafe extern "C" fn(Instance,i64,*mut bool)->i32,
    stop:unsafe extern "C" fn(Instance,i64)->i32,
    time:unsafe extern "C" fn(Instance,i64,i32,*mut u64)->i32,
    on_frames:unsafe extern "C" fn(Instance,FramesCb,*mut c_void)->i32,
    on_end:unsafe extern "C" fn(Instance,EndCb,*mut c_void)->i32,
    create_group:unsafe extern "C" fn(Instance,i64,*mut *mut c_char)->i32,
    free_string:unsafe extern "C" fn(*mut c_char),
    connect_group:unsafe extern "C" fn(Instance,i64,*const c_char,bool)->i32,
    presentation:unsafe extern "C" fn(Instance,i64,*mut *mut c_char)->i32,
    stop_presentation:unsafe extern "C" fn(Instance,i64)->i32,
    send_frame:unsafe extern "C" fn(Instance,i64,i32,*const u8,usize,FrameData)->i32,
    add_video:unsafe extern "C" fn(Instance,i64,i64,*const c_char,*const SsrcGroup,usize,*mut u32)->i32,
    remove_video:unsafe extern "C" fn(Instance,i64,*const c_char,*mut bool)->i32,
    get_mode:unsafe extern "C" fn(Instance,i64,*mut i32)->i32,
    state:unsafe extern "C" fn(Instance,i64,*mut MediaState)->i32,
    timestamp:unsafe extern "C" fn(Instance,i64,i64)->i32,
    segment:unsafe extern "C" fn(Instance,i64,i64,i32,i32,bool,*const u8,usize)->i32,
    on_timestamp:unsafe extern "C" fn(Instance,TimestampCb,*mut c_void)->i32,
    on_segment:unsafe extern "C" fn(Instance,SegmentCb,*mut c_void)->i32,
    on_participants:unsafe extern "C" fn(Instance,ParticipantsCb,*mut c_void)->i32,

}
static API:OnceLock<Api>=OnceLock::new();static LOAD:std::sync::Mutex<()>=std::sync::Mutex::new(());
fn api()->Result<Api,&'static str>{
    let _guard=LOAD.lock().map_err(|_|"Не удалось загрузить медиабиблиотеку звонков.")?;
    if let Some(api)=API.get(){return Ok(*api)}
    let reason="Не удалось проверить NTgCalls.dll. Для голосовых звонков нужен оригинальный DLL из комплекта Hadal.";
    let path=std::env::current_exe().map_err(|_|reason)?.with_file_name("ntgcalls.dll");let locks=crate::tgs_worker::lock_dirs(path.parent().ok_or(reason)?).ok_or(reason)?;
    let mut f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).map_err(|_|reason)?;let m=f.metadata().map_err(|_|reason)?;
    if !m.is_file()||m.len()!=SIZE.trim().parse::<u64>().map_err(|_|reason)?||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err(reason)}
    let digest=crate::tgs_worker::hash(&mut f).ok_or(reason)?.iter().map(|b|format!("{b:02x}")).collect::<String>();if digest!=HASH.trim(){return Err(reason)}
    let module=unsafe{if !GetModuleHandleW(windows_sys::core::w!("ntgcalls.dll")).is_null(){return Err(reason)}LoadLibraryExW(crate::accounts::wide(path.to_str().ok_or(reason)?).as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32)};
    if module.is_null(){return Err("Windows не смогла загрузить медиабиблиотеку звонков.")}
    macro_rules! sym {($name:literal,$ty:ty)=>{{let raw=unsafe{GetProcAddress(module,concat!($name,"\0").as_ptr())}.ok_or(reason)?;unsafe{std::mem::transmute::<unsafe extern "system" fn()->isize,$ty>(raw)}}};}
    // Pin the successfully loaded DLL for the process lifetime; no eager import.
    let api=Api{
        create:sym!("ntg_instance_create",unsafe extern "C" fn()->Instance),destroy:sym!("ntg_instance_destroy",unsafe extern "C" fn(Instance)),
        p2p:sym!("ntg_create_p2p_call",unsafe extern "C" fn(Instance,i64)->i32),get_protocol:sym!("ntg_get_protocol",unsafe extern "C" fn(*mut Protocol)->i32),free_protocol:sym!("ntg_protocol_free",unsafe extern "C" fn(*mut Protocol)),
        get_devices:sym!("ntg_get_media_devices",unsafe extern "C" fn(*mut Devices)->i32),free_devices:sym!("ntg_media_devices_free",unsafe extern "C" fn(*mut Devices)),
        set_stream:sym!("ntg_set_stream_sources",unsafe extern "C" fn(Instance,i64,i32,Media)->i32),skip:sym!("ntg_skip_exchange",unsafe extern "C" fn(Instance,i64,*const u8,usize,bool)->i32),
        connect:sym!("ntg_connect_p2p",unsafe extern "C" fn(Instance,i64,*const Server,usize,*const *const c_char,usize,bool,*const c_char)->i32),
        send_signal:sym!("ntg_send_signaling_data",unsafe extern "C" fn(Instance,i64,*const u8,usize)->i32),on_signal:sym!("ntg_on_signaling_data_callback",unsafe extern "C" fn(Instance,SignalCb,*mut c_void)->i32),on_conn:sym!("ntg_on_connection_change_callback",unsafe extern "C" fn(Instance,ConnCb,*mut c_void)->i32),set_log:sym!("ntg_set_log_callback",unsafe extern "C" fn(LogCb,*mut c_void)),
        mute:sym!("ntg_mute",unsafe extern "C" fn(Instance,i64,*mut bool)->i32),unmute:sym!("ntg_unmute",unsafe extern "C" fn(Instance,i64,*mut bool)->i32),stop:sym!("ntg_stop",unsafe extern "C" fn(Instance,i64)->i32),time:sym!("ntg_time",unsafe extern "C" fn(Instance,i64,i32,*mut u64)->i32),
        on_frames:sym!("ntg_on_frames_callback",unsafe extern "C" fn(Instance,FramesCb,*mut c_void)->i32),on_end:sym!("ntg_on_stream_end_callback",unsafe extern "C" fn(Instance,EndCb,*mut c_void)->i32),
        create_group:sym!("ntg_create_call",unsafe extern "C" fn(Instance,i64,*mut *mut c_char)->i32),free_string:sym!("ntg_string_free",unsafe extern "C" fn(*mut c_char)),connect_group:sym!("ntg_connect",unsafe extern "C" fn(Instance,i64,*const c_char,bool)->i32),presentation:sym!("ntg_init_presentation",unsafe extern "C" fn(Instance,i64,*mut *mut c_char)->i32),stop_presentation:sym!("ntg_stop_presentation",unsafe extern "C" fn(Instance,i64)->i32),send_frame:sym!("ntg_send_external_frame",unsafe extern "C" fn(Instance,i64,i32,*const u8,usize,FrameData)->i32),
        add_video:sym!("ntg_add_incoming_video",unsafe extern "C" fn(Instance,i64,i64,*const c_char,*const SsrcGroup,usize,*mut u32)->i32),remove_video:sym!("ntg_remove_incoming_video",unsafe extern "C" fn(Instance,i64,*const c_char,*mut bool)->i32),
        get_mode:sym!("ntg_get_connection_mode",unsafe extern "C" fn(Instance,i64,*mut i32)->i32),state:sym!("ntg_get_state",unsafe extern "C" fn(Instance,i64,*mut MediaState)->i32),
        timestamp:sym!("ntg_send_broadcast_timestamp",unsafe extern "C" fn(Instance,i64,i64)->i32),segment:sym!("ntg_send_broadcast_part",unsafe extern "C" fn(Instance,i64,i64,i32,i32,bool,*const u8,usize)->i32),
        on_timestamp:sym!("ntg_on_request_broadcast_timestamp_callback",unsafe extern "C" fn(Instance,TimestampCb,*mut c_void)->i32),on_segment:sym!("ntg_on_request_broadcast_part_callback",unsafe extern "C" fn(Instance,SegmentCb,*mut c_void)->i32),on_participants:sym!("ntg_on_request_participants_callback",unsafe extern "C" fn(Instance,ParticipantsCb,*mut c_void)->i32),
    };drop(f);drop(locks);let _=API.set(api);Ok(api)
}
unsafe extern "C" fn ignore_log(_:LogMessage,_:*mut c_void){} // Native engine diagnostics can contain relay credentials/candidates.
#[derive(Clone,Debug,Default,PartialEq,Eq)]pub struct DeviceInfo{pub name:String,pub meta:String}
#[derive(Clone,Debug,Default)]pub struct Catalog{pub microphones:Vec<DeviceInfo>,pub speakers:Vec<DeviceInfo>,pub cameras:Vec<DeviceInfo>}
#[derive(Clone,Debug,Default,PartialEq,Eq)]pub struct Selection{pub microphone:Option<DeviceInfo>,pub speaker:Option<DeviceInfo>,pub camera:Option<DeviceInfo>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum DeviceKind{Microphone,Speaker,Camera}
impl Selection{
 pub fn chosen(&self,kind:DeviceKind)->Option<&DeviceInfo>{match kind{DeviceKind::Microphone=>self.microphone.as_ref(),DeviceKind::Speaker=>self.speaker.as_ref(),DeviceKind::Camera=>self.camera.as_ref()}}
 fn replace(&mut self,kind:DeviceKind,value:DeviceInfo){match kind{DeviceKind::Microphone=>self.microphone=Some(value),DeviceKind::Speaker=>self.speaker=Some(value),DeviceKind::Camera=>self.camera=Some(value)}}
}
impl Catalog{
 pub fn devices(&self,kind:DeviceKind)->&[DeviceInfo]{match kind{DeviceKind::Microphone=>&self.microphones,DeviceKind::Speaker=>&self.speakers,DeviceKind::Camera=>&self.cameras}}
    pub fn select(&self,old:&Selection)->Selection{let pick=|rows:&[DeviceInfo],old:&Option<DeviceInfo>|old.as_ref().and_then(|old|rows.iter().find(|r|r.meta==old.meta)).cloned().or_else(||rows.first().cloned());Selection{microphone:pick(&self.microphones,&old.microphone),speaker:pick(&self.speakers,&old.speaker),camera:pick(&self.cameras,&old.camera)}}
    pub fn contains(&self,s:&Selection,_video:bool,group:bool)->bool{let allowed=|rows:&[DeviceInfo],s:&Option<DeviceInfo>|s.as_ref().is_some_and(|d|rows.iter().any(|r|r.meta==d.meta));allowed(&self.speakers,&s.speaker)&&(group&&s.microphone.is_none()||allowed(&self.microphones,&s.microphone))&&(s.camera.is_none()||allowed(&self.cameras,&s.camera))}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Mode{Private{outgoing:bool,video:bool},Group,Conference}
#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]pub struct FrameKey{pub local:bool,pub screen:bool,pub ssrc:i64}
#[derive(Default)]pub struct FrameStore{frames:Mutex<BTreeMap<FrameKey,(Instant,Arc<VideoFrame>)>>,camera:AtomicBool,screen:AtomicBool,screen_preview:AtomicBool}
impl FrameStore{
    pub fn snapshot(&self)->Vec<(FrameKey,Arc<VideoFrame>)>{let Ok(mut f)=self.frames.lock()else{return vec![]};let now=Instant::now();f.retain(|key,(t,_)|(!key.local||if key.screen{self.screen.load(Ordering::Acquire)&&self.screen_preview.load(Ordering::Acquire)}else{self.camera.load(Ordering::Acquire)})&&now.duration_since(*t)<Duration::from_secs(3));f.iter().map(|(key,(_,v))|(*key,v.clone())).collect()}
    fn local(&self,on:bool){self.camera.store(on,Ordering::Release);if !on{if let Ok(mut f)=self.frames.lock(){f.retain(|k,_|!k.local||k.screen);}}}
    fn local_screen(&self,on:bool){self.screen.store(on,Ordering::Release);if !on{if let Ok(mut f)=self.frames.lock(){f.retain(|k,_|!k.local||!k.screen);}}}
    pub fn preview_screen(&self,on:bool){if self.screen_preview.swap(on,Ordering::AcqRel)&&!on{if let Ok(mut f)=self.frames.lock(){f.retain(|k,_|!k.local||!k.screen);}}}
    fn put(&self,key:FrameKey,d:&FrameData,data:&[u8]){if key.local&&!(if key.screen{self.screen.load(Ordering::Acquire)&&self.screen_preview.load(Ordering::Acquire)}else{self.camera.load(Ordering::Acquire)}){return}let Ok(mut f)=self.frames.try_lock()else{return};let now=Instant::now();if f.get(&key).is_some_and(|(t,_)|now.duration_since(*t)<Duration::from_millis(67)){return}f.retain(|_,(t,_)|now.duration_since(*t)<Duration::from_secs(3));if f.len()>=9&&!f.contains_key(&key){return}if let Some(v)=calls_data::i420_to_bgra(u32::from(d.width),u32::from(d.height),d.rotation,data){f.insert(key,(now,Arc::new(v)));}}
    fn remove_ssrc(&self,ssrc:u32){if let Ok(mut f)=self.frames.lock(){f.retain(|k,_|k.local||k.ssrc!=i64::from(ssrc));}}
}
pub enum Event{Catalog(Catalog),RuntimeCatalog(u64,Catalog),DeviceChanged(u64,Selection),DeviceError(u64,&'static str),Prepared(Value),GroupPrepared(String),Signal(Vec<u8>),Connected,PlaybackStarted,Failed(&'static str),Muted(bool),Camera(bool),CameraError(&'static str),SharePrepared(u64,String),ShareActive(u64),ShareStopped(u64,Option<&'static str>),GroupMode(i32),Timestamp,Segment(Segment),Participants,VideoSources(Vec<(i64,String,u32)>)}
pub enum Command{Select(Selection),RuntimeDevices(u64),SwitchDevice(u64,DeviceKind,DeviceInfo),Connect(Ready),Signal(Vec<u8>),Mute(bool),Camera(bool),ShareStart(u64,screen::Source,Arc<AtomicBool>),ShareConnect(u64,String),ShareStop(u64),GroupConnect(String),GroupSources(Vec<VideoSource>,Vec<(i64,i32)>),Timestamp(i64),Segment(Segment,i32,Vec<u8>)}
struct Callback{peer:i64,events:mpsc::SyncSender<Event>,overflow:AtomicBool,connected:AtomicBool,presentation:AtomicI32,stopped:Arc<AtomicBool>,frames:Arc<FrameStore>}
impl Callback{fn event(&self,v:Event){if !self.stopped.load(Ordering::Acquire)&&self.events.try_send(v).is_err(){self.overflow.store(true,Ordering::Release);}}}
unsafe extern "C" fn on_signal(_:Instance,peer:i64,data:*const u8,len:usize,user:*mut c_void){if let Some(c)=user.cast::<Callback>().as_ref(){if c.peer!=peer||len>65536||data.is_null()||len==0{c.overflow.store(true,Ordering::Release);return;}c.event(Event::Signal(std::slice::from_raw_parts(data,len).to_vec()));}}
unsafe extern "C" fn on_conn(_:Instance,peer:i64,c:Connection,user:*mut c_void){if let Some(ctx)=user.cast::<Callback>().as_ref(){if ctx.peer!=peer{return}if c.kind==1{ctx.presentation.store(c.state,Ordering::Release);return}if c.kind!=0{return}match c.state{1=>{ctx.connected.store(true,Ordering::Release);ctx.event(Event::Connected);},2|3|4=>ctx.event(Event::Failed("Медиасоединение прервано.")),_=>{}}}}
unsafe extern "C" fn on_frames(_:Instance,peer:i64,mode:i32,device:i32,p:*const FfiFrame,n:usize,user:*mut c_void){let Some(c)=user.cast::<Callback>().as_ref()else{return};if c.peer!=peer||c.stopped.load(Ordering::Acquire)||!matches!(device,2|3)||!matches!(mode,0|1)||p.is_null()||n>32{return}for f in std::slice::from_raw_parts(p,n){if f.data.is_null()||f.len>4*1024*1024||f.len==0{continue}c.frames.put(FrameKey{local:mode==0,screen:device==3,ssrc:f.ssrc},&f.frame,std::slice::from_raw_parts(f.data,f.len));}}
unsafe extern "C" fn on_end(_:Instance,peer:i64,kind:i32,device:i32,user:*mut c_void){if let Some(c)=user.cast::<Callback>().as_ref(){if c.peer==peer{if kind==1&&device==2{c.frames.local(false);c.event(Event::CameraError("Камера остановлена. Проверь устройство и разрешение Windows."));}else if kind==0&&device==0{c.event(Event::Failed("Устройство записи остановлено."));}}}}
unsafe extern "C" fn on_timestamp(_:Instance,peer:i64,user:*mut c_void){if let Some(c)=user.cast::<Callback>().as_ref(){if c.peer==peer{c.event(Event::Timestamp)}}}
unsafe extern "C" fn on_segment(_:Instance,peer:i64,s:FfiSegment,user:*mut c_void){if let Some(c)=user.cast::<Callback>().as_ref(){if c.peer==peer{c.event(Event::Segment(Segment{segment:s.segment,part:s.part,limit:s.limit,timestamp:s.timestamp,quality_update:s.quality_update,channel:s.channel,quality:s.quality}))}}}
unsafe extern "C" fn on_participants(_:Instance,peer:i64,_:ParticipantRequest,user:*mut c_void){if let Some(c)=user.cast::<Callback>().as_ref(){if c.peer==peer{c.event(Event::Participants)}}}
struct Running{api:Api,handle:Instance,peer:i64}
impl Drop for Running{fn drop(&mut self){unsafe{(self.api.stop)(self.handle,self.peer);(self.api.destroy)(self.handle);}}}
fn ok(code:i32,msg:&'static str)->Result<(),&'static str>{if code==0{Ok(())}else{Err(msg)}}
unsafe fn get_text(p:*const c_char,max:usize)->Option<String>{if p.is_null(){return None}let s=CStr::from_ptr(p).to_str().ok()?;(s.len()<=max).then(||s.to_owned())}
unsafe fn get_devices(api:Api)->Result<Catalog,&'static str>{
    let mut d:Devices=std::mem::zeroed();let msg="Не удалось перечислить устройства Windows.";ok((api.get_devices)(&mut d),msg)?;
    let get=|p:*mut Device,n:usize|->Vec<DeviceInfo>{if p.is_null()||n==0||n>512{return vec![]}std::slice::from_raw_parts(p,n).iter().filter_map(|v|Some(DeviceInfo{name:get_text(v.name,512)?,meta:get_text(v.metadata,8192)?})).collect()};
    let c=Catalog{microphones:get(d.mic,d.mic_len),speakers:get(d.speaker,d.speaker_len),cameras:get(d.camera,d.camera_len)};(api.free_devices)(&mut d);Ok(c)
}
pub fn catalog()->Result<Catalog,&'static str>{unsafe{let a=api()?;(a.set_log)(ignore_log,null_mut());get_devices(a)}}
unsafe fn get_protocol(api:Api)->Result<Value,&'static str>{
    let mut p:Protocol=std::mem::zeroed();let msg="NTgCalls не вернула совместимый протокол голосовых звонков.";ok((api.get_protocol)(&mut p),msg)?;
    let protocol=(||{if p.versions.is_null()||p.len==0||p.len>64{return None};let v=std::slice::from_raw_parts(p.versions,p.len).iter().map(|x|get_text(*x,32)).collect::<Option<Vec<_>>>()?;calls_data::protocol(p.min,p.max,v,p.reflector)})();(api.free_protocol)(&mut p);protocol.ok_or(msg)
}
struct SensitiveCString(Vec<u8>);impl SensitiveCString{fn new(s:&str)->Result<Self,&'static str>{Ok(Self(CString::new(s).map_err(|_|"Неверные данные медиасервера.")?.into_bytes_with_nul()))}fn ptr(&mut self)->*mut c_char{self.0.as_mut_ptr().cast()}}impl Drop for SensitiveCString{fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
#[derive(Clone)]struct Sources{mic:Option<CString>,speaker:CString,camera:Option<CString>,mic_on:bool,cam_on:bool,screen_on:bool}
impl Sources{fn new(s:&Selection,mode:Mode)->Result<Self,&'static str>{let err="Устройство недоступно.";let input=|d:&Option<DeviceInfo>|d.as_ref().and_then(|d|CString::new(d.meta.as_str()).ok());Ok(Self{mic:input(&s.microphone),speaker:input(&s.speaker).ok_or(err)?,camera:input(&s.camera),mic_on:matches!(mode,Mode::Private{..}),cam_on:matches!(mode,Mode::Private{video:true,..})&&s.camera.is_some(),screen_on:false})}}
// NTgCalls 3.0.7 compares device input metadata when configuring a sink,
// and opens readers/writers synchronously for an initialized stream. A failed
// call may already have reconfigured part of a stream; restore ALL affected
// sources and verify the prior state before reporting a recoverable error.
fn change_device(sources:&mut Sources,selection:&mut Selection,catalog:&Catalog,kind:DeviceKind,device:&DeviceInfo,mut apply:impl FnMut(&Sources,DeviceKind)->Result<(),&'static str>,mut state:impl FnMut()->Result<MediaState,&'static str>)->Result<Result<Selection,&'static str>,&'static str>{
 let Some(device)=catalog.devices(kind).iter().find(|d|d.meta==device.meta)else{return Ok(Err("Устройство больше недоступно. Обнови список."))};
 if selection.chosen(kind).is_some_and(|d|d.meta==device.meta){return Ok(Ok(selection.clone()))}
 let input=match CString::new(device.meta.as_str()){Ok(c)=>c,Err(_)=>return Ok(Err("Неверные данные устройства."))};
 let before=state()?;let mut rollback=sources.clone();let mut next=sources.clone();
 // A muted microphone is never opened by changing a device. In private
 // calls that previously kept its reader open, close it on reconfiguration.
 if kind!=DeviceKind::Speaker&&before.muted{rollback.mic_on=false;next.mic_on=false;}
 match kind{DeviceKind::Microphone=>next.mic=Some(input),DeviceKind::Speaker=>next.speaker=input,DeviceKind::Camera=>next.camera=Some(input)};
 let must_apply=match kind{DeviceKind::Speaker=>true,DeviceKind::Microphone=>sources.mic_on||next.mic_on,DeviceKind::Camera=>sources.cam_on||sources.mic_on!=next.mic_on};
 let verify=|after:MediaState,expected:&Sources|after.muted==before.muted&&(kind==DeviceKind::Speaker||after.video_stopped==!expected.cam_on);
 let result=if must_apply{apply(&next,kind).and_then(|_|state()).and_then(|v|if verify(v,&next){Ok(())}else{Err("Устройство не подтвердило состояние медиасеанса.")})}else{state().and_then(|v|if verify(v,&next){Ok(())}else{Err("Состояние звонка изменилось.")})};
 if let Err(reason)=result{
  if must_apply{if apply(&rollback,kind).is_err(){return Err("Не удалось восстановить устройства; звонок остановлен.")}
   let restored=state()?;if !verify(restored,&rollback){return Err("Не удалось подтвердить восстановление устройств; звонок остановлен.")}}
  if must_apply{*sources=rollback;}return Ok(Err(reason));
 }
 *sources=next;selection.replace(kind,device.clone());Ok(Ok(selection.clone()))
}
fn screen_video()->Video{let empty=b"\0";Video{source:6,width:screen::WIDTH as i16,height:screen::HEIGHT as i16,fps:screen::FPS,input:empty.as_ptr().cast_mut().cast(),keep_open:true}}
fn audio(s:&CString)->Audio{Audio{source:4,rate:48000,channels:1,input:s.as_ptr().cast_mut(),keep_open:true}}
unsafe fn capture(r:&Running,s:&Sources,frames:&FrameStore)->Result<(),&'static str>{
    let mut mic=s.mic.as_ref().filter(|_|s.mic_on).map(audio);if s.mic_on&&mic.is_none(){return Err("Выбранный микрофон недоступен.")}
    let mut cam=s.camera.as_ref().filter(|_|s.cam_on).map(|c|Video{source:4,width:640,height:480,fps:24,input:c.as_ptr().cast_mut(),keep_open:true});if s.cam_on&&cam.is_none(){return Err("Выбранная камера недоступна.")}
    let mut screen=s.screen_on.then(screen_video);if !s.cam_on{frames.local(false);}if !s.screen_on{frames.local_screen(false);}let res=ok((r.api.set_stream)(r.handle,r.peer,0,Media{mic:mic.as_mut().map_or(null_mut(),|x|x),speaker:null_mut(),camera:cam.as_mut().map_or(null_mut(),|x|x),screen:screen.as_mut().map_or(null_mut(),|x|x)}),"Не удалось изменить устройства захвата.");if res.is_ok(){frames.local(s.cam_on);frames.local_screen(s.screen_on);}res
}
// A presentation is never opened until the exact local action is authorized;
// room transport waits for TDLib's actual start response and RTC connection.
struct ShareTx{serial:u64,source:screen::Source,cancel:Arc<AtomicBool>,capture:Option<screen::Capture>,presentation:bool,rtc_requested:bool,at:Instant,last_frame:Instant,sent:bool}
impl ShareTx{
 fn new(serial:u64,source:screen::Source,cancel:Arc<AtomicBool>,presentation:bool)->Self{Self{serial,source,cancel,capture:None,presentation,rtc_requested:false,at:Instant::now(),last_frame:Instant::now(),sent:false}}
 fn ready(&mut self)->Result<(),&'static str>{if self.cancel.load(Ordering::Acquire){return Err("Демонстрация отменена.")}self.capture=Some(screen::Capture::open(self.source.clone(),self.cancel.clone())?);self.last_frame=Instant::now();Ok(())}
 fn tick(&mut self,frames:&FrameStore,mut send:impl FnMut(&[u8],FrameData)->Result<(),&'static str>)->Result<bool,&'static str>{
  if self.cancel.load(Ordering::Acquire){return Err("Демонстрация остановлена.")}
  if self.capture.is_none(){if self.at.elapsed()>Duration::from_secs(30){return Err("Истекло ожидание подключения демонстрации.")}return Ok(false)}
  let Some(capture)=self.capture.as_mut()else{return Ok(false)};
  if let Some((timestamp,data))=capture.frame()?{if self.cancel.load(Ordering::Acquire){return Err("Демонстрация остановлена.")}let first=!self.sent;let d=FrameData{timestamp,rotation:0,width:screen::WIDTH,height:screen::HEIGHT};send(data,d)?;frames.put(FrameKey{local:true,screen:true,ssrc:0},&d,data);self.last_frame=Instant::now();self.sent=true;Ok(first)}
  else if !self.sent&&self.last_frame.elapsed()>Duration::from_secs(8){Err("Источник больше не передаёт кадры.")}else{Ok(false)}
 }
}
impl Drop for ShareTx{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
unsafe fn stop_share(r:&Running,s:&mut Sources,frames:&FrameStore,share:&mut Option<ShareTx>,cb:&Callback,reason:Option<&'static str>)->Result<(),&'static str>{
 let Some(tx)=share.take()else{return Ok(())};tx.cancel.store(true,Ordering::Release);let serial=tx.serial;let presentation=tx.presentation;drop(tx);s.screen_on=false;frames.local_screen(false);capture(r,s,frames)?;
 if presentation{ok((r.api.stop_presentation)(r.handle,r.peer),"Не удалось остановить медиапоток демонстрации.")?;}cb.presentation.store(0,Ordering::Release);cb.event(Event::ShareStopped(serial,reason));Ok(())
}
unsafe fn playback(r:&Running,s:&Sources)->Result<(),&'static str>{
    let mut speaker=audio(&s.speaker);let empty=b"\0";let mut camera=Video{source:6,width:0,height:0,fps:0,input:empty.as_ptr().cast_mut().cast(),keep_open:true};let mut screen=Video{source:6,width:0,height:0,fps:0,input:empty.as_ptr().cast_mut().cast(),keep_open:true};
    // Both NTgCalls GroupCall and P2PCall attach Playback/Microphone as the incoming audio track.
    ok((r.api.set_stream)(r.handle,r.peer,1,Media{mic:&mut speaker,speaker:null_mut(),camera:&mut camera,screen:&mut screen}),"Не удалось открыть устройства воспроизведения.")
}
unsafe fn connect_run(r:&Running,ready:Ready,outgoing:bool,s:&Sources,stop:&AtomicBool,frames:&FrameStore)->Result<(),&'static str>{
    if stop.load(Ordering::Acquire){return Err("Звонок отменён.")}let api=r.api;let fail="Не удалось запустить защищённое медиасоединение.";
    ok((api.skip)(r.handle,r.peer,ready.key.as_ptr(),ready.key.len(),outgoing),fail)?;if stop.load(Ordering::Acquire){return Err("Звонок отменён.")}capture(r,s,frames)?;if stop.load(Ordering::Acquire){return Err("Звонок отменён.")}playback(r,s)?;
    let mut inputs=Vec::new();for v in &ready.servers{inputs.push((SensitiveCString::new(&v.ip4)?,SensitiveCString::new(&v.ip6)?,SensitiveCString::new(&v.username)?,SensitiveCString::new(&v.password)?));}
    let ffi=ready.servers.iter().zip(inputs.iter_mut()).map(|(v,(a,b,c,d))|Server{id:v.id,ipv4:a.ptr(),ipv6:b.ptr(),port:v.port,username:if v.username.is_empty(){null_mut()}else{c.ptr()},password:if v.password.is_empty(){null_mut()}else{d.ptr()},turn:v.turn,stun:v.stun,tcp:v.tcp,tag:if v.tag.is_empty(){null_mut()}else{v.tag.as_ptr().cast_mut()},tag_len:v.tag.len()}).collect::<Vec<_>>();
    let versions=ready.versions.iter().map(|x|CString::new(x.as_str())).collect::<Result<Vec<_>,_>>().map_err(|_|fail)?;let pointers=versions.iter().map(|x|x.as_ptr()).collect::<Vec<_>>();let custom=CString::new(ready.custom.as_str()).map_err(|_|fail)?;
    if stop.load(Ordering::Acquire){return Err("Звонок отменён.")}ok((api.connect)(r.handle,r.peer,ffi.as_ptr(),ffi.len(),pointers.as_ptr(),pointers.len(),false,if ready.custom.is_empty(){null()}else{custom.as_ptr()}),fail)
}
unsafe fn update_sources(r:&Running,old:&mut BTreeMap<String,(VideoSource,u32)>,videos:Vec<VideoSource>,audio:Vec<(i64,i32)>,frames:&FrameStore)->Result<Vec<(i64,String,u32)>,&'static str>{
    let api=r.api;let fail="Не удалось обновить участников видеочата.";let wanted=videos.into_iter().take(8).map(|v|(v.endpoint.clone(),v)).collect::<BTreeMap<_,_>>();let remove=old.keys().filter(|k|wanted.get(*k)!=old.get(*k).map(|(v,_)|v)).cloned().collect::<Vec<_>>();
    for k in remove{let c=CString::new(k.as_str()).map_err(|_|fail)?;let mut out=false;let _=(api.remove_video)(r.handle,r.peer,c.as_ptr(),&mut out);if let Some((_,ssrc))=old.remove(&k){frames.remove_ssrc(ssrc)}}
    for (key,v) in wanted{if old.contains_key(&key){continue}let ep=CString::new(key.as_str()).map_err(|_|fail)?;let names=v.groups.iter().map(|(s,_)|CString::new(s.as_str())).collect::<Result<Vec<_>,_>>().map_err(|_|fail)?;let groups=v.groups.iter().zip(names.iter()).map(|((_,ids),n)|SsrcGroup{semantics:n.as_ptr().cast_mut(),ssrcs:ids.as_ptr().cast_mut(),ssrcs_len:ids.len()}).collect::<Vec<_>>();let mut result=0u32;if (api.add_video)(r.handle,r.peer,v.owner,ep.as_ptr(),groups.as_ptr(),groups.len(),&mut result)==0{old.insert(key,(v,result));}}
    // Bound group rooms mix incoming audio automatically by SSRC in upstream GroupConnection. update_audio_ssrc_mappings is exclusive to E2E ConferenceCall and must not be called on GroupCall.
    let _=audio;
    Ok(old.values().map(|(v,ssrc)|(v.owner,v.endpoint.clone(),*ssrc)).collect())
}
fn run(peer:i64,mode:Mode,stop:Arc<AtomicBool>,commands:mpsc::Receiver<Command>,events:mpsc::SyncSender<Event>,frames:Arc<FrameStore>)->Result<(),&'static str>{unsafe{
    let api=api()?;(api.set_log)(ignore_log,null_mut());if stop.load(Ordering::Acquire){return Ok(())}let catalog=get_devices(api)?;events.try_send(Event::Catalog(catalog.clone())).map_err(|_|"Звонок отменён.")?;
    let mut selection=loop{if stop.load(Ordering::Acquire){return Ok(())}match commands.recv_timeout(Duration::from_millis(50)){Ok(Command::Select(s))=>break s,Err(mpsc::RecvTimeoutError::Disconnected)=>return Ok(()),_=>{}}};if !catalog.contains(&selection,matches!(mode,Mode::Private{video:true,..}),mode==Mode::Group){return Err("Устройства изменились. Выбери их повторно.")}
    let mut sources=Sources::new(&selection,mode)?;let callback=Box::new(Callback{peer,events:events.clone(),overflow:AtomicBool::new(false),connected:AtomicBool::new(false),presentation:AtomicI32::new(0),stopped:stop.clone(),frames:frames.clone()});let raw=(api.create)();if raw.is_null(){return Err("Не удалось создать медиасеанс.")}let running=Running{api,handle:raw,peer};let ptr=(&*callback as *const Callback).cast_mut().cast();
    ok((api.on_conn)(raw,on_conn,ptr),"Ошибка обработчика звонка.")?;ok((api.on_frames)(raw,on_frames,ptr),"Ошибка обработчика кадров.")?;ok((api.on_end)(raw,on_end,ptr),"Ошибка обработчика устройств.")?;
    match mode{Mode::Private{..}=>{ok((api.on_signal)(raw,on_signal,ptr),"Ошибка обработчика сигнала звонка.")?;ok((api.p2p)(raw,peer),"Не удалось подготовить звонок.")?;let protocol=get_protocol(api)?;events.try_send(Event::Prepared(protocol)).map_err(|_|"Звонок отменён.")?;},Mode::Group=>{
        ok((api.on_timestamp)(raw,on_timestamp,ptr),"Ошибка обработчика трансляции.")?;ok((api.on_segment)(raw,on_segment,ptr),"Ошибка обработчика трансляции.")?;ok((api.on_participants)(raw,on_participants,ptr),"Ошибка обработчика участников.")?;let mut payload=null_mut();ok((api.create_group)(raw,peer,&mut payload),"Не удалось подготовить видеочат.")?;let result=get_text(payload,256*1024);if !payload.is_null(){(api.free_string)(payload);}let mut muted=false;ok((api.mute)(raw,peer,&mut muted),"Не удалось подготовить выключенный микрофон.")?;events.try_send(Event::GroupPrepared(result.ok_or("Не удалось получить данные входа в видеочат.")?)).map_err(|_|"Вход отменён.")?;
    },Mode::Conference=>return Err("Некорректный транспорт конференции.")}
    let mut mic_since:Option<Instant>=None;let mut cam_since:Option<Instant>=None;let mut playback_started=false;let mut group_mode=0;let mut old_sources=BTreeMap::new();let mut share:Option<ShareTx>=None;
    while !stop.load(Ordering::Acquire){if callback.overflow.load(Ordering::Acquire){return Err("Переполнена очередь сигналов звонка.")}
        if callback.connected.load(Ordering::Acquire){if !playback_started{let mut elapsed=0u64;if (api.time)(raw,peer,1,&mut elapsed)==0&&elapsed>0||frames.snapshot().iter().any(|(k,_)|!k.local){playback_started=true;callback.event(Event::PlaybackStarted);}}if sources.mic_on{let at=*mic_since.get_or_insert_with(Instant::now);if at.elapsed()>Duration::from_secs(12){let mut time=0;if (api.time)(raw,peer,0,&mut time)!=0||time==0{return Err("Медиасоединение установлено, но устройства захвата не передают аудиоданные.")}}}else{mic_since=None;}if sources.cam_on{let at=*cam_since.get_or_insert_with(Instant::now);if at.elapsed()>Duration::from_secs(10)&&!frames.snapshot().iter().any(|(k,_)|k.local&&!k.screen){sources.cam_on=false;capture(&running,&sources,&frames)?;callback.event(Event::CameraError("Камера не передала кадры. Проверь разрешение Windows или выбери другое устройство."));cam_since=None;}}else{cam_since=None;}}
        if let Some(tx)=share.as_mut(){
            let result=(||->Result<(),&'static str>{if tx.presentation&&matches!(callback.presentation.load(Ordering::Acquire),2|3|4){return Err("Медиасоединение демонстрации прервано.")}if tx.capture.is_none()&&tx.rtc_requested{
                match callback.presentation.load(Ordering::Acquire){1=>{sources.screen_on=true;capture(&running,&sources,&frames)?;tx.ready()?;},2|3|4=>return Err("Медиасоединение демонстрации не установлено."),_=>{}}
            }
            if tx.tick(&frames,|data,d|ok((api.send_frame)(raw,peer,3,data.as_ptr(),data.len(),d),"Не удалось передать кадр выбранного экрана."))?{callback.event(Event::ShareActive(tx.serial));}Ok(())})();
            if let Err(reason)=result{stop_share(&running,&mut sources,&frames,&mut share,&callback,Some(reason))?;}
        }
        match commands.recv_timeout(Duration::from_millis(if share.is_some(){20}else{50})){
            Ok(Command::RuntimeDevices(serial))=>{if callback.connected.load(Ordering::Acquire){match get_devices(api){Ok(c)=>callback.event(Event::RuntimeCatalog(serial,c)),Err(reason)=>callback.event(Event::DeviceError(serial,reason))}}else{callback.event(Event::DeviceError(serial,"Соединение ещё не установлено."));}},
            Ok(Command::SwitchDevice(serial,kind,device))=>{
                if !callback.connected.load(Ordering::Acquire)||(mode==Mode::Group&&group_mode!=1&&kind!=DeviceKind::Speaker){callback.event(Event::DeviceError(serial,"Устройство нельзя изменить в этом режиме."));continue}
                let c=match get_devices(api){Ok(c)=>c,Err(e)=>{callback.event(Event::DeviceError(serial,e));continue}};
                let result=change_device(&mut sources,&mut selection,&c,kind,&device,|s,k|if k==DeviceKind::Speaker{playback(&running,s)}else{if k==DeviceKind::Camera{frames.local(false);}let result=capture(&running,s,&frames);if k==DeviceKind::Camera{frames.local(false);frames.local(result.is_ok()&&s.cam_on);}result},||{let mut st:MediaState=std::mem::zeroed();ok((api.state)(raw,peer,&mut st),"Не удалось проверить состояние звонка.")?;Ok(st)})?;
                mic_since=None;cam_since=None;match result{Ok(s)=>callback.event(Event::DeviceChanged(serial,s)),Err(e)=>callback.event(Event::DeviceError(serial,e))}
            },
            Ok(Command::Connect(ready)) if matches!(mode,Mode::Private{..})=>{let Mode::Private{outgoing,..}=mode else{unreachable!()};connect_run(&running,ready,outgoing,&sources,&stop,&frames)?;},
            Ok(Command::GroupConnect(payload)) if mode==Mode::Group=>{let p=CString::new(payload).map_err(|_|"Неверный медиапараметр видеочата.")?;playback(&running,&sources)?;ok((api.connect_group)(raw,peer,p.as_ptr(),false),"Не удалось подключить медиасоединение видеочата.")?;ok((api.get_mode)(raw,peer,&mut group_mode),"Неизвестный режим видеочата.")?;callback.event(Event::GroupMode(group_mode));},
            Ok(Command::Signal(data)) if matches!(mode,Mode::Private{..})=>ok((api.send_signal)(raw,peer,data.as_ptr(),data.len()),"Ошибка сигнала звонка.")?,
            Ok(Command::Mute(want))=>{if mode==Mode::Group{if !want&&group_mode!=1{continue}if want{let mut r=false;ok((api.mute)(raw,peer,&mut r),"Не удалось отключить микрофон.")?;sources.mic_on=false;capture(&running,&sources,&frames)?;}else{sources.mic_on=true;capture(&running,&sources,&frames)?;let mut r=false;ok((api.unmute)(raw,peer,&mut r),"Не удалось включить микрофон.")?;}callback.event(Event::Muted(want));}else{let mut r=false;if !want&&!sources.mic_on{sources.mic_on=true;capture(&running,&sources,&frames)?;}let f=if want{api.mute}else{api.unmute};ok(f(raw,peer,&mut r),"Не удалось изменить состояние микрофона.")?;let mut st:MediaState=std::mem::zeroed();ok((api.state)(raw,peer,&mut st),"Не удалось проверить микрофон.")?;callback.event(Event::Muted(st.muted));}},
            Ok(Command::Camera(want))=>{if want&&share.is_some()&&matches!(mode,Mode::Private{..}){callback.event(Event::CameraError("Сначала останови демонстрацию экрана."));continue}if mode==Mode::Group&&group_mode!=1&&want{continue}if want&&sources.camera.is_none(){callback.event(Event::CameraError("Выбранная камера отключена или недоступна."));continue}sources.cam_on=want;capture(&running,&sources,&frames)?;callback.event(Event::Camera(want));},
            Ok(Command::ShareStart(serial,source,cancel))=>{
                if share.is_some()||cancel.load(Ordering::Acquire)||!source.valid()||!callback.connected.load(Ordering::Acquire)||(mode==Mode::Group&&group_mode!=1){callback.event(Event::ShareStopped(serial,Some("Демонстрация недоступна.")));continue}
                let mut tx=ShareTx::new(serial,source,cancel,mode==Mode::Group);
                if mode==Mode::Group{let mut p=null_mut();let result=(api.presentation)(raw,peer,&mut p);let payload=get_text(p,65536);if !p.is_null(){(api.free_string)(p);}if result!=0||payload.is_none(){let _=(api.stop_presentation)(raw,peer);callback.event(Event::ShareStopped(serial,Some("Не удалось подготовить демонстрацию.")));continue}callback.presentation.store(0,Ordering::Release);callback.event(Event::SharePrepared(serial,payload.unwrap()));share=Some(tx);}
                else{if sources.cam_on{sources.cam_on=false;capture(&running,&sources,&frames)?;callback.event(Event::Camera(false));}sources.screen_on=true;if capture(&running,&sources,&frames).is_err(){sources.screen_on=false;capture(&running,&sources,&frames)?;callback.event(Event::ShareStopped(serial,Some("Не удалось подготовить видеоканал демонстрации.")));continue}
                    if let Err(e)=tx.ready(){sources.screen_on=false;capture(&running,&sources,&frames)?;callback.event(Event::ShareStopped(serial,Some(e)));continue}share=Some(tx);}
            },
            Ok(Command::ShareConnect(serial,payload))=>{if let Some(tx)=share.as_mut().filter(|s|s.serial==serial&&s.presentation&&!s.rtc_requested&&!s.cancel.load(Ordering::Acquire)){
                let p=CString::new(payload.as_str()).map_err(|_|"Неверные медиапараметры демонстрации.")?;let rtc=serde_json::from_str::<Value>(&payload).is_ok_and(|j|j["transport"].is_object()&&j["stream"].is_null()&&j["rtmp"].is_null());if rtc&&(api.connect_group)(raw,peer,p.as_ptr(),true)==0{tx.rtc_requested=true;}else{stop_share(&running,&mut sources,&frames,&mut share,&callback,Some("Telegram не подключил демонстрацию."))?;}
            }},
            Ok(Command::ShareStop(serial))=>{if share.as_ref().is_some_and(|s|s.serial==serial){stop_share(&running,&mut sources,&frames,&mut share,&callback,None)?;}else{callback.event(Event::ShareStopped(serial,None));}},
            Ok(Command::GroupSources(v,a)) if mode==Mode::Group&&group_mode==1=>{let result=update_sources(&running,&mut old_sources,v,a,&frames)?;callback.event(Event::VideoSources(result));},
            Ok(Command::Timestamp(t)) if mode==Mode::Group&&group_mode>=2=>{let _=(api.timestamp)(raw,peer,t);},
            Ok(Command::Segment(s,status,data)) if mode==Mode::Group&&group_mode>=2=>{let _=(api.segment)(raw,peer,s.segment,s.part,status,s.quality_update,if data.is_empty(){null()}else{data.as_ptr()},data.len());},
            Err(mpsc::RecvTimeoutError::Disconnected)=>break,Err(mpsc::RecvTimeoutError::Timeout)=>{},_=>{}
        }
    }drop(share);frames.local(false);frames.local_screen(false);drop(running);drop(callback);Ok(())
}}
pub struct Worker{pub events:mpsc::Receiver<Event>,commands:mpsc::SyncSender<Command>,stop:Arc<AtomicBool>,thread:JoinHandle<()>,pub frames:Arc<FrameStore>,gate:Option<Arc<conference::Gate>>}
impl Worker{
    pub fn spawn(peer:i64,mode:Mode)->Option<Self>{let (tx,rx)=mpsc::sync_channel(128);let (etx,events)=mpsc::sync_channel(128);let stop=Arc::new(AtomicBool::new(false));let flag=stop.clone();let frames=Arc::new(FrameStore::default());let store=frames.clone();let gate=(mode==Mode::Conference).then(||Arc::new(conference::Gate::new()));let worker_gate=gate.clone();let thread=thread::Builder::new().name("hadal-call-media".into()).spawn(move||{let result=if let Some(gate)=worker_gate{conference::run(peer,gate,flag.clone(),rx,etx.clone(),store)}else{run(peer,mode,flag.clone(),rx,etx.clone(),store)};if let Err(msg)=result{if !flag.load(Ordering::Acquire){let _=etx.try_send(Event::Failed(msg));}}}).ok()?;Some(Self{events,commands:tx,stop,thread,frames,gate})}
    pub fn send(&self,c:Command)->bool{self.commands.try_send(c).is_ok()}
    pub fn bind_conference(&self,call:crate::network::CryptoCall,me:i64,members:BTreeSet<i64>)->bool{if let Some(gate)=&self.gate{gate.bind(call,me,members)}else{call.cancel();false}}
    pub fn conference_roster(&self,members:BTreeSet<i64>){if let Some(gate)=&self.gate{if gate.roster(members){if let Ok(mut frames)=self.frames.frames.lock(){frames.retain(|key,_|key.local);}}}}
    pub fn retire(self)->JoinHandle<()>{if let Some(gate)=&self.gate{gate.cancel();}self.stop.store(true,Ordering::Release);self.frames.local(false);self.frames.local_screen(false);drop(self.commands);drop(self.events);self.thread}
}
#[cfg(test)]mod runtime_device_tests{
 use super::*;
 fn dev(name:&str)->DeviceInfo{DeviceInfo{name:name.into(),meta:name.into()}}
 fn catalog_pair()->(Selection,Catalog){let initial=Selection{microphone:Some(dev("mic-a")),speaker:Some(dev("out-a")),camera:Some(dev("cam-a"))};let catalog=Catalog{microphones:vec![dev("mic-a"),dev("mic-b")],speakers:vec![dev("out-a"),dev("out-b")],cameras:vec![dev("cam-a"),dev("cam-b")]};(initial,catalog)}
 fn state(muted:bool,video:bool)->MediaState{MediaState{muted,video_paused:muted,video_stopped:!video,presentation_paused:false,presentation_stopped:true}}
 #[test]fn muted_change_does_not_open_microphone_and_camera_stays_off(){let (mut s,c)=catalog_pair();let mut src=Sources::new(&s,Mode::Private{outgoing:true,video:false}).unwrap();let applied=std::cell::Cell::new(0);let r=change_device(&mut src,&mut s,&c,DeviceKind::Microphone,&dev("mic-b"),|next,kind|{assert_eq!(kind,DeviceKind::Microphone);assert!(!next.mic_on&&!next.cam_on);assert_eq!(next.mic.as_ref().unwrap().to_str().unwrap(),"mic-b");applied.set(applied.get()+1);Ok(())},||Ok(state(true,false))).unwrap().unwrap();assert_eq!(applied.get(),1);assert!(!src.mic_on&&!src.cam_on);assert_eq!(r.microphone,Some(dev("mic-b")));}
 #[test]fn native_failure_rolls_back_old_device_and_selection(){let (mut s,c)=catalog_pair();let original=s.clone();let mut src=Sources::new(&s,Mode::Private{outgoing:true,video:false}).unwrap();let mut attempts=vec![];let r=change_device(&mut src,&mut s,&c,DeviceKind::Speaker,&dev("out-b"),|next,_|{let v=next.speaker.to_str().unwrap().to_owned();attempts.push(v.clone());if v=="out-b"{Err("device open failed")}else{Ok(())}},||Ok(state(false,false))).unwrap();assert!(r.is_err());assert_eq!(attempts,vec!["out-b","out-a"]);assert_eq!(s,original);assert_eq!(src.speaker.to_str().unwrap(),"out-a");}
 #[test]fn rollback_failure_is_fatal_and_stale_device_never_applied(){let (mut s,c)=catalog_pair();let mut src=Sources::new(&s,Mode::Group).unwrap();assert!(change_device(&mut src,&mut s,&c,DeviceKind::Speaker,&dev("out-b"),|_,_|Err("open failed"),||Ok(state(true,false))).is_err());let r=change_device(&mut src,&mut s,&c,DeviceKind::Speaker,&dev("not-in-catalog"),|_,_|panic!("must not apply stale device"),||panic!("no need to touch state")).unwrap();assert!(r.is_err());}
 #[test]fn camera_choice_when_disabled_is_only_a_selection(){let (mut s,c)=catalog_pair();let mut src=Sources::new(&s,Mode::Group).unwrap();let r=change_device(&mut src,&mut s,&c,DeviceKind::Camera,&dev("cam-b"),|_,_|panic!("disabled camera must not open"),||Ok(state(true,false))).unwrap().unwrap();assert!(!src.cam_on);assert_eq!(r.camera,Some(dev("cam-b")));}
}

#[cfg(test)]mod screen_frame_tests{use super::*;#[test]fn hidden_preview_drops_local_screen_only(){let f=FrameStore::default();let d=FrameData{timestamp:0,rotation:0,width:2,height:2};let screen=FrameKey{local:true,screen:true,ssrc:0};let camera=FrameKey{local:true,screen:false,ssrc:0};f.local(true);f.local_screen(true);f.preview_screen(true);f.put(screen,&d,&[80,80,80,80,128,128]);f.put(camera,&d,&[80,80,80,80,128,128]);assert_eq!(f.snapshot().len(),2);f.preview_screen(false);f.put(screen,&d,&[80,80,80,80,128,128]);assert_eq!(f.snapshot().iter().map(|(k,_)|k.screen).collect::<Vec<_>>(),vec![false]);}}
