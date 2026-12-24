//! Lazy, visible-only animated sticker cache. GPU-independent alpha blits.
//! No file/codec/process I/O on paint; a single bounded background worker owns
//! the no-UI renderer child and its timeout/memory job.
use super::*;
use crate::{media::File,tgs_data::{self,Mode}};
#[path="native_codec.rs"]
pub(crate) mod codec;
use std::{
    collections::VecDeque,
    io::{Read,Write},
    os::windows::{io::AsRawHandle,process::CommandExt},
    process::{Child,ChildStdin,ChildStdout,Command,Stdio},
    sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering},mpsc::{sync_channel,Receiver,SyncSender}},
    thread,time::{Duration,Instant},
};
use windows_sys::Win32::System::JobObjects::*;
pub const READY:u32=WM_APP+156;
pub const TIMER:usize=crate::timer_ids::TGS;
const FRAME_MS:u32=33;
const WEBM_FRAME_MS:u32=67;
const WEBM_CACHE_BYTES:usize=16*1024*1024;
const QUEUE:usize=6;
const MAX_ROWS:usize=32;
const MAX_BYTES:usize=6*1024*1024;
static SERIAL:AtomicU64=AtomicU64::new(1);

struct JobObject(isize);
impl JobObject{
    fn assign(child:&Child)->Option<Self>{unsafe{
        let h=CreateJobObjectW(null(),null());
        if h.is_null(){return None}
        let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=zeroed();
        info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE|JOB_OBJECT_LIMIT_PROCESS_MEMORY|JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit=1;
        info.ProcessMemoryLimit=160*1024*1024;
        if SetInformationJobObject(h,JobObjectExtendedLimitInformation,(&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()as u32)==0
            || AssignProcessToJobObject(h,child.as_raw_handle()as HANDLE)==0 {
            CloseHandle(h);return None
        }
        Some(Self(h as isize))
    }}
}
impl Drop for JobObject{fn drop(&mut self){unsafe{CloseHandle(self.0 as HANDLE);}}}

struct Client{
    child:Arc<Mutex<Child>>,
    _job:JobObject,
    input:ChildStdin,output:ChildStdout,
    alive:Arc<AtomicBool>,deadline:Arc<AtomicU64>,start:Instant
}
impl Client{
    fn spawn()->Option<Self>{
        const CREATE_NO_WINDOW:u32=0x0800_0000;
        let mut child=Command::new(std::env::current_exe().ok()?).arg("--tgs-worker")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW).spawn().ok()?;
        let Some(job)=JobObject::assign(&child)else{let _=child.kill();let _=child.wait();return None};
        let input=child.stdin.take()?;let output=child.stdout.take()?;
        let child=Arc::new(Mutex::new(child));let process=child.clone();
        let alive=Arc::new(AtomicBool::new(true));let live=alive.clone();
        let deadline=Arc::new(AtomicU64::new(0));let limit=deadline.clone();
        let start=Instant::now();
        thread::Builder::new().name("Hadal TGS timeout".into()).spawn(move||{
            while live.load(Ordering::Acquire){
                thread::sleep(Duration::from_millis(80));
                let at=limit.load(Ordering::Acquire);
                if at!=0 && start.elapsed().as_millis()as u64>=at {
                    if let Ok(mut c)=process.lock(){let _=c.kill();}
                    break;
                }
            }
        }).ok()?;
        let mut client=Self{child,_job:job,input,output,alive,deadline,start};
        client.deadline(3_000);
        let mut hello=[0u8;4];
        let valid=client.output.read_exact(&mut hello).is_ok() && &hello==b"TGS1";
        client.deadline.store(0,Ordering::Release);
        valid.then_some(client)
    }
    fn deadline(&self,ms:u64){self.deadline.store(self.start.elapsed().as_millis()as u64+ms,Ordering::Release);}
    fn render(&mut self,data:&[u8],size:u16,mode:Mode,time:u32)->Option<Option<Vec<u8>>>{
        self.deadline(2_000);
        let result=(||{
            let mut h=[0u8;11];h[..2].copy_from_slice(&size.to_le_bytes());h[2]=mode.code();
            h[3..7].copy_from_slice(&time.to_le_bytes());h[7..11].copy_from_slice(&(data.len()as u32).to_le_bytes());
            self.input.write_all(&h).ok()?;self.input.write_all(data).ok()?;self.input.flush().ok()?;
            let mut status=[0u8];self.output.read_exact(&mut status).ok()?;
            if status[0]==0{return Some(None)}
            if status[0]!=1{return None}
            let mut bgra=vec![0u8;usize::from(size)*usize::from(size)*4];
            self.output.read_exact(&mut bgra).ok()?;
            Some(Some(bgra))
        })();
        self.deadline.store(0,Ordering::Release);
        result
    }
}
impl Drop for Client{
    fn drop(&mut self){
        self.alive.store(false,Ordering::Release);
        if let Ok(mut child)=self.child.lock(){let _=child.kill();let _=child.wait();}
    }
}
#[derive(Clone)]
struct Job{serial:u64,path:String,size:u16,mode:Mode,time:u32,queued:Instant,animate:bool,webm:bool}
enum ResultFrame{Pixels(Vec<u8>),Failed,Skipped}
struct Worker{
    send:SyncSender<(isize,Job)>,recv:Receiver<(Job,ResultFrame)>,alive:Arc<AtomicBool>,motion:Arc<AtomicBool>,
}
impl Worker{
    fn new(motion:Arc<AtomicBool>)->Option<Self>{
        let (send,jobs)=sync_channel::<(isize,Job)>(QUEUE);
        let (output,recv)=sync_channel(QUEUE);
        let alive=Arc::new(AtomicBool::new(true));let live=alive.clone();let play=motion.clone();
        thread::Builder::new().name("Hadal TGS renderer".into()).spawn(move||{
            let mut client:Option<Client>=None;
            let mut bytes:VecDeque<(String,Vec<u8>)>=VecDeque::new();
            let mut webm:VecDeque<(String,u16,bool,codec::WebmClip)>=VecDeque::new();
            while let Ok((window,job))=jobs.recv(){
                if !live.load(Ordering::Acquire){break}
                let result=if job.queued.elapsed()>Duration::from_millis(900)
                    || job.animate&&!play.load(Ordering::Acquire){
                    ResultFrame::Skipped
                }else if job.webm{
                    let moving=play.load(Ordering::Acquire)&&matches!(job.mode,Mode::Loop|Mode::Once);
                    let full=moving||job.mode==Mode::Result;
                    let cached=webm.iter().position(|(path,size,whole,_)|path==&job.path&&*size==job.size&&(*whole||!full)).and_then(|i|webm.remove(i));
                    let clip=cached.or_else(||pictures::local_bytes_bounded(&job.path,codec::WEBM_LIMIT as u64)
                        .and_then(|data|codec::decode_webm(data,job.size,full,&||!live.load(Ordering::Acquire)||(moving&&!play.load(Ordering::Acquire)))).map(|clip|(job.path.clone(),job.size,full,clip)));
                    if let Some(clip)=clip{
                        let frame=clip.3.frame(job.mode,job.time).map_or(ResultFrame::Failed,ResultFrame::Pixels);
                        webm.push_front(clip);
                        while webm.len()>4||webm.iter().map(|(_,_,_,c)|c.bytes()).sum::<usize>()>WEBM_CACHE_BYTES{webm.pop_back();}
                        frame
                    }else if moving&&!play.load(Ordering::Acquire){ResultFrame::Skipped}else{ResultFrame::Failed}
                }else{
                    let data=if let Some(i)=bytes.iter().position(|(p,_)|p==&job.path){bytes.remove(i)}
                    else{pictures::local_bytes_bounded(&job.path,tgs_data::MAX_COMPRESSED as u64)
                        .map(|b|(job.path.clone(),b))};
                    if let Some(data)=data{
                        let valid=tgs_data::gzip(&data.1).is_some();
                        let result=if valid {
                            if client.is_none(){client=Client::spawn();}
                            match client.as_mut().and_then(|c|c.render(&data.1,job.size,job.mode,job.time)){
                                Some(Some(p))=>ResultFrame::Pixels(p),
                                Some(None)=>ResultFrame::Failed,
                                None=>{client=None;ResultFrame::Failed}
                            }
                        }else{ResultFrame::Failed};
                        bytes.push_front(data);while bytes.len()>8{bytes.pop_back();}
                        result
                    }else{ResultFrame::Failed}
                };
                if !live.load(Ordering::Acquire)||output.send((job,result)).is_err(){break}
                if live.load(Ordering::Acquire){unsafe{PostMessageW(window as HWND,READY,0,0);}}
            }
        }).ok()?;
        Some(Self{send,recv,alive,motion})
    }
}
impl Drop for Worker{fn drop(&mut self){self.alive.store(false,Ordering::Release);self.motion.store(false,Ordering::Release);}}

struct Bitmap(HBITMAP,u16);
impl Drop for Bitmap{fn drop(&mut self){unsafe{DeleteObject(self.0);}}}
impl Bitmap{
    unsafe fn make(bytes:Vec<u8>,size:u16)->Option<Self>{
        let n=usize::from(size);
        if bytes.len()!=n*n*4||n==0||n>tgs_data::MAX_SIDE{return None}
        let mut info:BITMAPINFO=zeroed();
        info.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;
        info.bmiHeader.biWidth=i32::from(size);info.bmiHeader.biHeight=-i32::from(size);
        info.bmiHeader.biPlanes=1;info.bmiHeader.biBitCount=32;info.bmiHeader.biCompression=BI_RGB;
        let mut bits=null_mut();
        let bmp=CreateDIBSection(null_mut(),&info,DIB_RGB_COLORS,&mut bits,null_mut(),0);
        if bmp.is_null()||bits.is_null(){if !bmp.is_null(){DeleteObject(bmp);}return None}
        std::ptr::copy_nonoverlapping(bytes.as_ptr(),bits.cast(),bytes.len());Some(Self(bmp,size))
    }
    unsafe fn draw(&self,dc:HDC,rect:RECT,bg:Option<u32>)->bool{
        let w=rect.right-rect.left;let h=rect.bottom-rect.top;let side=w.min(h);
        if side<=0{return false}
        let mem=CreateCompatibleDC(dc);if mem.is_null(){return false}
        let Some(tinted)=crate::emoji_tint::bitmap(self.0,u32::from(self.1),u32::from(self.1))else{DeleteDC(mem);return false};let old=SelectObject(mem,tinted.0);
        if old.is_null(){DeleteDC(mem);return false}
        if let Some(color)=bg{SetDCBrushColor(dc,rgb(color));FillRect(dc,&rect,GetStockObject(DC_BRUSH));}
        let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        let n=i32::from(self.1);
        let ok=GdiAlphaBlend(dc,rect.left+(w-side)/2,rect.top+(h-side)/2,side,side,mem,0,0,n,n,blend)!=0;
        SelectObject(mem,old);DeleteDC(mem);ok
    }
}
struct Row{
    path:String,size:u16,mode:Mode,instance:u64,webm:bool,bitmap:Option<Bitmap>,pending:Option<u64>,
    last_frame:Option<u32>,bad:Option<Instant>,seen:Instant,elapsed:u32,
    animated:bool,targets:Vec<RECT>,
}
impl Row{
    fn bytes(&self)->usize{self.bitmap.as_ref().map_or(0,|b|usize::from(b.1).pow(2)*4)}
}
#[derive(Default)]
pub struct Cache{
    rows:VecDeque<Row>,worker:Option<Worker>,motion:Arc<AtomicBool>,timer:bool,
}
impl Cache{
    pub unsafe fn set_motion(&mut self,hwnd:HWND,active:bool){
        self.motion.store(active,Ordering::Release);
        if !active && self.timer{KillTimer(hwnd,TIMER);self.timer=false;}
    }
    pub fn begin_paint(&mut self,area:RECT){for row in &mut self.rows{row.targets.retain(|r|!tgs_data::intersects([r.left,r.top,r.right,r.bottom],[area.left,area.top,area.right,area.bottom]));}}
    pub unsafe fn hide(&mut self,hwnd:HWND){self.worker.take();for row in &mut self.rows{row.targets.clear();row.pending=None;}self.set_motion(hwnd,false);}
    pub unsafe fn tick(&mut self,hwnd:HWND,active:bool){
        self.set_motion(hwnd,active);if !active{return}let mut visible=false;
        for row in &mut self.rows{if row.animated&&row.bad.is_none(){for rect in &row.targets{InvalidateRect(hwnd,rect,0);visible=true;}}}
        if !visible&&self.timer{KillTimer(hwnd,TIMER);self.timer=false;}
    }
    pub unsafe fn paint(&mut self,hwnd:HWND,dc:HDC,path:&str,rect:RECT,bg:Option<u32>,mode:Mode,instance:u64,external:u32,motion:bool,webm:bool,register:bool)->bool{
        let w=rect.right-rect.left;let h=rect.bottom-rect.top;
        if w<=0||h<=0||RectVisible(dc,&rect)==0||path.is_empty(){return false}
        let size=w.min(h).clamp(1,tgs_data::MAX_SIDE as i32)as u16;
        // The same square decode can be reused by cells with equal physical size.
        let now=Instant::now();
        let existing=self.rows.iter().position(|r|r.path==path&&r.size==size&&r.mode==mode&&r.instance==instance&&r.webm==webm);
        let mut row=existing.and_then(|i|self.rows.remove(i)).unwrap_or_else(||Row{path:path.into(),size,mode,instance,webm,bitmap:None,
            pending:None,last_frame:None,bad:None,seen:now,elapsed:0,animated:false,targets:Vec::new()});
        let since=now.duration_since(row.seen);
        let animate=motion&&matches!(mode,Mode::Loop|Mode::Once);
        if mode==Mode::Once{row.elapsed=external;}else if animate{row.elapsed=row.elapsed.wrapping_add(since.as_millis().min(250)as u32);}
        row.seen=now;row.animated=animate;if row.bad.is_some_and(|t|t.elapsed()>Duration::from_secs(30)){row.bad=None;}
        let same=|r:&RECT|r.left==rect.left&&r.top==rect.top&&r.right==rect.right&&r.bottom==rect.bottom;
        if register&&!row.targets.iter().any(same)&&row.targets.len()<32{row.targets.push(rect);}
        let effective=if !motion&&mode==Mode::Loop{Mode::First}
            else if !motion&&mode==Mode::Once{Mode::Result}else{mode};
        let step=if webm{WEBM_FRAME_MS}else{FRAME_MS};
        let time=if matches!(effective,Mode::First|Mode::Result){0}else{row.elapsed/step*step};
        let frame_key=if effective==Mode::Result{u32::MAX}else{time};
        let pending_count=self.rows.iter().filter(|r|r.pending.is_some()).count();
        let static_needed=row.bitmap.is_none();
        if row.pending.is_none()&&row.bad.is_none()&&row.last_frame!=Some(frame_key)
            && pending_count<QUEUE && (static_needed||!animate||pending_count<2){
            if self.worker.is_none(){self.worker=Worker::new(self.motion.clone());}
            if let Some(worker)=&self.worker{
                let serial=SERIAL.fetch_add(1,Ordering::Relaxed);
                let job=Job{serial,path:path.into(),size,mode:effective,time,queued:now,animate:animate&&!static_needed,webm};
                if worker.send.try_send((hwnd as isize,job)).is_ok(){row.pending=Some(serial);}
            }
        }
        let drawn=row.bitmap.as_ref().is_some_and(|bmp|bmp.draw(dc,rect,bg));
        if animate && row.bad.is_none() && !self.timer{
            if SetTimer(hwnd,TIMER,FRAME_MS,None)!=0{self.timer=true;}
        }
        self.rows.push_front(row);
        self.trim();drawn
    }
    fn trim(&mut self){
        let mut used=self.rows.iter().map(Row::bytes).sum::<usize>();
        while self.rows.len()>MAX_ROWS||used>MAX_BYTES{
            if let Some(row)=self.rows.pop_back(){used-=row.bytes();}else{break}
        }
    }
    pub fn retry_pending(&self)->bool{self.rows.iter().any(|r|r.bad.is_some())}
    pub fn retry_due(&mut self)->bool{let mut due=false;for row in &mut self.rows{if row.bad.is_some_and(|at|at.elapsed()>=Duration::from_secs(30)){row.bad=None;due=true;}}due}
    pub unsafe fn drain(&mut self,hwnd:HWND){
        let Some(worker)=&self.worker else{return};
        while let Ok((job,result))=worker.recv.try_recv(){
            let Some(row)=self.rows.iter_mut().find(|r|r.pending==Some(job.serial))else{continue};
            row.pending=None;
            match result{
                ResultFrame::Pixels(p)=>{
                    if let Some(b)=Bitmap::make(p,job.size){
                        row.bitmap=Some(b);row.last_frame=Some(if job.mode==Mode::Result{u32::MAX}else{job.time});row.bad=None;
                    }else{row.bad=Some(Instant::now());}
                }
                ResultFrame::Failed=>row.bad=Some(Instant::now()),
                ResultFrame::Skipped=>{}
            }
            for r in &row.targets{InvalidateRect(hwnd,r,0);}
        }
        for row in self.rows.iter().filter(|r|r.bitmap.is_none()&&r.pending.is_none()&&r.bad.is_none()){for r in &row.targets{InvalidateRect(hwnd,r,0);}}
        self.trim();
    }
}

impl App{
    fn tgs_motion(&self)->bool{unsafe{!self.locked.get()&&!self.contact_is_open()&&self.preferences.get().effective_thumbnails()&&crate::visual_system::motion_enabled(self.preferences.get().effective_motion())&&self.active.get()&&IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0&&!self.panel.open()}}
    pub unsafe fn sync_tgs(&self){
        let active=self.tgs_motion();
        if let Ok(mut files)=self.files.try_borrow_mut(){if self.locked.get()||IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{files.tgs.hide(self.hwnd)}else{files.tgs.set_motion(self.hwnd,active);}}
    }
    pub unsafe fn tgs_tick(&self){
        let active=self.tgs_motion();
        self.files.borrow_mut().tgs.tick(self.hwnd,active);
    }
    pub unsafe fn tgs_ready(&self){
        self.files.borrow_mut().tgs.drain(self.hwnd);
        if self.files.borrow().tgs.retry_pending(){SetTimer(self.hwnd,transfers::RETRY_TIMER,2000,None);}
    }
    pub unsafe fn tgs_preview(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,play:bool)->bool{
        self.render_tgs(p,file,rect,background,if play{Mode::Loop}else{Mode::First},0,0,false)
    }
    pub unsafe fn tgs_result(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>)->bool{
        self.render_tgs(p,file,rect,background,Mode::Result,0,0,false)
    }
    pub unsafe fn tgs_once(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,elapsed_ms:u32,instance:u64)->bool{
        self.render_tgs(p,file,rect,background,Mode::Once,instance,elapsed_ms.min(tgs_data::MAX_TIME_MS),false)
    }
    pub unsafe fn webm_preview(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,play:bool)->bool{
        self.render_tgs(p,file,rect,background,if play{Mode::Loop}else{Mode::First},0,0,true)
    }
    pub unsafe fn webm_result(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>)->bool{
        self.render_tgs(p,file,rect,background,Mode::Result,0,0,true)
    }
    pub unsafe fn webm_once(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,elapsed_ms:u32,instance:u64)->bool{
        self.render_tgs(p,file,rect,background,Mode::Once,instance,elapsed_ms.min(tgs_data::MAX_TIME_MS),true)
    }
    pub unsafe fn popup_tgs(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,webm:bool)->bool{
        self.render_tgs_impl(p,file,rect,background,Mode::First,0,0,webm,true)
    }
    unsafe fn render_tgs(&self,p:&Pen,file:&File,rect:[i32;4],background:Option<u32>,mode:Mode,instance:u64,time:u32,webm:bool)->bool{self.render_tgs_impl(p,file,rect,background,mode,instance,time,webm,false)}
    unsafe fn render_tgs_impl(&self,p:&Pen,file:&File,[x,y,w,h]:[i32;4],background:Option<u32>,mode:Mode,instance:u64,time:u32,webm:bool,explicit:bool)->bool{
        if self.locked.get()||!explicit&&!self.preferences.get().effective_thumbnails()||w<1||h<1{return false}
        let r=p.g.rect(x,y,w,h);if RectVisible(p.dc,&r)==0{return false}
        let active=self.tgs_motion();
        let mut files=self.files.borrow_mut();
        let f=files.latest(file).clone();
        if files.secret_excluded(f.id){return false}files.track_file(f.id,r);
        if f.path.is_empty(){
            // Never queue a heavy or unknown size animated download from paint.
            // TDLib metadata is bounded again on the worker after completion.
            let limit=if webm{codec::WEBM_LIMIT}else{tgs_data::MAX_COMPRESSED};
            let (id,small)= (f.id, f.size>=0&&f.size<=limit as i64);
            if small&&id>0{drop(files);if explicit{self.popup_animated_download(file,limit);}else{self.animated_download(file,limit);}}
            return false;
        }
        let path=f.path.clone();
        files.tgs.set_motion(self.hwnd,active);
        let register=files.pictures.tracking();files.tgs.paint(self.hwnd,p.dc,&path,r,background,mode,instance,time,active,webm,register)
    }
}

/// Separate one-view renderer for secret-chat TGS. A fresh process and bounded
/// message channel are owned by this view only; never use Cache/Worker above.
pub(crate) struct SecretTgs{
    input:SyncSender<u32>,output:Receiver<Option<codec::SecretBytes>>,alive:Arc<AtomicBool>,frame:Option<codec::SecretBytes>,pending:bool,failed:bool,
}
impl Drop for SecretTgs{fn drop(&mut self){self.alive.store(false,Ordering::Release);}}
impl SecretTgs{
    pub(crate) fn new(mut path:String,webm:bool)->Option<Self>{
        let (input,requests)=sync_channel::<u32>(1);let (results,output)=sync_channel(1);let alive=Arc::new(AtomicBool::new(true));let live=alive.clone();
        thread::Builder::new().name("Hadal isolated protected TGS".into()).spawn(move||{
            let data=codec::secret_bytes(&path,if webm{codec::WEBM_LIMIT as u64}else{tgs_data::MAX_COMPRESSED as u64});crate::config::wipe(&mut path);
            let Some(mut data)=data else{let _=results.send(None);return};
            let mut client=if webm{None}else{Client::spawn()};
            let clip=if webm&&data.0.starts_with(&[0x1a,0x45,0xdf,0xa3]){codec::decode_webm(std::mem::take(&mut data.0),192,true,&||!live.load(Ordering::Acquire))}else{None};
            if webm&&clip.is_none()||!webm&&client.is_none(){let _=results.send(None);return}
            // Closing a view drops its channels and signals the worker. The
            // private child is killed on Drop, with no reusable model cache.
            while live.load(Ordering::Acquire){match requests.recv_timeout(Duration::from_millis(50)){
                Ok(time)=>{let frame=if let Some(c)=&clip{c.frame(Mode::Loop,time)}else{client.as_mut().and_then(|c|c.render(&data.0,192,Mode::Loop,time)).flatten()}.map(codec::SecretBytes);let failed=frame.is_none();if !live.load(Ordering::Acquire)||results.send(frame).is_err()||failed{break}},
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>{},Err(_)=>break
            }}
        }).ok()?;
        let mut p=Self{input,output,alive,frame:None,pending:false,failed:false};p.request(0);Some(p)
    }
    fn request(&mut self,time:u32){if !self.pending&&!self.failed{match self.input.try_send(time){Ok(())=>self.pending=true,Err(std::sync::mpsc::TrySendError::Disconnected(_))=>self.failed=true,_=>{}}}}
    pub(crate) fn tick(&mut self,time:Option<u32>)->bool{let mut changed=false;match self.output.try_recv(){Ok(Some(x))=>{self.frame=Some(x);self.pending=false;changed=true},Ok(None)|Err(std::sync::mpsc::TryRecvError::Disconnected)=>self.failed=true,_=>{}}if let Some(ms)=time{self.request(ms);}changed}
    pub(crate) fn ready(&self)->bool{self.frame.is_some()&&!self.failed}
    pub(crate) fn failed(&self)->bool{self.failed}
    pub(crate) unsafe fn paint(&self,dc:HDC,r:RECT){let Some(frame)=&self.frame else{return};let size=192i32;if frame.0.len()!=size as usize*size as usize*4{return}
        let mut bmi:BITMAPINFO=zeroed();bmi.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>()as u32;bmi.bmiHeader.biWidth=size;bmi.bmiHeader.biHeight=-size;bmi.bmiHeader.biPlanes=1;bmi.bmiHeader.biBitCount=32;bmi.bmiHeader.biCompression=BI_RGB;
        let mut ptr=null_mut();let bmp=CreateDIBSection(dc,&bmi,DIB_RGB_COLORS,&mut ptr,null_mut(),0);if bmp.is_null()||ptr.is_null(){if !bmp.is_null(){DeleteObject(bmp);}return}
        std::ptr::copy_nonoverlapping(frame.0.as_ptr(),ptr.cast(),frame.0.len());let mem=CreateCompatibleDC(dc);if !mem.is_null(){let old=SelectObject(mem,bmp);let side=(r.right-r.left).min(r.bottom-r.top).max(1);let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};GdiAlphaBlend(dc,r.left+(r.right-r.left-side)/2,r.top+(r.bottom-r.top-side)/2,side,side,mem,0,0,size,size,blend);SelectObject(mem,old);DeleteDC(mem);}
        for b in std::slice::from_raw_parts_mut(ptr.cast::<u8>(),frame.0.len()){std::ptr::write_volatile(b,0);}DeleteObject(bmp);
    }
}
