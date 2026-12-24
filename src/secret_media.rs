//! Explicit protected secret-chat media. Download through TDLib only; a
//! separate WDA window, fresh message authorization, real openMessageContent
//! ACK, continuous press for tap-only media, bounded local cleanup journal.
use super::*;
#[path="secret_playback.rs"]mod playback;
use crate::tgs::codec::{self,SecretBytes};
use data::MediaKind;
use std::{io::{Read,Write},path::Path,os::windows::fs::{MetadataExt,OpenOptionsExt},sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc::{self,Receiver}}};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_ATTRIBUTE_OFFLINE,FILE_ATTRIBUTE_DEVICE,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum Phase{Checking,Downloading,Preparing,AwaitHold,Opening,Playing}
struct MemoryInput{bytes:SecretBytes,hint:&'static str,video:bool,converted:bool}
struct SensitiveText(String);
impl Drop for SensitiveText{fn drop(&mut self){config::wipe(&mut self.0);}}
struct PrivatePath(String);
impl Drop for PrivatePath{fn drop(&mut self){config::wipe(&mut self.0);}}
static NEXT_MEDIA_VIEW:AtomicU64=AtomicU64::new(1);
pub(super) struct MediaView{
    token:u64,pub mid:i64,pub desc:data::Media,phase:Phase,path:PrivatePath,phase_since:Instant,hold_pressed:bool,revealed_at:Option<Instant>,
    frame_rx:Option<Receiver<Option<pictures::SecretFrame>>>,frame:Option<pictures::SecretFrame>,
    codec_rx:Option<Receiver<Option<MemoryInput>>>,cancel:Arc<AtomicBool>,player:Option<playback::Playback>,child:HWND,
    gif:Option<crate::gif_player::GifPlayer>,sticker:Option<crate::tgs::SecretTgs>,text:Option<SensitiveText>,caption:Option<SensitiveText>,
    export_target:Option<PrivatePath>,cleanup:bool,converted:bool,
}
impl Drop for MediaView{fn drop(&mut self){self.cancel.store(true,Ordering::Release);unsafe{if !self.child.is_null(){ShowWindow(self.child,SW_HIDE);}}self.player.take();self.gif.take();self.sticker.take();self.frame.take();self.text.take();self.caption.take();unsafe{if !self.child.is_null(){DestroyWindow(self.child);}}}}
impl MediaView{
    fn new(token:u64,mid:i64,desc:data::Media,export_target:Option<String>)->Self{Self{token,mid,desc,phase:Phase::Checking,path:PrivatePath(String::new()),phase_since:Instant::now(),hold_pressed:false,revealed_at:None,frame_rx:None,frame:None,codec_rx:None,cancel:Arc::new(AtomicBool::new(false)),player:None,child:null_mut(),gif:None,sticker:None,text:None,caption:None,export_target:export_target.map(PrivatePath),cleanup:false,converted:false}}
    fn phase(&mut self,p:Phase){self.phase=p;self.phase_since=Instant::now();}
    pub(super) unsafe fn paint(&self,dc:HDC,r:RECT){if self.phase!=Phase::Playing{return}if let Some(f)=&self.frame{f.paint(dc,r)}if let Some(g)=&self.gif{g.draw(dc,r);}if let Some(s)=&self.sticker{s.paint(dc,r);}if let Some(text)=&self.text{let mut rect=r;let mut w=accounts::wide(&text.0);SetTextColor(dc,rgb(view::theme().ink));DrawTextW(dc,w.as_ptr(),(w.len()-1)as i32,&mut rect,DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL|DT_END_ELLIPSIS);for x in &mut w{std::ptr::write_volatile(x,0);}}if let Some(c)=&self.caption{let mut rect=RECT{left:r.left,top:r.bottom+4,right:r.right,bottom:r.bottom+52};let mut w=accounts::wide(&c.0);SetTextColor(dc,rgb(view::theme().ink));DrawTextW(dc,w.as_ptr(),(w.len()-1)as i32,&mut rect,DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL|DT_END_ELLIPSIS);for x in &mut w{std::ptr::write_volatile(x,0);}}}
    pub(super) unsafe fn place(&self,r:RECT){if !self.child.is_null(){let (width,height)=((r.right-r.left).max(1),(r.bottom-r.top).max(1));MoveWindow(self.child,r.left,r.top,width,height,1);if let Some(p)=&self.player{p.resize(width,height);}}}
    pub(super) fn status(&self)->&'static str{match self.phase{Phase::Checking=>"Проверяю сообщение в Telegram…",Phase::Downloading=>"Загружаю в изолированное хранилище Telegram…",Phase::Preparing=>"Подготавливаю защищённый нативный просмотр…",Phase::AwaitHold=>"Удерживай эту полоску, чтобы увидеть содержимое",Phase::Opening=>"Telegram подтверждает открытие…",Phase::Playing if self.desc.hold=>"Отпусти кнопку, чтобы закрыть просмотр",Phase::Playing if self.player.as_ref().is_some_and(|p|p.paused())||self.gif.as_ref().is_some_and(|p|!p.playing())=>"Пауза · нажми здесь для продолжения",Phase::Playing if self.player.is_some()||self.gif.is_some()=>"Защищённое воспроизведение · нажми здесь для паузы",Phase::Playing=>"Защищённый просмотр · «Закрыть» для выхода"}}
    fn focused(hwnd:HWND)->bool{unsafe{let f=GetForegroundWindow();(f==hwnd||IsChild(hwnd,f)!=0)&&IsIconic(hwnd)==0&&capture_protected(hwnd)}}
    fn ready(&self)->bool{self.export_target.is_some()||self.frame.is_some()||self.gif.is_some()||self.sticker.as_ref().is_some_and(|s|s.ready())||self.text.is_some()}
    unsafe fn start_play(&mut self)->bool{
        if let Some(p)=self.player.as_mut(){if !p.start(){return false}if p.has_video()&&!self.child.is_null(){let mut r:RECT=zeroed();GetClientRect(self.child,&mut r);p.resize(r.right,r.bottom);ShowWindow(self.child,SW_SHOW);}}
        if let Some(g)=self.gif.as_mut(){if !g.playing(){g.toggle();}}
        self.phase(Phase::Playing);self.revealed_at=Some(Instant::now());true
    }
}
pub(super) fn hold_rect(hwnd:HWND)->RECT{unsafe{let mut r:RECT=zeroed();GetClientRect(hwnd,&mut r);RECT{left:12,top:118,right:r.right-12,bottom:151}}}
pub(super) fn media_rect(hwnd:HWND)->RECT{unsafe{let mut r:RECT=zeroed();GetClientRect(hwnd,&mut r);RECT{left:12,top:155,right:r.right-12,bottom:(r.bottom-142).max(156)}}}
pub(super) fn capture_protected(hwnd:HWND)->bool{unsafe{let mut affinity=0u32;let mut composition=0;windows_sys::Win32::Graphics::Dwm::DwmIsCompositionEnabled(&mut composition)>=0&&composition!=0&&GetWindowDisplayAffinity(hwnd,&mut affinity)!=0&&matches!(affinity,WDA_EXCLUDEFROMCAPTURE|WDA_MONITOR)}}
pub(super) fn local_safe(raw:&str)->Option<String>{let path=pictures::local_name(raw)?;let file=Path::new(&path);for sub in file.ancestors(){if sub.as_os_str().is_empty(){continue}let md=std::fs::symlink_metadata(sub).ok()?;if md.file_attributes()&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|FILE_ATTRIBUTE_DEVICE)!=0{return None}}file.is_file().then_some(path)}
fn owned_path(p:&profiles::Profile,file:&Value)->Option<String>{
    if file["local"]["can_be_deleted"]!=true{return None}let path=local_safe(file["local"]["path"].as_str()?)?;
    let (_,root)=profiles::directories(p).ok()?;let canon=std::fs::canonicalize(&path).ok()?;let root=std::fs::canonicalize(root).ok()?;canon.starts_with(&root).then_some(path)
}
fn same_file_size(v:&Value,path:&str)->bool{let len=data::num(&v["size"]);len<=0||std::fs::metadata(path).is_ok_and(|m|m.len()==len as u64)}
fn matching_file(v:&Value,id:i64)->Option<&Value>{if v["@type"]=="file"&&data::num(&v["id"])==id{return Some(v)}match v{Value::Object(o)=>o.values().find_map(|x|matching_file(x,id)),Value::Array(a)=>a.iter().find_map(|x|matching_file(x,id)),_=>None}}
fn image_signature(b:&[u8])->bool{b.starts_with(b"\xff\xd8")||b.starts_with(b"\x89PNG\r\n\x1a\n")||b.starts_with(b"BM")||b.starts_with(b"GIF87a")||b.starts_with(b"GIF89a")||b.starts_with(b"RIFF")&&b.get(8..12)==Some(b"WEBP")}
fn read_prefix(path:&str)->Option<SecretBytes>{let p=Path::new(path);let _dirs=crate::tgs_worker::lock_dirs(p.parent()?)?;let mut f=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).ok()?;let m=f.metadata().ok()?;if !m.is_file()||m.file_attributes()&(FILE_ATTRIBUTE_REPARSE_POINT|FILE_ATTRIBUTE_OFFLINE|FILE_ATTRIBUTE_DEVICE)!=0{return None}let mut b=SecretBytes(vec![0;64]);let n=f.read(&mut b.0).ok()?;b.0.truncate(n);Some(b)}
fn scrubbed_notice(w:&mut ChatWindow,text:&str){config::wipe(&mut w.notice);w.notice=text.into();}

/// The selected destination belongs to the user. Reject reparse points,
/// overwrite/collision and directories inside our private TDLib cache.
fn export_document(source:&str,dest:&str,profile:&profiles::Profile,max:u64)->bool{
    let Some(name)=pictures::local_name(dest)else{return false};let p=Path::new(&name);let Some(parent)=p.parent()else{return false};
    for sub in parent.ancestors(){if sub.as_os_str().is_empty(){continue}let Ok(md)=std::fs::symlink_metadata(sub)else{return false};if !md.is_dir()||md.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return false}}
    let Ok(parent)=std::fs::canonicalize(parent)else{return false};let Ok((db,cache))=profiles::directories(profile)else{return false};if [db,cache].iter().any(|d|std::fs::canonicalize(d).is_ok_and(|base|parent.starts_with(base))){return false}
    let Some(bytes)=codec::secret_bytes(source,max)else{return false};let Ok(mut out)=std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p)else{return false};
    let ok=out.write_all(&bytes.0).and_then(|_|out.sync_all()).is_ok();drop(out);if !ok{let _=std::fs::remove_file(p);}ok
}

impl App{
    fn media_journal(&self,ids:&BTreeSet<i64>)->bool{self.profile().is_some_and(|p|profiles::secret_media_cleanup(&p,Some(&json!({"me":self.model.borrow().me,"files":ids}))).is_ok())}
    pub(crate) unsafe fn secret_restore_cleanup(&self){let Some(p)=self.profile()else{return};let Ok(v)=profiles::secret_media_cleanup(&p,None)else{return};let me=self.model.borrow().me;let ids=if v.is_null(){BTreeSet::new()}else{if data::num(&v["me"])!=me{return}let Some(a)=v["files"].as_array()else{return};if a.len()>64{return}a.iter().map(data::num).filter(|x|*x>0).collect::<BTreeSet<_>>()};self.files.borrow_mut().exclude_secret_ids(&ids);self.secret.borrow_mut().cleanup_ready=true;self.secret.borrow_mut().cleanup=ids.clone();self.secret.borrow_mut().known_files.extend(&ids);for id in ids{self.media_cleanup(id);}}
    fn media_cleanup(&self,id:i64){if !self.secret.borrow().cleanup.contains(&id){return}self.secret_req(0,0,"media_cancel",json!({"@type":"cancelDownloadFile","file_id":id,"only_if_pending":false}));}
    fn media_clear_marker(&self,id:i64){let mut ids=self.secret.borrow().cleanup.clone();ids.remove(&id);if self.media_journal(&ids){self.secret.borrow_mut().cleanup=ids;}}
    pub(super) unsafe fn secret_media_close(&self){let media=self.secret.borrow_mut().win.as_mut().and_then(|w|w.media.take().map(|m|(w.hwnd,m)));if let Some((hwnd,v))=media{let file=v.desc.file;let cleanup=v.cleanup;let hold=v.hold_pressed;drop(v);if hold&&GetCapture()==hwnd{ReleaseCapture();}if cleanup{self.media_cleanup(file);}if IsWindow(hwnd)!=0{SetTimer(hwnd,TIMER,200,None);InvalidateRect(hwnd,null(),0);}}}
    unsafe fn media_fail(&self,text:&str){self.secret_media_close();if let Some(w)=self.secret.borrow_mut().win.as_mut(){scrubbed_notice(w,text);InvalidateRect(w.hwnd,null(),0);}}
    pub(super) unsafe fn secret_media_command(&self,export:bool){
        if self.secret.borrow().win.as_ref().is_some_and(|w|w.media.is_some()){self.secret_media_close();return}
        let Some((chat,gen,hwnd,mid,desc,mut name))=({let s=self.secret.borrow();s.win.as_ref().and_then(|w|{let m=s.chats.get(&w.chat)?;if m.state!="ready"||!m.verified||w.fingerprint{return None}if w.send_pending{return None}let mid=w.selected?;let row=w.rows.get(&mid)?;if row.ttl.is_some()&&w.view_pending.as_ref().is_some_and(|(_,ids,_)|ids.contains(&mid)){return None}Some((w.chat,w.generation,w.hwnd,mid,row.media?,row.media_name.clone().unwrap_or_else(||"Файл".into())))})})else{return};
        let target=if export{if !desc.export{config::wipe(&mut name);return}let dest=file_ui::destination(hwnd,&name);config::wipe(&mut name);match dest{Ok(Some(p))=>Some(p),_=>return}}else{config::wipe(&mut name);None};
        let mut target=target;let still={let s=self.secret.borrow();s.win.as_ref().is_some_and(|w|w.chat==chat&&w.generation==gen&&w.selected==Some(mid)&&w.media.is_none()&&w.rows.get(&mid).is_some_and(|r|r.media==Some(desc))&&s.chats.get(&chat).is_some_and(|m|m.verified&&m.state=="ready"))};if !still||!self.secret_allowed(){if let Some(p)=target.as_mut(){config::wipe(p);}return}
        let token=NEXT_MEDIA_VIEW.fetch_add(1,Ordering::Relaxed);if token==0{return}
        if !self.secret_req(chat,gen,"media_check",json!({"@type":"getMessage","chat_id":chat,"message_id":mid,"@extra":{"view_token":token}})){if let Some(p)=target.as_mut(){config::wipe(p);}return}
        if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==gen){w.media=Some(MediaView::new(token,mid,desc,target.take()));SetTimer(w.hwnd,TIMER,50,None);scrubbed_notice(w,"");InvalidateRect(w.hwnd,null(),0);}if let Some(p)=target.as_mut(){config::wipe(p);}
    }
    pub(super) unsafe fn secret_hold_down(&self,hwnd:HWND,x:i32,y:i32)->bool{
        let r=hold_rect(hwnd);if x<r.left||x>=r.right||y<r.top||y>=r.bottom{return false}
        let need={let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut().filter(|w|w.hwnd==hwnd)else{return false};let Some(v)=w.media.as_mut()else{return false};if v.phase==Phase::Playing&&!v.desc.hold{if let Some(p)=v.player.as_mut(){p.toggle();}if let Some(g)=v.gif.as_mut(){g.toggle();}InvalidateRect(hwnd,null(),0);return true}if v.phase!=Phase::AwaitHold||!v.desc.hold{return true}v.hold_pressed=true;true};
        if need{SetCapture(hwnd);if GetCapture()!=hwnd{self.secret_media_close();return true}self.media_request_open();}true
    }
    pub(super) unsafe fn secret_hold_release(&self,hwnd:HWND)->bool{let was=self.secret.borrow().win.as_ref().filter(|w|w.hwnd==hwnd).and_then(|w|w.media.as_ref()).is_some_and(|v|v.hold_pressed);if was{self.secret_media_close();}was}
    pub(super) fn secret_media_retry(&self){let now=Instant::now();let ids={let mut s=self.secret.borrow_mut();if s.cleanup_last.is_some_and(|x|now.duration_since(x)<Duration::from_secs(8)){return}s.cleanup_last=Some(now);let active=s.win.as_ref().and_then(|w|w.media.as_ref()).map(|m|m.desc.file);s.cleanup.iter().copied().filter(|id|Some(*id)!=active).collect::<Vec<_>>()};for id in ids{self.media_cleanup(id);}}
    pub(super) fn secret_media_valid(&self)->bool{if !self.secret_allowed(){return false}let s=self.secret.borrow();s.win.as_ref().is_some_and(|w|s.chats.get(&w.chat).is_some_and(|m|m.verified&&m.state=="ready")&&w.media.as_ref().is_some_and(|v|w.rows.get(&v.mid).is_some_and(|r|r.media==Some(v.desc)&&r.expiry.is_none_or(|e|e>Instant::now()))))}
    pub(super) unsafe fn secret_media_tick(&self,active:bool){
        if !self.secret.borrow().win.as_ref().is_some_and(|w|w.media.is_some()){return}
        if !active||!self.secret_media_valid(){self.secret_media_close();return}
        let mut begin=false;let mut bad=false;let mut ended=false;let mut retry=false;
        {let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut()else{return};let Some(v)=w.media.as_mut()else{return};
            // High-priority fail closed even if focus/capture-loss messages are
            // missed by a child HWND or driver. Never keep a held frame visible.
            if v.hold_pressed&&(GetCapture()!=w.hwnd||GetAsyncKeyState(VK_LBUTTON as i32)>=0){bad=true;}
            if !bad&&v.phase!=Phase::Playing&&v.phase_since.elapsed()>Duration::from_secs(match v.phase{Phase::Downloading|Phase::Preparing=>190,Phase::AwaitHold=>30,_=>20}){bad=true;}
            if !bad&&v.phase==Phase::Preparing{
                let mut ready=v.ready();
                if let Some(rx)=v.frame_rx.as_ref(){match rx.try_recv(){Ok(Some(f))=>{v.frame=Some(f);v.frame_rx=None;ready=true},Ok(None)|Err(mpsc::TryRecvError::Disconnected)=>bad=true,_=>{}}}
                if let Some(rx)=v.codec_rx.as_ref(){match rx.try_recv(){Ok(Some(i))=>{v.codec_rx=None;v.converted=i.converted;v.player=playback::Playback::prepare(v.child,&i.bytes.0,i.hint,i.video);if v.player.is_none(){if v.converted{bad=true}else{retry=true;}}},Ok(None)|Err(mpsc::TryRecvError::Disconnected)=>bad=true,_=>{}}}
                if let Some(p)=v.player.as_mut(){match p.poll(){playback::Poll::Ready=>ready=true,playback::Poll::Failed|playback::Poll::Ended=>if v.converted{bad=true}else{retry=true},_=>{}}}
                if let Some(sticker)=v.sticker.as_mut(){sticker.tick(None);if sticker.failed(){bad=true}if sticker.ready(){ready=true}}
                if ready&&!bad&&!retry{if v.desc.hold{v.phase(Phase::AwaitHold);}else{begin=true;}InvalidateRect(w.hwnd,null(),0);}
            }else if !bad&&v.phase==Phase::Playing{
                if let Some(p)=v.player.as_mut(){match p.poll(){playback::Poll::Ended=>ended=true,playback::Poll::Failed=>bad=true,_=>{}}}
                if let Some(g)=v.gif.as_mut(){if g.tick(){InvalidateRect(w.hwnd,null(),0);}}
                if let Some(sticker)=v.sticker.as_mut(){let time=v.revealed_at.map(|t|t.elapsed().as_millis().min(u32::MAX as u128)as u32);if sticker.tick(time){InvalidateRect(w.hwnd,null(),0);}if sticker.failed(){bad=true;}}
            }
            if retry{v.player.take();v.codec_rx=None;}
        }
        if bad{self.media_fail("Просмотр закрыт: право, состояние окна или декодирование не подтверждено.");return}if ended{self.secret_media_close();return}
        if retry{if !self.media_start_codec(true){self.media_fail("Не удалось подготовить безопасное воспроизведение.");}return}
        if begin{self.media_request_open();}
    }
    // Start the server timer only when the image/decoder is ready and the
    // user actually starts the protected hold; never during prefetch.
    unsafe fn media_request_open(&self){if !self.secret_media_valid(){self.secret_media_close();return}let data={let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut()else{return};let Some(v)=w.media.as_mut()else{return};if !matches!(v.phase,Phase::Preparing|Phase::AwaitHold)||!MediaView::focused(w.hwnd)||v.desc.hold&&(!v.hold_pressed||GetCapture()!=w.hwnd||GetAsyncKeyState(VK_LBUTTON as i32)>=0){return}v.phase(Phase::Opening);(w.chat,w.generation,v.mid,v.token)};
        if !self.secret_req(data.0,data.1,"media_open",json!({"@type":"openMessageContent","chat_id":data.0,"message_id":data.2,"@extra":{"view_token":data.3}})){self.secret_media_close();}
    }
    pub(super) unsafe fn secret_media_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let action=v["@extra"]["action"].as_str().unwrap_or("");let id=data::num(&v["@extra"]["file"]);
        if v["@extra"]["op"]=="secret_chat"&&action=="media_cancel"{self.secret_req(0,0,"media_cleanup_get",json!({"@type":"getFile","file_id":id}));return true}
        if v["@extra"]["op"]=="secret_chat"&&action=="media_delete"{if ty=="ok"{self.media_clear_marker(id);}return true}
        if v["@extra"]["op"]=="secret_chat"&&action=="media_cleanup_get"{if ty=="file"&&self.secret.borrow().cleanup.contains(&id){self.media_discard_file(id,v);}return true}
        if ty=="updateFile"{let f=&v["file"];let id=data::num(&f["id"]);if !self.secret.borrow().known_files.contains(&id){return false}
            if self.secret.borrow().win.as_ref().and_then(|w|w.media.as_ref()).is_some_and(|m|m.desc.file==id&&m.phase==Phase::Downloading){self.media_download(f);}else if self.secret.borrow().cleanup.contains(&id)&&!self.secret.borrow().win.as_ref().and_then(|w|w.media.as_ref()).is_some_and(|m|m.desc.file==id){self.media_discard_file(id,f);}return true}
        if v["@extra"]["op"]!="secret_chat"||!action.starts_with("media_"){return false}
        let chat=data::num(&v["@extra"]["chat"]);let gen=v["@extra"]["generation"].as_u64().unwrap_or_default();
        let Some((mid,desc,phase,token))=self.secret.borrow().win.as_ref().filter(|w|w.chat==chat&&w.generation==gen).and_then(|w|w.media.as_ref().filter(|m|data::media_reply_matches(&v["@extra"],w.chat,w.generation,m.token,m.mid,m.desc.file)).map(|m|(m.mid,m.desc,m.phase,m.token)))else{return true};
        if ty=="error"||!self.secret_media_valid(){self.media_fail("Telegram отклонил просмотр или сообщение уже недоступно.");return true}
        match action{
            "media_check" if ty=="message"&&phase==Phase::Checking=>{
                let mut ids=BTreeSet::new();data::files(v,&mut ids);self.secret.borrow_mut().known_files.extend(&ids);self.files.borrow_mut().exclude_secret_ids(&ids);
                if data::num(&v["id"])!=mid||data::num(&v["chat_id"])!=chat||data::media(v)!=Some(desc){self.media_fail("Содержимое или разрешение изменилось в Telegram.");return true}
                // Match authoritative remaining lifetime before any preparation.
                if let Some(left)=data::lifespan(v){let at=Instant::now()+Duration::from_secs_f64(left.min(366.*86400.));if let Some(w)=self.secret.borrow_mut().win.as_mut(){if let Some(r)=w.rows.get_mut(&mid){r.expiry=Some(r.expiry.map_or(at,|x|x.min(at)));w.deadlines.insert(mid,r.expiry.unwrap());}}}
                let mut caption=crate::rich_semantics::masked(v["content"]["caption"]["text"].as_str().unwrap_or_default(),&v["content"]["caption"]);if !caption.is_empty(){let visible=caption.chars().take(4096).collect();if let Some(w)=self.secret.borrow_mut().win.as_mut(){if let Some(m)=w.media.as_mut(){m.caption=Some(SensitiveText(visible));}}}config::wipe(&mut caption);
                let Some(f)=matching_file(&v["content"],desc.file)else{self.secret_media_close();return true};
                let owned=self.profile().and_then(|p|owned_path(&p,f));
                // Outgoing local originals are never registered for deletion.
                // They can be previewed read-only if Telegram still refers to
                // this exact local file. Incoming external paths are rejected.
                if f["local"]["is_downloading_completed"]==true&&desc.outgoing{if let Some(path)=f["local"]["path"].as_str().and_then(local_safe).filter(|p|same_file_size(f,p)){self.media_begin_prepare(path,false);return true}self.media_fail("Исходный файл изменился или больше недоступен.");return true}
                if f["local"]["is_downloading_completed"]==true&&owned.is_none(){self.media_fail("Файл вне защищённой папки Telegram.");return true}
                let mut pending=self.secret.borrow().cleanup.clone();if !self.secret.borrow().cleanup_ready||pending.len()>=64||pending.contains(&desc.file){self.media_fail("Предыдущая очистка защищённого файла ещё не завершена.");return true}pending.insert(desc.file);if !self.media_journal(&pending){self.media_fail("Не удалось создать журнал обязательной очистки.");return true}
                {let mut s=self.secret.borrow_mut();s.cleanup=pending;if let Some(m)=s.win.as_mut().and_then(|w|w.media.as_mut()){m.cleanup=true;m.phase(Phase::Downloading);}}
                if let Some(path)=owned.filter(|p|same_file_size(f,p)){self.media_begin_prepare(path,true);}else if !self.secret_req(chat,gen,"media_download",json!({"@type":"downloadFile","file_id":desc.file,"priority":16,"offset":0,"limit":0,"synchronous":false,"@extra":{"view_token":token}})){self.secret_media_close();}
            },
            "media_download" if ty=="file"&&phase==Phase::Downloading=>self.media_download(v),
            "media_open" if ty=="ok"&&phase==Phase::Opening=>{
                let valid=self.secret_media_valid();let reveal={let s=self.secret.borrow();let w=s.win.as_ref().unwrap();let m=w.media.as_ref().unwrap();data::may_reveal(m.desc.hold,m.hold_pressed&&GetCapture()==w.hwnd&&GetAsyncKeyState(VK_LBUTTON as i32)<0,MediaView::focused(w.hwnd),true,valid)};
                if !reveal{self.secret_media_close();return true}
                // Conservative client deadline at or before server TTL. For
                // tap-only secret media TDLib starts the timer in this ACK's
                // underlying open operation (on release it keeps running).
                {let mut s=self.secret.borrow_mut();let w=s.win.as_mut().unwrap();let m=w.media.as_ref().unwrap();if !m.desc.outgoing&&m.desc.hold{if let Some(r)=w.rows.get_mut(&mid){if let Some(ttl)=r.ttl{let at=m.phase_since+Duration::from_secs(ttl.min(366*86400));r.expiry=Some(r.expiry.map_or(at,|x|x.min(at)));w.deadlines.insert(mid,r.expiry.unwrap());}}}}
                if !self.secret_media_valid(){self.secret_media_close();return true}
                let export={let s=self.secret.borrow();s.win.as_ref().and_then(|w|w.media.as_ref()).is_some_and(|m|m.export_target.is_some())};
                if export{let ok={let s=self.secret.borrow();let m=s.win.as_ref().unwrap().media.as_ref().unwrap();m.desc.export&&self.profile().is_some_and(|p|export_document(&m.path.0,&m.export_target.as_ref().unwrap().0,&p,m.desc.max()))};self.secret_media_close();if let Some(w)=self.secret.borrow_mut().win.as_mut(){scrubbed_notice(w,if ok{"Файл сохранён по выбранному пути."}else{"Не удалось сохранить: выбери новое имя и проверь доступ."});InvalidateRect(w.hwnd,null(),0);}return true}
                let mut s=self.secret.borrow_mut();let w=s.win.as_mut().unwrap();let ok=w.media.as_mut().unwrap().start_play();let hwnd=w.hwnd;drop(s);if !ok{self.media_fail("Нативный проигрыватель не подтвердил запуск.");}InvalidateRect(hwnd,null(),0);
            },_=>{}
        }true
    }
    fn media_discard_file(&self,id:i64,file:&Value){if file["local"]["is_downloading_active"]==true{return}let path=file["local"]["path"].as_str().unwrap_or("");if path.is_empty()||pictures::local_name(path).is_some_and(|p|std::fs::symlink_metadata(p).is_err_and(|e|e.kind()==std::io::ErrorKind::NotFound)){self.media_clear_marker(id);return}if self.profile().and_then(|p|owned_path(&p,file)).is_some(){self.secret_req(0,0,"media_delete",json!({"@type":"deleteFile","file_id":id}));}}
    unsafe fn media_download(&self,file:&Value){if !self.secret_media_valid(){self.secret_media_close();return}if file["local"]["is_downloading_completed"]!=true{return}let Some(path)=self.profile().and_then(|p|owned_path(&p,file)).filter(|p|same_file_size(file,p))else{self.media_fail("Telegram вернул файл вне защищённой папки.");return};let good=self.secret.borrow().win.as_ref().and_then(|w|w.media.as_ref()).is_some_and(|m|m.phase==Phase::Downloading&&data::num(&file["id"])==m.desc.file);if !good{return}self.media_begin_prepare(path,true);}
    unsafe fn media_begin_prepare(&self,mut path:String,cleanup:bool){
        let valid=self.secret_media_valid();let Some((kind,hwnd,export,max))=({let s=self.secret.borrow();s.win.as_ref().and_then(|w|w.media.as_ref().map(|m|(m.desc.kind,w.hwnd,m.export_target.is_some(),m.desc.max())))})else{config::wipe(&mut path);return};
        if !valid||std::fs::metadata(&path).map_or(true,|m|m.len()==0||m.len()>max){config::wipe(&mut path);self.media_fail("Файл недоступен или слишком велик для защищённого просмотра.");return}
        let prefix=read_prefix(&path);let head=prefix.as_ref().map(|x|x.0.as_slice()).unwrap_or_default();
        let gif=head.starts_with(b"GIF87a")||head.starts_with(b"GIF89a");let image=kind.image()||kind==MediaKind::Document&&image_signature(head);let sticker=matches!(kind,MediaKind::StickerVideo|MediaKind::StickerTgs);
        let mut audio=kind.audio();let mut video=kind.video();if kind==MediaKind::Document&&!image{video=crate::media_input::playback_demuxer(&path,head,true).is_some();audio=!video&&crate::media_input::playback_demuxer(&path,head,false).is_some();}
        {let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut()else{return};let Some(v)=w.media.as_mut()else{return};v.path=PrivatePath(std::mem::take(&mut path));v.cleanup=cleanup;v.phase(Phase::Preparing);}
        if export{self.media_request_open();return}
        if sticker{let mut s=self.secret.borrow_mut();let w=s.win.as_mut().unwrap();let v=w.media.as_mut().unwrap();v.sticker=crate::tgs::SecretTgs::new(v.path.0.clone(),kind==MediaKind::StickerVideo);if v.sticker.is_some(){return}}
        else if gif&&(image||kind==MediaKind::Animation){let mut s=self.secret.borrow_mut();let v=s.win.as_mut().unwrap().media.as_mut().unwrap();v.gif=crate::gif_player::GifPlayer::open(&v.path.0,false).ok();if v.gif.is_some(){return}}
        else if image{let mut s=self.secret.borrow_mut();let v=s.win.as_mut().unwrap().media.as_mut().unwrap();v.frame_rx=codec::secret_bytes(&v.path.0,v.desc.max().min(10*1024*1024)).and_then(|b|pictures::secret_photo_bytes(b.take()));if v.frame_rx.is_some(){return}}
        else if video||audio{
            {let mut s=self.secret.borrow_mut();let v=s.win.as_mut().unwrap().media.as_mut().unwrap();v.child=CreateWindowExW(0,w!("STATIC"),w!(""),WS_CHILD,0,0,1,1,hwnd,null_mut(),GetModuleHandleW(null()),null());if v.child.is_null(){drop(s);self.media_fail("Не удалось создать защищённую видеоповерхность.");return}v.place(media_rect(hwnd));}
            if self.media_start_codec(false){return}
        }else if kind==MediaKind::Document{
            let mut s=self.secret.borrow_mut();let v=s.win.as_mut().unwrap().media.as_mut().unwrap();if let Some(b)=codec::secret_bytes(&v.path.0,64*1024){if let Ok(txt)=std::str::from_utf8(&b.0){if !txt.contains('\0')&&txt.chars().all(|c|!c.is_control()||matches!(c,'\n'|'\r'|'\t')){v.text=Some(SensitiveText(txt.to_owned()));return}}}
        }
        self.media_fail("Безопасный нативный просмотр этого формата недоступен. Если Telegram разрешает сохранение обычного файла, используй «Сохранить».");
    }
    unsafe fn media_start_codec(&self,force:bool)->bool{
        let mut s=self.secret.borrow_mut();let Some(v)=s.win.as_mut().and_then(|w|w.media.as_mut())else{return false};if v.child.is_null(){return false}
        let mut path=PrivatePath(v.path.0.clone());let max=v.desc.max();let cancel=v.cancel.clone();let kind=v.desc.kind;
        let video=if kind==MediaKind::Document{read_prefix(&path.0).is_some_and(|h|crate::media_input::playback_demuxer(&path.0,&h.0,true).is_some())}else{kind.video()};
        let (tx,rx)=mpsc::sync_channel(1);v.converted=force;v.codec_rx=Some(rx);v.phase(Phase::Preparing);
        let spawned=std::thread::Builder::new().name("Hadal isolated protected decoder".into()).spawn(move||{
            let result=(||{if cancel.load(Ordering::Acquire){return None}
                if !force{let head=read_prefix(&path.0)?;let fmt=crate::media_input::playback_demuxer(&path.0,&head.0,video);let hint=match fmt{Some("wav")if !video=>Some("media.wav"),Some("mp3")if !video=>Some("media.mp3"),_=>None};if let Some(hint)=hint{return Some(MemoryInput{bytes:codec::secret_bytes(&path.0,max)?,hint,video,converted:false})}}
                let (bytes,hint)=codec::secret_memory_playback(&path.0,video,max,&cancel)?;Some(MemoryInput{bytes,hint,video,converted:true})
            })();config::wipe(&mut path.0);if !cancel.load(Ordering::Acquire){let _=tx.send(result);}
        }).is_ok();if !spawned{v.codec_rx=None;}spawned
    }
}
