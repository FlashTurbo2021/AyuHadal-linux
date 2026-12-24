//! Visible thumbnails only. TDLib owns downloads and its on-disk cache.
use super::*;
use crate::{
    dialogs::Message,
    media::{self, Attachment, File},
};
use serde_json::{Value,json};
use crate::autoload_data::{self,Kind as AutoKind};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::Receiver,
};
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
}
#[derive(Clone)]
struct AutoJob{kind:AutoKind,profile:String,chat:i64,limit:u64,expected:u64,explicit:bool}
fn limited_request(id:i64,priority:i32,limit:u64)->Value{
    let mut v=media::download(id,priority);
    v["limit"]=json!(limit);v["@extra"]["op"]=json!("autoload");v
}
fn policy_cancel(id:i64)->Value{let mut v=media::cancel(id);v["@extra"]["op"]=json!("autoload_cancel");v}
struct Waiting {
    chat: i64,
    id: i64,
    goal: Goal,
    initiated:bool,
}
#[derive(Default)]
pub struct Files {
    pub autoload:crate::autoload::State,
    autos:HashMap<i64,AutoJob>,
    pub speech:crate::speech_ui::State,
    pub pictures: pictures::Cache,
    pub tgs: crate::tgs::Cache,
    current: HashMap<i64, File>,
    secret_ids:std::collections::BTreeSet<i64>,
    queued: HashMap<i64,Instant>,
    visible: HashMap<i64,(Instant,Instant,i64)>,
    retry: HashMap<i64,(Instant,u8,bool)>,
    paused: HashSet<i64>,
    manual: HashMap<i64, Waiting>,
    manual_ack:HashSet<i64>,
    copies: Vec<(Receiver<bool>,i64,String)>,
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
    pub fn secret_excluded(&self,id:i64)->bool{self.secret_ids.contains(&id)}
    /// Secret-window ownership is isolated. Purge early metadata from the
    /// ordinary transfer state; the secret window alone controls its transfers.
    pub fn exclude_secret_ids(&mut self,ids:&std::collections::BTreeSet<i64>){
        self.secret_ids.extend(ids.iter().copied());
        let mut had_path=false;
        for id in ids{
            if let Some(mut f)=self.current.remove(id){had_path|=!f.path.is_empty();crate::config::wipe(&mut f.path);}
            self.queued.remove(id);self.visible.remove(id);self.retry.remove(id);self.autos.remove(id);
            self.manual.remove(id);self.manual_ack.remove(id);self.paused.remove(id);
        }
        self.ready.retain_mut(|(_,id,path)|{if ids.contains(id){crate::config::wipe(path);had_path=true;false}else{true}});
        self.verifying.retain(|_,(_,id,path)|{if ids.contains(id){crate::config::wipe(path);had_path=true;false}else{true}});
        if had_path{self.pictures.clear();self.tgs=Default::default();}
    }
    pub fn latest<'a>(&'a self, f: &'a File) -> &'a File {
        self.current.get(&f.id).unwrap_or(f)
    }
    fn remember(&mut self, mut f: File) {
        if self.secret_excluded(f.id){crate::config::wipe(&mut f.path);return}
        if self.current.len() >= 1024 && !self.current.contains_key(&f.id) {
            self.current
                .retain(|k, f| f.active || f.uploading || self.manual.contains_key(k));
            self.queued.retain(|id,_| self.current.contains_key(id));
        }
        if f.active||!f.path.is_empty() {
            self.queued.remove(&f.id);
            if !f.path.is_empty(){self.retry.remove(&f.id);self.visible.remove(&f.id);self.autos.remove(&f.id);}
        }
        if let Some((_,progress,bytes))=self.visible.get_mut(&f.id){if f.downloaded>*bytes{*bytes=f.downloaded;*progress=Instant::now();}}
        self.current.insert(f.id, f);
    }
}
impl Files {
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
        if self.locked.get()||files.secret_excluded(f.id)||f.id<=0||!f.path.is_empty()||files.manual.contains_key(&f.id){return}
        let context=if explicit{self.profile().map(|p|(p.id,0))}else{self.autoload_context(kind)};
        let Some((profile,chat))=context else{return};
        let limit=if explicit{hard}else{files.autoload.limit(kind,&profile,chat).min(hard)};
        let unknown_ok=f.size==0&&limit>0&&(explicit||matches!(kind,AutoKind::Avatar|AutoKind::Preview|AutoKind::Sticker));
        if (!autoload_data::eligible(f.size,limit)&&!unknown_ok)||f.downloaded.max(0)as u64>=limit{return}
        if files.paused.contains(&f.id){return}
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
                files.autos.insert(f.id,AutoJob{kind,profile,chat,limit,expected:f.size as u64,explicit});
            }else{files.retry_after(f.id);}
        }
        if arm{unsafe{SetTimer(self.hwnd,RETRY_TIMER,2000,None);}}
    }
    pub unsafe fn autoload_enforce(&self){
        let ids={let f=self.files.borrow();f.autos.iter().filter_map(|(&id,a)|{
            if f.manual.contains_key(&id){return None}
            let observed=f.current.get(&id);
            let size=observed.map_or(a.expected,|file|file.size.max(0) as u64).max(a.expected);
            let limit=if self.locked.get(){0}else if a.explicit{a.limit}else{f.autoload.limit(a.kind,&a.profile,a.chat).min(a.limit)};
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
    pub unsafe fn emoji_preview(&self,p:&Pen,file:&File,rect:[i32;4],bg:u32)->bool {
        self.draw_preview(p,file,rect,pictures::Shape::Image(0),Some(bg),AutoKind::Sticker,false)
    }
    pub unsafe fn photo_file_preview(&self,p:&Pen,file:&File,rect:[i32;4],radius:i32,allow_network:bool)->bool{
        // A photo's main file is not a thumbnail; respect the photo policy.
        // Protected main files can be painted if already cached, not auto-fetched.
        if allow_network{return self.draw_preview(p,file,rect,pictures::Shape::Image(p.g.s(radius)),None,AutoKind::Photo,false)}
        let [x,y,w,h]=rect;let r=p.g.rect(x,y,w,h);if w<1||h<1||RectVisible(p.dc,&r)==0{return false}
        let mut files=self.files.borrow_mut();let f=files.latest(file).clone();
        if files.secret_excluded(f.id){return false}
        !f.path.is_empty()&&files.pictures.paint(self.hwnd,p.dc,&f.path,r,pictures::Shape::Image(p.g.s(radius)))
    }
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
        let r = p.g.rect(x, y, w, h);
        if w < 1 || h < 1 || RectVisible(p.dc, &r) == 0 {
            return false;
        }
        let mut files = self.files.borrow_mut();
        let f = files.latest(file).clone();
        if files.secret_excluded(f.id){return false}
        if f.path.is_empty() {
            self.auto_start(&mut files,&f,kind,if explicit||kind==AutoKind::Photo{8*1024*1024}else{2*1024*1024},explicit);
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
        if files.manual.get(&id).is_some_and(|x| x.goal == Goal::View) {
            files.manual.remove(&id);files.manual_ack.remove(&id);
        }
    }
    pub unsafe fn attachment_action(&self, msg: &Message, goal: Goal) {
        let Some(media) = msg.attachment.as_ref() else {
            return;
        };
        if !self.media_visible(msg){return;}
        if matches!(goal, Goal::Save | Goal::Copy)
            && (msg.protected || self.model.borrow().selected().is_none_or(|c| c.private))
        {
            return;
        }
        let file = self.files.borrow().latest(&media.file).clone();
        if self.files.borrow().secret_excluded(file.id){return}
        if goal==Goal::Listen && !media.is_audio(){return;}
        if goal == Goal::View && (!media.viewable() || !self.show_gallery(msg, media)) {
            return;
        }
        if !file.path.is_empty() {
            if matches!(goal, Goal::Save | Goal::Copy) && !self.model.borrow().demo {
                self.files.borrow_mut().ready.push((
                    Waiting {
                        chat: msg.chat_id,
                        id: msg.id,
                        goal,
                        initiated:false,
                    },
                    file.id,
                    file.path,
                ));
                self.finish_waiting();
            } else {
                self.finish_file(msg, media, goal, &file.path);
            }
            return;
        }
        let mut files = self.files.borrow_mut();
        if files
            .manual
            .get(&file.id)
            .is_some_and(|t| matches!(t.goal, Goal::Save | Goal::Copy))
        {
            drop(files);
            self.alert("Для этого файла уже выполняется сохранение или копирование.");
            return;
        }
        if files.manual.len() >= 16 && !files.manual.contains_key(&file.id) {
            drop(files);
            if goal == Goal::View {
                self.dismiss();
            }
            self.alert("Дождись завершения текущих загрузок.");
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
                    initiated:!joined,
                },
            );
            self.redraw();
        } else {
            drop(files);
            if goal == Goal::View {
                self.dismiss();
            }
            self.alert("Не удалось начать загрузку.");
        }
    }
    pub unsafe fn cancel_file(&self, id: i64) {
        if self.send(media::cancel(id)) {
            let mut files = self.files.borrow_mut();
            files.manual.remove(&id);files.manual_ack.remove(&id);files.autos.remove(&id);
            files.queued.remove(&id);
            files.paused.insert(id);files.visible.remove(&id);
            files.retry.remove(&id);
        }
    }
    unsafe fn finish_file(&self, msg: &Message, media: &Attachment, goal: Goal, path: &str) {
        if !self.media_visible(msg){return;}
        if goal==Goal::Listen{
            if self.model.borrow().current_id()==Some(msg.chat_id)&&self.audio_requested(msg.chat_id,msg.id){
                self.start_audio(msg,media,path);
            }
            return;
        }
        if goal == Goal::Fetch {
            return;
        }
        if goal == Goal::View {
            if self.model.borrow().current_id().unwrap_or(0) != msg.chat_id {
                return;
            }
            if self.ui.borrow().zoom == Some(msg.id) && self.gallery.file.get() == media.file.id {
                self.gallery.ready();
            }
            return;
        }
        if msg.protected || !self.export_allowed(msg.chat_id) {
            return;
        }
        let profile=self.profile();
        self.busy.set(true);
        let result = if goal == Goal::Copy {
            pictures::copy_image(self.hwnd, path)
        } else {
            let name = if media.kind == "photo" && msg.chat_id != 0 {
                format!("Фото-{}.jpg", msg.id)
            } else {
                media.name.clone()
            };
            let initial=self.save_directory(msg.chat_id,&name);
            file_ui::destination_in(self.gallery.owner(self.hwnd), &name,initial.as_deref()).and_then(|dest| {
                let Some(dest) = dest else { return Ok(()) };
                if self.locked.get()||self.profile()!=profile||!self.export_allowed(msg.chat_id) {
                    return Err("Нет разрешения на сохранение.".into());
                }
                let existing=match std::fs::symlink_metadata(&dest){
                    Ok(_)=>{let fp=crate::file_tools::fingerprint(&dest).ok_or("Файл назначения недоступен или является ссылкой.")?;
                        if !modal::confirm(self.hwnd,"Заменить существующий файл?",&format!("{dest}\nСуществующий файл будет заменён только после полного копирования."),"Заменить"){return Ok(())}Some(fp)},
                    Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,
                    Err(e)=>return Err(e.to_string())
                };
                if self.locked.get()||self.profile()!=profile||!self.export_allowed(msg.chat_id){return Err("Доступ к сохранению изменился.".into())}
                let source = path.to_owned();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                let handle = self.hwnd as isize;
                std::thread::Builder::new()
                    .name("hadal-save".into())
                    .spawn(move || {
                        let ok = save_copy(&source, &dest,existing).is_ok();
                        if tx.send(ok).is_ok() {
                            PostMessageW(handle as HWND, SAVED, 0, 0);
                        }
                    })
                    .map_err(|_| "Не удалось начать сохранение.")?;
                self.files.borrow_mut().copies.push((rx,msg.chat_id,self.profile().map(|p|p.id).unwrap_or_default()));
                Ok(())
            })
        };
        self.busy.set(self.locked.get());
        if let Err(e) = result {
            self.alert(&e);
        }
    }
    pub unsafe fn saved(&self) {
        let mut failed = false;
        let mut completed=Vec::new();
        self.files
            .borrow_mut()
            .copies
            .retain(|(c,chat,profile)| match c.try_recv() {
                Ok(ok) => {
                    failed |= !ok;
                    if ok{completed.push((*chat,profile.clone()));}
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    failed = true;
                    false
                }
                _ => true,
            });
        for (chat,p) in completed{if self.profile().is_some_and(|x|x.id==p){self.count_export(chat);}}
        if failed {
            self.alert("Не удалось сохранить файл. Проверь свободное место и доступ к папке.");
        }
    }
    fn export_allowed(&self, chat: i64) -> bool {
        let m = self.model.borrow();
        m.demo || m.ready && !self.locked.get() && !self.resume.borrow().dev_archive.policy.denied(chat) && m.ids.get(&chat).is_some_and(|&i| !m.chats[i].private)
    }
    pub unsafe fn finish_waiting(&self) {
        if self.busy.get() {
            SetTimer(self.hwnd, crate::timer_ids::TRANSFER_PROGRESS, 250, None);
            return;
        }
        let mut files = self.files.borrow_mut();
        while let Some((task, file, path)) = files.ready.pop() {
            files.serial += 1;
            let token = files.serial;
            if !self.send(serde_json::json!({"@type":"getMessage","chat_id":task.chat,"message_id":task.id,"@extra":{"op":"export","token":token}})){
 drop(files);self.alert("Не удалось проверить доступ к файлу.");return;
 }
            files.verifying.insert(token, (task, file, path));
        }
    }
    pub unsafe fn file_event(&self, v: &Value) -> bool {
        let op = v["@extra"]["op"].as_str().unwrap_or("");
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
                        if task.initiated{self.count_download(&msg,&path);}
                        self.finish_file(&msg, media, task.goal, &path);
                        return true;
                    }
                }
                self.alert("Файл изменился или Telegram не разрешил сохранение.");
            }
            return true;
        }
        let update = v["@type"] == "updateFile";
        if !update && !matches!(op, "download" | "cancel_download"|"autoload"|"autoload_cancel") {
            return false;
        }
        if op=="autoload_cancel"{return true}
        if self.files.borrow().secret_excluded(live::number(&v["@extra"]["file"])){return true}
        if op=="autoload"&&!self.files.borrow().autos.contains_key(&live::number(&v["@extra"]["file"])){return true}
        if v["@type"] == "error" {
            let id = live::number(&v["@extra"]["file"]);
            let requested = {
                let mut files = self.files.borrow_mut();
                let manual=if op=="autoload"{false}else{files.manual_ack.remove(&id);files.manual.remove(&id).is_some()};
                if op=="cancel_download" {files.queued.remove(&id);}else{if let Some(f)=files.current.get_mut(&id){f.active=false;}files.retry_after(id); SetTimer(self.hwnd,RETRY_TIMER,2000,None);}
                manual
            };
            if self.gallery.file.get() == id && id > 0 {
                self.dismiss();
            }
            if requested || op == "cancel_download" {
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
        let pending = if done || manual_stopped {
            files.manual_ack.remove(&id);files.manual.remove(&id)
        } else {None};
        let path = f.path.clone();
        if stopped || (!done&&!f.active&&matches!(op,"download"|"autoload")) {
            if !files.paused.contains(&id){files.retry_after(id);SetTimer(self.hwnd,RETRY_TIMER,2000,None);}
        }
        files.remember(f);
        drop(files);self.autoload_enforce();
        if self.gallery.file.get() == id {
            self.gallery.repaint();
        }
        if let Some(task) = pending {
            if manual_stopped {
                if task.goal == Goal::View {
                    self.dismiss();
                }
                self.alert("Загрузка прервалась. Можно запустить её снова.");
                return true;
            }
            if matches!(task.goal, Goal::Save | Goal::Copy) {
                self.files.borrow_mut().ready.push((task, id, path));
                self.finish_waiting();
                return true;
            }
            let message = {
                let m = self.model.borrow();
                m.row(task.id)
                    .filter(|r| r.data.chat_id == task.chat)
                    .map(|r| r.data.clone())
            };
            if let Some(msg) = message {
                if let Some(a) = msg.attachment.as_ref().filter(|a| a.file.id == id) {
                    if task.initiated{self.count_download(&msg,&path);}
                    self.finish_file(&msg, a, task.goal, &path);
                }
            }
        }
        true
    }
}

// Write a fresh file in the chosen directory, then replace only after a complete copy.
// Even a hard link to the source must never truncate the original.
fn save_copy(source: &str, dest: &str,existing:Option<(u64,u64)>) -> std::io::Result<()> {
    use std::{fs, io, os::windows::ffi::OsStrExt, path::Path};
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let dst = Path::new(dest);
    if !crate::file_tools::local(dest)||!crate::file_tools::local(source){return Err(io::Error::other("Локальный безопасный путь обязателен"));}
    if fs::canonicalize(source)
        .ok()
        .is_some_and(|p| Some(p) == fs::canonicalize(dst).ok())
    {
        return Ok(());
    }
    let mut input = fs::File::open(source)?;
    let dir = dst.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let _dirs=crate::update_winfile::lock_dirs(dir).map_err(io::Error::other)?;
    let temp = dir.join(format!(
        ".hadal-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        io::copy(&mut input, &mut out)?;
        out.sync_all()?;
        drop(out);
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if existing.is_some()&&crate::file_tools::fingerprint(dest)!=existing{return Err(io::Error::other("Файл назначения изменился"));}
        if unsafe {
            MoveFileExW(
                wide(&temp).as_ptr(),
                wide(dst).as_ptr(),
                (if existing.is_some(){MOVEFILE_REPLACE_EXISTING}else{0}) | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}


#[cfg(test)]
mod save_tests{
 use super::*;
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
