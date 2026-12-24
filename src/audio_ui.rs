//! One explicit inline audio session. No decoder or audio device opens during
//! history painting. Stops on chat/profile changes.
use super::*;
use crate::{dialogs::Message,media::Attachment,player::Player,transfers::Goal};
use std::time::{Duration,Instant};
pub const AUDIO_TIMER:usize=crate::timer_ids::AUDIO;
#[link(name="ole32")]
extern "system"{
    fn CoInitializeEx(p:*mut std::ffi::c_void,mode:u32)->i32;
    fn CoUninitialize();
}
#[derive(Default)]
pub struct Inline {
    requested:Option<(i64,i64)>,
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
        match crate::tgs::codec::PlaybackJob::start(path,false,ordinary){Ok(job)=>{self.fallback=Some(job);self.error.clear();},Err(e)=>self.error=e}
    }
}
impl Drop for Inline{
    fn drop(&mut self){unsafe{self.close();}}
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
            &&m.row(id).is_some_and(|r|r.data.chat_id==chat&&!r.data.protected&&!r.data.restricted&&r.data.archive_safe
                &&r.data.attachment.as_ref().is_some_and(|a|a.is_audio()&&!self.files.borrow().secret_excluded(a.file.id))&&self.media_visible(&r.data))
    }
    pub fn audio_requested(&self,chat:i64,id:i64)->bool{self.gallery.audio.borrow().requested==Some((chat,id))}
    pub unsafe fn audio_stop(&self){
        KillTimer(self.hwnd,AUDIO_TIMER);
        let mut old=self.gallery.audio.replace(Inline::default());
        old.close();
    }
    pub unsafe fn audio_action(&self,msg:&Message,rect:[i32;4],x:i32,y:i32){
        let Some(media)=msg.attachment.as_ref().filter(|a|a.is_audio())else{return};
        if !self.media_visible(msg){return}
        let current=self.audio_requested(msg.chat_id,msg.id);
        if current{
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
                if !converting{self.cancel_file(media.file.id);}self.audio_stop();self.redraw();return;
            }
        }
        self.audio_stop();
        self.gallery.audio.borrow_mut().requested=Some((msg.chat_id,msg.id));
        self.attachment_action(msg,Goal::Listen);
        self.redraw();
    }
    pub unsafe fn start_audio(&self,msg:&Message,_media:&Attachment,path:&str){
        if !self.audio_requested(msg.chat_id,msg.id)||!self.media_visible(msg){return}
        let ordinary=self.ordinary_audio(msg.chat_id,msg.id);
        let mut s=self.gallery.audio.borrow_mut();s.close();s.error.clear();
        s.original=Some(path.to_owned());s.fallback_tried=false;s.opened=false;
        if let Err(e)=s.open_player(self.hwnd,path){s.fallback(ordinary,e);}
        if s.player.is_some()||s.fallback.is_some(){SetTimer(self.hwnd,AUDIO_TIMER,180,None);}
        let opened=s.player.is_some();s.opened=opened;drop(s);
        if opened{self.send(serde_json::json!({"@type":"openMessageContent","chat_id":msg.chat_id,"message_id":msg.id,"@extra":{"op":"audio_open","chat":msg.chat_id}}));}
        self.redraw();
    }
    pub unsafe fn audio_tick(&self){
        let key=self.gallery.audio.borrow().requested;
        let Some((chat,id))=key else{KillTimer(self.hwnd,AUDIO_TIMER);return};
        if self.model.borrow().current_id()!=Some(chat)||self.locked.get(){self.audio_stop();return}
        let secret=self.model.borrow().row(id).and_then(|r|r.data.attachment.as_ref()).is_some_and(|a|self.files.borrow().secret_excluded(a.file.id));
        if secret{self.audio_stop();return}
        let ordinary=self.ordinary_audio(chat,id);
        let mut s=self.gallery.audio.borrow_mut();
        if !ordinary&&(s.fallback.is_some()||s.converted.is_some()){s.close();s.error="Доступ к медиа изменился.".into();KillTimer(self.hwnd,AUDIO_TIMER);drop(s);self.redraw();return}
        let complete=s.fallback.as_ref().and_then(|job|job.poll());
        if let Some(result)=complete{
            s.fallback.take();
            if !ordinary{s.close();s.error="Доступ к медиа изменился.".into();}
            else{match result{
                Ok(tmp)=>{
                    let path=tmp.0.to_str().unwrap_or_default().to_owned();
                    match s.open_player(self.hwnd,&path){Ok(())=>s.converted=Some(tmp),Err(e)=>s.error=e}
                },Err(e)=>s.error=e,
            }}
        }
        let failed=if let Some(player)=s.player.as_ref(){
            let (now,len)=player.time();
            if player.playing()||now>0.&&len>0.{s.started=None;false}
            else{s.started.is_some_and(|t|t.elapsed()>Duration::from_secs(8))}
        }else{false};
        if failed{s.close();s.fallback(ordinary,"Windows не поддерживает аудиокодек.".into());}
        let open_now=s.player.is_some()&&!s.opened;if open_now{s.opened=true;}
        if s.player.is_none()&&s.fallback.is_none(){KillTimer(self.hwnd,AUDIO_TIMER);}
        else if s.player.is_some()&&s.started.is_none()&&s.player.as_ref().is_some_and(|p|!p.playing()){KillTimer(self.hwnd,AUDIO_TIMER);}
        drop(s);
        if open_now{self.send(serde_json::json!({"@type":"openMessageContent","chat_id":chat,"message_id":id,"@extra":{"op":"audio_open","chat":chat}}));}
        self.redraw();
    }
    pub unsafe fn draw_audio(&self,p:&Pen,msg:&Message,item:&Attachment,[x,y,w,h]:[i32;4],bg:u32){
        let (playing,time,duration,error,loading,converting)={
            let s=self.gallery.audio.borrow();
            if s.requested==Some((msg.chat_id,msg.id)){
                let (now,len)=s.player.as_ref().map(|p|p.time()).unwrap_or_default();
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
        p.pill(left,y+25,seek_w,5,2,t.line,bg);
        let done=if duration>0.{(seek_w as f64*time/duration).clamp(0.,seek_w as f64) as i32}else{0};
        if done>0{p.pill(left,y+25,done,5,2,t.accent,t.line);}
        p.text(left+seek_w+3,y+17,45,21,&stamp(if playing||time>0.{time}else{duration}),SMALL,t.secondary,DT_RIGHT);
        p.text(left,y+h-17,room,16,if converting{"Нажми, чтобы отменить подготовку"}else if loading{"Нажми, чтобы отменить загрузку"}else{"Воспроизведение · позиция по полосе"},SMALL,t.secondary,DT_LEFT);
    }
}
