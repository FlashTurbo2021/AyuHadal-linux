//! One explicit inline audio session. No decoder or audio device opens during
//! history painting. Stops on chat/profile changes.
use super::*;
use crate::{dialogs::Message,media::Attachment,player::Player,transfers::Goal};
use std::time::{Duration,Instant};
use crate::audio_speed::Rate;
pub const AUDIO_TIMER:usize=crate::timer_ids::AUDIO;
static SOUND_SERIAL:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
#[link(name="ole32")]
extern "system"{
    fn CoInitializeEx(p:*mut std::ffi::c_void,mode:u32)->i32;
    fn CoUninitialize();
}
#[derive(Default)]
pub struct Inline {
    requested:Option<(i64,i64)>,
    file:i64,
    revision:u64,
    profile:String,
    initially_ordinary:bool,
    emoji:bool,
    emoji_token:u64,
    emoji_pending:bool,
    emoji_owned:bool,
    emoji_since:Option<Instant>,
    player:Option<Player>,
    window:HWND,
    initialized:bool,
    started:Option<Instant>,
    error:String,
    original:Option<String>,
    fallback:Option<crate::tgs::codec::PlaybackJob>,
    converted:Option<std::sync::Arc<crate::paste::Temporary>>,
    fallback_tried:bool,
    opened:bool,
    rate:Rate,wanted_rate:Rate,resume_seek:Option<(f64,bool)>,voice:bool,
}
impl Inline{
    unsafe fn close(&mut self){
        self.fallback.take();self.player.take();self.converted.take();
        if !self.window.is_null(){DestroyWindow(self.window);self.window=null_mut();}
        if self.initialized{CoUninitialize();self.initialized=false;}
        self.started=None;
    }
}
impl Inline{
    unsafe fn open_player(&mut self,owner:HWND,path:&str)->Result<(),String>{
        self.close();
        let child=CreateWindowExW(0,w!("STATIC"),null(),WS_CHILD,0,0,1,1,owner,null_mut(),GetModuleHandleW(null()),null());
        if child.is_null(){return Err("Не удалось создать аудиоплеер".into())}
        self.window=child;self.initialized=CoInitializeEx(null_mut(),2)>=0;
        match Player::open(child,std::path::Path::new(path)){
            Ok(p)=>{self.player=Some(p);self.started=Some(Instant::now());self.error.clear();Ok(())},
            Err(e)=>{self.close();Err(e)}
        }
    }
    unsafe fn fallback(&mut self,ordinary:bool,why:String){
        if self.fallback_tried||!ordinary{self.error=why;return}
        self.fallback_tried=true;
        let Some(path)=self.original.clone()else{self.error=why;return};
        self.close();
        let job=if self.voice&&self.wanted_rate!=Rate::Normal{crate::tgs::codec::PlaybackJob::start_rate(path,self.wanted_rate,ordinary)}else{crate::tgs::codec::PlaybackJob::start(path,false,ordinary)};match job{Ok(job)=>{self.fallback=Some(job);self.error.clear();},Err(e)=>self.error=e}
    }
}
impl Drop for Inline{
    fn drop(&mut self){unsafe{self.close();}}
}
/// Shared file updates must continue through the rest of the transfer pipeline.
/// Explicit responses are owned by this session, but a stale token cannot
/// begin playback even if the returned file ID happens to match.
fn emoji_event_route(v:&serde_json::Value,pending:bool,token:u64)->(bool,bool){
    let op=v["@extra"]["op"].as_str().unwrap_or("");
    let shared=v["@type"]=="updateFile";
    if shared{return (pending,false)}
    match op{
        "emoji_sound_cancel"=>(false,true),
        "emoji_sound"=>(pending&&v["@extra"]["token"].as_u64()==Some(token),true),
        _=>(false,false),
    }
}
#[cfg(test)]
mod emoji_event_tests{
    use super::*;
    use serde_json::json;
    #[test]fn only_exact_emoji_reply_is_consumed_and_shared_updates_propagate(){
        let update=json!({"@type":"updateFile","file":{"id":7}});
        assert_eq!(emoji_event_route(&update,true,9),(true,false));
        assert_eq!(emoji_event_route(&update,false,9),(false,false));
        let reply=json!({"@type":"file","id":7,"@extra":{"op":"emoji_sound","token":9}});
        assert_eq!(emoji_event_route(&reply,true,9),(true,true));
        assert_eq!(emoji_event_route(&reply,true,10),(false,true));
        assert_eq!(emoji_event_route(&reply,false,9),(false,true));
        assert_eq!(emoji_event_route(&json!({"@type":"ok","@extra":{"op":"emoji_sound_cancel"}}),true,9),(false,true));
        assert_eq!(emoji_event_route(&json!({"@type":"file","id":7,"@extra":{"op":"attachment","token":9}}),true,9),(false,false));
    }
}
fn stamp(value:f64)->String{
    let sec=value.clamp(0.,86400.) as u64;
    format!("{}:{:02}",sec/60,sec%60)
}
impl App{
    fn ordinary_audio(&self,chat:i64,id:i64)->bool{
        if self.locked.get(){return false}
        let m=self.model.borrow();
        m.current_id()==Some(chat)&&!m.stream&&m.selected().is_some_and(|c|!c.private&&c.real.as_ref().is_some_and(|d|d.kind!="secret"))
            &&!self.resume.borrow().dev_archive.policy.denied(chat)&&m.row(id).is_some_and(|r|r.data.chat_id==chat&&!r.data.protected&&!r.data.restricted&&r.data.archive_safe
                &&r.data.attachment.as_ref().is_some_and(|a|a.is_audio()&&!self.files.borrow().secret_excluded(a.file.id))&&self.media_visible(&r.data))
    }
    pub fn audio_requested(&self,chat:i64,id:i64)->bool{self.gallery.audio.borrow().requested==Some((chat,id))}
    fn audio_valid(&self)->bool{
        let s=self.gallery.audio.borrow();let Some((chat,id))=s.requested else{return false};
        if self.locked.get()||self.profile().map(|p|p.id).unwrap_or_default()!=s.profile||self.transfer_revision(chat,id)!=s.revision||(if s.initially_ordinary{self.resume.borrow().dev_archive.policy.denied(chat)}else{self.resume.borrow().dev_archive.policy.view_denied(chat)}){return false}
        if s.emoji&&(!self.preferences.get().emoji_sound||!crate::visual_system::motion_enabled(self.preferences.get().effective_motion())){return false}
        let m=self.model.borrow();
        m.current_id()==Some(chat)&&!m.stream&&m.row(id).is_some_and(|r|r.data.chat_id==chat&&!r.data.restricted&&!r.data.local_deleted&&(!s.initially_ordinary||!r.data.protected&&r.data.archive_safe)&&r.data.attachment.as_ref().is_some_and(|a|if s.emoji{a.kind=="animated_emoji"&&a.emoji_sound.as_ref().is_some_and(|f|f.id==s.file&&!self.files.borrow().secret_excluded(f.id))}else{a.file.id==s.file&&a.is_audio()&&!self.files.borrow().secret_excluded(a.file.id)})&&self.media_visible(&r.data))
    }
    pub(crate) unsafe fn audio_reconcile(&self){if self.gallery.audio.borrow().requested.is_some()&&!self.audio_valid(){self.audio_stop();self.redraw();}}
    pub(crate) fn audio_waiting(&self,chat:i64,id:i64)->bool{let s=self.gallery.audio.borrow();!s.emoji&&s.requested==Some((chat,id))&&s.player.is_none()&&s.fallback.is_none()&&s.error.is_empty()}
    pub(crate) unsafe fn audio_fail(&self,chat:i64,id:i64){if self.audio_requested(chat,id){self.audio_stop();self.redraw();}}
    pub unsafe fn audio_stop(&self){
        KillTimer(self.hwnd,AUDIO_TIMER);
        let mut old=self.gallery.audio.replace(Inline::default());
        if old.emoji_pending&&old.emoji_owned&&self.profile().map(|p|p.id).unwrap_or_default()==old.profile{
            let _=self.send(serde_json::json!({"@type":"cancelDownloadFile","file_id":old.file,"only_if_pending":false,"@extra":{"op":"emoji_sound_cancel","token":old.emoji_token}}));
        }
        old.close();
    }
    /// An explicit click on an ordinary animated-emoji message only. No
    /// playback, transfer or decoding during painting or scrolling.
    pub unsafe fn animated_sound(&self,msg:&Message){
        if !self.preferences.get().emoji_sound||!crate::visual_system::motion_enabled(self.preferences.get().effective_motion())||self.locked.get()||msg.protected||msg.restricted||!msg.archive_safe||!self.media_visible(msg)||!self.file_tools_allowed(msg.chat_id){return}
        if !self.model.borrow().current_id().is_some_and(|c|c==msg.chat_id)||self.model.borrow().stream{return}
        let Some(sound)=msg.attachment.as_ref().and_then(|a|a.emoji_sound.as_ref())else{return};
        let sound=self.files.borrow().latest(sound).clone();
        if self.files.borrow().secret_excluded(sound.id){return}
        self.audio_stop();
        let token=SOUND_SERIAL.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        {let mut state=self.gallery.audio.borrow_mut();state.requested=Some((msg.chat_id,msg.id));state.file=sound.id;
         state.revision=self.transfer_revision(msg.chat_id,msg.id);state.profile=self.profile().map(|p|p.id).unwrap_or_default();state.initially_ordinary=true;state.emoji=true;
         state.emoji_token=token;state.emoji_since=Some(Instant::now());}
        if !self.audio_valid(){self.audio_stop();return}
        if !sound.path.is_empty()&&crate::file_tools::fingerprint(&sound.path).is_some_and(|f|f.0>0&&f.0<=2*1024*1024){
            self.start_emoji_sound(&sound.path);
        }else{
            {let mut state=self.gallery.audio.borrow_mut();state.emoji_pending=true;state.emoji_owned=!sound.active;}
            if !sound.active&&!self.send(serde_json::json!({"@type":"downloadFile","file_id":sound.id,"priority":24,"offset":0,"limit":2*1024*1024,"synchronous":false,"@extra":{"op":"emoji_sound","token":token}})){
                self.audio_stop();self.alert("Не удалось запросить звук эмодзи.");return
            }
        }
        SetTimer(self.hwnd,AUDIO_TIMER,180,None);self.redraw();
    }
    unsafe fn start_emoji_sound(&self,path:&str){
        if !self.audio_valid()||!self.gallery.audio.borrow().emoji{return}
        let mut state=self.gallery.audio.borrow_mut();state.emoji_pending=false;state.emoji_owned=false;state.original=Some(path.into());state.fallback_tried=false;
        // Force the sandboxed local audio demux/decoder first. Only its
        // self-contained PCM reaches the native player, never embedded URLs.
        state.fallback(true,"Звук эмодзи не поддерживается.".into());
    }
    pub(crate) unsafe fn emoji_sound_event(&self,v:&serde_json::Value)->bool{
        let update=v["@type"]=="updateFile";
        let (id,token,pending)={let s=self.gallery.audio.borrow();(s.file,s.emoji_token,s.emoji&&s.emoji_pending)};
        let (process,consume)=emoji_event_route(v,pending,token);
        if !process{return consume}
        if !self.audio_valid(){self.audio_stop();return consume}
        if v["@type"]=="error"{self.audio_stop();self.alert("Telegram не вернул звук эмодзи.");return true}
        let Some(f)=crate::media::File::parse(if update{&v["file"]}else{v}).filter(|f|f.id==id)else{return !update};
        if f.size>2*1024*1024||f.downloaded>2*1024*1024{self.audio_stop();return consume}
        if !f.path.is_empty(){if crate::file_tools::fingerprint(&f.path).is_some_and(|p|p.0>0&&p.0<=2*1024*1024){self.start_emoji_sound(&f.path);}else{self.audio_stop();self.alert("Файл звука недоступен.");}}
        else if !f.active&&!update{self.audio_stop();self.alert("Загрузка звука эмодзи не завершилась.");}
        // A shared TDLib updateFile belongs to all listeners, even when
        // this emoji finishes. Only consume an explicitly routed response.
        consume
    }
    unsafe fn audio_rate_menu(&self,msg:&Message,rect:[i32;4]){
        if !self.ordinary_audio(msg.chat_id,msg.id){return}
        let old=self.gallery.voice_rate.get();let profile=self.profile();let options=Rate::ALL.iter().enumerate().map(|(i,r)|(i+1,format!("{}{}",if *r==old{"✓ "}else{""},r.label()))).chain(std::iter::once((5,if self.gallery.voice_chain.get(){"✓ Воспроизводить следующие голосовые".into()}else{"Воспроизводить следующие голосовые".into()}))).collect::<Vec<_>>();
        let geo=self.geo.get();let choice=popup::show(self.hwnd,&options,geo.s(rect[0]+rect[2]-110),geo.s(rect[1]+rect[3]));
        if self.profile()!=profile||!self.ordinary_audio(msg.chat_id,msg.id)||self.locked.get(){return}
        if choice==5{self.gallery.voice_chain.set(!self.gallery.voice_chain.get());self.redraw();return}
        let Some(rate)=choice.checked_sub(1).and_then(|i|Rate::ALL.get(i)).copied()else{return};
        self.gallery.voice_rate.set(rate);
        if self.audio_requested(msg.chat_id,msg.id)&&self.audio_valid(){
            let mut s=self.gallery.audio.borrow_mut();s.wanted_rate=rate;
            if let Some(path)=s.original.clone(){
                let old=s.player.as_ref().map(|p|{let (at,_)=p.time();(at*s.rate.factor(),p.playing())}).or(s.resume_seek).unwrap_or((0.,true));
                let job=crate::tgs::codec::PlaybackJob::start_rate(path,rate,true);
                match job{Ok(job)=>{if let Some(p)=s.player.as_ref(){if p.playing(){p.toggle();}}s.fallback=Some(job);s.resume_seek=Some(old);s.error.clear();SetTimer(self.hwnd,AUDIO_TIMER,180,None);},Err(e)=>s.error=e}
            }
        }
        self.redraw();
    }
    pub unsafe fn audio_action(&self,msg:&Message,rect:[i32;4],x:i32,y:i32){
        let Some(media)=msg.attachment.as_ref().filter(|a|a.is_audio())else{return};
        if self.model.borrow().stream||!self.media_visible(msg){return}
        if media.kind=="voice"&&x>=rect[0]+rect[2]-55&&y>=rect[1]+rect[3]-18&&self.ordinary_audio(msg.chat_id,msg.id){self.audio_rate_menu(msg,rect);return}
        let current=self.audio_requested(msg.chat_id,msg.id);
        if current{
            // A pointer event can arrive before the idle reconcile timer.
            // Never toggle/seek a stale native player after access changed.
            if !self.audio_valid(){self.audio_stop();self.redraw();return}
            let mut s=self.gallery.audio.borrow_mut();
            if let Some(player)=s.player.as_ref(){
                if x>=rect[0]+54&&(rect[1]+16..rect[1]+39).contains(&y){
                    let (_,len)=player.time();
                    let ratio=((x-rect[0]-54) as f64/(rect[2]-110).max(1) as f64).clamp(0.,1.);
                    if len>0.{player.seek(len*ratio);}
                }else{player.toggle();s.started=None;}
                SetTimer(self.hwnd,AUDIO_TIMER,180,None);
                drop(s);self.redraw();return;
            }
            if s.error.is_empty(){
                let converting=s.fallback.is_some();s.requested=None;drop(s);
                if !converting{self.cancel_listen(media.file.id,msg.chat_id,msg.id);}self.audio_stop();self.redraw();return;
            }
        }
        self.begin_audio_request(msg);
    }

    pub(crate) unsafe fn begin_audio_request(&self, msg: &Message) {
        let Some(media) = msg.attachment.as_ref().filter(|a| a.is_audio()) else { return };
        if self.locked.get() || self.model.borrow().stream || !self.media_visible(msg) { return }
        self.audio_stop();
        {
            let mut s=self.gallery.audio.borrow_mut();
            s.requested=Some((msg.chat_id,msg.id));s.file=media.file.id;s.revision=self.transfer_revision(msg.chat_id,msg.id);
            s.profile=self.profile().map(|p|p.id).unwrap_or_default();s.initially_ordinary=self.ordinary_audio(msg.chat_id,msg.id);s.voice=media.kind=="voice";s.wanted_rate=if s.voice&&s.initially_ordinary{self.gallery.voice_rate.get()}else{Rate::Normal};
        }
        SetTimer(self.hwnd,AUDIO_TIMER,180,None);
        self.attachment_action(msg,Goal::Listen);
        self.redraw();
    }
    pub unsafe fn start_audio(&self,msg:&Message,_media:&Attachment,path:&str){
        if !self.audio_requested(msg.chat_id,msg.id)||!self.audio_valid()||self.gallery.audio.borrow().file!=_media.file.id||!self.media_visible(msg){return}
        let ordinary=self.ordinary_audio(msg.chat_id,msg.id);
        let mut s=self.gallery.audio.borrow_mut();s.close();s.error.clear();
        s.original=Some(path.to_owned());s.fallback_tried=false;s.opened=false;
        if s.voice&&ordinary&&s.wanted_rate!=Rate::Normal{
            match crate::tgs::codec::PlaybackJob::start_rate(path.into(),s.wanted_rate,true){Ok(job)=>s.fallback=Some(job),Err(e)=>s.error=e}
        }else if let Err(e)=s.open_player(self.hwnd,path){s.fallback(ordinary,e);}
        if s.player.is_some()||s.fallback.is_some(){SetTimer(self.hwnd,AUDIO_TIMER,180,None);}
        let opened=s.player.is_some();s.opened=opened;drop(s);
        if opened{self.send(serde_json::json!({"@type":"openMessageContent","chat_id":msg.chat_id,"message_id":msg.id,"@extra":{"op":"audio_open","chat":msg.chat_id}}));}
        self.redraw();
    }
    pub unsafe fn audio_tick(&self){
        let key=self.gallery.audio.borrow().requested;
        let Some((chat,id))=key else{KillTimer(self.hwnd,AUDIO_TIMER);return};
        if !self.audio_valid(){self.audio_stop();self.redraw();return}
        let secret=self.model.borrow().row(id).and_then(|r|r.data.attachment.as_ref()).is_some_and(|a|self.files.borrow().secret_excluded(a.file.id));
        if secret{self.audio_stop();return}
        let emoji=self.gallery.audio.borrow().emoji;
        let ordinary=emoji||self.ordinary_audio(chat,id);
        let mut s=self.gallery.audio.borrow_mut();
        if !ordinary&&(s.fallback.is_some()||s.converted.is_some()){s.close();s.error="Доступ к медиа изменился.".into();KillTimer(self.hwnd,AUDIO_TIMER);drop(s);self.redraw();return}
        if emoji&&s.emoji_since.is_some_and(|t|t.elapsed()>Duration::from_secs(45)){drop(s);self.audio_stop();self.redraw();return}
        let complete=s.fallback.as_ref().and_then(|job|job.poll());
        if let Some(result)=complete{
            s.fallback.take();
            if !ordinary{s.close();s.error="Доступ к медиа изменился.".into();}
            else{match result{
                Ok(tmp)=>{
                    let path=tmp.0.to_str().unwrap_or_default().to_owned();
                    match s.open_player(self.hwnd,&path){Ok(())=>{s.converted=Some(tmp);s.rate=s.wanted_rate;},Err(e)=>s.error=e}
                },Err(e)=>{s.error=e;s.wanted_rate=s.rate;s.resume_seek=None;if s.voice{self.gallery.voice_rate.set(s.rate);}}
            }}
        }
        if let Some((at,play))=s.resume_seek{if let Some(player)=s.player.as_ref(){let (_,len)=player.time();if len>0.&&s.fallback.is_none(){player.seek((at/s.rate.factor()).min(len));if !play&&player.playing(){player.toggle();}s.resume_seek=None;}}}
        let next_voice=s.voice&&!emoji&&s.fallback.is_none()&&s.resume_seek.is_none()&&self.gallery.voice_chain.get()&&s.player.as_ref().is_some_and(|p|{let (at,len)=p.time();len>0.&&!p.playing()&&s.started.is_none()&&at>=len-0.15});
        if next_voice{
            drop(s);
            let next={let m=self.model.borrow();m.selected().and_then(|c|c.recent.iter().skip_while(|r|r.data.id!=id).skip(1).find(|r|r.data.attachment.as_ref().is_some_and(|a|a.kind=="voice")&&!r.data.local_deleted&&!r.data.protected&&!r.data.restricted&&r.data.archive_safe)).map(|r|r.data.clone())};
            self.audio_stop();if let Some(msg)=next.filter(|m|self.ordinary_audio(m.chat_id,m.id)){if let Some(a)=msg.attachment.as_ref(){let mut s=self.gallery.audio.borrow_mut();s.requested=Some((msg.chat_id,msg.id));s.file=a.file.id;s.profile=self.profile().map(|p|p.id).unwrap_or_default();s.revision=self.transfer_revision(msg.chat_id,msg.id);s.initially_ordinary=true;s.voice=true;s.wanted_rate=self.gallery.voice_rate.get();drop(s);SetTimer(self.hwnd,AUDIO_TIMER,180,None);self.attachment_action(&msg,Goal::Listen);}}
            self.redraw();return
        }
        let failed=if let Some(player)=s.player.as_ref(){
            let (now,len)=player.time();
            if player.playing()||now>0.&&len>0.{s.started=None;false}
            else{s.started.is_some_and(|t|t.elapsed()>Duration::from_secs(8))}
        }else{false};
        if failed{s.close();s.fallback(ordinary,"Windows не поддерживает аудиокодек.".into());}
        let open_now=!emoji&&s.player.is_some()&&!s.opened;if open_now{s.opened=true;}
        if emoji&&(s.error.len()>0||s.player.as_ref().is_some_and(|p|{let(now,len)=p.time();!p.playing()&&s.started.is_none()&&len>0.&&now>=len-0.15})){
            let error=s.error.clone();drop(s);self.audio_stop();if !error.is_empty(){self.alert(&error);}self.redraw();return
        }
        // Keep checking all sessions, including paused players.
        drop(s);
        if open_now{self.send(serde_json::json!({"@type":"openMessageContent","chat_id":chat,"message_id":id,"@extra":{"op":"audio_open","chat":chat}}));}
        self.redraw();
    }
    pub unsafe fn draw_audio(&self,p:&Pen,msg:&Message,item:&Attachment,[x,y,w,h]:[i32;4],bg:u32){
        let (playing,time,duration,error,loading,converting)={
            let s=self.gallery.audio.borrow();
            if s.requested==Some((msg.chat_id,msg.id)){
                let (now,len)=s.player.as_ref().map(|p|p.time()).unwrap_or_default();let (now,len)=(now*s.rate.factor(),len*s.rate.factor());
                (s.player.as_ref().is_some_and(|p|p.playing()),now,if len>0.{len}else{item.duration as f64},
                    s.error.clone(),s.player.is_none()&&s.error.is_empty(),s.fallback.is_some())
            }else{(false,0.,item.duration as f64,String::new(),false,false)}
        };
        let t=view::theme();
        p.pill(x+4,y+4,44,44,22,t.accent,bg);
        p.text(x+4,y+4,44,44,if playing{"\u{e769}"}else if loading{"×"}else{"\u{e768}"},ICON,t.base,DT_CENTER);
        let left=x+54;let room=(w-62).max(1);
        p.text(left,y+1,room,18,if !error.is_empty(){&error}else if converting{"Нативный декодер…"}else if loading{"Загрузка…"}else{&item.name},SUB,t.ink,DT_LEFT);
        let seek_w=(room-48).max(1);
        let done=if duration>0.{(seek_w as f64*time/duration).clamp(0.,seek_w as f64) as i32}else{0};
        if item.waveform.is_empty(){
            p.pill(left,y+25,seek_w,5,2,t.line,bg);if done>0{p.pill(left,y+25,done,5,2,t.accent,t.line);}
        }else{
            let count=(seek_w/3).max(1).min(item.waveform.len()as i32);
            for i in 0..count{let a=i as usize*item.waveform.len()/count as usize;let b=((i+1)as usize*item.waveform.len()/count as usize).max(a+1).min(item.waveform.len());
                let peak=item.waveform[a..b].iter().copied().max().unwrap_or(0)as i32;let bar=2+peak*16/31;
                let px=i*seek_w/count;let bw=((i+1)*seek_w/count-px-1).max(1);p.pill(left+px,y+27-bar/2,bw,bar,1,if px<done{t.accent}else{t.line},bg);}
        }
        p.text(left+seek_w+3,y+17,45,21,&stamp(if playing||time>0.{time}else{duration}),SMALL,t.secondary,DT_RIGHT);
        let rate_control=item.kind=="voice"&&self.ordinary_audio(msg.chat_id,msg.id);let footer_room=if rate_control{(room-50).max(1)}else{room};if rate_control{p.pill(x+w-52,y+h-20,48,18,8,t.field,bg);p.text(x+w-52,y+h-20,48,18,self.gallery.voice_rate.get().label(),SMALL,t.ink,DT_CENTER);}
        let clock = format!("{} / {}", stamp(time), stamp(duration));
        let hint = if converting { "Нажми, чтобы отменить подготовку" }
            else if loading { "Нажми, чтобы отменить загрузку" }
            else if duration > 0. { &clock } else { "Длительность неизвестна" };
        p.text(left, y + h - 17, footer_room, 16, hint, SMALL, t.secondary, DT_LEFT);
    }
}
