//! Visible thumbnails only. TDLib owns downloads and its on-disk cache.
use super::*;
use crate::{
    dialogs::Message,
    media::{self, Attachment, File},
};
use serde_json::{Value,json};
use crate::autoload_data::{self,Kind as AutoKind};
use crate::transfer_data::{Row as TransferRow,Phase};
use std::sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering}};
static TRANSFER_SERIAL:AtomicU64=AtomicU64::new(1);
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::Receiver,
};
mod gallery_save;
mod queue;
mod restart;
mod clipboard;
use clipboard::ClipboardJob;
pub const SAVED: u32 = WM_APP + 143;
pub const RETRY_TIMER:usize=crate::timer_ids::RETRY;
use std::time::{Instant,Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    View,
    Listen,
    Save,
    Copy,
    Fetch,
    Preview,
}
impl Goal{fn key(self)->&'static str{match self{Self::View=>"view",Self::Listen=>"listen",Self::Save=>"save",Self::Copy=>"copy",Self::Fetch=>"fetch",Self::Preview=>"preview"}}}
#[derive(Clone)]
struct AutoJob{kind:AutoKind,profile:String,chat:i64,limit:u64,expected:u64,explicit:bool,picker_generation:Option<u64>}
fn limited_request(id:i64,priority:i32,limit:u64)->Value{
    let mut v=media::download(id,priority);
    v["limit"]=json!(limit);v["@extra"]["op"]=json!("autoload");v
}
fn policy_cancel(id:i64)->Value{let mut v=media::cancel(id);v["@extra"]["op"]=json!("autoload_cancel");v}
#[derive(Clone)]
struct Waiting {
    chat: i64,
    id: i64,
    goal: Goal,
    initiated:bool,
    clipboard_sequence: u32,
    key:u64,
    neutral:bool,
    created:i64,
    meta:Option<TransferRow>,
    since:Instant,
}
struct CopyJob{rx:Receiver<std::io::Result<PreparedSave>>,chat:i64,message:i64,file:i64,revision:u64,profile:String,key:u64,neutral:bool,created:i64,total:u64,meta:Option<TransferRow>,cancel:Arc<AtomicBool>,progress:Arc<AtomicU64>}
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum ManagerAction{Retry,Folder,Open,Preview,CopyPath,CheckLocal}
struct ManagerRequest{row:TransferRow,action:ManagerAction,scope:(String,i64),started:Instant}
struct FileTooltip{window:HWND,owner:HWND,key:(i64,i64),text:Vec<u16>}
impl FileTooltip{
    unsafe fn info(&mut self)->windows_sys::Win32::UI::Controls::TTTOOLINFOW{
        use windows_sys::Win32::UI::Controls::*;
        let mut i:TTTOOLINFOW=std::mem::zeroed();i.cbSize=std::mem::size_of::<TTTOOLINFOW>()as u32;
        i.hwnd=self.owner;i.uId=1;i.uFlags=TTF_TRACK|TTF_ABSOLUTE;i.lpszText=self.text.as_mut_ptr();i
    }
    unsafe fn open(owner:HWND,key:(i64,i64),label:&str)->Option<Self>{
        use windows_sys::Win32::UI::Controls::*;
        let init=INITCOMMONCONTROLSEX{dwSize:std::mem::size_of::<INITCOMMONCONTROLSEX>()as u32,dwICC:ICC_WIN95_CLASSES};InitCommonControlsEx(&init);
        let window=CreateWindowExW(WS_EX_TOPMOST|WS_EX_NOACTIVATE,w!("tooltips_class32"),null(),WS_POPUP|TTS_NOPREFIX|TTS_NOANIMATE,0,0,0,0,owner,null_mut(),GetModuleHandleW(null()),null());
        if window.is_null(){return None}
        let mut tip=Self{window,owner,key,text:accounts::wide(label)};let info=tip.info();
        if SendMessageW(window,TTM_ADDTOOLW,0,&info as *const _ as isize)==0{return None}
        SendMessageW(window,TTM_SETMAXTIPWIDTH,0,480);Some(tip)
    }
    unsafe fn show(&mut self){use windows_sys::Win32::UI::Controls::*;let mut pt:POINT=std::mem::zeroed();if GetCursorPos(&mut pt)==0{return}let x=pt.x.clamp(i16::MIN as i32,i16::MAX as i32);let y=(pt.y+24).clamp(i16::MIN as i32,i16::MAX as i32);let packed=((x as i16 as u16 as u32)|((y as i16 as u16 as u32)<<16))as isize;
        SendMessageW(self.window,TTM_TRACKPOSITION,0,packed);let info=self.info();SendMessageW(self.window,TTM_TRACKACTIVATE,1,&info as *const _ as isize);
    }
}
impl Drop for FileTooltip{fn drop(&mut self){unsafe{if !self.window.is_null(){DestroyWindow(self.window);}}}}
#[derive(Default)]
pub struct Files {
    pub autoload:crate::autoload::State,
    autos:HashMap<i64,AutoJob>,
    pub speech:crate::speech_ui::State,
    pub pictures: pictures::Cache,
    pub tgs: crate::tgs::Cache,
    file_targets:Vec<(i64,RECT)>,
    current: HashMap<i64, File>,
    // Recency is touched on updates and visible painting, independently of
    // download interests. Evicted completed entries retain IDs only, never paths.
    current_seen: HashMap<i64,Instant>,
    evicted_complete: HashMap<i64,Instant>,
    refresh_file: HashMap<i64,(Instant,String,i64)>,
    secret_ids:std::collections::BTreeSet<i64>,
    queued: HashMap<i64,Instant>,
    visible: HashMap<i64,(Instant,Instant,i64)>,
    retry: HashMap<i64,(Instant,u8,bool)>,
    paused: HashSet<i64>,
    manual: HashMap<i64, Waiting>,
    backlog: std::collections::VecDeque<(i64, Waiting)>,
    backlog_probe: Option<(u64, u64, Instant)>,
    manual_ack:HashSet<i64>,
    copies: Vec<CopyJob>,
    clipboard:Option<ClipboardJob>,
    tooltip:Option<FileTooltip>,
    cancel_pending:HashMap<i64,(Option<TransferRow>,Instant,u64)>,
    manager_timeout:bool,
    playback: Option<restart::Playback>,
    local_check: Option<restart::LocalCheck>,
    manager_requests:HashMap<u64,ManagerRequest>,
    revoked:HashMap<(i64,i64),u64>,
    revoke_serial:u64,
    revoke_epoch:u64,
    ready: Vec<(Waiting, i64, String)>,
    verifying: HashMap<u64, (Waiting, i64, String)>,
    serial: u64,
}
fn size(bytes: i64) -> String {
    match bytes {
        ..=0 => String::new(),
        1..=1023 => format!("{bytes} Б"),
        1024..=1_048_575 => format!("{} КБ", bytes / 1024),
        _ => format!("{:.1} МБ", bytes as f64 / 1048576.0),
    }
}
impl Files {
    pub fn cleanup_idle(&self)->bool{self.autos.is_empty()&&self.manual.is_empty()&&self.backlog.is_empty()&&self.ready.is_empty()&&self.verifying.is_empty()&&self.queued.is_empty()&&self.copies.is_empty()&&self.clipboard.is_none()&&!self.current.values().any(|f|f.active||f.uploading)}
    pub fn secret_excluded(&self,id:i64)->bool{self.secret_ids.contains(&id)}
    /// Secret-window ownership is isolated. Purge early metadata from the
    /// ordinary transfer state; the secret window alone controls its transfers.
    pub fn exclude_secret_ids(&mut self,ids:&std::collections::BTreeSet<i64>){
        self.secret_ids.extend(ids.iter().copied());
        let mut had_path=false;
        for id in ids{
            if let Some(mut f)=self.current.remove(id){had_path|=!f.path.is_empty();crate::config::wipe(&mut f.path);}
            self.current_seen.remove(id);self.evicted_complete.remove(id);self.refresh_file.remove(id);
            self.queued.remove(id);self.visible.remove(id);self.retry.remove(id);self.autos.remove(id);
            self.manual.remove(id);self.manual_ack.remove(id);self.paused.remove(id);self.cancel_pending.remove(id);
            if self.clipboard.as_ref().is_some_and(|c|c.file==*id){self.clipboard.take();}
            for c in &self.copies{if c.file==*id{c.cancel.store(true,Ordering::Release);}}
        }
        self.backlog.retain(|(file, _)| !ids.contains(file));
        self.clear_backlog_probe();
        self.ready.retain_mut(|(_,id,path)|{if ids.contains(id){crate::config::wipe(path);had_path=true;false}else{true}});
        self.verifying.retain(|_,(_,id,path)|{if ids.contains(id){crate::config::wipe(path);had_path=true;false}else{true}});
        self.manager_requests.retain(|_,r|!ids.contains(&r.row.file));
        if had_path{self.pictures.clear();self.tgs=Default::default();}
    }
    pub fn latest<'a>(&'a self, f: &'a File) -> &'a File {
        self.current.get(&f.id).unwrap_or(f)
    }
    fn remember_checked(&mut self,mut f:File){
        if !f.path.is_empty()&&file_tools::fingerprint(&f.path).is_none(){f.path.clear();f.active=false;}
        self.remember(f);
    }
    fn touch_file(&mut self,id:i64){
        if let Some(at)=self.current_seen.get_mut(&id){*at=Instant::now();}
    }
    fn note_evicted(&mut self,id:i64){
        if self.evicted_complete.len()>=1024&&!self.evicted_complete.contains_key(&id){
            if let Some(old)=self.evicted_complete.iter().min_by_key(|(_,at)|**at).map(|(&id,_)|id){
                self.evicted_complete.remove(&old);self.refresh_file.remove(&old);
            }
        }
        self.evicted_complete.insert(id,Instant::now());
    }
    fn current_victim(&self)->Option<i64>{
        // The clipped viewport can contain hundreds of file targets. Sort
        // their IDs once on the stack, instead of scanning the viewport for
        // every one of the 1024 metadata candidates. Preserve the same
        // active/manual exclusions, visibility priority and recency order.
        let mut visible=[0i64;512];let n=self.file_targets.len();let indexed=(9..=visible.len()).contains(&n);
        if indexed{for (slot,(id,_)) in visible.iter_mut().zip(&self.file_targets){*slot=*id;}visible[..n].sort_unstable();}
        let is_visible=|id:i64|if indexed{visible[..n].binary_search(&id).is_ok()}else{self.file_targets.iter().any(|(target,_)|*target==id)};
        self.current.iter().filter(|(k,f)|!f.active&&!f.uploading&&!self.manual.contains_key(*k)&&!self.queued.contains_key(*k))
            .min_by_key(|(k,_)|(is_visible(**k),self.current_seen.get(*k).copied())).map(|(&id,_)|id)
    }
    fn reserve_current(&mut self,id:i64)->bool{
        if self.current.len()<1024||self.current.contains_key(&id){return true}
        let Some(victim)=self.current_victim() else{return false};
        if let Some(mut f)=self.current.remove(&victim){
            if !f.path.is_empty(){self.note_evicted(victim);crate::config::wipe(&mut f.path);}
        }
        self.current_seen.remove(&victim);true
    }
    #[cfg(test)]
    pub(crate) fn observed_bytes(&self, id:i64)->Option<i64>{
        self.current.get(&id).map(|file|file.downloaded)
    }
    fn remember(&mut self, mut f: File) {
        if self.secret_excluded(f.id){crate::config::wipe(&mut f.path);return}
        self.evicted_complete.remove(&f.id);
        self.refresh_file.remove(&f.id);
        let room=self.reserve_current(f.id);
        if f.active||!f.path.is_empty() {
            self.queued.remove(&f.id);
            if !f.path.is_empty(){self.retry.remove(&f.id);self.visible.remove(&f.id);self.autos.remove(&f.id);}
        }
        if let Some((_,progress,bytes))=self.visible.get_mut(&f.id){if f.downloaded>*bytes{*bytes=f.downloaded;*progress=Instant::now();}}
        if room{
            self.current_seen.insert(f.id,Instant::now());self.current.insert(f.id,f);
        }else if !f.path.is_empty(){self.note_evicted(f.id);crate::config::wipe(&mut f.path);}

    }
}
impl Files {
    pub fn begin_paint(&mut self,area:RECT,dc:HDC){self.file_targets.retain(|(_,r)|!crate::gdi::dirty_intersects(dc,area,*r));self.pictures.begin_paint(area,dc);self.tgs.begin_paint(area,dc);}
    pub fn end_paint(&mut self){self.pictures.end_paint();self.tgs.end_paint();}
    pub fn hide_targets(&mut self){self.file_targets.clear();self.pictures.pause_decodes();}
    pub(crate) fn release_hidden_pixels(&mut self){self.file_targets.clear();self.pictures.release_hidden_pixels();}
    pub fn track_file(&mut self,id:i64,r:RECT){self.touch_file(id);if id>0&&self.pictures.tracking()&&!self.secret_excluded(id)&&self.file_targets.len()<512&&!self.file_targets.iter().any(|(k,o)|*k==id&&o.left==r.left&&o.top==r.top&&o.right==r.right&&o.bottom==r.bottom){self.file_targets.push((id,r));}}
    pub unsafe fn invalidate_file(&self,hwnd:HWND,id:i64){for (_,r) in self.file_targets.iter().filter(|(k,_)|*k==id){InvalidateRect(hwnd,r,0);}}
    // Interests are touched only by visible, clipped painting. The timer
    // invalidates to refresh the set; stale/off-screen entries age out.
    fn watch(&mut self,file:&File)->bool{
        if file.id<=0||!file.path.is_empty()||self.paused.contains(&file.id){return false}
        let now=Instant::now();
        if self.visible.len()>=256&&!self.visible.contains_key(&file.id){
            self.visible.retain(|_,(seen,_,_)|now.duration_since(*seen)<Duration::from_secs(8));
            if self.visible.len()>=256{return false}
        }
        let inserted=!self.visible.contains_key(&file.id);
        let (seen,progress,bytes)=self.visible.entry(file.id).or_insert((now,now,file.downloaded));
        *seen=now;if file.downloaded>*bytes{*bytes=file.downloaded;*progress=now;}
        inserted
    }
    fn retry_after(&mut self,id:i64){
        self.queued.remove(&id);
        if self.retry.len()>=1024&&!self.retry.contains_key(&id){self.retry.retain(|_,(when,_,_)|*when>Instant::now());if self.retry.len()>=1024{return}}
        let count=self.retry.get(&id).map_or(0,|(_,n,_)|*n).saturating_add(1);
        self.retry.insert(id,(Instant::now()+Duration::from_secs(crate::fix_data::retry_seconds(count)),count,false));
    }
    fn can_queue(&mut self,id:i64)->bool{
        let now=Instant::now();
        if self.queued.get(&id).is_some_and(|at|now.duration_since(*at)>=Duration::from_secs(30)){self.retry_after(id);}
        self.queued.retain(|_,at|now.duration_since(*at)<Duration::from_secs(35));
        !self.paused.contains(&id)&&!self.queued.contains_key(&id)&&self.queued.len()<80&&self.retry.get(&id).is_none_or(|(at,_,_)|now>=*at) && self.current.values().filter(|f|f.active).take(80).count()<80
    }
}
impl App {
    fn auto_start(&self,files:&mut Files,f:&File,kind:AutoKind,hard:u64,explicit:bool){
        let picker_generation=crate::stickers::preview_generation();
        // A request touched outside the picker may also be used by history,
        // gallery or another explicit preview and must never be cancelled on tab change.
        if let Some(job)=files.autos.get_mut(&f.id){if job.picker_generation.is_some(){job.picker_generation=picker_generation;}}
        if self.locked.get()||files.secret_excluded(f.id)||f.id<=0||!f.path.is_empty()||files.manual.contains_key(&f.id){return}
        let context=if explicit{self.profile().map(|p|(p.id,0))}else{self.autoload_context(kind)};
        let Some((profile,chat))=context else{return};
        let limit=if explicit{hard}else{files.autoload.limit(kind,&profile,chat).min(hard)};
        let unknown_ok=f.size==0&&limit>0&&(explicit||matches!(kind,AutoKind::Avatar|AutoKind::Preview|AutoKind::Sticker));
        if (!autoload_data::eligible(f.size,limit)&&!unknown_ok)||f.downloaded.max(0)as u64>=limit{return}
        if files.paused.contains(&f.id){return}
        files.touch_file(f.id);
        // Message objects may predate updateFile. Rehydrate a known evicted
        // completion once before starting another download. Only the already
        // authorized auto-start route can request this metadata.
        if files.evicted_complete.contains_key(&f.id){
            if chat!=0&&!self.resume.try_borrow().is_ok_and(|r|!r.dev_archive.policy.view_denied(chat)){return}
            let now=Instant::now();
            files.refresh_file.retain(|_,(at,_,_)|now.duration_since(*at)<Duration::from_secs(30));
            if files.refresh_file.len()<64&&!files.refresh_file.contains_key(&f.id){
                if self.send(json!({"@type":"getFile","file_id":f.id,"@extra":{"op":"cached_file_refresh","file":f.id}})){
                    files.refresh_file.insert(f.id,(now,profile.clone(),chat));
                }
            }
            files.watch(f);unsafe{SetTimer(self.hwnd,RETRY_TIMER,2000,None);}
            return
        }
        // An active transfer we didn't request is not ours to limit/cancel.
        // Explicit preview can promote our own bounded request, but must not
        // downgrade another manual/full TDLib transfer.
        if f.active&&!files.autos.contains_key(&f.id){return}
        let mut arm=files.watch(f);
        let replace=explicit&&files.autos.get(&f.id).is_some_and(|a|!a.explicit);
        if replace||!f.active&&files.can_queue(f.id){
            if files.autos.len()>=256&&!files.autos.contains_key(&f.id){return}
            arm=true;
            if self.send(limited_request(f.id,if explicit{24}else{4},limit)){
                files.queued.insert(f.id,Instant::now());
                let picker_generation=if files.autos.get(&f.id).is_some_and(|job|job.picker_generation.is_none()){None}else{picker_generation};
                files.autos.insert(f.id,AutoJob{kind,profile,chat,limit,expected:f.size as u64,explicit,picker_generation});
            }else{files.retry_after(f.id);}
        }
        if arm{unsafe{SetTimer(self.hwnd,RETRY_TIMER,2000,None);}}
    }
    pub(crate) unsafe fn cancel_picker_previews(&self,current:Option<u64>){
        let obsolete={let Ok(f)=self.files.try_borrow()else{return};f.autos.iter().filter_map(|(&id,job)|job.picker_generation.filter(|generation|Some(*generation)!=current).filter(|_|!f.manual.contains_key(&id)).map(|_|id)).collect::<Vec<_>>()};
        for id in obsolete{if self.send(policy_cancel(id)){let mut files=self.files.borrow_mut();files.autos.remove(&id);files.queued.remove(&id);files.visible.remove(&id);files.retry.remove(&id);}}
    }
    pub unsafe fn autoload_enforce(&self){
        let ids={let f=self.files.borrow();f.autos.iter().filter_map(|(&id,a)|{
            if f.manual.contains_key(&id){return None}
            let observed=f.current.get(&id);
            let size=observed.map_or(a.expected,|file|file.size.max(0) as u64).max(a.expected);
            let limit=if self.locked.get(){0}else if a.explicit{a.limit}else if self.preferences.get().build_quiet||a.kind==AutoKind::Avatar&&!self.preferences.get().effective_avatars()||a.kind!=AutoKind::Avatar&&!self.preferences.get().effective_thumbnails(){0}else{f.autoload.limit(a.kind,&a.profile,a.chat).min(a.limit)};
            (limit==0||limit<a.limit||size>limit||observed.is_some_and(|v|v.downloaded.max(0) as u64>limit)).then_some(id)
        }).collect::<Vec<_>>()};
        for id in ids{
            if self.send(policy_cancel(id)){
                let mut f=self.files.borrow_mut();f.autos.remove(&id);f.queued.remove(&id);f.visible.remove(&id);f.retry.remove(&id);
            }
        }
    }
    /// Full-file auto-download is only for a visible ordinary message and only
    /// when the type's explicit per-network policy allows its known size.
    pub unsafe fn auto_primary(&self,msg:&Message,attachment:&Attachment){
        if msg.protected||msg.restricted||!msg.archive_safe||msg.pending||msg.failed||!self.media_visible(msg){return}
        let kind=match attachment.kind.as_str(){"photo"=>AutoKind::Photo,"voice"=>AutoKind::Voice,"audio"=>AutoKind::Audio,"video"|"video_note"|"animation"=>AutoKind::Video,"document"=>AutoKind::Document,_=>return};
        let mut files=self.files.borrow_mut();let f=files.latest(&attachment.file).clone();
        self.auto_start(&mut files,&f,kind,autoload_data::MAX,false);
    }
    pub unsafe fn forget_profile_preview(&self,id:i64){
        let owned={let f=self.files.borrow();f.autos.contains_key(&id)&&!f.manual.contains_key(&id)};
        if owned&&self.send(policy_cancel(id)){
            let mut f=self.files.borrow_mut();f.autos.remove(&id);f.queued.remove(&id);f.visible.remove(&id);f.retry.remove(&id);
        }
    }
    pub unsafe fn cancel_explicit_image(&self,id:i64){
        let owned=self.files.borrow().autos.get(&id).is_some_and(|a|a.explicit);
        if owned&&self.send(policy_cancel(id)){let mut f=self.files.borrow_mut();f.autos.remove(&id);f.queued.remove(&id);f.visible.remove(&id);}
    }
    pub unsafe fn media_retry_tick(&self){
        if self.locked.get(){self.files.borrow_mut().visible.clear();KillTimer(self.hwnd,RETRY_TIMER);return}
        self.autoload_enforce();
        let now=Instant::now();
        let visible=IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0;
        let (needs,interested,stalled)={
            let mut f=self.files.borrow_mut();
            if !visible{f.visible.clear();}
            f.visible.retain(|_,(seen,_,_)|now.duration_since(*seen)<Duration::from_secs(8));
            let stale=f.autos.keys().filter(|id|!f.visible.contains_key(id)&&!f.queued.contains_key(id)&&!f.current.get(id).is_some_and(|file|file.active)).copied().collect::<Vec<_>>();
            for id in stale{f.autos.remove(&id);}
            let expired=f.queued.iter().filter(|(_,at)|now.duration_since(**at)>=Duration::from_secs(30)).map(|(&id,_)|id).collect::<Vec<_>>();
            for id in expired{f.retry_after(id);}
            let mut due=false;
            for (at,_,notified) in f.retry.values_mut(){if now>=*at&&!*notified{*notified=true;due=true;}}
            f.retry.retain(|_,(at,_,_)|now.saturating_duration_since(*at).as_secs()<120);
            // TDLib can keep a failed/stalled download marked active. A
            // visible item gets a bounded re-request after 30s of no progress.
            // No cancellation/deletion; an explicit user pause wins.
            let stalled=f.visible.iter().filter(|(id,(_,at,_))|now.duration_since(*at)>=Duration::from_secs(30)&&
                f.current.get(id).is_some_and(|x|x.active&&x.path.is_empty())&&!f.paused.contains(id)&&!f.manual.contains_key(id)&&f.autos.contains_key(id)).filter_map(|(&id,_)|f.autos.get(&id).map(|a|(id,a.limit,a.explicit))).take(4).collect::<Vec<_>>();
            for (id,_,_) in &stalled{if let Some((_,at,_))=f.visible.get_mut(id){*at=now;}}
            (due,!f.visible.is_empty(),stalled)
        };
        for (id,limit,explicit) in stalled{let _=self.send(limited_request(id,if explicit{24}else{4},limit));}
        let emoji=self.custom_retry_due();let pictures=self.files.borrow_mut().pictures.retry_due();let tgs=self.files.borrow_mut().tgs.retry_due();
        if visible&&(needs||interested||emoji||pictures||tgs){self.redraw();}
        if self.files.borrow().visible.is_empty()&&self.files.borrow().queued.is_empty()&&!self.files.borrow().retry.values().any(|(_,_,notified)|!*notified)&&!self.custom_retry_pending()&&!self.files.borrow().pictures.retry_pending()&&!self.files.borrow().tgs.retry_pending(){KillTimer(self.hwnd,RETRY_TIMER);}
    }
    pub fn popup_animated_download(&self,file:&File,limit:usize){
        let mut files=self.files.borrow_mut();let f=files.latest(file).clone();self.auto_start(&mut files,&f,AutoKind::Sticker,limit as u64,true);
    }
    pub fn animated_download(&self,file:&File,limit:usize){
        let mut files=self.files.borrow_mut();let f=files.latest(file).clone();
        self.auto_start(&mut files,&f,AutoKind::Sticker,limit as u64,false);
    }
    pub fn file_status(&self, file: &File) -> String {
        let files = self.files.borrow();
        let f = files.latest(file);
        let full = size(f.size);
        let state = if f.uploading || f.active {
            let count = if f.uploading {
                f.uploaded
            } else {
                f.downloaded
            };
            let label = if f.uploading {
                "Отправка"
            } else {
                "Загрузка"
            };
            if f.size > 0 {
                format!(
                    "{label} {}%",
                    count
                        .saturating_mul(100)
                        .checked_div(f.size)
                        .unwrap_or(0)
                        .min(100)
                )
            } else {
                format!("{label} {}", size(count))
            }
        } else if !f.path.is_empty() {
            "Сохранить как…".into()
        } else if files.manual.contains_key(&f.id) {
            "Загрузка…".into()
        } else {
            "Скачать".into()
        };
        if full.is_empty() {
            state
        } else {
            format!("{full}  ·  {state}")
        }
    }
    pub(crate) fn attachment_label(&self, msg: &Message) -> String {
        let neutral = || "Открыть вложение".to_owned();
        if self.model.borrow().stream || msg.restricted || msg.protected || msg.local_deleted
            || crate::secret_data::is_secret(msg.chat_id) {
            return neutral();
        }
        let Some(a) = msg.attachment.as_ref().filter(|a| !a.spoiler) else {return neutral()};
        if a.kind=="document" {
            let (meta,action,_)=self.document_status(msg,a);
            let name=crate::notice_data::safe_text(&a.name,512);
            let safe=crate::preview_privacy::redact(msg.chat_id,0,&name,&name);
            return format!("{action}. Документ {safe}. {meta}");
        }
        let kind=match a.kind.as_str(){
            "photo"=>"Фотография","video"=>"Видео","audio"=>"Аудио","voice"=>"Голосовое сообщение",
            "video_note"=>"Видеосообщение","animation"=>"Анимация","sticker"=>"Стикер",_=>"Вложение",
        };
        let Ok(files)=self.files.try_borrow() else {return kind.to_owned()};
        let f=files.latest(&a.file);
        let mut parts=vec![kind.to_owned()];
        if a.duration>0 {parts.push(format!("{} мин. {} сек.",a.duration/60,a.duration%60));}
        if f.size>0 {parts.push(size(f.size));}
        let state=if files.cancel_pending.contains_key(&f.id) {"Отмена запрошена".into()}
            else if f.active || f.uploading {
                let (action,done)=if f.uploading {("Отправка",f.uploaded)} else {("Загрузка",f.downloaded)};
                if f.size>0 {format!("{action} {}%",done.saturating_mul(100).checked_div(f.size).unwrap_or(0).clamp(0,99))}
                else {action.into()}
            } else if !f.path.is_empty() {"Загружено. Открыть".into()}
            else if files.paused.contains(&f.id) {"Загрузка приостановлена".into()}
            else if files.retry.contains_key(&f.id) {"Повторить загрузку".into()}
            else if files.manual.contains_key(&f.id) || files.queued.contains_key(&f.id)
                || files.backlog.iter().any(|(id,_)|*id==f.id) {"В очереди на загрузку".into()}
            else {"Загрузить и открыть".into()};
        parts.push(state);
        parts.join(". ")
    }

    pub(crate) fn document_status(&self,msg:&Message,a:&Attachment)->(String,String,bool){
        let f=self.files.borrow();let file=f.latest(&a.file);
        let ext=std::path::Path::new(&a.name).extension().and_then(|s|s.to_str()).filter(|s|s.len()<=12&&s.chars().all(|c|c.is_ascii_alphanumeric())).map(|s|s.to_ascii_uppercase()).unwrap_or_else(||"Файл".into());
        let detail=format!("{} · {}",ext,if file.size>0{size(file.size)}else{"Размер неизвестен".into()});
        let label=if f.cancel_pending.contains_key(&file.id){"Отмена запрошена".into()}
            else if file.uploading{"Отправка…".into()}
            else if file.active||f.manual.contains_key(&file.id){if file.size>0{format!("Отмена · {}%",file.downloaded.saturating_mul(100).checked_div(file.size).unwrap_or(0).clamp(0,100))}else{"Отмена · загрузка".into()}}
            else if msg.protected||msg.restricted||self.model.borrow().stream{"Недоступно".into()}
            else if !file.path.is_empty(){"Сохранить…".into()}
            else if f.retry.contains_key(&file.id){"Повторить загрузку".into()}
            else{"Скачать".into()};
        let enabled=!msg.protected&&!msg.restricted&&!self.model.borrow().stream&&!f.cancel_pending.contains_key(&file.id)&&!file.uploading;
        (detail,label,enabled)
    }
    pub(crate) unsafe fn file_tip_hide(&self){if let Ok(mut f)=self.files.try_borrow_mut(){f.tooltip.take();}}
    pub(crate) unsafe fn file_tip_pointer(&self,x:i32,y:i32){
        let candidate=(||{
            if self.locked.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||self.picker_contains(x,y){return None}
            let g=self.geo.get();if crate::composer_geometry::contains(crate::sidebar_layout::account(g),x,y){let m=self.model.borrow();if m.ready && !m.demo {
                return Some(((0, -881), crate::sidebar_layout::account_label(self, &m)))
            }}
            if x<crate::sidebar_layout::RAIL{let m=self.model.borrow();if let Some(row)=crate::sidebar_layout::items(g,&m,self.update_button_visible()).into_iter().find(|r|crate::composer_geometry::contains(r.rect,x,y)){
                if let crate::sidebar_layout::RailAction::Folder(id)=row.action{let count=if m.stream{None}else{m.folders.unread_chats(id)};return Some(((0,-9000-i64::from(id)),format!("{}{}",row.title,count.map(|n|format!(" · непрочитанных: {n}")).unwrap_or_default())))}
            }}
            if crate::composer_geometry::contains(crate::sidebar_layout::search_clear(g),x,y)&&!self.nav.open.get(){let m=self.model.borrow();if crate::sidebar_layout::search_command(self,&m){return Some(((0,-882),format!("Команды Hadal · {}\nНажми или введи > в поиске",self.shortcut_label(crate::hotkey_data::Action::Palette))))}}
            if let Some(id)=self.ui.borrow().archive_hits.iter().find(|(r,_)|crate::composer_geometry::contains(*r,x,y)).map(|(_,id)|*id){let m=self.model.borrow();let chat=m.current_id()?;if !m.stream&&!m.demo&&!m.bot&&self.resume.borrow().dev_archive.policy.allowed(chat){return Some(((chat,id),"Удалено в Telegram · локальная копия
Правая кнопка: локальные действия".into()))}return None}
            let hit=self.ui.borrow().hit(x,y)?;
            let [hx,hy,hw,hh]=hit.rect;
            if x>=hx+hw-100&&y>=hy+hh-26{
                let m=self.model.borrow();if !m.stream{if let (Some(c),Some(row))=(m.selected(),m.row(hit.id)){if !row.data.protected&&!row.data.restricted{if let Some((status,_))=crate::history::delivery_status(&m,c,&row.data){return Some(((row.data.chat_id,row.data.id),status.into()));}}}}
            }
            let [l,t,w,h]=hit.media?;
            if !(l..l+w).contains(&x)||!(t..t+h).contains(&y){return None}
            let m=self.model.borrow();if m.stream{return None}let msg=&m.row(hit.id)?.data;
            let a=msg.attachment.as_ref()?;if a.kind!="document"||msg.protected||msg.restricted||msg.local_deleted||!self.media_visible(msg)||self.files.borrow().secret_excluded(a.file.id){return None}
            let name=a.name.chars().filter(|c|!c.is_control()&&!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(4096).collect::<String>();
            let (meta,action,_)=self.document_status(msg,a);Some(((msg.chat_id,msg.id),format!("{name}\n{meta}\n{action}")))
        })();
        let mut f=self.files.borrow_mut();let Some((key,label))=candidate else{f.tooltip.take();return};
        if f.tooltip.as_ref().is_some_and(|tip|tip.key==key&&tip.text==accounts::wide(&label)){return}
        f.tooltip.take();f.tooltip=FileTooltip::open(self.hwnd,key,&label);if let Some(tip)=f.tooltip.as_mut(){tip.show();}
    }
    pub fn decode_failed(&self, file: &File) -> bool {
        let files = self.files.borrow();
        files.pictures.failed(&files.latest(file).path)
    }
    pub fn transfer_state(&self, file: &File) -> (bool, bool) {
        let files = self.files.borrow();
        let f = files.latest(file);
        (
            !f.path.is_empty(),
            f.active || files.manual.contains_key(&f.id),
        )
    }
    pub unsafe fn preview(&self, p: &Pen, file: &File, rect: [i32; 4], radius: i32) -> bool {
        self.draw_preview(p, file, rect, pictures::Shape::Image(p.g.s(radius)), None,AutoKind::Preview,false)
    }
    pub unsafe fn avatar_preview(&self, p: &Pen, file: &File, rect: [i32; 4]) -> bool {
        self.draw_preview(p, file, rect, pictures::Shape::Avatar, None,AutoKind::Avatar,false)
    }
    pub(crate) unsafe fn account_avatar(&self, p: &Pen, m: &Model, rect: [i32; 4]) -> bool {
        if m.me <= 0 || !self.identity_visible(m) { return false }
        let Some(file) = m.user_photos.get(&m.me) else { return false };
        // The account switcher has a single, small profile photo. Its owner
        // does not change with the selected chat or the list avatar setting.
        self.draw_preview(p, file, rect, pictures::Shape::Avatar, None, AutoKind::Avatar, true)
    }
    pub unsafe fn popup_emoji_preview(&self,p:&Pen,file:&File,rect:[i32;4],bg:u32)->bool {
        self.draw_preview(p,file,rect,pictures::Shape::Image(0),Some(bg),AutoKind::Sticker,true)
    }
    pub unsafe fn emoji_preview(&self,p:&Pen,file:&File,rect:[i32;4],bg:u32)->bool {
        self.draw_preview(p,file,rect,pictures::Shape::Image(0),Some(bg),AutoKind::Sticker,false)
    }
    pub(crate) unsafe fn media_tile_preview(&self,p:&Pen,file:&File,rect:[i32;4],radius:i32)->bool{
        self.draw_preview(p,file,rect,pictures::Shape::Tile(p.g.s(radius)),None,AutoKind::Preview,false)
    }
    pub unsafe fn photo_file_preview(&self,p:&Pen,file:&File,rect:[i32;4],radius:i32,allow_network:bool,tile:bool)->bool{
        let shape=if tile{pictures::Shape::Tile(p.g.s(radius))}else{pictures::Shape::Image(p.g.s(radius))};
        // A photo's main file is not a thumbnail; respect the photo policy.
        // Protected main files can be painted if already cached, not auto-fetched.
        if allow_network{return self.draw_preview(p,file,rect,shape,None,AutoKind::Photo,false)}
        let [x,y,w,h]=rect;let r=p.g.rect(x,y,w,h);if w<1||h<1||RectVisible(p.dc,&r)==0{return false}
        let mut files=self.files.borrow_mut();let f=files.latest(file).clone();
        if files.secret_excluded(f.id){return false}files.track_file(f.id,r);
        !f.path.is_empty()&&files.pictures.paint(self.hwnd,p.dc,&f.path,r,shape)
    }
    pub(crate) fn sticker_problem(&self,file:&File)->bool{let files=self.files.borrow();let f=files.latest(file);files.retry.contains_key(&f.id)||files.pictures.failed(&f.path)||files.tgs.failed_path(&f.path)}
    pub(crate) fn retry_sticker_preview(&self,file:&File){
        let mut files=self.files.borrow_mut();let f=files.latest(file).clone();if self.locked.get()||files.secret_excluded(f.id)||f.id<=0||files.paused.contains(&f.id){return}
        if !f.active&&!files.queued.contains_key(&f.id){files.retry.remove(&f.id);}
        files.pictures.retry_path(&f.path);files.tgs.retry_path(&f.path);
    }
    pub(crate) unsafe fn explicit_sticker_preview(&self,p:&Pen,file:&File,rect:[i32;4])->bool{self.draw_preview(p,file,rect,pictures::Shape::Image(0),None,AutoKind::Sticker,true)}
    pub unsafe fn sticker_image_preview(&self,p:&Pen,file:&File,rect:[i32;4],radius:i32)->bool{
        self.draw_preview(p,file,rect,pictures::Shape::Image(p.g.s(radius)),None,AutoKind::Sticker,false)
    }
    pub unsafe fn explicit_image_preview(&self,p:&Pen,file:&File,rect:[i32;4],radius:i32)->bool{
        self.draw_preview(p,file,rect,pictures::Shape::Image(p.g.s(radius)),None,AutoKind::Photo,true)
    }
    unsafe fn draw_preview(
        &self,
        p: &Pen,
        file: &File,
        [x, y, w, h]: [i32; 4],
        shape: pictures::Shape,
        background: Option<u32>,
        kind:AutoKind,explicit:bool,
    ) -> bool {
        let prefs=self.preferences.get();if !explicit&&(kind==AutoKind::Avatar&&!prefs.effective_avatars()||kind!=AutoKind::Avatar&&!prefs.effective_thumbnails()){return false}
        let r = p.g.rect(x, y, w, h);
        if w < 1 || h < 1 || RectVisible(p.dc, &r) == 0 {
            return false;
        }
        let mut files = self.files.borrow_mut();
        let f = files.latest(file).clone();
        if files.secret_excluded(f.id){return false}files.track_file(f.id,r);
        if f.path.is_empty() {
            let limit = if (explicit && kind != AutoKind::Avatar) || kind == AutoKind::Photo { 8 } else { 2 };
            self.auto_start(&mut files, &f, kind, limit * 1024 * 1024, explicit);
            return false;
        }
        let path = f.path.clone();
        if background.is_none() {
            files.pictures.paint(self.hwnd,p.dc,&path,r,shape)
        } else {
            files.pictures.paint_bg(self.hwnd,p.dc,&path,r,shape,background)
        }
    }
    pub fn forget_view(&self, id: i64) {
        let mut files = self.files.borrow_mut();
        if files.manual.get(&id).is_some_and(|x| x.goal == Goal::View&&x.meta.is_none()) {
            files.manual.remove(&id);files.manual_ack.remove(&id);
            drop(files);
            unsafe { self.wake_backlog(); }
        }
    }
    pub(crate) fn transfers_scope(&self)->Option<(String,i64)>{
        let m=self.model.borrow();if self.locked.get()||!m.ready||m.demo||m.bot||m.stream||m.me<=0||!self.resume.borrow().loaded||self.resume.borrow().aux_blocked{return None}Some((self.profile()?.id,m.me))
    }
    fn transfer_meta(&self,msg:&Message,goal:Goal,file:&File)->Option<TransferRow>{
        if !self.file_tools_allowed(msg.chat_id)||!msg.archive_safe||msg.protected||msg.restricted||msg.local_deleted||msg.pending||msg.failed||msg.attachment.as_ref().is_none_or(|a|a.spoiler){return None}
        let m=self.model.borrow();let title=m.ids.get(&msg.chat_id).and_then(|&i|m.chats.get(i)).map(|c|c.name.as_str()).unwrap_or("Чат");
        let a=msg.attachment.as_ref()?;let fallback=format!("{}-{}",a.kind,msg.id);let name=if a.name.trim().is_empty(){fallback.as_str()}else{a.name.as_str()};
        let safe=|s:&str,n|s.chars().filter(|c|!c.is_control()).take(n).collect::<String>();
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        let key=now.wrapping_add(TRANSFER_SERIAL.fetch_add(1,Ordering::Relaxed));
        Some(TransferRow{key,chat:msg.chat_id,message:msg.id,file:file.id,name:safe(name,256),title:safe(title,180),date:date_ui::now(),goal:goal.key().into(),phase:Phase::Download,path:String::new(),bytes:file.downloaded.max(0)as u64,total:file.size.max(0)as u64})
    }
    fn terminal_transfer(&self,meta:Option<TransferRow>,phase:Phase,path:Option<&str>){
        let Some(mut row)=meta else{return};if !self.file_tools_allowed(row.chat)||self.files.borrow().secret_excluded(row.file){return}
        row.phase=phase;row.path=String::new();
        if phase==Phase::Done{if let Some((p,(bytes,_)))=path.and_then(|p|file_tools::fingerprint(p).map(|fp|(p,fp))){row.path=p.to_owned();row.bytes=bytes;row.total=bytes;}else{row.phase=Phase::Unknown;}}

        crate::transfer_data::insert(&mut self.resume.borrow_mut().file_tools.data.transfer_history,row);
    }
    pub(crate) fn transfer_rows(&self)->Vec<TransferRow>{if self.transfers_scope().is_none(){return Vec::new()}self.transfer_rows_inner(true)}
    pub(crate) fn transfer_snapshot_rows(&self)->Vec<TransferRow>{let m=self.model.borrow();if m.demo||m.bot||m.me<=0||!self.resume.borrow().loaded||self.profile().is_none(){return Vec::new()}drop(m);self.transfer_rows_inner(false).into_iter().filter(|r|!r.phase.terminal()).collect()}
    fn transfer_rows_inner(&self,live:bool)->Vec<TransferRow>{
        let r=self.resume.borrow();let f=self.files.borrow();let allowed=|row:&TransferRow|r.dev_archive.policy.allowed(row.chat)&&!f.secret_excluded(row.file);
        let mut rows=Vec::new();let mut add=|task:&Waiting,id:i64,phase:Phase|{
            let meta=task.meta.clone().filter(|x|allowed(x)).or_else(||{
                if task.neutral&&r.dev_archive.policy.allowed(task.chat){
                    let msg=self.model.borrow().row(task.id).filter(|m|m.data.chat_id==task.chat&&m.data.attachment.as_ref().is_some_and(|a|a.file.id==id)).map(|m|m.data.clone());
                    if let Some(msg)=msg{if let Some(file)=msg.attachment.as_ref().map(|a|&a.file){if let Some(mut row)=self.transfer_meta(&msg,task.goal,file){row.key=task.key;return Some(row)}}}
                }
                None
            }).or_else(||{
                (live&&task.neutral&&!r.dev_archive.policy.denied(task.chat)&&!f.secret_excluded(id)).then(||TransferRow{key:task.key,chat:task.chat,message:task.id,file:id,name:"Передача файла".into(),title:"Данные сообщения не сохранены".into(),date:task.created,goal:task.goal.key().into(),phase,path:String::new(),bytes:0,total:0})
            });
            if let Some(mut row)=meta{row.phase=phase;if let Some(file)=f.current.get(&id){row.bytes=file.downloaded.max(0)as u64;row.total=file.size.max(0)as u64}rows.push(row);}};
        for (file, task) in &f.backlog { add(task, *file, Phase::Queued); }
        for (&id,t) in &f.manual{add(t,id,if f.cancel_pending.contains_key(&id){Phase::Cancelling}else if f.current.get(&id).is_some_and(|x|x.active){Phase::Download}else{Phase::Queued})}for (t,id,_) in &f.ready{add(t,*id,Phase::Verify)}for (t,id,_) in f.verifying.values(){add(t,*id,Phase::Verify)}
        if let Some(mut row) = f.clipboard.as_ref().and_then(|c| c.meta.clone()).filter(|row| allowed(row)) {
            row.phase = Phase::Verify;
            rows.push(row);
        }
        for c in &f.copies{if let Some(mut row)=c.meta.clone().filter(|x|allowed(x)).or_else(||(live&&c.neutral&&!r.dev_archive.policy.denied(c.chat)&&!f.secret_excluded(c.file)).then(||TransferRow{key:c.key,chat:c.chat,message:c.message,file:c.file,name:"Сохранение файла".into(),title:"Данные сообщения не сохранены".into(),date:c.created,goal:"save".into(),phase:Phase::Save,path:String::new(),bytes:0,total:c.total})){row.phase=if c.cancel.load(Ordering::Relaxed){Phase::Cancelling}else{Phase::Save};row.bytes=c.progress.load(Ordering::Relaxed);rows.push(row)}}
        for (id,(row,_,_)) in &f.cancel_pending{if !f.manual.contains_key(id){if let Some(mut row)=row.clone().filter(|r|allowed(r)){row.phase=Phase::Cancelling;rows.push(row);}}}
        rows.sort_by_key(|r|std::cmp::Reverse(r.key));rows.extend(r.file_tools.data.transfer_history.iter().filter(|x|allowed(x)).cloned());rows
    }
    pub(crate) unsafe fn manager_cancel(&self,row:&TransferRow){
        if self.transfers_scope().is_none()||self.resume.borrow().dev_archive.policy.denied(row.chat){return}
        let mut f=self.files.borrow_mut();
        if f.manual.get(&row.file).is_some_and(|t|t.key==row.key&&t.chat==row.chat&&t.id==row.message){drop(f);self.cancel_file(row.file);return}
        let mut cancelled=None;let mut hit_task=false;
        if f.clipboard.as_ref().and_then(|job| job.meta.as_ref()).is_some_and(|m| m.key == row.key) {
            cancelled = f.clipboard.take().and_then(|mut job| job.meta.take());
            hit_task = true;
        }
        f.backlog.retain(|(file, t)| {
            let hit = t.key == row.key && t.chat == row.chat && t.id == row.message && *file == row.file;
            if hit { hit_task = true; cancelled = t.meta.clone(); }
            !hit
        });
        f.clear_backlog_probe();
        f.ready.retain(|(t,_,_)|{let hit=t.key==row.key&&t.chat==row.chat&&t.id==row.message;if hit{hit_task=true;cancelled=t.meta.clone()}!hit});
        f.verifying.retain(|_,(t,_,_)|{let hit=t.key==row.key&&t.chat==row.chat&&t.id==row.message;if hit{hit_task=true;cancelled=t.meta.clone()}!hit});
        if let Some(c)=f.copies.iter().find(|c|c.key==row.key&&c.chat==row.chat&&c.message==row.message&&c.file==row.file){c.cancel.store(true,Ordering::Relaxed);return}
        drop(f);if hit_task{self.audio_fail(row.chat,row.message);self.wake_backlog();}if cancelled.is_some(){self.terminal_transfer(cancelled,Phase::Cancelled,None);}
    }
    pub(crate) unsafe fn manager_clear_history(&self){
        if self.transfers_scope().is_none(){return}
        {let mut r=self.resume.borrow_mut();r.file_tools.data.transfer_history.clear();r.aux_critical=true;r.aux_dirty=true;}
        if let Err(e)=self.persist_aux_durable(){self.alert(&format!("История скрыта; запись очистки не подтверждена: {e}"));}
    }
    pub(crate) unsafe fn manager_request(&self,row:TransferRow,action:ManagerAction){
        let Some(scope)=self.transfers_scope()else{return};if !self.file_tools_allowed(row.chat)||self.files.borrow().secret_excluded(row.file)||!row.valid()||match action { ManagerAction::Retry => !row.phase.terminal(), ManagerAction::CheckLocal => !row.can_check_local(), _ => row.phase != Phase::Done }{return}
        let token=TRANSFER_SERIAL.fetch_add(1,Ordering::Relaxed);
        let mut f=self.files.borrow_mut();if action == ManagerAction::Retry {
            if let Some(key) = f.occupied(row.file) {
                drop(f);
                self.show_occupied(key);
                return;
            }
        }
        if f.manager_requests.len()>=16||f.manager_requests.values().any(|q|q.row.file==row.file){drop(f);self.alert("Дождись проверки предыдущих файлов.");return}
        if self.send(json!({"@type":"getMessage","chat_id":row.chat,"message_id":row.message,"@extra":{"op":"transfer_action","token":token}})){f.manager_requests.insert(token,ManagerRequest{row,action,scope,started:Instant::now()});SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,250,None);}else{drop(f);self.alert("Не удалось проверить доступ к сообщению.");}
    }
    pub(crate) fn transfer_revision(&self,chat:i64,id:i64)->u64{let f=self.files.borrow();f.revoked.get(&(chat,id)).copied().unwrap_or(f.revoke_epoch)}
    pub(crate) fn transfer_pending_count(&self)->usize{let f=self.files.borrow();f.manual.len()+f.backlog.len()+usize::from(f.clipboard.is_some())+f.ready.len()+f.verifying.len()+f.copies.len()+f.cancel_pending.keys().filter(|id|!f.manual.contains_key(id)).count()}
    pub(crate) fn transfer_retire_snapshot(&self){
        let mut rows=self.transfer_snapshot_rows();let mut r=self.resume.borrow_mut();for row in &mut rows{if !row.phase.terminal(){row.interrupted();crate::transfer_data::insert(&mut r.file_tools.data.transfer_history,row.clone());}}
        drop(r);self.transfer_cancel_exports();
    }
    pub(crate) fn transfer_cancel_exports(&self){
        if let Ok(mut f)=self.files.try_borrow_mut(){for c in &f.copies{c.cancel.store(true,Ordering::Release);}f.clipboard.take();f.local_check.take();f.playback.take();}
    }
    pub(crate) unsafe fn transfer_maintenance(&self){
        let now=Instant::now();let mut unknown=Vec::new();let mut audio_unknown=Vec::new();let mut f=self.files.borrow_mut();
        let mut timed_out=false;
        f.manager_requests.retain(|_,req|{let keep=now.duration_since(req.started)<Duration::from_secs(20);timed_out|=!keep;keep});f.manager_timeout|=timed_out;
        f.verifying.retain(|_,(t,_,_)|{let keep=now.duration_since(t.since)<Duration::from_secs(20);if !keep{unknown.push(t.meta.clone());audio_unknown.push((t.chat,t.id));}keep});
        let expired=f.cancel_pending.iter().filter(|(_,(_,when,_))|now.duration_since(*when)>=Duration::from_secs(20)).map(|(&id,_)|id).collect::<Vec<_>>();
        for id in expired{if let Some((row,_,_))=f.cancel_pending.remove(&id){if !f.manual.contains_key(&id){unknown.push(row);}else{f.manager_timeout=true;}}}
        let notify=f.manager_timeout&&!self.busy.get();if notify{f.manager_timeout=false}
        let waiting=!f.manager_requests.is_empty()||!f.verifying.is_empty()||!f.cancel_pending.is_empty()||f.manager_timeout;drop(f);
        for (chat,id) in audio_unknown{self.audio_fail(chat,id);}
        for m in unknown{self.terminal_transfer(m,Phase::Unknown,None);}
        if notify{self.alert("Telegram не подтвердил действие с файлом. Проверь состояние передачи.");}
        if waiting{SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,250,None);}
    }
    pub(crate) fn transfer_policy_event(&self,v:&Value){
        let tag=v["@type"].as_str().unwrap_or("");let chat=live::number(&v["chat_id"]);let mut keys=Vec::new();
        if tag=="updateDeleteMessages"{keys.extend(v["message_ids"].as_array().into_iter().flatten().map(|id|(chat,live::number(id))));}
        if matches!(tag,"updateMessageContent"|"updateMessageEdited"){keys.push((chat,live::number(&v["message_id"])));}
        let edited=keys.clone();
        let mut raw=Vec::new();match tag{"message"=>raw.push(v),"messages"=>raw.extend(v["messages"].as_array().into_iter().flatten().take(100)),"updateNewMessage"|"updateMessageSendSucceeded"=>raw.push(&v["message"]),_=>{}}
        for v in raw{if !archive_data::message_allowed(v){keys.push(archive_data::key(v));}}
        let mut scoped=self.resume.borrow_mut();let r=&mut *scoped;let mut f=self.files.borrow_mut();
        if !keys.is_empty(){for key in &keys{f.revoke_serial=f.revoke_serial.wrapping_add(1);let serial=f.revoke_serial;f.revoked.insert(*key,serial);}if f.revoked.len()>4096{f.revoked.clear();f.revoke_serial=f.revoke_serial.wrapping_add(1);f.revoke_epoch=f.revoke_serial;}}
        let bad=|row:&TransferRow|r.dev_archive.policy.denied(row.chat)||keys.contains(&(row.chat,row.message));
        let purge=|m:&mut Option<TransferRow>|{if m.as_ref().is_some_and(&bad){*m=None}};
        let denied=|chat,id|r.dev_archive.policy.denied(chat)||keys.contains(&(chat,id));
        for t in f.manual.values_mut(){purge(&mut t.meta)}for (t,_,_) in &mut f.ready{purge(&mut t.meta)}for (t,_,_) in f.verifying.values_mut(){purge(&mut t.meta)}
        for c in &mut f.copies{if denied(c.chat,c.message){c.neutral=false;c.meta=None;c.cancel.store(true,Ordering::Release);}}
        if f.clipboard.as_ref().is_some_and(|c|denied(c.message.chat_id,c.message.id)){f.clipboard.take();}
        let task_denied=|t:&Waiting|if t.neutral||matches!(t.goal,Goal::Save|Goal::Copy|Goal::Preview){denied(t.chat,t.id)}else{r.dev_archive.policy.view_denied(t.chat)||edited.contains(&(t.chat,t.id))};
        let cancelled=f.manual.iter().filter_map(|(&file,t)|task_denied(t).then_some(file)).collect::<Vec<_>>();
        for file in &cancelled{f.manual.remove(file);f.manual_ack.remove(file);}
        f.backlog.retain(|(_,t)|!task_denied(t));
        f.clear_backlog_probe();
        f.ready.retain(|(t,_,_)|!task_denied(t));f.verifying.retain(|_,(t,_,_)|!task_denied(t));
        f.cancel_pending.retain(|file,(row,_,_)|!cancelled.contains(file)&&row.as_ref().is_none_or(|row|!bad(row)));let pending=f.manager_requests.len();f.manager_requests.retain(|_,q|!bad(&q.row));if f.manager_requests.len()!=pending{f.manager_timeout=true;}
        let before=r.file_tools.data.transfer_history.len();
        r.file_tools.data.transfer_history.retain(|row|!bad(row)&&!f.secret_excluded(row.file));
        if before!=r.file_tools.data.transfer_history.len()&&r.loaded{r.aux_critical=true;r.aux_dirty=true;}
        if f.tooltip.as_ref().is_some_and(|tip|denied(tip.key.0,tip.key.1)){f.tooltip.take();}
        drop(f);drop(scoped);
        for id in cancelled{let _=self.send(media::cancel(id));}
        unsafe {
            self.wake_backlog();
            self.audio_reconcile();
        }
    }
    pub unsafe fn attachment_action(&self, msg: &Message, goal: Goal) {
        let Some(media) = msg.attachment.as_ref() else {
            return;
        };
        if !self.media_visible(msg){if goal==Goal::Listen{self.audio_fail(msg.chat_id,msg.id);}return;}
        if matches!(goal, Goal::Save | Goal::Copy | Goal::Preview)
            && (msg.protected || !self.export_allowed(msg.chat_id))
        {
            return;
        }
        let mut file = self.files.borrow().latest(&media.file).clone();
        if !file.path.is_empty()&&file_tools::fingerprint(&file.path).is_none(){file.path.clear();file.active=false;self.files.borrow_mut().remember(file.clone());}
        if self.files.borrow().secret_excluded(file.id){if goal==Goal::Listen{self.audio_fail(msg.chat_id,msg.id);}return}
        if goal==Goal::Preview&&(!msg.archive_safe||media.spoiler||!self.file_tools_allowed(msg.chat_id)||!crate::transfer_data::text_extension(&media.name)){return}
        let meta=if file.path.is_empty()||matches!(goal, Goal::Save | Goal::Copy | Goal::Preview){self.transfer_meta(msg,goal,&file)}else{None};
        let key=meta.as_ref().map_or_else(||TRANSFER_SERIAL.fetch_add(1,Ordering::Relaxed),|r|r.key);
        let neutral=!msg.protected&&!msg.restricted&&msg.archive_safe&&!msg.local_deleted&&!msg.pending&&!msg.failed&&!media.spoiler&&!secret_data::is_secret(msg.chat_id);
        if neutral&&meta.is_none(){let req=self.resume.borrow().dev_archive.policy.verification_request(msg.chat_id);if let Some(mut req)=req{req["@extra"]=json!({"op":"transfer_policy","chat":msg.chat_id});let _=self.send(req);}}
        if goal==Goal::Listen && !media.inline_playable(){return;}
        let clipboard_sequence = clipboard::sequence(goal);
        if goal == Goal::View && (!media.viewable() || !self.show_gallery(msg, media)) {
            return;
        }
        if !file.path.is_empty() {
            if matches!(goal, Goal::Save | Goal::Copy | Goal::Preview) && !self.model.borrow().demo {
                let occupied = self.files.borrow().occupied(file.id);
                if let Some(key) = occupied {
                    self.show_occupied(key);
                    return;
                }
                self.files.borrow_mut().ready.push((
                    Waiting {
                        chat: msg.chat_id,
                        id: msg.id,
                        goal,
                        clipboard_sequence,
                        initiated:false,key,neutral,created:date_ui::now(),
                        meta,since:Instant::now(),
                    },
                    file.id,
                    file.path,
                ));
                self.finish_waiting();
            } else {
                self.finish_file(msg, media, goal, &file.path,meta,clipboard::sequence(goal));
            }
            return;
        }
        let mut files = self.files.borrow_mut();
        if goal == Goal::View && files.waiting_for(file.id)
            .is_some_and(|t| t.chat == msg.chat_id && t.id == msg.id
                && matches!(t.goal, Goal::Save | Goal::View)) { return }
        if goal==Goal::Listen {
            if files.manual.get(&file.id).is_some_and(|t|t.chat==msg.chat_id&&t.id==msg.id){return}
            if files.ready.iter().any(|(t,id,_)|*id==file.id&&t.chat==msg.chat_id&&t.id==msg.id)||files.verifying.values().any(|(t,id,_)|*id==file.id&&t.chat==msg.chat_id&&t.id==msg.id){return}
        }
        if let Some(existing) = files.occupied(file.id) {
            drop(files);
            if goal == Goal::View { self.dismiss(); }
            if goal == Goal::Listen { self.audio_fail(msg.chat_id, msg.id); return; }
            self.show_occupied(existing);
            return;
        }
        if files.manual.len() >= queue::ACTIVE || !files.backlog.is_empty() {
            drop(files);
            let accepted = self.offer_queue(file.id, Waiting {
                chat: msg.chat_id, id: msg.id, goal, initiated: false, key, clipboard_sequence,
                neutral, created: date_ui::now(), meta, since: Instant::now(),
            });
            if !accepted {
                if goal == Goal::View { self.dismiss(); }
                if goal == Goal::Listen { self.audio_fail(msg.chat_id, msg.id); }
            }
            return;
        }
        let joined=file.active&&!files.autos.contains_key(&file.id);
        if joined || self.send(media::download(file.id, 28)) {
            if joined{files.manual_ack.insert(file.id);}else{files.manual_ack.remove(&file.id);}
            files.autos.remove(&file.id);files.visible.remove(&file.id);files.queued.remove(&file.id);files.retry.remove(&file.id);
            files.paused.remove(&file.id);
            files.manual.insert(
                file.id,
                Waiting {
                    chat: msg.chat_id,
                    id: msg.id,
                    goal,
                    clipboard_sequence,
                    initiated:!joined,key,neutral,created:date_ui::now(),
                    meta,since:Instant::now(),
                },
            );
            self.redraw();
        } else {
            drop(files);
            if goal == Goal::View {
                self.dismiss();
            }
            self.terminal_transfer(meta,Phase::Error,None);
            if goal==Goal::Listen{self.audio_fail(msg.chat_id,msg.id);return;}
            self.alert("Не удалось начать загрузку.");
        }
    }
    pub(crate) unsafe fn cancel_gallery_view(&self,id:i64){
        let only=self.files.borrow().manual.get(&id).is_some_and(|t|t.goal==Goal::View);if only{self.cancel_file(id);}
    }
    pub unsafe fn cancel_listen(&self,file:i64,chat:i64,id:i64){
        let only=self.files.borrow().manual.get(&file).is_some_and(|t|t.goal==Goal::Listen&&t.chat==chat&&t.id==id);
        if only{self.cancel_file(file);}
    }
    pub unsafe fn cancel_file(&self,id:i64){
        if self.files.borrow().cancel_pending.contains_key(&id){return}
        let token=TRANSFER_SERIAL.fetch_add(1,Ordering::Relaxed);let mut req=media::cancel(id);req["@extra"]["token"]=json!(token);
        if self.send(req){let mut files=self.files.borrow_mut();if let Some(row)=files.manual.get(&id).map(|t|t.meta.clone()){files.cancel_pending.insert(id,(row,Instant::now(),token));SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,250,None);}else{files.manual.remove(&id);files.manual_ack.remove(&id);}
            files.autos.remove(&id);files.queued.remove(&id);files.paused.insert(id);files.visible.remove(&id);files.retry.remove(&id);
        }else{self.alert("Не удалось отправить запрос отмены.");}
    }
    unsafe fn finish_file(&self, msg: &Message, media: &Attachment, goal: Goal, path: &str,meta:Option<TransferRow>,clipboard_sequence:u32) {
        if !self.media_visible(msg){return;}
        if goal == Goal::Preview {
            let revision = self.transfer_revision(msg.chat_id, msg.id);
            let scope = self.transfers_scope();
            let ok = self.preview_document(msg, media, path);
            if scope == self.transfers_scope() && self.transfer_revision(msg.chat_id, msg.id) == revision {
                self.terminal_transfer(meta, if ok { Phase::Done } else { Phase::Error }, Some(path));
            }
            return;
        }
        if matches!(goal,Goal::Fetch|Goal::View|Goal::Listen){self.terminal_transfer(meta.clone(),Phase::Done,Some(path));}
        if media.inline_playable()&&self.audio_waiting(msg.chat_id,msg.id){self.start_audio(msg,media,path);}
        if goal==Goal::Listen{return;}
        if goal == Goal::Fetch {
            return;
        }
        if matches!(goal, Goal::View | Goal::Save) {
            if goal == Goal::View && self.model.borrow().current_id().unwrap_or(0) != msg.chat_id {
                return;
            }
            if self.ui.borrow().zoom == Some(msg.id) && self.gallery.file.get() == media.file.id
                && self.model.borrow().current_id() == Some(msg.chat_id) {
                if goal == Goal::View { self.gallery.ready(); } else { self.gallery.repaint(); }
            }
            if goal == Goal::View { return }
        }
        if msg.protected || !self.export_allowed(msg.chat_id) {return;}
        if goal==Goal::Copy{
            if let Err(e)=self.copy_to_clipboard_async(msg,media,path,meta.clone(),clipboard_sequence){self.terminal_transfer(meta,Phase::Error,None);self.alert(&e);}
            return;
        }
        let profile=self.profile();let revision=self.transfer_revision(msg.chat_id,msg.id);
        self.busy.set(true);
        let mut spawned=false;
        let result = {
            let name = if media.kind == "photo" && msg.chat_id != 0 {
                format!("Фото-{}.jpg", msg.id)
            } else {
                media.name.clone()
            };
            let initial=self.save_directory(msg.chat_id,&name);
            file_ui::destination_in(self.gallery.owner(self.hwnd), &name,initial.as_deref()).and_then(|dest| {
                let Some(dest) = dest else { return Ok(()) };
                if self.locked.get()||self.profile()!=profile||!self.export_allowed(msg.chat_id)||self.transfer_revision(msg.chat_id,msg.id)!=revision {
                    return Err("Нет разрешения на сохранение.".into());
                }
                let existing=match std::fs::symlink_metadata(&dest){
                    Ok(_)=>{let fp=crate::file_tools::fingerprint(&dest).ok_or("Файл назначения недоступен или является ссылкой.")?;
                        if !modal::confirm_danger(self.hwnd,"Заменить существующий файл?",&format!("{dest}\nСуществующий файл будет заменён только после полного копирования."),"Заменить"){return Ok(())}Some(fp)},
                    Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,
                    Err(e)=>return Err(e.to_string())
                };
                if self.locked.get()||self.profile()!=profile||!self.export_allowed(msg.chat_id)||self.transfer_revision(msg.chat_id,msg.id)!=revision{return Err("Доступ к сохранению изменился.".into())}
                let source = path.to_owned();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let cancel=Arc::new(AtomicBool::new(false));let stop=cancel.clone();let progress=Arc::new(AtomicU64::new(0));let report=progress.clone();let mut save_meta=meta.clone();if let Some(row)=&mut save_meta{row.path=dest.clone();row.total=file_tools::fingerprint(path).map_or(row.total,|fp|fp.0);row.bytes=0;}
                let key=save_meta.as_ref().map_or_else(||TRANSFER_SERIAL.fetch_add(1,Ordering::Relaxed),|r|r.key);
                let neutral=!msg.protected&&!msg.restricted&&msg.archive_safe&&!msg.local_deleted&&!media.spoiler&&!secret_data::is_secret(msg.chat_id);
                let total=file_tools::fingerprint(path).map_or(0,|fp|fp.0);
                let handle = self.hwnd as isize;
                std::thread::Builder::new()
                    .name("hadal-save".into())
                    .spawn(move || {
                        let result = save_copy_stage(&source, &dest,existing,&stop,&report);
                        if tx.send(result).is_ok() {
                            PostMessageW(handle as HWND, SAVED, 0, 0);
                        }
                    })
                    .map_err(|_| "Не удалось начать сохранение.")?;
                self.files.borrow_mut().copies.push(CopyJob{rx,chat:msg.chat_id,message:msg.id,file:media.file.id,revision,profile:self.profile().map(|p|p.id).unwrap_or_default(),key,neutral,created:date_ui::now(),total,meta:save_meta,cancel,progress});spawned=true;
                Ok(())
            })
        };
        self.busy.set(self.locked.get());
        if !spawned{self.terminal_transfer(meta,if result.is_err(){Phase::Error}else if goal==Goal::Copy{Phase::Done}else{Phase::Cancelled},if goal==Goal::Copy{Some(path)}else{None});}
        if let Err(e) = result {
            self.alert(&e);
        }
    }
    pub unsafe fn saved(&self) {
        self.clipboard_saved();
        self.local_check_tick();
        let mut results=Vec::new();
        self.files.borrow_mut().copies.retain(|c|match c.rx.try_recv(){
            Ok(result)=>{results.push((result,c.cancel.load(Ordering::Acquire),c.chat,c.message,c.file,c.revision,c.profile.clone(),c.meta.clone()));false},
            Err(std::sync::mpsc::TryRecvError::Disconnected)=>{results.push((Err(std::io::Error::other("Копирование прервано")),c.cancel.load(Ordering::Acquire),c.chat,c.message,c.file,c.revision,c.profile.clone(),c.meta.clone()));false},_=>true});
        let mut failed=false;
        for (staged,cancel,chat,message,file,revision,p,meta) in results{
            if !self.profile().is_some_and(|x|x.id==p){continue}
            let allowed=!cancel&&!self.locked.get()&&self.export_allowed(chat)&&self.transfer_revision(chat,message)==revision&&!self.files.borrow().secret_excluded(file);
            // UI owns final rename after policy check; worker cannot commit.
            let ok=allowed&&staged.and_then(PreparedSave::commit).is_ok();
            if ok{self.count_export(chat);}else{failed|=allowed;}
            let path=meta.as_ref().map(|r|r.path.clone());
            self.terminal_transfer(meta,if ok{Phase::Done}else if !allowed{Phase::Cancelled}else{Phase::Error},path.as_deref());
        }
        if failed{self.alert("Не удалось сохранить файл. Проверь свободное место и доступ к папке.");}
    }
    pub(crate) fn export_allowed(&self, chat: i64) -> bool {
        let m = self.model.borrow();
        !m.stream&&!self.locked.get()&&(m.demo || m.ready && !self.resume.borrow().dev_archive.policy.denied(chat) && m.ids.get(&chat).is_some_and(|&i| !m.chats[i].private))
    }
    pub unsafe fn finish_waiting(&self) {
        self.transfer_maintenance();
        self.pump_backlog();
        self.local_check_tick();
        self.clipboard_saved();
        if self.busy.get() {
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
            return;
        }
        self.playback_tick();
        let mut files = self.files.borrow_mut();
        while let Some((mut task, file, path)) = files.ready.pop() {
            task.since=Instant::now();
            files.serial += 1;
            let token = files.serial;
            if !self.send(serde_json::json!({"@type":"getMessage","chat_id":task.chat,"message_id":task.id,"@extra":{"op":"export","token":token}})){
 let more=!files.ready.is_empty();drop(files);self.audio_fail(task.chat,task.id);self.terminal_transfer(task.meta,Phase::Unknown,None);
                if more{SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,500,None);}
                if task.goal!=Goal::Listen{self.alert("Не удалось проверить доступ к файлу.");}return;
 }
            files.verifying.insert(token, (task, file, path));
            SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,250,None);
        }
    }
    pub unsafe fn file_event(&self, v: &Value) -> bool {
        if self.emoji_sound_event(v){return true}
        let op = v["@extra"]["op"].as_str().unwrap_or("");
        if op == "queued_transfer" { self.backlog_checked(v); return true }
        if op == "clipboard_check" {
            self.clipboard_checked(v);
            return true;
        }
        if op=="transfer_action"{
            let token=v["@extra"]["token"].as_u64().unwrap_or_default();let req=self.files.borrow_mut().manager_requests.remove(&token);
            if let Some(req)=req{if self.busy.get(){self.files.borrow_mut().manager_timeout=true;SetTimer(self.hwnd,crate::timer_ids::TRANSFER_PROGRESS,250,None);return true}let scope=self.transfers_scope();let row=req.row;
                if scope.as_ref()!=Some(&req.scope){return true}if !self.file_tools_allowed(row.chat)||!archive_data::message_allowed(v)||archive_data::key(v)!=(row.chat,row.message){self.alert("Доступ к файлу не подтверждён.");return true}
                let Some(msg)=dialogs::message(v)else{return true};let Some(a)=msg.attachment.as_ref().filter(|a|a.file.id==row.file&&!a.spoiler)else{self.alert("Сообщение или вложение изменилось.");return true};
                if self.files.borrow().secret_excluded(row.file){return true}
                self.files.borrow_mut().remember_checked(a.file.clone());
                match req.action {
                    ManagerAction::Retry => self.retry_transfer(&row, &msg, req.scope),
                    ManagerAction::CheckLocal => self.check_interrupted(row, &msg, req.scope),
                    ManagerAction::CopyPath => {
                        if row.goal != "save" || row.path.is_empty() || file_tools::fingerprint(&row.path).is_none() {
                            self.alert("Файл больше недоступен.");
                        } else if let Err(e) = file_ui::clipboard(self.hwnd, &row.path) {
                            self.alert(&e);
                        }
                    }
                    ManagerAction::Preview=>{let path=if row.goal=="save"&&row.phase==Phase::Done&&!row.path.is_empty(){row.path}else{self.files.borrow().latest(&a.file).path.clone()};self.preview_document(&msg,a,&path);},
                    ManagerAction::Folder|ManagerAction::Open=>{
                        let latest=self.files.borrow().latest(&a.file).path.clone();
                        let path=if row.goal=="save"&&row.phase==Phase::Done&&!row.path.is_empty(){row.path}else{latest};
                        self.external_transfer_file(&msg,&path,req.action==ManagerAction::Open);
                    }
                }
            }return true
        }
        if op == "export" {
            let token = v["@extra"]["token"].as_u64().unwrap_or_default();
            let task = self.files.borrow_mut().verifying.remove(&token);
            if let Some((task, id, path)) = task {
                if self.busy.get() {
                    self.files.borrow_mut().ready.push((task, id, path));
                    SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
                    return true;
                }
                if let Some(msg) = dialogs::message(v).filter(|m| {
                    m.id == task.id
                        && m.chat_id == task.chat
                        && !m.protected
                        && !m.restricted
                        && self.export_allowed(task.chat)
                }) {
                    if let Some(media) = msg.attachment.as_ref().filter(|a| a.file.id == id) {
                        self.files.borrow_mut().remember_checked(media.file.clone());
                        let fresh=self.files.borrow().latest(&media.file).path.clone();
                        if fresh.is_empty()||file_tools::fingerprint(&fresh).is_none(){
                            // Never replay an old clipboard request or a save dialog automatically.
                            self.audio_fail(task.chat, task.id);
                            self.terminal_transfer(task.meta, Phase::Error, None);
                            if task.goal!=Goal::Listen{self.alert("Файл удалён из кэша. Загрузи его ещё раз.");}
                            return true;
                        }
                        let path=fresh;
                        if task.initiated{self.count_download(&msg,&path);}
                        let meta=task.meta.or_else(||self.transfer_meta(&msg,task.goal,&media.file).map(|mut row|{row.key=task.key;row}));
                        self.finish_file(&msg, media, task.goal, &path,meta,task.clipboard_sequence);
                        return true;
                    }
                }
                self.audio_fail(task.chat,task.id);self.terminal_transfer(task.meta,Phase::Error,None);
                if task.goal!=Goal::Listen{self.alert("Файл изменился или Telegram не разрешил сохранение.");}
            }
            return true;
        }
        if op=="cached_file_refresh"{
            let id=live::number(&v["@extra"]["file"]);
            let mut files=self.files.borrow_mut();
            let Some((_,profile,chat))=files.refresh_file.get(&id)else{return true};
            if files.secret_excluded(id)||self.locked.get()||self.profile().as_ref().map(|p|&p.id)!=Some(profile)||*chat!=0&&!self.resume.try_borrow().is_ok_and(|r|!r.dev_archive.policy.view_denied(*chat)){files.refresh_file.remove(&id);return true}
            if let Some(file)=File::parse(v).filter(|f|f.id==id){
                files.remember(file);files.invalidate_file(self.hwnd,id);
            }
            // On error retain the ID and throttle the next metadata request.
            return true
        }
        let update = v["@type"] == "updateFile";
        if !update && !matches!(op, "download" | "cancel_download"|"autoload"|"autoload_cancel") {
            return false;
        }
        if op=="autoload_cancel"{return true}
        if op=="cancel_download"{
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
            let id=live::number(&v["@extra"]["file"]);let token=v["@extra"]["token"].as_u64().unwrap_or_default();let ok=v["@type"]=="ok";
            let mut f=self.files.borrow_mut();let pending=if f.cancel_pending.get(&id).is_some_and(|(_,_,t)|*t==token){f.cancel_pending.remove(&id)}else{None};
            if let Some((row,_,_))=pending{if ok{let task=f.manual.remove(&id);f.manual_ack.remove(&id);drop(f);if let Some(task)=task{self.audio_fail(task.chat,task.id);}self.terminal_transfer(row,Phase::Cancelled,None);}else{f.paused.remove(&id);let active=f.manual.contains_key(&id);drop(f);if !active{self.terminal_transfer(row,Phase::Unknown,None);}self.alert("Telegram не подтвердил отмену загрузки.");}}
            else if !ok{drop(f);self.alert("Telegram не смог отменить загрузку.");}
            return true
        }
        if self.files.borrow().secret_excluded(live::number(&v["@extra"]["file"])){return true}
        if op=="autoload"&&!self.files.borrow().autos.contains_key(&live::number(&v["@extra"]["file"])){return true}
        if v["@type"] == "error" {
            let id = live::number(&v["@extra"]["file"]);
            let requested = {
                let mut files = self.files.borrow_mut();
                let manual=if op=="autoload"{None}else{files.manual_ack.remove(&id);files.manual.remove(&id)};
                if op=="cancel_download" {files.queued.remove(&id);}else{if let Some(f)=files.current.get_mut(&id){f.active=false;}files.retry_after(id); SetTimer(self.hwnd,RETRY_TIMER,2000,None);}
                manual
            };
            if self.gallery.file.get() == id && id > 0 {
                self.dismiss();
            }
            self.wake_backlog();
            let was_requested=requested.as_ref().is_some_and(|t|t.goal!=Goal::Listen);if let Some(t)=requested{self.audio_fail(t.chat,t.id);self.terminal_transfer(t.meta,Phase::Error,None);}
            if was_requested || op == "cancel_download" {
                self.alert("Telegram не смог выполнить запрос к файлу.");
            }
            return true;
        }
        let Some(f) = File::parse(if update { &v["file"] } else { v }) else {
            return true;
        };
        let id = f.id;
        if self.files.borrow().secret_excluded(id){return true}
        let done = !f.path.is_empty();
        let mut files = self.files.borrow_mut();
        let stopped =
            update && !done && !f.active && files.current.get(&id).is_some_and(|x| x.active);
        // Until the explicit unlimited request is acknowledged, an inactive
        // update may refer to the earlier bounded auto request, not the user.
        if op=="download"&&f.active&&files.manual.contains_key(&id){files.manual_ack.insert(id);}
        let manual_stopped=(stopped&&files.manual_ack.contains(&id))||op=="download"&&!done&&!f.active&&files.manual.contains_key(&id);
        if done{files.cancel_pending.remove(&id);}
        let waiting_cancel=files.cancel_pending.contains_key(&id);
        let pending = if done || manual_stopped&&!waiting_cancel {
            files.manual_ack.remove(&id);files.manual.remove(&id)
        } else {None};
        let path = f.path.clone();
        if stopped || (!done&&!f.active&&matches!(op,"download"|"autoload")) {
            if !files.paused.contains(&id){files.retry_after(id);SetTimer(self.hwnd,RETRY_TIMER,2000,None);}
        }
        files.remember(f);files.invalidate_file(self.hwnd,id);
        drop(files);self.autoload_enforce();
        if self.gallery.file.get() == id {
            self.gallery.repaint();
        }
        if let Some(task) = pending {
            self.wake_backlog();
            if done && task.goal == Goal::Save && self.gallery.file.get() == id
                && self.ui.borrow().zoom == Some(task.id) && self.model.borrow().current_id() == Some(task.chat) {
                self.gallery.ready();
            }
            if manual_stopped {
                if waiting_cancel{return true}
                if task.goal == Goal::View {
                    self.dismiss();
                }
                self.audio_fail(task.chat,task.id);self.terminal_transfer(task.meta,Phase::Error,None);
                if task.goal!=Goal::Listen{self.alert("Загрузка прервалась. Можно запустить её снова.");}
                return true;
            }
            if matches!(task.goal, Goal::Save | Goal::Copy | Goal::Preview)||task.meta.is_some()||task.neutral {
                self.files.borrow_mut().ready.push((task, id, path));
                self.finish_waiting();
                return true;
            }
            let message = {
                let m = self.model.borrow();
                m.row(task.id)
                    .filter(|r| r.data.chat_id == task.chat)
                    .map(|r| r.data.clone())
            }.or_else(|| if task.goal == Goal::View {
                self.gallery_download_message(task.chat,task.id,id)
            } else { None });
            if let Some(msg) = message {
                if let Some(a) = msg.attachment.as_ref().filter(|a| a.file.id == id) {
                    if task.initiated{self.count_download(&msg,&path);}
                    self.finish_file(&msg, a, task.goal, &path,task.meta,task.clipboard_sequence);
                }
            }
        }
        true
    }
}

// Write a fresh file in the chosen directory, then replace only after a complete copy.
// Even a hard link to the source must never truncate the original.
// Worker creates and flushes a stage; UI exclusively authorizes publication.
struct PreparedSave{temp:Option<std::path::PathBuf>,dest:std::path::PathBuf,existing:Option<(u64,u64)>,_source:std::fs::File,_source_dirs:Vec<std::fs::File>,_dest_dirs:Vec<std::fs::File>}
impl Drop for PreparedSave{fn drop(&mut self){if let Some(path)=self.temp.take(){let _=std::fs::remove_file(path);}}}
impl PreparedSave{
    fn commit(mut self)->std::io::Result<()>{
        use std::{io,os::windows::ffi::OsStrExt,path::Path};
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW,MOVEFILE_REPLACE_EXISTING,MOVEFILE_WRITE_THROUGH};
        let Some(temp)=self.temp.as_ref()else{return Ok(())};
        if self.existing.is_some()&&self.dest.to_str().and_then(file_tools::fingerprint)!=self.existing{return Err(io::Error::other("Файл назначения изменился"))}
        let wide=|p:&Path|p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if unsafe{MoveFileExW(wide(temp).as_ptr(),wide(&self.dest).as_ptr(),(if self.existing.is_some(){MOVEFILE_REPLACE_EXISTING}else{0})|MOVEFILE_WRITE_THROUGH)}==0{return Err(io::Error::last_os_error())}
        self.temp.take();Ok(())
    }
}
#[cfg(test)]
fn save_copy(source:&str,dest:&str,existing:Option<(u64,u64)>)->std::io::Result<()>{save_copy_cancel(source,dest,existing,&AtomicBool::new(false),&AtomicU64::new(0))}
#[cfg(test)]
fn save_copy_cancel(source:&str,dest:&str,existing:Option<(u64,u64)>,cancel:&AtomicBool,progress:&AtomicU64)->std::io::Result<()>{
    let stage=save_copy_stage(source,dest,existing,cancel,progress)?;
    if cancel.load(Ordering::Acquire){return Err(std::io::Error::other("Отменено"))}stage.commit()
}
fn save_copy_stage(source:&str,dest:&str,existing:Option<(u64,u64)>,cancel:&AtomicBool,progress:&AtomicU64)->std::io::Result<PreparedSave>{
    use std::{fs,io,path::Path,os::windows::fs::{OpenOptionsExt,MetadataExt}};
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ};
    let dst=Path::new(dest);let src=Path::new(source);
    if !crate::file_tools::local(dest)||!crate::file_tools::local(source){return Err(io::Error::other("Локальный безопасный путь обязателен"))}
    let src_dirs=crate::update_winfile::lock_dirs(src.parent().ok_or(io::ErrorKind::InvalidInput)?).map_err(io::Error::other)?;
    let mut input=fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(src)?;
    let meta=input.metadata()?;if !meta.is_file()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err(io::Error::other("Небезопасный исходный файл"))}
    let dir=dst.parent().ok_or(io::ErrorKind::InvalidInput)?;let dirs=crate::update_winfile::lock_dirs(dir).map_err(io::Error::other)?;
    if fs::canonicalize(src).ok().is_some_and(|p|Some(p)==fs::canonicalize(dst).ok()){
        return Ok(PreparedSave{temp:None,dest:dst.to_owned(),existing,_source:input,_source_dirs:src_dirs,_dest_dirs:dirs})
    }
    let temp=dir.join(format!(".hadal-{}-{}.tmp",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
    let mut out=fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let result=(||{
        use std::io::{Read,Write};let mut block=vec![0u8;1024*1024];loop{if cancel.load(Ordering::Acquire){return Err(io::Error::other("Отменено"))}let n=input.read(&mut block)?;if n==0{break}out.write_all(&block[..n])?;progress.fetch_add(n as u64,Ordering::Relaxed);}
        if cancel.load(Ordering::Acquire){return Err(io::Error::other("Отменено"))}out.sync_all()?;Ok(())
    })();drop(out);
    if let Err(e)=result{let _=fs::remove_file(&temp);return Err(e)}
    Ok(PreparedSave{temp:Some(temp),dest:dst.to_owned(),existing,_source:input,_source_dirs:src_dirs,_dest_dirs:dirs})
}


#[cfg(test)]
mod save_tests{
 use super::*;
 #[test] fn cancelled_copy_never_replaces_destination(){
  let root=std::env::temp_dir().join(format!("hadal-cancel-copy-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));std::fs::create_dir(&root).unwrap();
  let source=root.join("source.txt");let dest=root.join("dest.txt");std::fs::write(&source,b"new").unwrap();std::fs::write(&dest,b"old").unwrap();
  let dst=dest.to_str().unwrap();let fp=crate::file_tools::fingerprint(dst).unwrap();assert!(save_copy_cancel(source.to_str().unwrap(),dst,Some(fp),&AtomicBool::new(true),&AtomicU64::new(0)).is_err());assert_eq!(std::fs::read(&dest).unwrap(),b"old");assert_eq!(std::fs::read_dir(&root).unwrap().count(),2);std::fs::remove_dir_all(root).unwrap();
 }
 #[test]fn staged_copy_requires_final_ui_authorization(){
  let root=std::env::temp_dir().join(format!("hadal-stage-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));std::fs::create_dir(&root).unwrap();
  let source=root.join("src.txt");let dest=root.join("dst.txt");std::fs::write(&source,b"new").unwrap();std::fs::write(&dest,b"old").unwrap();
  let stage=save_copy_stage(source.to_str().unwrap(),dest.to_str().unwrap(),crate::file_tools::fingerprint(dest.to_str().unwrap()),&AtomicBool::new(false),&AtomicU64::new(0)).unwrap();
  assert_eq!(std::fs::read(&dest).unwrap(),b"old");assert_eq!(std::fs::read_dir(&root).unwrap().count(),3);
  drop(stage);assert_eq!(std::fs::read(&dest).unwrap(),b"old");assert_eq!(std::fs::read_dir(&root).unwrap().count(),2);std::fs::remove_dir_all(root).unwrap();
 }
 #[test] fn explicit_conflict_and_atomic_copy(){
  let root=std::env::temp_dir().join(format!("hadal-save-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
  std::fs::create_dir(&root).unwrap();
  let source=root.join("a.txt");let dest=root.join("b.txt");let src=source.to_str().unwrap();let dst=dest.to_str().unwrap();
  std::fs::write(&source,b"payload").unwrap();std::fs::write(&dest,b"original").unwrap();
  assert!(save_copy(src,dst,None).is_err());assert_eq!(std::fs::read(&dest).unwrap(),b"original");
  let fp=crate::file_tools::fingerprint(dst).unwrap();std::fs::write(&dest,b"different bytes").unwrap();
  assert!(save_copy(src,dst,Some(fp)).is_err());assert_eq!(std::fs::read(&dest).unwrap(),b"different bytes");
  let fp=crate::file_tools::fingerprint(dst).unwrap();assert!(save_copy(src,dst,Some(fp)).is_ok());assert_eq!(std::fs::read(&dest).unwrap(),b"payload");
  std::fs::remove_dir_all(root).unwrap();
 }
}


#[cfg(test)]
mod current_cache_tests {
 use super::*;
 fn file(id:i64,path:bool,active:bool)->File{File{id,path:if path{format!("C:/synthetic/{id}")}else{String::new()},active,..Default::default()}}
 #[test]
 fn completed_cache_evicts_only_one_and_preserves_visible_and_recent(){
  let mut files=Files::default();
  for id in 1..=1024 {files.remember(file(id,true,false));}
  files.file_targets.push((1,RECT{left:0,top:0,right:10,bottom:10}));
  files.touch_file(1023);
  files.current_seen.insert(2,Instant::now()-Duration::from_secs(20));
  files.remember(file(1025,true,false));
  assert_eq!(files.current.len(),1024);
  assert_eq!(files.evicted_complete.len(),1);
  assert!(files.evicted_complete.contains_key(&2));
  assert!(files.current.contains_key(&1)&&files.current.contains_key(&1023));
  assert!(!files.latest(&file(1024,false,false)).path.is_empty());
  files.exclude_secret_ids(&[2,1023].into_iter().collect());
  assert!(!files.evicted_complete.contains_key(&2)&&!files.current.contains_key(&1023));
 }
 #[test]
 fn indexed_visible_victim_matches_original_full_scan(){
  let mut files=Files::default();for id in 1..=1024{files.remember(file(id,true,id%17==0));files.current_seen.insert(id,Instant::now()-Duration::from_secs(id as u64));}
  for n in [0,4,8,9,64,256,512]{files.file_targets.clear();for i in 0..n{files.file_targets.push(((i*97%1024+1)as i64,RECT{left:0,top:0,right:10,bottom:10}));}
   let old=||files.current.iter().filter(|(k,f)|!f.active&&!f.uploading&&!files.manual.contains_key(*k)&&!files.queued.contains_key(*k)).min_by_key(|(k,_)|(files.file_targets.iter().any(|(target,_)|target==*k),files.current_seen.get(*k).copied())).map(|(&id,_)|id);
   assert_eq!(files.current_victim(),old());if n>=9{let mut b=vec![];let mut a=vec![];for i in 0..100{if i%2==0{let t=Instant::now();std::hint::black_box(old());b.push(t.elapsed().as_nanos());let t=Instant::now();std::hint::black_box(files.current_victim());a.push(t.elapsed().as_nanos());}else{let t=Instant::now();std::hint::black_box(files.current_victim());a.push(t.elapsed().as_nanos());let t=Instant::now();std::hint::black_box(old());b.push(t.elapsed().as_nanos());}}b.sort_unstable();a.sort_unstable();eprintln!("1024 file entries / {n} visible targets: old p95={}ns new p95={}ns",b[94],a[94]);}
  }
 }
 #[test]
 fn active_saturation_never_grows_metadata_map(){
  let mut files=Files::default();
  for id in 1..=1025 {files.remember(file(id,false,true));}
  assert_eq!(files.current.len(),1024);
  assert_eq!(files.current_seen.len(),1024);
  files.remember(file(1200,true,false));
  assert_eq!(files.current.len(),1024);
  assert!(files.evicted_complete.contains_key(&1200));
 }
}
