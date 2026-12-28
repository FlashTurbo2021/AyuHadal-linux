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
    sync::{Arc,Mutex,Condvar,atomic::{AtomicBool,AtomicU64,Ordering},mpsc::{sync_channel,Receiver,SyncSender}},
    thread,time::{Duration,Instant},
};
use windows_sys::Win32::System::JobObjects::*;
pub const READY:u32=WM_APP+156;
pub const TIMER:usize=crate::timer_ids::TGS;
const TGS_FPS:u32=30;
const WEBM_FPS:u32=15;
const WEBM_CACHE_BYTES:usize=16*1024*1024;
const TGS_SOURCE_BYTES:usize=16*tgs_data::MAX_COMPRESSED;
const QUEUE:usize=6;
// Dense expanded pickers contain more than 32 small visible tiles. The
// byte budget remains the hard cap, independent of the slot count.
const MAX_ROWS:usize=96;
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
    alive:Arc<AtomicBool>,deadline:Arc<AtomicU64>,cancel_slot:Arc<Mutex<Option<Arc<AtomicBool>>>>,start:Instant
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
        let deadline=Arc::new(AtomicU64::new(0));let limit=deadline.clone();let cancel_slot=Arc::new(Mutex::new(None::<Arc<AtomicBool>>));let interrupt=cancel_slot.clone();
        let start=Instant::now();
        thread::Builder::new().name("Hadal TGS timeout".into()).spawn(move||{
            while live.load(Ordering::Acquire){
                thread::sleep(Duration::from_millis(80));
                let at=limit.load(Ordering::Acquire);
                let cancelled=interrupt.lock().ok().and_then(|v|v.as_ref().map(|t|t.load(Ordering::Acquire))).unwrap_or(false);
                if cancelled||at!=0 && start.elapsed().as_millis()as u64>=at {
                    if let Ok(mut c)=process.lock(){let _=c.kill();}
                    break;
                }
            }
        }).ok()?;
        let mut client=Self{child,_job:job,input,output,alive,deadline,cancel_slot,start};
        client.deadline(3_000);
        let mut hello=[0u8;4];
        let valid=client.output.read_exact(&mut hello).is_ok() && &hello==b"TGS1";
        client.deadline.store(0,Ordering::Release);
        valid.then_some(client)
    }
    fn deadline(&self,ms:u64){self.deadline.store(self.start.elapsed().as_millis()as u64+ms,Ordering::Release);}
    fn render(&mut self,data:&[u8],size:u16,mode:Mode,time:u32)->Option<Option<Vec<u8>>>{self.render_cancellable(data,size,mode,time,None)}
    fn render_cancellable(&mut self,data:&[u8],size:u16,mode:Mode,time:u32,cancel:Option<Arc<AtomicBool>>)->Option<Option<Vec<u8>>>{
        *self.cancel_slot.lock().ok()?=cancel;self.deadline(2_000);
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
        self.deadline.store(0,Ordering::Release);if let Ok(mut slot)=self.cancel_slot.lock(){slot.take();}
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
struct Job{serial:u64,path:String,size:u16,mode:Mode,time:u32,key:u32,queued:Instant,animate:bool,webm:bool,priority:u8,cancel:Arc<AtomicBool>}
impl Job{fn cancelled(&self)->bool{self.cancel.load(Ordering::Acquire)}}
enum ResultFrame{Pixels(Vec<u8>,Option<(usize,usize,bool)>),Failed,Skipped}
#[derive(Default)]
struct JobQueue{jobs:VecDeque<(isize,Job)>}
impl JobQueue{
    fn prune(&mut self){self.jobs.retain(|(_,j)|!j.cancelled());}
    fn promote(&mut self,serial:u64){if let Some(i)=self.jobs.iter().position(|(_,j)|j.serial==serial){if let Some((window,mut job))=self.jobs.remove(i){job.priority=3;let _=self.enqueue(window,job);}}}
    fn enqueue(&mut self,window:isize,job:Job)->bool{
        self.prune();if self.jobs.len()>=QUEUE{return false}
        // Explicit preview first, then visible first frames, then animation.
        // FIFO within a priority avoids starving a still visible tile.
        let i=self.jobs.iter().position(|(_,j)|j.priority<job.priority).unwrap_or(self.jobs.len());
        self.jobs.insert(i,(window,job));true
    }
}
// The same compressed sticker is needed on every frame. Keep a dense
// viewport of small emoji within the previous 16 full-size source budget.
#[derive(Default)]
struct TgsSources{
    entries:VecDeque<(String,Vec<u8>)>,
    bytes:usize,
}
impl TgsSources{
    fn get_or_load(&mut self,path:&str,load:impl FnOnce()->Option<Vec<u8>>)->Option<&[u8]>{
        if let Some(i)=self.entries.iter().position(|(key,_)|key==path){
            if i!=0{let hit=self.entries.remove(i)?;self.entries.push_front(hit);}
        }else{
            let data=load()?;
            if data.len()>tgs_data::MAX_COMPRESSED{return None}
            while self.entries.len()>=MAX_ROWS||self.bytes+data.len()>TGS_SOURCE_BYTES{
                self.bytes-=self.entries.pop_back()?.1.len();
            }
            self.bytes+=data.len();
            self.entries.push_front((path.to_owned(),data));
        }
        Some(&self.entries.front()?.1)
    }
}
struct Worker{
    requests:Arc<(Mutex<JobQueue>,Condvar)>,recv:Receiver<(Job,ResultFrame)>,alive:Arc<AtomicBool>,motion:Arc<AtomicBool>,
}
impl Worker{
    fn new(motion:Arc<AtomicBool>)->Option<Self>{
        let requests=Arc::new((Mutex::new(JobQueue::default()),Condvar::new()));let jobs=requests.clone();
        let (output,recv)=sync_channel(QUEUE);
        let alive=Arc::new(AtomicBool::new(true));let live=alive.clone();let play=motion.clone();
        thread::Builder::new().name("Hadal TGS renderer".into()).spawn(move||{
            let mut client:Option<Client>=None;
            let mut sources=TgsSources::default();
            let mut webm:VecDeque<(String,u16,bool,codec::WebmClip)>=VecDeque::new();
            loop{
                let (window,job)={
                    let(lock,cv)=&*jobs;let Ok(mut q)=lock.lock()else{break};
                    while q.jobs.is_empty()&&live.load(Ordering::Acquire){q=match cv.wait(q){Ok(v)=>v,Err(_)=>return};}
                    if !live.load(Ordering::Acquire){break}
                    let Some(v)=q.jobs.pop_front()else{continue};v
                };
                let cancelled=||!live.load(Ordering::Acquire)||job.cancelled()||job.animate&&!play.load(Ordering::Acquire);
                // A visible first frame may have legitimately waited behind a
                // decoder. Never expire valid previews merely by queue age.
                let result=if cancelled() || job.animate&&job.queued.elapsed()>Duration::from_millis(900){
                    ResultFrame::Skipped
                }else if job.webm{
                    let full=matches!(job.mode,Mode::Loop|Mode::Once|Mode::Result);
                    let cached=webm.iter().position(|(path,size,whole,_)|path==&job.path&&*size==job.size&&(*whole||!full)).and_then(|i|webm.remove(i));
                    let clip=cached.or_else(||pictures::local_bytes_bounded(&job.path,codec::WEBM_LIMIT as u64)
                        .and_then(|data|if cancelled(){None}else{codec::decode_webm(data,job.size,full,&cancelled)}).map(|clip|(job.path.clone(),job.size,full,clip)));
                    if let Some(clip)=clip{
                        if clip.2{webm.retain(|(path,size,whole,_)|*whole||path!=&job.path||*size!=job.size);}
                        let frame=clip.3.index(job.mode,job.time).zip(clip.3.frame(job.mode,job.time))
                            .map_or(ResultFrame::Failed,|(i,p)|ResultFrame::Pixels(p,Some((i,clip.3.frame_count(),clip.2))));
                        webm.push_front(clip);
                        while webm.len()>MAX_ROWS||webm.iter().map(|(_,_,_,c)|c.bytes()).sum::<usize>()>WEBM_CACHE_BYTES{webm.pop_back();}
                        frame
                    }else if cancelled(){ResultFrame::Skipped}else{ResultFrame::Failed}
                }else{
                    let data=sources.get_or_load(&job.path,||pictures::local_bytes_bounded(&job.path,tgs_data::MAX_COMPRESSED as u64));
                    if let Some(data)=data{
                        if cancelled(){ResultFrame::Skipped}else if tgs_data::gzip(data).is_some(){
                            if client.is_none(){client=Client::spawn();}
                            match client.as_mut().and_then(|c|c.render_cancellable(data,job.size,job.mode,job.time,Some(job.cancel.clone()))){
                                Some(Some(p))=>ResultFrame::Pixels(p,None),
                                Some(None)=>ResultFrame::Failed,
                                None=>{client=None;ResultFrame::Failed}
                            }
                        }else{ResultFrame::Failed}
                    }else{ResultFrame::Failed}
                };
                let result=if cancelled(){ResultFrame::Skipped}else{result};
                if !live.load(Ordering::Acquire)||output.send((job,result)).is_err(){break}
                if live.load(Ordering::Acquire){unsafe{PostMessageW(window as HWND,READY,0,0);}}
            }
        }).ok()?;
        Some(Self{requests,recv,alive,motion})
    }
    fn enqueue(&self,window:isize,job:Job)->bool{let(lock,cv)=&*self.requests;let Ok(mut q)=lock.lock()else{return false};if !q.enqueue(window,job){return false}cv.notify_one();true}
    fn prune(&self){if let Ok(mut q)=self.requests.0.lock(){q.prune();}}
    fn promote(&self,serial:u64){if let Ok(mut q)=self.requests.0.lock(){q.promote(serial);}}
}
impl Drop for Worker{fn drop(&mut self){self.alive.store(false,Ordering::Release);self.motion.store(false,Ordering::Release);if let Ok(mut q)=self.requests.0.lock(){q.jobs.clear();}self.requests.1.notify_one();}}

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
struct Pending{serial:u64,cancel:Arc<AtomicBool>,explicit:bool,animate:bool}
impl Drop for Pending{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
struct Row{
    path:String,size:u16,mode:Mode,instance:u64,webm:bool,bitmap:Option<Bitmap>,pending:Option<Pending>,
    last_frame:Option<u32>,displayed:Option<usize>,webm_count:Option<usize>,bad:Option<Instant>,
    clock:tgs_data::FrameClock,external:u32,animated:bool,targets:Vec<RECT>,
}
impl Row{
    fn bytes(&self)->usize{self.bitmap.as_ref().map_or(0,|b|usize::from(b.1).pow(2)*4)}
    fn fps(&self)->u32{if self.webm{WEBM_FPS}else{TGS_FPS}}
    fn desired(&self,now:Instant,motion:bool)->(Mode,u32,u32){
        let mode=if !motion&&self.mode==Mode::Loop{Mode::First}else if !motion&&self.mode==Mode::Once{Mode::Result}else{self.mode};
        if mode==Mode::Result{return(mode,u32::MAX,0)}
        // Visible first frame is cheap even for a complex WebM; only then
        // schedule full animation decoding at the true resampled cadence.
        if self.bitmap.is_none()&&self.last_frame.is_none()&&mode==Mode::Loop{return(Mode::First,0,0)}
        let elapsed=if mode==Mode::Once{self.external as u64}else{self.clock.elapsed(now)};
        let mut key=if mode==Mode::First{0}else{tgs_data::frame_key(elapsed,self.fps())};
        if let Some(n)=self.webm_count.filter(|n|*n>0){key=if mode==Mode::Loop{key%n as u32}else{key.min(n as u32-1)};}
        (mode,key,tgs_data::frame_time(key,self.fps()))
    }
}
#[derive(Default)]
pub struct Cache{
    rows:VecDeque<Row>,worker:Option<Worker>,motion:Arc<AtomicBool>,timer:Option<u32>,owner:isize,
}
impl Cache{
    pub(crate) fn bench_counts(&self)->[usize;4]{[self.rows.iter().filter(|r|r.pending.is_some()).count(),self.rows.len(),self.rows.iter().filter(|r|r.bitmap.is_some()).count(),self.rows.iter().map(Row::bytes).sum()]}
    pub unsafe fn set_motion(&mut self,hwnd:HWND,active:bool){
        let prior=self.motion.swap(active,Ordering::AcqRel);if prior!=active{
            let now=Instant::now();
            for row in &mut self.rows{
                row.clock.set_running(active&&row.animated&&!row.targets.is_empty()&&row.bitmap.is_some(),now);
                if !active&&row.pending.as_ref().is_some_and(|p|p.animate&&!p.explicit){row.pending.take();}
            }
            if let Some(w)=&self.worker{w.prune();}
        }
        if !active&&self.timer.take().is_some(){KillTimer(hwnd,TIMER);}
    }
    pub fn begin_paint(&mut self,area:RECT,dc:HDC){for row in &mut self.rows{row.targets.retain(|r|!crate::gdi::dirty_intersects(dc,area,*r));}}
    /// Reconcile after all clipped paints, not during begin_paint: a visible
    /// row can be drawn again in the very same WM_PAINT.
    pub fn end_paint(&mut self){
        let now=Instant::now();let active=self.motion.load(Ordering::Acquire);
        for row in &mut self.rows{
            row.clock.set_running(active&&row.animated&&!row.targets.is_empty()&&row.bitmap.is_some(),now);
            if row.targets.is_empty()&&row.pending.as_ref().is_some_and(|p|!p.explicit){row.pending.take();}
        }
        if let Some(w)=&self.worker{w.prune();}
        if self.owner!=0{unsafe{self.schedule(self.owner as HWND);}}
    }
    pub unsafe fn hide(&mut self,hwnd:HWND){self.worker.take();let now=Instant::now();for row in &mut self.rows{row.targets.clear();row.pending.take();row.clock.set_running(false,now);row.bitmap.take();}self.set_motion(hwnd,false);}
    pub unsafe fn tick(&mut self,hwnd:HWND,active:bool){
        self.set_motion(hwnd,active);
        // No invalidation while waiting for a decode, and no repaint simply
        // because a timer fired. The worker result is the paint source.
        if active{self.schedule(hwnd);}
    }
    fn request(&mut self,hwnd:HWND,i:usize,explicit:bool,now:Instant)->bool{
        let active=self.motion.load(Ordering::Acquire);let row=&self.rows[i];
        if row.pending.is_some()||row.bad.is_some(){return false}
        let (mode,key,time)=row.desired(now,active);
        if row.bitmap.is_some()&&row.last_frame==Some(key){return false}
        if self.worker.is_none(){self.worker=Worker::new(self.motion.clone());}
        let Some(worker)=&self.worker else{return false};
        let serial=SERIAL.fetch_add(1,Ordering::Relaxed);let cancel=Arc::new(AtomicBool::new(false));
        let animate=active&&matches!(mode,Mode::Loop|Mode::Once)&&row.bitmap.is_some();
        let priority=if explicit{3}else if row.bitmap.is_none(){2}else if !animate{1}else{0};
        let job=Job{serial,path:row.path.clone(),size:row.size,mode,time,key,queued:now,animate,webm:row.webm,priority,cancel:cancel.clone()};
        if !worker.enqueue(hwnd as isize,job){return false}
        self.rows[i].pending=Some(Pending{serial,cancel,explicit,animate});true
    }
    unsafe fn schedule(&mut self,hwnd:HWND){
        let now=Instant::now();let active=self.motion.load(Ordering::Acquire);
        let mut pending=self.rows.iter().filter(|r|r.pending.is_some()).count();
        // LRU order favors most recently touched viewport. First frames do
        // not wait behind more than two queued animation jobs.
        for initial in [true,false]{for i in 0..self.rows.len(){
            let row=&self.rows[i];if (row.bitmap.is_none())!=initial||row.targets.is_empty()||row.pending.is_some()||row.bad.is_some(){continue}
            // Once animations use their owner-supplied timestamp; only the
            // owner's paint updates it. No fabricated time on this timer.
            let (mode,key,_)=row.desired(now,active);if row.bitmap.is_some()&&row.last_frame==Some(key){continue}
            let is_animation=matches!(mode,Mode::Loop|Mode::Once)&&!initial;
            if pending>=QUEUE||is_animation&&pending>=2{continue}
            if self.request(hwnd,i,false,now){pending+=1;}
        }}
        let mut next=None::<u32>;
        if active&&pending<2{for row in &self.rows{
            if !row.animated||row.mode!=Mode::Loop||row.targets.is_empty()||row.pending.is_some()||row.bad.is_some()||row.webm_count==Some(1){continue}
            let delay=if row.last_frame!=Some(row.desired(now,active).1){15}else{tgs_data::next_frame_ms(row.clock.elapsed(now),row.fps())};
            next=Some(next.map_or(delay,|n|n.min(delay)));
        }}
        let next=next.map(|d|d.max(10));
        if next!=self.timer{
            if self.timer.take().is_some(){KillTimer(hwnd,TIMER);}
            if let Some(delay)=next{let delay=delay.max(10);if SetTimer(hwnd,TIMER,delay,None)!=0{self.timer=Some(delay);}}
        }
    }
    pub unsafe fn paint(&mut self,hwnd:HWND,dc:HDC,path:&str,rect:RECT,bg:Option<u32>,mode:Mode,instance:u64,external:u32,motion:bool,webm:bool,register:bool,explicit:bool)->bool{
        let w=rect.right-rect.left;let h=rect.bottom-rect.top;
        if w<=0||h<=0||RectVisible(dc,&rect)==0||path.is_empty(){return false}
        self.owner=hwnd as isize;
        let size=w.min(h).clamp(1,tgs_data::MAX_SIDE as i32)as u16;let now=Instant::now();
        let existing=self.rows.iter().position(|r|r.path==path&&r.size==size&&r.mode==mode&&r.instance==instance&&r.webm==webm);
        let mut row=existing.and_then(|i|self.rows.remove(i)).unwrap_or_else(||Row{path:path.into(),size,mode,instance,webm,bitmap:None,
            pending:None,last_frame:None,displayed:None,webm_count:None,bad:None,clock:Default::default(),external:0,animated:false,targets:Vec::new()});
        row.external=external;row.animated=motion&&matches!(mode,Mode::Loop|Mode::Once);if row.bad.is_some_and(|t|t.elapsed()>Duration::from_secs(30)){row.bad=None;}
        let same=|r:&RECT|r.left==rect.left&&r.top==rect.top&&r.right==rect.right&&r.bottom==rect.bottom;
        if register&&!row.targets.iter().any(same)&&row.targets.len()<32{row.targets.push(rect);}
        // Non-main-window explicit previews are not governed by the main
        // viewport's end_paint. They request an image on demand.
        let drawn=row.bitmap.as_ref().is_some_and(|bmp|bmp.draw(dc,rect,bg));
        self.rows.push_front(row);
        if explicit||!register{
            if let Some(pending)=self.rows[0].pending.as_mut(){pending.explicit=true;if let Some(w)=&self.worker{w.promote(pending.serial);}}
            else{self.request(hwnd,0,true,now);}
        }
        self.trim();drawn
    }
    fn trim(&mut self){
        let mut used=self.rows.iter().map(Row::bytes).sum::<usize>();let mut removed=false;
        while self.rows.len()>MAX_ROWS||used>MAX_BYTES{
            // Prefer an untracked LRU row. Removing a pending row cancels
            // its work via RAII; a stale result cannot attach to a new row.
            let i=self.rows.iter().rposition(|r|r.targets.is_empty()&&r.pending.as_ref().is_none_or(|p|!p.explicit)).or_else(||self.rows.iter().rposition(|r|r.pending.as_ref().is_none_or(|p|!p.explicit))).unwrap_or(self.rows.len()-1);
            if let Some(row)=self.rows.remove(i){used-=row.bytes();removed=true;}else{break}
        }
        if removed{if let Some(w)=&self.worker{w.prune();}}
    }
    pub fn failed_path(&self,path:&str)->bool{!path.is_empty()&&self.rows.iter().any(|r|r.path==path&&r.bad.is_some())}
    pub fn retry_path(&mut self,path:&str){if !path.is_empty(){for r in &mut self.rows{if r.path==path{r.bad=None;}}}}
    pub fn retry_pending(&self)->bool{self.rows.iter().any(|r|r.bad.is_some())}
    pub fn retry_due(&mut self)->bool{let mut due=false;for row in &mut self.rows{if row.bad.is_some_and(|at|at.elapsed()>=Duration::from_secs(30)){row.bad=None;due=true;}}due}
    pub unsafe fn drain(&mut self,hwnd:HWND){
        let Some(worker)=&self.worker else{return};let mut changed=Vec::<RECT>::new();
        while let Ok((job,result))=worker.recv.try_recv(){
            let Some(row)=self.rows.iter_mut().find(|r|r.pending.as_ref().is_some_and(|p|p.serial==job.serial))else{continue};
            row.pending.take();
            let mut repaint=false;
            match result{
                ResultFrame::Pixels(p,webm)=>{
                    if let Some((index,count,full))=webm{if full{row.webm_count=Some(count);}if row.displayed==Some(index)&&row.bitmap.is_some(){row.last_frame=Some(if job.mode==Mode::Result{u32::MAX}else{index as u32});continue}}
                    if let Some(b)=Bitmap::make(p,job.size){
                        row.bitmap=Some(b);row.displayed=webm.map(|(i,_,_)|i);row.last_frame=Some(if job.mode==Mode::Result{u32::MAX}else{webm.map_or(job.key,|(i,_,_)|i as u32)});row.bad=None;repaint=true;
                        row.clock.set_running(self.motion.load(Ordering::Acquire)&&row.animated&&!row.targets.is_empty(),Instant::now());
                    }else{row.bad=Some(Instant::now());repaint=true;}
                }
                ResultFrame::Failed=>{row.bad=Some(Instant::now());repaint=true;}
                ResultFrame::Skipped=>{}
            }
            if repaint{changed.extend_from_slice(&row.targets);}
        }
        // Merge overlapping visible rectangles. A result cannot cause a
        // second stale all-animated repaint while its frame is pending.
        let merged=tgs_data::coalesce(changed.into_iter().map(|r|[r.left,r.top,r.right,r.bottom]).collect());
        for [left,top,right,bottom] in merged{InvalidateRect(hwnd,&RECT{left,top,right,bottom},0);}
        self.trim();self.schedule(hwnd);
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
        let register=files.pictures.tracking();files.tgs.paint(self.hwnd,p.dc,&path,r,background,mode,instance,time,active,webm,register,explicit)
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

#[cfg(test)]
mod scheduler_tests{
 use super::*;
 #[test]fn dense_emoji_reuse_sources_within_the_byte_budget(){
    let mut sources=TgsSources::default();
    let mut reads=0;
    for _ in 0..3{for id in 0..MAX_ROWS{
        let data=sources.get_or_load(&id.to_string(),||{reads+=1;Some(vec![id as u8;4096])}).unwrap();
        assert_eq!(data[0],id as u8);
    }}
    assert_eq!(reads,MAX_ROWS);
    assert!(sources.get_or_load("0",||None).is_some());
    assert!(sources.get_or_load("new",||Some(vec![2;4096])).is_some());
    assert!(sources.get_or_load("0",||None).is_some());
    assert!(sources.get_or_load("1",||None).is_none());
    for id in 0..17{
        let data=sources.get_or_load(&format!("large-{id}"),||Some(vec![0;tgs_data::MAX_COMPRESSED]));
        assert!(data.is_some());
        assert!(sources.bytes<=TGS_SOURCE_BYTES&&sources.entries.len()<=MAX_ROWS);
    }
    assert_eq!(sources.bytes,TGS_SOURCE_BYTES);
    assert_eq!(sources.entries.len(),16);
    assert!(sources.get_or_load("large-0",||None).is_none());
 }
 fn job(serial:u64,priority:u8)->Job{Job{serial,path:format!("synthetic-{serial}"),size:64,mode:Mode::First,time:0,key:0,queued:Instant::now(),animate:priority==0,webm:true,priority,cancel:Arc::new(AtomicBool::new(false))}}
 #[test]fn fifteen_seconds_viewport_churn_prunes_stale_and_preserves_manual_preview(){
    let mut q=JobQueue::default();let explicit=job(1,3);assert!(q.enqueue(0,explicit.clone()));let mut prior=vec![];let mut enqueued=0;let mut decoded=0;
    for step in 0..150{
        // Five tiles enter the viewport every 100 ms. Simulate a slow
        // decoder that can consume only one queued request each step.
        for j in prior.drain(..){let j:Job=j;j.cancel.store(true,Ordering::Release);}q.prune();
        for n in 0..5{let j=job(10+step*5+n,2);assert!(q.enqueue(0,j.clone()));prior.push(j);enqueued+=1;}
        assert!(q.jobs.len()<=QUEUE);
        if step==0{assert_eq!(q.jobs.pop_front().unwrap().1.serial,explicit.serial);}
        else{let (_,j)=q.jobs.pop_front().unwrap();assert!(!j.cancelled());decoded+=1;}
    }
    assert_eq!(enqueued,750);assert_eq!(decoded,149);
    for j in prior{j.cancel.store(true,Ordering::Release);}q.prune();assert!(q.jobs.is_empty());
    let a=job(800,0);let b=job(801,2);let c=job(802,2);
    assert!(q.enqueue(0,a));assert!(q.enqueue(0,b));assert!(q.enqueue(0,c));q.promote(802);
    assert_eq!(q.jobs.pop_front().unwrap().1.serial,802);assert_eq!(q.jobs.pop_front().unwrap().1.serial,801);assert_eq!(q.jobs.pop_front().unwrap().1.serial,800);
 }
}

#[cfg(test)]mod hidden_pixel_tests{
 use super::*;
 #[test]fn hidden_releases_native_frame_but_keeps_logical_animation(){unsafe{
   let mut cache=Cache::default();let now=Instant::now();let mut clock=tgs_data::FrameClock::default();clock.set_running(true,now-std::time::Duration::from_millis(250));
   let r=Row{path:"synthetic".into(),size:32,mode:Mode::Loop,instance:1,webm:false,bitmap:Bitmap::make(vec![255;32*32*4],32),pending:None,last_frame:Some(6),displayed:None,webm_count:None,bad:None,clock,external:0,animated:true,targets:vec![]};assert_eq!(r.bytes(),4096);cache.rows.push_back(r);cache.hide(std::ptr::null_mut());let r=&cache.rows[0];assert_eq!(r.bytes(),0);assert_eq!(r.last_frame,Some(6));assert!(r.clock.elapsed(Instant::now())>=250);let (mode,key,_)=r.desired(Instant::now(),true);assert!(mode==Mode::Loop);assert!(key>0);assert!(cache.worker.is_none());
 }}
}
