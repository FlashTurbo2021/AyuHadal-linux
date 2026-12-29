use super::*;
use crate::{
    accounts::wide,
    dialogs::Message,
    interaction::{Edit, Upload},
};
use serde_json::json;
use std::path::Path;

#[derive(Clone,Copy)]pub(crate) struct UploadCaps{allowed:[bool;5]}
impl UploadCaps{pub(crate) fn from_model(m:&Model)->Self{use crate::media_input::Kind;Self{allowed:[m.can_media(Kind::Photo),m.can_media(Kind::Animation),m.can_media(Kind::Video),m.can_media(Kind::Audio),m.can_media(Kind::Document)]}}fn allows(self,k:crate::media_input::Kind)->bool{use crate::media_input::Kind;match k{Kind::Photo=>self.allowed[0],Kind::Animation=>self.allowed[1],Kind::Video=>self.allowed[2],Kind::Audio=>self.allowed[3],_=>self.allowed[4]}}}
pub(crate) fn prepare_upload_worker(path:String,temp:Option<std::sync::Arc<paste::Temporary>>,caps:UploadCaps)->Result<Upload,String>{
        use crate::media_input::{Kind,Info};
        let p=Path::new(&path);
        if !p.is_absolute()||path.starts_with(r"\\")||path.starts_with("//"){return Err("Выбери локальный файл.".into())}
        let lock=match &temp{Some(t)=>crate::file_tools::LockedFile::capture_temp(&path,t.clone())?,None=>crate::file_tools::LockedFile::capture(&path,true)?};
        let meta=p.metadata().map_err(|_|"Не удалось прочитать файл.")?;
        if !meta.is_file()||meta.len()==0{return Err("Выбери непустой файл.".into())}
        let name=p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let extension=p.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let mut info=Info::default();
        let kind=match extension.as_str(){
            "jpeg"|"jpg"|"png" if meta.len()<=10*1024*1024=>{
                if let Some((w,h))=media::photo_size(&path).filter(|&(w,h)|w>0&&h>0&&w.saturating_add(h)<=10000&&w.max(h)<=20*w.min(h)){
                    info.width=w;info.height=h;Kind::Photo
                }else{Kind::Document}
            }
            "gif"=>{
                if let Some((w,h))=media::photo_size(&path).filter(|&(w,h)|w<=4096&&h<=4096){info.width=w;info.height=h;Kind::Animation}
                else{Kind::Document}
            }
            "mp4"|"m4v"|"mov"=>{
                if let Some(v)=crate::media_input::probe_mp4(&path).filter(|v|v.h264&&v.width>0&&v.height>0){
                    info=v;Kind::Video
                }else{Kind::Document}
            }
            "m4a"|"mp3"|"aac"|"flac"|"wav"|"ogg"|"opus"=>{
                if extension=="m4a"{info=crate::media_input::probe_mp4(&path).unwrap_or_default();}
                Kind::Audio
            }
            _=>Kind::Document,
        };
        let can_photo=kind!=Kind::Document&&caps.allows(kind);
        let can_convert=crate::media_input::video_demuxer(&path).is_some()&&temp.is_none()&&caps.allows(Kind::Video);
        if !can_photo&&!can_convert&&!caps.allows(Kind::Document){return Err("Этот тип вложения запрещён в чате.".into())}
        Ok(Upload{path,name,photo:can_photo,can_photo,temp,kind,info,spoiler:false,strip_metadata:false,conversion:None,caption:None,recent_lock:Some(lock),recent_digest:None})
    }

fn prepare_clean_metadata(mut batch:Vec<Upload>,cancel:&std::sync::atomic::AtomicBool)->Result<Vec<Upload>,String>{
    let mut budget=0u64;
    for f in &mut batch{
        if !f.strip_metadata{continue}
        if f.conversion.is_some(){return Err("Выбери один способ подготовки вложения.".into())}
        f.verify_bytes()?;
        let guard=f.recent_lock.as_ref().ok_or("Вложение не проверено.")?;
        let bytes=guard.read_bounded(32*1024*1024,cancel)?;
        let cleaned=crate::media_input::strip_metadata(&bytes).ok_or("Не удалось безопасно удалить метаданные; файл не отправлен.")?;
        budget=budget.checked_add(cleaned.len()as u64).filter(|n|*n<=crate::resume_data::MAX_PROFILE_TEMP_BYTES).ok_or("Слишком большой объём временных вложений.")?;
        let temp=crate::paste::snapshot_named_cancellable(&cleaned,&f.name,cancel)?;
        f.verify_bytes()?;
        f.path=temp.0.to_str().ok_or("Недопустимый путь.")?.to_owned();f.temp=Some(temp);f.strip_metadata=false;
        f.recent_lock=Some(crate::file_tools::LockedFile::capture_temp(&f.path,f.temp.as_ref().ok_or("Временный файл недоступен.")?.clone())?);f.recent_digest=None;
    }
    if cancel.load(std::sync::atomic::Ordering::Acquire){return Err("Подготовка отменена.".into())}
    Ok(batch)
}
#[cfg(test)]
#[test]fn metadata_preparation_exact_locked_copy_and_cancel(){
 use std::sync::atomic::AtomicBool;
 let src=b"\xff\xd8\xff\xe1\0\x06Exif\xff\xe2\0\x06ICC!\xff\xfe\0\x06text\xff\xda\0\x04\x00\x00\x77\xff\xd9";
 let temp=crate::paste::snapshot_named(src,"synthetic.jpg").unwrap();let path=temp.0.to_str().unwrap().to_owned();
 let mut original=prepare_upload_worker(path.clone(),Some(temp),UploadCaps{allowed:[true;5]}).unwrap();original.strip_metadata=true;
 let done=prepare_clean_metadata(vec![original.clone()],&AtomicBool::new(false)).unwrap();
 assert_eq!(std::fs::read(&path).unwrap(),src);assert!(!done[0].strip_metadata);assert_ne!(done[0].path,path);done[0].verify_bytes().unwrap();
 assert_eq!(std::fs::read(&done[0].path).unwrap(),crate::media_input::strip_metadata(src).unwrap());
 assert!(prepare_clean_metadata(vec![original],&AtomicBool::new(true)).is_err());
}

impl App {
    pub unsafe fn compose_on(&self, msg: &Message, edit: bool) {
        if self.resume.borrow().load_failed||!self.model.borrow().can_write() {
            return;
        }
        let current = get_text(self.editor);
        let mut ui = self.ui.borrow_mut();
        if ui.edit.as_ref().is_some_and(|e| e.sending) {
            return;
        }
        let draft = ui.edit.take().map(|e| e.draft).unwrap_or(current);
        ui.forward.clear();
        ui.selected.clear();
        ui.zoom = None;
        let text = if edit {
            ui.editing = msg.format.clone();
            ui.edit = Some(Edit {
                id: msg.id,
                draft,
                caption: !msg.plain,
                sending: false,
            });
            msg.format["text"].as_str().map(str::to_owned).unwrap_or_else(||msg.attachment.as_ref().map(|a|a.caption.clone()).unwrap_or_else(||msg.text.clone()))
        } else {
            if let Some(o)=ui.format.as_object_mut(){o.remove("reply_quote");o.remove("_hadal_send_route");o.remove("_hadal_inline_expected_bot");}
            ui.reply = Some(msg.id);
            draft
        };
        drop(ui);
        self.update_input(&wide(&text));
        self.refresh_ui();
        SetFocus(self.editor);
        editor_end(self.editor);
    }
    pub unsafe fn pick_file(&self) {
        if self.article_mode(){self.alert("Для вставки файла открой редактор статьи и нажми кнопку изображения.");return}
        if self.resume.borrow().load_failed||self.busy.get() || !self.model.borrow().can_write() {
            return;
        }
        if self.ui.borrow().recording.is_some(){return}
        if self.ui.borrow().edit.is_some() {
            self.alert("Заверши редактирование перед прикреплением файла.");
            return;
        }
        if !self.model.borrow().can_write(){
            self.alert("В этом чате запрещены вложения.");return;
        }
        let chat = self.model.borrow().current_id();let profile=self.profile();let topic=self.current_topic();
        self.busy.set(true);
        let answer = file_ui::pick(self.hwnd);
        self.busy.set(self.locked.get());
        let path = match answer {
            Ok(Some(path)) => path,
            Err(e) => {
                self.alert(&e);
                return;
            }
            _ => return,
        };
        if self.locked.get()||!self.show_editor()||self.profile()!=profile||self.current_topic()!=topic||self.model.borrow().current_id() != chat {return;}
        self.add_paths(path);
    }
    pub fn prepare_upload(&self,path:String,temp:Option<std::sync::Arc<paste::Temporary>>)->Result<Upload,String>{prepare_upload_worker(path,temp,UploadCaps::from_model(&self.model.borrow()))}
    pub unsafe fn submit(&self) {
        use crate::text_data::SendMode;
        if self.locked.get() || self.busy.get() { return }
        let recovered = {
            let ui = self.ui.borrow();
            ui.recovered_mode.filter(|_| ui.edit.is_none() && ui.send_mode == SendMode::Normal)
        };
        if let Some(original) = recovered {
            let Some(mode) = self.choose_recovered_mode(original) else { return };
            self.ui.borrow_mut().send_mode = mode;
            self.submit_composition();
            self.ui.borrow_mut().send_mode = SendMode::Normal;
        } else {
            self.submit_composition();
        }
    }

    unsafe fn submit_composition(&self) {
        if !self.attachment_wait(){return}
        if self.resume.borrow().load_failed{return}if self.resume.borrow().restoring_files(){self.alert("Идёт восстановление вложений. Дождись результата.");return}if self.resume.borrow().missing_count()>0{self.alert("Есть недоступные сохранённые вложения. Сначала восстанови или явно удали их в меню вложений.");return}
        if self.locked.get() || self.busy.get()
            || self.ui.borrow().recording.is_some()
            || !self.model.borrow().can_write()
            || !self.ui.borrow().selected.is_empty()
        {
            return;
        }
        let body = get_text(self.editor);
        let article=self.article_mode();
        if article {
            if let Err(error)=self.prepare_article_files(&body){
                self.alert(&error);
                return;
            }
        }
        if !article&&body.trim()=="/snippet"&&self.ui.borrow().edit.is_none(){self.snippet_menu(true);return}

        let (edit, uploads, reply) = {
            let ui = self.ui.borrow();
            if !ui.forward.is_empty() || ui.zoom.is_some() {
                return;
            }
            (
                ui.edit.clone(),
                if ui.edit.is_some() {
                    Vec::new()
                } else {
                    ui.uploads.clone()
                },
                ui.reply,
            )
        };
        let demo = self.model.borrow().demo;
        let chat = self.model.borrow().current_id().unwrap_or(0);
        for file in &uploads {
            if let Err(e)=file.verify_bytes(){self.alert(&e);return}
            if !self.model.borrow().can_media(file.actual_kind()) {
                self.alert("Отправка этого типа медиа в чате запрещена.");
                return;
            }
            if !Path::new(&file.path)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                self.alert("Файл больше не доступен. Выбери его заново.");
                return;
            }
        }
        if uploads.is_empty()
            && !demo
            && edit.is_none()
            && !self.model.borrow().may_send(self.model.borrow().active)
        {
            self.alert("В этом чате нельзя отправлять текст отдельно.");
            return;
        }
        if !self.validate_reply_quote(){return;}
        let caption=!uploads.is_empty()||edit.as_ref().is_some_and(|e|e.caption);
        let limit=if caption{self.text_limits().caption}else{self.text_limits().text};
        if article&&caption{self.alert("Статья отправляется отдельно от вложений.");return}
        if article&&demo{self.alert("Для публикации статьи нужен подключённый профиль Telegram.");return}
        if !article&&body.encode_utf16().count()>limit{
            if edit.is_some(){self.alert(&format!("Редактирование нельзя разрезать на несколько сообщений. Сократи до {limit} единиц UTF-16."));return}
            if self.long_submit(chat,&body,&uploads,reply){return;}
        }
        if !caption&&body.trim().is_empty(){return}
        if !self.send_mode_valid(){self.alert("Время запланированной отправки прошло.");return;}
        if let Some(e) = edit {
            if e.sending {
                return;
            }
            if demo {
                let mut m = self.model.borrow_mut();
                let i = m.active;
                if let Some(r) = m.chats[i].recent.iter_mut().find(|r| r.data.id == e.id) {
                    if let Some(a) = &mut r.data.attachment {
                        a.caption = body.clone();
                    }
                    r.data.text = body.clone();
                    r.body = body;
                    r.data.edited = true;
                }
                drop(m);
                self.dismiss();
                return;
            }
            let mut request=self.edit_request(chat,e.id,&body,e.caption);
            if article{
                let input={
                    let ui=self.ui.borrow();
                    self.article_locks(&ui.editing).and_then(|_|self.article_input(&body,&ui.editing))
                };
                match input{
                    Ok(content)=>request["input_message_content"]=content,
                    Err(error)=>{self.alert(&error);return}
                }
            }
            if self.send(request) {
                if let Some(editor) = self.ui.borrow_mut().edit.as_mut() {
                    editor.sending = true;
                }
                self.input_visible();
            } else {
                self.alert("Очередь Telegram недоступна.");
            }
            return;
        }
        if demo {
            let mut t: SYSTEMTIME = zeroed();
            GetLocalTime(&mut t);
            let mut m = self.model.borrow_mut();
            let time = format!("{:02}:{:02}", t.wHour, t.wMinute);
            for i in 0..uploads.len().max(1) {
                let upload = uploads.get(i).cloned();
                let body = if i == 0 { body.clone() } else { String::new() };
                let fallback = upload.as_ref().map(|u| u.name.as_str()).unwrap_or("");
                m.push(
                    time.clone(),
                    if body.trim().is_empty() {
                        fallback
                    } else {
                        &body
                    },
                );
                let i = m.active;
                if let Some(row) = m.chats[i].recent.last_mut() {
                    if let Some(id) = reply {
                        row.data.reply = Some(Box::new(actions::Reply {
                            id,
                            chat: 0,
                            quote: String::new(),
                            ..Default::default()
                        }));
                    }
                    if let Some(u) = upload {
                        let (width,height)=(u.info.width,u.info.height);
                        let kind=u.actual_kind();
                        let f = media::File {
                            _temp: u.temp,
                            id: 0,
                            size: std::fs::metadata(&u.path)
                                .map(|d| d.len() as i64)
                                .unwrap_or(0),
                            path: u.path,
                            ..Default::default()
                        };
                        row.data.attachment = Some(Box::new(media::Attachment {
                            thumb: (kind==crate::media_input::Kind::Photo).then(|| f.clone()),
                            file: f,
                            kind:kind.key().into(),
                            name: u.name,
                            width,
                            height,
                            caption: body,
                            editable_caption:kind.caption(),
                            duration:u.info.duration,spoiler:u.spoiler&&kind.spoiler(),
                            sticker_set:0,
                            sticker_webp:false,
                            sticker_webm:false,sticker_tgs:false,speech:Default::default(),waveform:u.info.waveform.map(|v|media::decode_waveform(&crate::calls_data::b64_encode(&v))).unwrap_or_default(),emoji_sound:None,
                        }));
                        row.data.plain = false;
                    }
                }
            }
        } else if !uploads.is_empty() {
            if let Err(error) = self.send_files(chat, &uploads, &body, reply) {
                self.alert(&error);
                return;
            }
        } else {
            if !article && self.preferences.get().confirm_send_text
                && !self.confirm_plain_text_send(chat, &body, reply)
            {
                return;
            }
            if let Err(error) = self.queue_message(chat, &body, None, true) {
                self.alert(&error);
                return;
            }
        }
        self.finish_composition(chat);
    }
    unsafe fn confirm_plain_text_send(&self, chat: i64, body: &str, reply: Option<i64>) -> bool {
        let profile = self.profile();
        let topic = self.current_topic();
        let send_mode = self.ui.borrow().send_mode;
        let format = crate::rich::adjust(&self.ui.borrow().format, body);

        self.busy.set(true);
        let accepted = crate::modal::confirm(
            self.hwnd,
            "Подтвердить отправку",
            "Отправить текст в текущий чат?",
            "Отправить",
        );
        self.busy.set(self.locked.get());

        if !accepted || self.locked.get() || self.updating.get()
            || self.profile() != profile || self.current_topic() != topic
            || self.model.borrow().current_id() != Some(chat)
            || get_text(self.editor) != body || self.article_mode()
        {
            return false;
        }
        let unchanged = {
            let ui = self.ui.borrow();
            ui.reply == reply && ui.send_mode == send_mode && ui.edit.is_none()
                && ui.uploads.is_empty() && ui.forward.is_empty()
                && crate::rich::adjust(&ui.format, body) == format
        };
        unchanged && self.send_mode_valid() && self.validate_reply_quote()
    }

    pub unsafe fn finish_composition(&self,chat:i64){
        {
            let mut ui = self.ui.borrow_mut();
            ui.reply = None;
            ui.format = serde_json::Value::Null;
            ui.split_files = false;
            ui.recovered_mode = None;
            ui.article_locks.clear();
            ui.uploads.clear();
        }
        self.update_input(&wide(""));
        self.typing.set(None);
        self.scroll.set(0);
        let past = self.model.borrow().selected().is_some_and(|c| c.newer);
        if past {
            self.open_chat(None, Some(chat));
        }
        self.refresh_ui();
        SetFocus(self.editor);
    }
    pub fn composition_target(&self,chat:i64,reply:Option<i64>)->Result<serde_json::Value,String>{
        let m=self.model.borrow();let current=m.selected().ok_or("Чат недоступен.")?;
        if m.current_id()!=Some(chat){return Err("Чат изменился.".into())}
        let mut target=current.forum.target();
        let ui=self.ui.borrow();let marker=&ui.format["_hadal_send_route"];
        if marker.is_object() {
            if crate::live::number(&marker["chat"])!=chat||!target.is_null()&&target!=marker["target"]{return Err("Маршрут черновика изменился.".into())}
            target=marker["target"].clone();
        }
        if let Some(id)=reply {
            let row=m.row(id).filter(|r|r.data.chat_id==chat&&!r.data.failed&&!r.data.pending&&!r.data.local_deleted);
            if let Some(row)=row {
                if target.is_null(){target=row.data.topic.clone();}
                else if !crate::text_data::in_topic(&target,&json!({"id":id,"topic_id":row.data.topic})){return Err("Ответ относится к другой теме.".into())}
            }else if !marker.is_object()||!self.recovered_reply_valid(chat,id,&target,&ui.format["reply_quote"]){return Err("Источник ответа не загружен или доступ не подтверждён. Повтори отправку после проверки.".into())}
        }
        Ok(target)
    }
    pub fn bind_reply(&self, request: &mut serde_json::Value, id: i64) {
        request["reply_to"] = actions::reply(id);
        if let Some(quote)=self.reply_quote(id){request["reply_to"]["quote"]=quote;}
        if let Some(r) = self.model.borrow().row(id) {
            if self.current_topic()==0 && !r.data.topic.is_null() {
                request["topic_id"] = r.data.topic.clone();
            }
        }
    }
}
impl App {
    pub unsafe fn files_menu(&self, x: i32, y: i32) {
        let scope=(self.profile(),self.model.borrow().current_id(),self.current_topic());
        let ui = self.ui.borrow();let originals=ui.uploads.clone();
        let mut items = vec![(
            1,
            if ui.split_files {
                "Группировать в альбомы"
            } else {
                "Отправить раздельно"
            }
            .into(),
        )];
        if ui.uploads.len()>1||ui.uploads.iter().any(|f|f.caption.is_some()){items.insert(0,(3,"Порядок и подписи вложений…".into()));}
        if self.gallery_has_draft_photos(&ui.uploads) { items.push((4, "Посмотреть фотографии…".into())); }
        if self.resume.borrow().missing_count() != 0 { items.insert(0, (5, "Недоступные вложения…".into())); }
        if ui.uploads.iter().any(|f|f.recent_lock.is_none()){items.push((2,"Проверить восстановленные вложения…".into()));}
        for (i,file) in ui.uploads.iter().enumerate(){
            let name=file.name.chars().take(24).collect::<String>();
            if file.recent_lock.as_ref().is_none_or(|guard| guard.failed()) {
                items.push((18+9*i, format!("Проверить или заменить · {name}")));
            }
            items.push((10+9*i,format!("Удалить · {name}")));
            if file.can_photo{
                items.push((11+9*i,format!("{} · {name}",if file.photo{"Оригинал без изменений / EXIF"}else{file.kind.label()})));
            }
            if file.actual_kind().spoiler(){
                items.push((12+9*i,format!("{} · {name}",if file.spoiler{"Убрать спойлер"}else{"Скрыть спойлером"})));
            }
            if file.recent_lock.is_some() && crate::media_input::video_demuxer(&file.path).is_some() && self.model.borrow().can_media(crate::media_input::Kind::Video) && file.temp.is_none(){
                for (offset,q) in [(14,crate::media_input::VideoQuality::Compact),(15,crate::media_input::VideoQuality::Balanced),(16,crate::media_input::VideoQuality::High)]{
                    items.push((offset+9*i,format!("{} MP4 · {}p · {name}",if file.conversion==Some(q){"✓"}else{"Подготовить"},q.key())));
                }
                if file.conversion.is_some(){items.push((17+9*i,format!("Вернуть исходный файл · {name}")));}
            }
            if matches!(Path::new(&file.path).extension().and_then(|s|s.to_str()).map(str::to_ascii_lowercase).as_deref(),Some("jpg"|"jpeg"|"png")){
                items.push((13+9*i,format!("{} · {name}",if file.strip_metadata{"Оставить EXIF/текстовые метаданные"}else{"Удалить EXIF/текст (поворот может измениться)"})));
            }
        }
        drop(ui);
        let g = self.geo.get();
        self.busy.set(true);
        let n = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(self.locked.get());
        if self.locked.get()||scope!=(self.profile(),self.model.borrow().current_id(),self.current_topic()){return}
        let mut ui = self.ui.borrow_mut();
        if ui.uploads.len()!=originals.len()||ui.uploads.iter().zip(&originals).any(|(a,b)|!a.same_configuration(b)){return}
        if n == 2 {drop(ui);self.verify_restored_attachments();return;}
        if n == 3 {drop(ui);self.album_editor();return;}
        if n == 4 {drop(ui);self.gallery_preview_draft();return;}
        if n == 5 {drop(ui);self.missing_draft_menu();return;}
        if n == 1 {
            ui.split_files = !ui.split_files;
        }
        if n>=10{
            let i=(n-10)/9;
            if i<ui.uploads.len(){
                match (n-10)%9{
                    0=>{ui.uploads.remove(i);self.resume.borrow_mut().attachment_removed(i);}
                    8=>{drop(ui);self.existing_draft_menu(i);return;}
                    1=>{
                        let f=&mut ui.uploads[i];
                        let target=if f.photo{crate::media_input::Kind::Document}else{f.kind};
                        if f.can_photo&&self.model.borrow().can_media(target){f.conversion=None;f.photo=!f.photo;}
                    }
                    2=>{let f=&mut ui.uploads[i];if f.actual_kind().spoiler(){f.spoiler=!f.spoiler;}}
                    3=>{let f=&mut ui.uploads[i];f.strip_metadata=!f.strip_metadata;}
                    4..=6=>{
                        let f=&mut ui.uploads[i];let q=match (n-10)%9{4=>crate::media_input::VideoQuality::Compact,5=>crate::media_input::VideoQuality::Balanced,_=>crate::media_input::VideoQuality::High};
                        if f.recent_lock.is_some()&&f.temp.is_none()&&crate::media_input::video_demuxer(&f.path).is_some()&&self.model.borrow().can_media(crate::media_input::Kind::Video){f.conversion=Some(q);f.photo=false;f.strip_metadata=false;}
                    }
                    7=>{let f=&mut ui.uploads[i];f.conversion=None;f.photo=false;f.spoiler=false;}
                    _=>{}
                }
            }
        }
        drop(ui);
        self.refresh_ui();
    }
    pub(crate) unsafe fn send_files(
        &self,
        chat: i64,
        files: &[Upload],
        body: &str,
        reply: Option<i64>,
    ) -> Result<(), String> {
        let target=self.composition_target(chat,reply)?;
        self.send_files_to(chat,files,body,reply,&target)
    }
    pub(crate) unsafe fn send_files_to(&self,chat:i64,files:&[Upload],body:&str,reply:Option<i64>,target:&serde_json::Value)->Result<(),String>{
        let original_files=files;
        // Validate every caption and its exact destination before the first
        // album is queued, so a later invalid item cannot send half a batch.
        let original_format=self.ui.borrow().format.clone();let quoted=original_format["reply_quote"].clone();
        let captions=crate::album_ui::captions(files,body,&original_format,self.text_limits().caption)?;
        let mut prepared=files.to_vec();
        let original_profile=self.profile();let original_topic=self.current_topic();
        let original_text=get_text(self.editor);let original_mode=self.ui.borrow().send_mode;let original_split=self.ui.borrow().split_files;
        let current=||{
            if self.locked.get()||self.profile()!=original_profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=original_topic||!self.show_editor(){return false}
            let ui=self.ui.borrow();
            ui.reply==reply&&ui.send_mode==original_mode&&ui.split_files==original_split&&ui.format==original_format&&ui.uploads.len()==original_files.len()
                &&ui.uploads.iter().zip(original_files).all(|(a,b)|a.same_configuration(b))&&get_text(self.editor)==original_text
        };
        let needs_preparation=prepared.iter().any(|f|f.strip_metadata||f.conversion.is_some());
        // One cancellable worker prepares all metadata-stripped copies using
        // the exact selected handles. No original file is modified, and no
        // read/strip/write work occurs in the message/UI thread.
        for f in &prepared{f.verify_bytes()?;}
        if prepared.iter().any(|f|f.strip_metadata){
            let batch=prepared;
            prepared=crate::tgs::codec::progress_named(self,"Hadal · Подготовка вложений","Удаляю метаданные изображений. Исходные файлы не изменяются…",&current,move|cancel|prepare_clean_metadata(batch,cancel))?;
            if !current(){return Err("Черновик, маршрут или профиль изменились. Копии не отправлены.".into())}
        }
        for f in &mut prepared{
            if let Some(q)=f.conversion{
                if f.temp.is_some()||self.locked.get()||!self.model.borrow().can_media(crate::media_input::Kind::Video){return Err("Подготовка видео недоступна.".into())}
                let video=crate::tgs::codec::prepare(self,&f.path,q)?;
                if self.locked.get()||self.profile()!=original_profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=original_topic{
                    return Err("Профиль, чат или тема изменились. Копия не отправлена.".into())
                }
                f.path=video.file.0.to_str().ok_or("Недопустимый путь.")?.to_owned();
                f.name=format!("{}.mp4",Path::new(&f.name).file_stem().and_then(|s|s.to_str()).unwrap_or("video"));
                f.info=video.info;f.temp=Some(video.file);f.kind=crate::media_input::Kind::Video;f.can_photo=true;f.photo=true;f.conversion=None;f.recent_lock=Some(crate::file_tools::LockedFile::capture_temp(&f.path,f.temp.as_ref().ok_or("Временный файл недоступен.")?.clone())?);f.recent_digest=None;
            }

        }
        if needs_preparation{
            if !current(){return Err("Черновик, маршрут или профиль изменились. Проверь вложения.".into())}
            // Validate both the current originals and exact generated handles
            // again immediately before giving any path to TDLib.
            for f in original_files.iter().chain(prepared.iter()){f.verify_bytes()?;}
            self.check_temp_budget(&prepared)?;
        }
        let files=&prepared;
        if !body.trim().is_empty() && files.first().is_some_and(|f|!f.actual_kind().caption()){
            return Err("Видеосообщение отправляется без подписи. Отправь текст отдельно.".into());
        }
        let topic = self.current_topic();
        let split = self.ui.borrow().split_files;
        let mut start = 0;
        while start < files.len() {
            if self.locked.get()||self.profile()!=original_profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return Err("Профиль, чат или тема изменились.".into())}
            {let ui=self.ui.borrow();let expected=&original_files[start..];
             if ui.uploads.len()!=expected.len()||ui.uploads.iter().zip(expected).any(|(a,b)|!a.same_configuration(b)){return Err("Список вложений изменился. Проверь черновик и повтори отправку.".into())}}
            if self.ui.borrow().reply!=reply||self.composition_target(chat,reply).as_ref()!=Ok(target)||!self.validate_reply_quote(){return Err("Источник ответа или маршрут изменились. Проверь черновик.".into())}
            if !self.send_mode_valid(){return Err("Время запланированной отправки прошло.".into())}
            if captions[start..].iter().any(|f|crate::text_data::source_text(f).encode_utf16().count()>self.text_limits().caption){return Err("Лимит подписи изменился.".into())}
            let kind=files[start].actual_kind();
            if !self.model.borrow().can_media(kind) {
                return Err("Права на отправку изменились.".into());
            }
            let n = if split {
                1
            } else {
                files[start..]
                    .iter()
                    .take(10)
                    .enumerate()
                    .take_while(|(i,f)|*i==0||kind.compatible(f.actual_kind()))
                    .count()
            };
            if files[start..start+n].iter().any(|f|!self.model.borrow().can_media(f.actual_kind())){return Err("Права на отправку одного из вложений изменились.".into())}
            let mut seqs = Vec::new();
            let mut contents = Vec::new();
            let mut request = serde_json::Value::Null;
            for (i, file) in files[start..start + n].iter().enumerate() {
                let actual=file.actual_kind();
                let fmt=&captions[start+i];let caption=crate::text_data::source_text(fmt);
                let mut book = self.book.borrow_mut();
                // The receipt owns its actual caption independently. Retrying
                // this item in the editor must never duplicate it.
                let mut receipt_file=file.clone();receipt_file.caption=None;
                let seq = match book.allocate_upload(chat, receipt_file, caption, reply) {
                    Ok(seq) => seq,
                    Err(e) => {
                        for seq in seqs {
                            book.cancel(seq)
                        }
                        return Err(e);
                    }
                };
                book.set_topic(seq, topic);
                seqs.push(seq);
                let mut part=crate::media_input::request(chat,&file.path,caption,actual,file.info,file.spoiler&&actual.spoiler(),seq,reply.unwrap_or(0));
                {
                    if !caption.is_empty(){part["input_message_content"]["caption"]["entities"]=fmt["entities"].clone();}
                    let mut receipt_fmt=fmt.clone();if !quoted.is_null(){receipt_fmt["reply_quote"]=quoted.clone();}
                    book.format(seq,receipt_fmt);
                    book.destination(seq,chat,topic,target);
                }
                if n == 1 {
                    request = part;
                    request["@extra"]["upload"] = json!(true);
                } else {
                    contents.push(part["input_message_content"].take());
                }
            }
            if n > 1 {
                request = json!({"@type":"sendMessageAlbum","chat_id":chat,"input_message_contents":contents,"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},"@extra":{"op":"album","chat":chat,"seqs":seqs}});
            }
            self.bind_topic(&mut request);
            if let Some(id) = reply {
                self.bind_reply(&mut request, id);
            }
            request["topic_id"]=target.clone();
            self.apply_send_mode(&mut request);
            if !self.send(request) {
                let mut book = self.book.borrow_mut();
                for seq in seqs {
                    book.cancel(seq)
                }
                return Err("Очередь Telegram недоступна.".into());
            }
            self.ui.borrow_mut().uploads.drain(..n);
            if start == 0 {
                self.update_input(&wide(""));
                let mut next=json!({"text":"","entities":[]});
                if original_format["_hadal_send_route"].is_object(){next["_hadal_send_route"]=original_format["_hadal_send_route"].clone();}
                if !quoted.is_null(){next["reply_quote"]=quoted.clone();}
                self.ui.borrow_mut().format = next;
            }
            start += n;
        }
        Ok(())
    }
}
