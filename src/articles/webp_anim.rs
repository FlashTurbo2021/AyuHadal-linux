//! Native animated WebP for explicitly authorized Instant View media only.
//! Full frames come from the pinned libwebp adapter in an early-startup,
//! memory-limited subprocess. No browser, profile state, URL or media path
//! crosses the worker boundary. UI paints premultiplied BGRA, not frame 0.
use super::data::direct_data::{self as data, AnimationPlan};
use std::{
    fs::{File,OpenOptions},io::{self,Read,Write},
    os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle,process::CommandExt},
    process::{Child,Command,Stdio},ptr::null_mut, sync::{Arc,atomic::{AtomicBool,Ordering}},
    thread,time::{Duration,Instant},
};
use windows_sys::{core::w,Win32::{
    Foundation::{CloseHandle,HANDLE,RECT},Graphics::Gdi::*,
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ},
    System::{JobObjects::*,LibraryLoader::{GetModuleHandleW,GetProcAddress,LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32}},
}};
const SIZE:&str=include_str!("../../native/hadal_webp.size");
const HASH:&str=include_str!("../../native/hadal_webp.sha256");
const MAX_OUTPUT:usize=4+16+data::WEBP_MAX_FRAMES*4+data::WEBP_MAX_PIXELS*4;
const BAD:&str="Не удалось полностью декодировать WebP. Проверь файл и наличие полного комплекта Hadal.";
const CREATE_NO_WINDOW:u32=0x0800_0000;

type Info=unsafe extern "C" fn(*const u8,usize,*mut u32,usize)->i32;
type Decode=unsafe extern "C" fn(*const u8,usize,*const u32,usize,*mut u8,usize,*mut u32,usize)->i32;
struct Api{info:Info,decode:Decode,_file:File,_dirs:Vec<File>}
fn api()->Option<Api>{
    let exe=std::env::current_exe().ok()?;let dir=exe.parent()?;let dirs=crate::tgs_worker::lock_dirs(dir)?;let path=dir.join("hadal_webp.dll");
    let mut file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).ok()?;
    let meta=file.metadata().ok()?;
    if !meta.is_file()||meta.len()!=SIZE.trim().parse::<u64>().ok()?||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return None}
    let hash=crate::tgs_worker::hash(&mut file)?.iter().map(|b|format!("{b:02x}")).collect::<String>();if hash!=HASH.trim(){return None}
    let wide:Vec<_>=path.as_os_str().encode_wide().chain([0]).collect();
    unsafe{
        if !GetModuleHandleW(w!("hadal_webp.dll")).is_null(){return None}
        let module=LoadLibraryExW(wide.as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32);if module.is_null(){return None}
        let info=std::mem::transmute::<unsafe extern "system" fn()->isize,Info>(GetProcAddress(module,c"hadal_webp_info".as_ptr().cast())?);
        let decode=std::mem::transmute::<unsafe extern "system" fn()->isize,Decode>(GetProcAddress(module,c"hadal_webp_decode".as_ptr().cast())?);
        Some(Api{info,decode,_file:file,_dirs:dirs})
    }
}
fn safe_meta(meta:[u32;4],animated:bool)->Option<(usize,usize)>{
    let[w,h,n,loops]=meta.map(|x|x as usize);let edge=if animated{data::WEBP_MAX_EDGE}else{8192};
    if !(1..=edge).contains(&w)||!(1..=edge).contains(&h)||!(1..=data::WEBP_MAX_FRAMES).contains(&n)||(!animated&&n!=1)||loops>65535{return None}
    let frame=w.checked_mul(h)?.checked_mul(4)?;let all=frame.checked_mul(n)?;if all>data::WEBP_MAX_PIXELS*4{return None}Some((frame,all))
}
/// Executed before creating the normal App. One in-memory request, one
/// response; no inherited account or network work is performed here.
pub fn worker()->io::Result<()> {
    let error=||io::Error::other("webp decode failed");let api=api().ok_or_else(error)?;
    let mut bytes=Vec::new();io::stdin().lock().take(data::WEBP_MAX_FILE as u64+1).read_to_end(&mut bytes)?;
    let animated=data::webp_animation(&bytes).ok_or_else(error)?;
    let mut meta=[0u32;4];
    if unsafe{(api.info)(bytes.as_ptr(),bytes.len(),meta.as_mut_ptr(),4)}!=1{return Err(error())}
    let (_,all)=safe_meta(meta,animated).ok_or_else(error)?;
    let mut pixels=vec![0u8;all];let mut timestamps=vec![0u32;meta[2]as usize];
    if unsafe{(api.decode)(bytes.as_ptr(),bytes.len(),meta.as_ptr(),4,pixels.as_mut_ptr(),all,timestamps.as_mut_ptr(),timestamps.len())}!=1{return Err(error())}
    AnimationPlan::new(&timestamps,meta[3]).ok_or_else(error)?;
    let mut out=io::stdout().lock();out.write_all(b"AWP1")?;
    for value in meta.into_iter().chain(timestamps){out.write_all(&value.to_le_bytes())?;}
    out.write_all(&pixels)?;out.flush()
}
struct Job(HANDLE);
impl Drop for Job{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
impl Job{
    fn assign(child:&Child)->Option<Self>{unsafe{
        let handle=CreateJobObjectW(null_mut(),null_mut());if handle.is_null(){return None}let job=Self(handle);
        let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_PROCESS_MEMORY|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit=1;info.ProcessMemoryLimit=384*1024*1024;
        if SetInformationJobObject(handle,JobObjectExtendedLimitInformation,(&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()as u32)==0||AssignProcessToJobObject(handle,child.as_raw_handle()as HANDLE)==0{return None}
        Some(job)
    }}
}
pub struct Clip{pub width:i32,pub height:i32,pub animated:bool,frame_bytes:usize,start:usize,bytes:Vec<u8>,plan:AnimationPlan}
impl Clip{
    fn parse(bytes:Vec<u8>,animated:bool)->Option<Self>{
        if bytes.get(..4)!=Some(b"AWP1")||bytes.len()>MAX_OUTPUT{return None}
        let number=|at:usize|->Option<u32>{Some(u32::from_le_bytes(bytes.get(at..at+4)?.try_into().ok()?))};
        let meta=[number(4)?,number(8)?,number(12)?,number(16)?];let(frame_bytes,all)=safe_meta(meta,animated)?;
        let start=20+meta[2]as usize*4;if bytes.len()!=start+all{return None}
        let mut times=Vec::with_capacity(meta[2]as usize);for i in 0..meta[2]as usize{times.push(number(20+i*4)?);}
        let plan=AnimationPlan::new(&times,meta[3])?;
        // Defensive boundary: a premultiplied BGRA pixel cannot have a color
        // component greater than alpha. Never let malformed worker output draw.
        if bytes[start..].chunks_exact(4).any(|p|p[0]>p[3]||p[1]>p[3]||p[2]>p[3]){return None}
        Some(Self{width:meta[0]as i32,height:meta[1]as i32,animated,frame_bytes,start,bytes,plan})
    }
    fn frame(&self,index:usize)->&[u8]{let a=self.start+index*self.frame_bytes;&self.bytes[a..a+self.frame_bytes]}
}
/// The already downloaded file is ordinary user-authorized media. The child
/// receives bytes only. Cancellation/timeout kills the isolated decoder job.
pub fn decode_bytes(bytes:Vec<u8>,cancel:&AtomicBool)->Result<Arc<Clip>,String>{
    if cancel.load(Ordering::Acquire){return Err("Отменено.".into())}
    let animated=data::webp_animation(&bytes).ok_or(BAD)?;
    let exe=std::env::current_exe().map_err(|_|BAD)?;let mut command=Command::new(&exe);
    command.arg("--article-webp-worker").current_dir(exe.parent().ok_or(BAD)?).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).env_clear();
    if let Some(root)=std::env::var_os("SystemRoot"){command.env("SystemRoot",&root);command.env("WINDIR",&root);}
    let mut child=command.spawn().map_err(|_|BAD)?;let Some(job)=Job::assign(&child)else{let _=child.kill();let _=child.wait();return Err("Не удалось ограничить процесс WebP-декодера.".into())};
    let (Some(mut input),Some(output))=(child.stdin.take(),child.stdout.take())else{let _=child.kill();let _=child.wait();return Err(BAD.into())};
    let writer=thread::spawn(move||input.write_all(&bytes));
    let reader=thread::spawn(move||{let mut b=Vec::new();output.take(MAX_OUTPUT as u64+1).read_to_end(&mut b).map(|_|b)});
    let start=Instant::now();let status=loop{
        if cancel.load(Ordering::Acquire){break Err("Отменено.")}
        if start.elapsed()>Duration::from_secs(30){break Err("Декодер WebP не ответил вовремя.")}
        match child.try_wait(){Ok(Some(status))=>break if status.success(){Ok(())}else{Err(BAD)},Ok(None)=>thread::sleep(Duration::from_millis(25)),Err(_)=>break Err(BAD)}
    };
    if status.is_err(){let _=child.kill();let _=child.wait();}drop(job);
    let written=writer.join().map_err(|_|BAD)?.is_ok();let output=reader.join().map_err(|_|BAD)?.map_err(|_|BAD)?;
    status?;if !written||cancel.load(Ordering::Acquire){return Err(BAD.into())}
    Clip::parse(output,animated).map(Arc::new).ok_or_else(||BAD.into())
}

/// The UI owns one DIB, updates its pixels only on frame changes, and blits
/// premultiplied BGRA at draw time; decoding never occurs on the UI thread.
struct Surface{dc:HDC,bmp:HBITMAP,previous:HGDIOBJ,bits:*mut u8}
impl Surface{
    unsafe fn new(width:i32,height:i32)->Option<Self>{
        let dc=CreateCompatibleDC(null_mut());if dc.is_null(){return None}
        let mut info:BITMAPINFO=std::mem::zeroed();info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;info.bmiHeader.biWidth=width;info.bmiHeader.biHeight=-height;info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
        let mut bits=null_mut();let bmp=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
        if bmp.is_null()||bits.is_null(){if !bmp.is_null(){DeleteObject(bmp);}DeleteDC(dc);return None}
        let previous=SelectObject(dc,bmp);if previous.is_null()||previous as isize==-1{DeleteObject(bmp);DeleteDC(dc);return None}
        Some(Self{dc,bmp,previous,bits:bits.cast()})
    }
    unsafe fn copy(&self,frame:&[u8]){std::ptr::copy_nonoverlapping(frame.as_ptr(),self.bits,frame.len());}
}
impl Drop for Surface{fn drop(&mut self){unsafe{SelectObject(self.dc,self.previous);DeleteObject(self.bmp);DeleteDC(self.dc);}}}
pub struct Player{clip:Arc<Clip>,surface:Surface,at:usize,elapsed:Duration,running:Option<Instant>,finished:bool}
impl Player{
    pub unsafe fn new(clip:Arc<Clip>,play:bool)->Result<Self,String>{
        let surface=Surface::new(clip.width,clip.height).ok_or("Не удалось создать поверхность WebP.")?;surface.copy(clip.frame(0));
        let running=(play&&clip.animated).then(Instant::now);
        Ok(Self{clip,surface,at:0,elapsed:Duration::ZERO,running,finished:false})
    }
    fn elapsed_now(&self)->Duration{self.elapsed.saturating_add(self.running.map_or(Duration::ZERO,|start|start.elapsed()))}
    pub fn playable(&self)->bool{self.clip.animated}
    pub fn playing(&self)->bool{self.running.is_some()}
    pub fn toggle(&mut self){
        if !self.playable(){return}
        if self.playing(){self.tick();if self.playing(){self.elapsed=self.elapsed_now();self.running=None;}}
        else{if self.finished{self.elapsed=Duration::ZERO;self.finished=false;self.at=0;unsafe{self.surface.copy(self.clip.frame(0));}}self.running=Some(Instant::now());}
    }
    pub fn tick(&mut self)->bool{
        if !self.playing(){return false}
        let elapsed=self.elapsed_now();let(index,done)=self.clip.plan.frame(elapsed.as_millis().min(u128::from(u64::MAX))as u64);
        let changed=index!=self.at;if changed{self.at=index;unsafe{self.surface.copy(self.clip.frame(index));}}
        if done{self.elapsed=elapsed;self.running=None;self.finished=true;}
        changed||done
    }
    pub unsafe fn draw(&self,dc:HDC,r:RECT)->bool{
        let w=r.right-r.left;let h=r.bottom-r.top;if w<=0||h<=0{return false}
        let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        GdiAlphaBlend(dc,r.left,r.top,w,h,self.surface.dc,0,0,self.clip.width,self.clip.height,blend)!=0
    }
}
