//! Isolated memory-backed Media Foundation playback. No temporary copies,
//! URL sources, gallery/cache, shell launches or ordinary media state.
use crate::mf_lazy::{MFStartup,MFShutdown,MFCreateMFByteStreamOnStream,MFCreateSourceResolver,MFCreateTopology,MFCreateTopologyNode,MFCreateVideoRendererActivate,MFCreateAudioRendererActivate,MFCreateMediaSession,MFGetService};
use std::{ptr::{null,null_mut},slice};
use windows::{core::{Interface,PCWSTR,PROPVARIANT},Win32::{
    Foundation::{BOOL,HWND as Wnd,HGLOBAL,RECT},
    Media::MediaFoundation::*,System::{Com::{CoInitializeEx,CoUninitialize,COINIT_APARTMENTTHREADED,IStream,StructuredStorage::CreateStreamOnHGlobal}},
}};
use windows_sys::Win32::{Foundation::{HWND,GlobalFree},System::Memory::{GlobalAlloc,GlobalLock,GlobalUnlock,GMEM_MOVEABLE,GMEM_ZEROINIT}};

fn wipe(b:&mut [u8]){for x in b{unsafe{std::ptr::write_volatile(x,0)}}}
struct Memory{h:HGLOBAL,len:usize}
impl Drop for Memory{fn drop(&mut self){unsafe{let p=GlobalLock(self.h.0);if !p.is_null(){wipe(slice::from_raw_parts_mut(p.cast(),self.len));let _=GlobalUnlock(self.h.0);}let _=GlobalFree(self.h.0);}}}
impl Memory{unsafe fn from_bytes(bytes:&[u8])->Option<Self>{if bytes.is_empty(){return None}let h=GlobalAlloc(GMEM_MOVEABLE|GMEM_ZEROINIT,bytes.len());if h.is_null(){return None}let block=Self{h:HGLOBAL(h),len:bytes.len()};let p=GlobalLock(h);if p.is_null(){return None}std::ptr::copy_nonoverlapping(bytes.as_ptr(),p.cast(),bytes.len());let _=GlobalUnlock(h);Some(block)}}
struct Runtime{com:bool,mf:bool}
impl Runtime{unsafe fn new()->Option<Self>{let hr=CoInitializeEx(None,COINIT_APARTMENTTHREADED);let com=hr.is_ok();if !com&&hr.0!=0x80010106u32 as i32{return None}let mut x=Self{com,mf:false};if MFStartup(MF_VERSION,MFSTARTUP_NOSOCKET).is_err(){return None}x.mf=true;Some(x)}}
impl Drop for Runtime{fn drop(&mut self){unsafe{if self.mf{let _=MFShutdown();}if self.com{CoUninitialize();}}}}

/// These fields are all owned by exactly one secret viewer on its GUI thread.
/// Drop shuts down native decoders before wiping and releasing global memory.
pub struct Playback{
    session:Option<IMFMediaSession>,source:Option<IMFMediaSource>,stream:Option<IMFByteStream>,input:Option<IStream>,mem:Option<Memory>,runtime:Option<Runtime>,
    display:Option<IMFVideoDisplayControl>,video:bool,ready:bool,started:bool,paused:bool,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Poll{Loading,Ready,Playing,Ended,Failed}
impl Drop for Playback{fn drop(&mut self){unsafe{
    self.display.take();if let Some(s)=self.session.take(){let _=s.Stop();if s.Close().is_ok(){let start=std::time::Instant::now();while start.elapsed()<std::time::Duration::from_millis(150){if s.GetEvent(MF_EVENT_FLAG_NO_WAIT).ok().and_then(|e|e.GetType().ok())==Some(MESessionClosed.0 as u32){break}std::thread::sleep(std::time::Duration::from_millis(4));}}let _=s.Shutdown();}if let Some(s)=self.source.take(){let _=s.Shutdown();}
    if let Some(s)=self.stream.take(){let _=s.Close();}self.input.take();self.mem.take();self.runtime.take();
}}}
impl Playback{
    /// `name` is only a static extension hint to the local byte-stream
    /// resolver; it is never a user path or URL. Caller keeps HWND hidden
    /// until explicit authorized Start and holds WDA protection on its owner.
    pub unsafe fn prepare(hwnd:HWND,bytes:&[u8],name:&str,want_video:bool)->Option<Self>{
        if hwnd.is_null()||!matches!(name,"media.mp4"|"media.wav"|"media.mp3"|"media.m4a"|"media.aac"|"media.wmv"|"media.avi"){return None}
        let runtime=Runtime::new()?;
        let mut p=Self{session:None,source:None,stream:None,input:None,mem:None,runtime:Some(runtime),display:None,video:want_video,ready:false,started:false,paused:false};
        let mem=Memory::from_bytes(bytes)?;
        let input=CreateStreamOnHGlobal(mem.h,false).ok()?;p.mem=Some(mem);p.input=Some(input);
        let stream=MFCreateMFByteStreamOnStream(p.input.as_ref()?).ok()?;p.stream=Some(stream);
        let resolver=MFCreateSourceResolver().ok()?;let mut ty=MF_OBJECT_TYPE::default();let mut result=None;
        let wide=name.encode_utf16().chain([0]).collect::<Vec<_>>();
        resolver.CreateObjectFromByteStream(p.stream.as_ref()?,PCWSTR(wide.as_ptr()),MF_RESOLUTION_MEDIASOURCE.0 as u32,None,&mut ty,&mut result).ok()?;
        if ty!=MF_OBJECT_MEDIASOURCE{return None}let source:IMFMediaSource=result?.cast().ok()?;p.source=Some(source);
        let source=p.source.as_ref()?;let pres=source.CreatePresentationDescriptor().ok()?;let topology=MFCreateTopology().ok()?;
        let count=pres.GetStreamDescriptorCount().ok()?;if count==0||count>32{return None}
        let mut audio=false;let mut video=false;
        for i in 0..count{let mut sel=BOOL::default();let mut descr=None;pres.GetStreamDescriptorByIndex(i,&mut sel,&mut descr).ok()?;let d=descr?;
            let major=d.GetMediaTypeHandler().ok()?.GetMajorType().ok()?;
            let is_video=major==MFMediaType_Video;let is_audio=major==MFMediaType_Audio;
            let allowed=(is_video&&want_video&&!video)||(is_audio&&!audio);
            if !allowed{pres.DeselectStream(i).ok()?;continue}
            pres.SelectStream(i).ok()?;
            let src=MFCreateTopologyNode(MF_TOPOLOGY_SOURCESTREAM_NODE).ok()?;
            src.SetUnknown(&MF_TOPONODE_SOURCE,source).ok()?;src.SetUnknown(&MF_TOPONODE_PRESENTATION_DESCRIPTOR,&pres).ok()?;src.SetUnknown(&MF_TOPONODE_STREAM_DESCRIPTOR,&d).ok()?;
            let sink=MFCreateTopologyNode(MF_TOPOLOGY_OUTPUT_NODE).ok()?;
            let activate=if is_video{MFCreateVideoRendererActivate(Wnd(hwnd.cast())).ok()?}else{MFCreateAudioRendererActivate().ok()?};
            sink.SetObject(&activate).ok()?;sink.SetUINT32(&MF_TOPONODE_STREAMID,0).ok()?;sink.SetUINT32(&MF_TOPONODE_NOSHUTDOWN_ON_REMOVE,0).ok()?;
            topology.AddNode(&src).ok()?;topology.AddNode(&sink).ok()?;src.ConnectOutput(0,&sink,0).ok()?;
            if is_video{video=true}else{audio=true}
        }
        if (want_video&&!video)||(!want_video&&!audio){return None}
        p.session=Some(MFCreateMediaSession(None).ok()?);p.session.as_ref()?.SetTopology(0,&topology).ok()?;Some(p)
    }
    pub unsafe fn poll(&mut self)->Poll{
        let Some(s)=self.session.as_ref()else{return Poll::Failed};
        // Nonblocking on the protected viewer UI thread. Bound the queue per
        // tick so expiry/release processing cannot be starved by media events.
        for _ in 0..32{
            let e=match s.GetEvent(MF_EVENT_FLAG_NO_WAIT){Ok(e)=>e,Err(e)if e.code()==MF_E_NO_EVENTS_AVAILABLE=>break,Err(_)=>return Poll::Failed};
            if e.GetStatus().map_or(true,|x|x.is_err()){return Poll::Failed}
            let Ok(t)=e.GetType()else{return Poll::Failed};
            if t==MEError.0 as u32{return Poll::Failed}
            if t==MESessionEnded.0 as u32||t==MESessionClosed.0 as u32{return Poll::Ended}
            if t==MESessionTopologyStatus.0 as u32&&e.GetUINT32(&MF_EVENT_TOPOLOGY_STATUS).ok()==Some(MF_TOPOSTATUS_READY.0 as u32){
                self.ready=true;
                if self.video{let mut ptr=null_mut();if MFGetService(s,&MR_VIDEO_RENDER_SERVICE,&IMFVideoDisplayControl::IID,&mut ptr).is_ok()&&!ptr.is_null(){self.display=Some(IMFVideoDisplayControl::from_raw(ptr));}}
            }
        }
        if self.started{Poll::Playing}else if self.ready{Poll::Ready}else{Poll::Loading}
    }
    pub unsafe fn start(&mut self)->bool{if !self.ready||self.started{return false}let Some(s)=self.session.as_ref()else{return false};let v=PROPVARIANT::default();if s.Start(null(),&v).is_err(){return false}self.started=true;true}
    pub fn has_video(&self)->bool{self.video}
    pub unsafe fn toggle(&mut self)->bool{if !self.started{return false}let Some(s)=self.session.as_ref()else{return false};let ok=if self.paused{s.Start(null(),&PROPVARIANT::default()).is_ok()}else{s.Pause().is_ok()};if ok{self.paused=!self.paused;}ok}
    pub fn paused(&self)->bool{self.paused}
    pub unsafe fn resize(&self,w:i32,h:i32){if let Some(d)=&self.display{let _=d.SetVideoPosition(null(),&RECT{left:0,top:0,right:w.max(1),bottom:h.max(1)});}}
}
