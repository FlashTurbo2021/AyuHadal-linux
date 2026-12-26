//! Server text limits, explicit split/file send and one-shot scheduling.
use super::*;
use crate::{text_data::{self,Limits,SendMode},interaction::Upload};
use serde_json::{json,Value};
use std::sync::{Arc,atomic::{AtomicU64,Ordering}};
static NEXT:AtomicU64=AtomicU64::new(1);

impl App{
    pub fn text_limits(&self)->Limits { self.model.borrow().text_limits }
    pub fn request_text_limits(&self){
        for name in text_data::OPTIONS{
            self.send(json!({"@type":"getOption","name":name,"@extra":{"op":"text_limit","name":name}}));
        }
    }
    pub fn apply_send_mode(&self, request: &mut Value) {
        let mode = self.ui.borrow().send_mode;
        if mode != SendMode::Normal {
            self.book.borrow_mut().record_mode(&request["@extra"], mode);
        }
        mode.apply(request);
    }
    pub fn send_mode_valid(&self)->bool{!self.locked.get()&&self.ui.borrow().send_mode.valid_at(crate::date_ui::now())}
    pub unsafe fn input_counter(&self,caption:bool)->Option<(String,bool)>{
        let lim=if self.article_mode(){crate::rich_message::SOURCE_LIMIT}else if caption{self.text_limits().caption}else{self.text_limits().text};
        if GetWindowTextLengthW(self.editor).max(0)as usize+128<lim{return None}
        let used=crate::editor_snapshot::read(self.editor).units;
        let delta=lim as i64-used as i64;
        (delta<=128).then(||(delta.to_string(),delta<0))
    }
    fn queue_part(&self,chat:i64,format:&Value,reply:Option<i64>,target:&Value)->Result<(),String>{
        let body=text_data::source_text(format);
        if !self.send_mode_valid(){return Err("Время запланированной отправки уже прошло.".into())}
        if self.model.borrow().current_id()!=Some(chat)||!self.model.borrow().can_write(){
            return Err("Чат или право отправки изменились.".into())
        }
        if body.encode_utf16().count()>self.text_limits().text{return Err("Предел текста Telegram изменился.".into())}
        let seq=self.book.borrow_mut().allocate(chat,None,body)?;
        let mut req=network::text_request(chat,body,seq);
        req["input_message_content"]["text"]["entities"]=format["entities"].clone();
        req["input_message_content"]["link_preview_options"]=crate::articles::preview_options(format,false);
        self.book.borrow_mut().format(seq,format.clone());
        self.bind_topic(&mut req);
        self.book.borrow_mut().set_topic(seq,self.current_topic());
        if let Some(id)=reply{
            self.book.borrow_mut().reply(seq,id);self.bind_reply(&mut req,id);
        }
        req["topic_id"]=target.clone();self.book.borrow_mut().destination(seq,chat,self.current_topic(),target);
        self.apply_send_mode(&mut req);
        if !self.send(req){self.book.borrow_mut().cancel(seq);return Err("Очередь Telegram недоступна.".into())}
        Ok(())
    }
    unsafe fn preserve_text(&self,format:&Value,reply:Option<i64>){
        let body=text_data::source_text(format);
        {let mut ui=self.ui.borrow_mut();ui.format=format.clone();ui.reply=reply;}
        self.update_input(&accounts::wide(body));self.refresh_ui();
    }
    unsafe fn long_error(&self,format:&Value,consumed:usize,reply:Option<i64>,error:&str){
        let len=text_data::source_text(format).encode_utf16().count();
        if let Ok(rest)=text_data::slice(format,consumed,len){self.preserve_text(&rest,if consumed==0{reply}else{None});}
        else {self.preserve_text(format,if consumed==0{reply}else{None});}
        self.alert(&format!("{error}\nНеотправленная часть оставлена в редакторе. Уже поставленные в очередь части не повторяются."));
    }
    /// True if the long text request was handled or cancelled by the user.
    pub unsafe fn long_submit(&self,chat:i64,body:&str,uploads:&[Upload],reply:Option<i64>)->bool{
        let limits=self.text_limits();
        let first=if uploads.is_empty(){limits.text}else{limits.caption};
        if body.encode_utf16().count()<=first{return false}
        let m=self.model.borrow();
        if m.demo{drop(m);self.alert("Длинные сообщения можно отправить после входа в Telegram.");return true}
        let text_allowed=m.may_send(m.active);let file_allowed=m.can_attach(false);
        drop(m);
        let target=match self.composition_target(chat,reply){Ok(t)=>t,Err(e)=>{self.alert(&e);return true}};
        let mut original=crate::rich::adjust(&self.ui.borrow().format,body);
        original["_hadal_send_route"]=json!({"chat":chat,"display":self.current_topic(),"target":target});
        let split=if text_allowed{text_data::split(&original,first,limits.text).ok()}else{None};
        let mut items=Vec::new();
        if self.markdown_available(){items.push((3,"Открыть как статью · Markdown…".into()));}
        if let Some(parts)=&split{items.push((1,format!("Разбить на {} частей",parts.len())));}
        if file_allowed&&uploads.len()<crate::paste::MAX_FILES{
            let formatted=original["entities"].as_array().is_some_and(|v|!v.is_empty());
            items.push((2,if formatted{"Отправить файлом (.json с форматированием)".into()}else{"Отправить текст файлом (.txt)".into()}));
        }
        if items.is_empty(){self.alert("Текст превышает лимит Telegram. Разбиение или файл недоступны в этом чате.");return true}
        let topic=self.current_topic();let profile=self.profile();
        let g=self.geo.get();let r=g.composer().send;
        self.busy.set(true);
        let choice=popup::show(self.hwnd,&items,g.s(r[0]),g.s(r[1]));
        self.busy.set(self.locked.get());
        if self.locked.get()||choice==0||self.profile()!=profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic||get_text(self.editor)!=body||self.composition_target(chat,reply).as_ref()!=Ok(&target){return true}
        if !self.send_mode_valid(){self.alert("Время запланированной отправки уже прошло.");return true}
        if !self.validate_reply_quote(){return true}
        if choice==3{self.open_markdown_editor();return true}
        if choice==1{
            let Some(chunks)=split else{return true};
            let mut first_index=0;
            if !uploads.is_empty(){
                self.ui.borrow_mut().format=chunks[0].format.clone();
                let count=uploads.len();
                if let Err(e)=self.send_files_to(chat,uploads,text_data::source_text(&chunks[0].format),reply,&target){
                    let consumed=if self.ui.borrow().uploads.len()<count{chunks[0].end}else{0};
                    self.long_error(&original,consumed,reply,&e);return true
                }
                first_index=1;
                self.ui.borrow_mut().reply=None;
            }
            for (i,c) in chunks.iter().enumerate().skip(first_index){
                self.ui.borrow_mut().format=c.format.clone();
                let part_reply=if i==0{reply}else{None};
                if let Err(e)=self.queue_part(chat,&c.format,part_reply,&target){
                    self.long_error(&original,c.start,reply,&e);return true
                }
                if i==0{self.ui.borrow_mut().reply=None;}
            }
            self.finish_composition(chat);
        }else if choice==2{
            let result=(||->Result<(),String>{
                use std::fs;
                let formatted=original["entities"].as_array().is_some_and(|v|!v.is_empty());
                let (name,bytes)=if formatted {
                    let file=json!({"@type":"formattedText","text":body,"entities":original["entities"]});
                    ("Сообщение.json",serde_json::to_vec_pretty(&file).map_err(|e|e.to_string())?)
                }else{("Сообщение.txt",body.as_bytes().to_vec())};
                let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
                let dir=std::env::temp_dir().join(format!("Hadal-text-{}-{nonce}",std::process::id()));
                fs::create_dir(&dir).map_err(|e|e.to_string())?;
                let path=dir.join(name);
                let temp=Arc::new(crate::paste::Temporary(path.clone()));
                fs::write(&path,bytes).map_err(|e|e.to_string())?;
                let mut file=self.prepare_upload(path.to_str().ok_or("Недопустимый путь.")?.to_owned(),Some(temp))?;
                file.photo=false;file.can_photo=false;
                self.ui.borrow_mut().uploads.push(file);
                let files=self.ui.borrow().uploads.clone();
                if let Err(e)=self.send_files(chat,&files,"",reply){
                    // The generated text document is the final queue item. If
                    // still pending, restore the original editor text instead.
                    let mut ui=self.ui.borrow_mut();
                    let sent=!ui.uploads.iter().any(|f|f.path==path.to_string_lossy());
                    ui.uploads.retain(|f|f.path!=path.to_string_lossy());
                    drop(ui);
                    if sent{self.preserve_text(&json!({"text":"","entities":[]}),None);}else{self.preserve_text(&original,reply);}
                    return Err(e)
                }
                Ok(())
            })();
            if let Err(e)=result{self.alert(&e);return true}
            self.finish_composition(chat);
        }
        true
    }
    pub(crate) fn schedule_allowed(&self)->bool{
        let m=self.model.borrow();
        !m.bot&&m.ready&&m.can_write()&&m.selected().and_then(|c|c.real.as_ref()).is_some_and(|d|d.kind!="secret")
    }
    pub unsafe fn send_mode_menu(&self,x:i32,y:i32)->bool{
        let g=self.geo.get();let [l,t,w,h]=g.composer().send;
        if self.locked.get()||self.busy.get()||!(l..l+w).contains(&x)||!(t..t+h).contains(&y)||!self.show_editor(){return false}
        if self.ui.borrow().edit.is_some(){return true}
        let mut items=vec![(1,"Отправить без звука".into())];
        if self.markdown_available(){items.push((4,"Статья · Markdown…".into()));}
        if self.schedule_allowed(){items.push((2,"Запланировать…".into()));items.push((3,"Отложенные сообщения".into()));}
        let chat=self.model.borrow().current_id();let topic=self.current_topic();
        self.busy.set(true);let n=popup::show(self.hwnd,&items,g.s(x),g.s(y));self.busy.set(self.locked.get());
        if self.locked.get()||self.model.borrow().current_id()!=chat||self.current_topic()!=topic{return true}
        match n {
            1=>{self.ui.borrow_mut().send_mode=SendMode::Silent;self.submit();self.ui.borrow_mut().send_mode=SendMode::Normal;},
            2=>{
                self.busy.set(true);let when=crate::date_ui::choose_schedule(self.hwnd);self.busy.set(self.locked.get());
                if let Some(when)=when.filter(|n|SendMode::At(*n).valid_at(crate::date_ui::now())){
                    if !self.locked.get()&&self.schedule_allowed()&&self.model.borrow().current_id()==chat&&self.current_topic()==topic{
                        self.ui.borrow_mut().send_mode=SendMode::At(when);self.submit();self.ui.borrow_mut().send_mode=SendMode::Normal;
                    }
                }
            },
            3 => self.open_scheduled(),
            4 => self.open_markdown_editor(),
            _=>{}
        }
        true
    }
    pub unsafe fn text_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if op=="text_limit"||v["@type"]=="updateOption"{
            let name=if op=="text_limit"{ex["name"].as_str()}else{v["name"].as_str()}.unwrap_or("");
            if text_data::OPTIONS.contains(&name){
                self.model.borrow_mut().text_limits.update(name,if op=="text_limit"{v}else{&v["value"]});
                self.schedule_resize();
                self.redraw();return true
            }
            if op=="text_limit"{return true}
        }
        if self.model.borrow().current_id().is_some_and(|chat| text_data::schedule_invalidated(v,chat)) {
            self.ui.borrow_mut().scheduled_token=0;
        }
        false
    }
}

impl App{
    pub unsafe fn open_text_link(&self,link:crate::links::Link){
        use crate::links::Kind;
        match link.kind{
            Kind::Hashtag=>{self.search_hashtag(&link.url);},
            Kind::User(user)=>self.open_verified_user(user),
            Kind::Url{hidden}=>{
                let url=&link.url;
                if self.locked.get()||self.busy.get(){return}
                if !crate::links::safe_http(url)&&!crate::bot_social_data::safe_telegram_link(url){self.alert("Небезопасный адрес.");return}
                let internal=crate::bot_social_data::safe_telegram_link(url)&&!self.model.borrow().bot;
                let host=url.split_once("://").map(|(_,s)|s.split(['/', '?','#']).next().unwrap_or("")).unwrap_or("");
                if (hidden||!internal)&&!self.approve(if internal{"Открыть скрытую ссылку?"}else{"Открыть ссылку в браузере?"},&format!("Домен: {host}\n\n{url}"),"Открыть"){return}
                if self.locked.get(){return}
                if internal{
                    if self.telegram_deep_link(url){return;}
                    self.show_topics(false);SetWindowTextW(self.search,accounts::wide(url).as_ptr());self.search_chats();
                }else{
                    if url.starts_with("tg://"){self.alert("Ссылка Telegram недоступна в этом режиме.");return}
                    let opened=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(url).as_ptr(),null(),null(),SW_SHOWNORMAL);
                    if opened as isize<=32{self.alert("Не удалось открыть ссылку в браузере.");}
                }
            }
        }
    }
    pub unsafe fn open_verified_user(&self,user:i64){
        if self.locked.get()||self.busy.get()||user<=0||self.model.borrow().bot||!self.model.borrow().ready{return}
        let chat=self.model.borrow().current_id().unwrap_or(0);
        let token=NEXT.fetch_add(1,Ordering::Relaxed);self.ui.borrow_mut().origin_token=token;
        self.send(json!({"@type":"getUser","user_id":user,"@extra":{"op":"origin_user","chat":chat,"topic":self.current_topic(),"token":token,"user":user}}));
    }
    pub unsafe fn open_origin(&self,origin:crate::text_data::ForwardOrigin){
        use crate::text_data::ForwardOrigin::*;
        if self.locked.get()||self.busy.get(){return}
        let token=NEXT.fetch_add(1,Ordering::Relaxed);self.ui.borrow_mut().origin_token=token;
        let chat=self.model.borrow().current_id().unwrap_or(0);
        match origin{
            User(user)=>self.open_verified_user(user),
            Chat(id,_)=>{self.send(json!({"@type":"getChat","chat_id":id,"@extra":{"op":"origin_chat","chat":chat,"topic":self.current_topic(),"token":token,"target":id}}));},
            Channel(id,message,_) if message>0=>{self.send(json!({"@type":"getMessage","chat_id":id,"message_id":message,"@extra":{"op":"origin_message","chat":chat,"topic":self.current_topic(),"token":token,"target":id,"message":message}}));},
            Channel(id,_,_)=>{self.send(json!({"@type":"getChat","chat_id":id,"@extra":{"op":"origin_chat","chat":chat,"topic":self.current_topic(),"token":token,"target":id}}));},
            _=>{}
        }
    }
    pub unsafe fn origin_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if !op.starts_with("origin_"){return false}
        if self.locked.get()||self.model.borrow().current_id()!=text_data::num(&ex["chat"])||self.busy.get()||text_data::num(&ex["topic"])!=Some(i64::from(self.current_topic()))||ex["token"].as_u64()!=Some(self.ui.borrow().origin_token){return true}
        if v["@type"]=="error"{self.alert("Исходный профиль или сообщение недоступны.");return true}
        match op{
            "origin_user"=>{
                let id=text_data::num(&ex["user"]).unwrap_or(0);
                if v["@type"]=="user"&&text_data::num(&v["id"])==Some(id)&&id>0&&v["type"]["@type"]!="userTypeDeleted"{
                    self.open_user_profile(id);
                }
            },
            "origin_chat"=>{
                let id=text_data::num(&ex["target"]).unwrap_or(0);
                if v["@type"]=="chat"&&text_data::num(&v["id"])==Some(id)&&id!=0{
                    self.model.borrow_mut().chat_update(v);
                    self.jump(id,0,true);
                }
            },
            "origin_message"=>{
                let chat=text_data::num(&ex["target"]).unwrap_or(0);let id=text_data::num(&ex["message"]).unwrap_or(0);
                if dialogs::message(v).is_some_and(|m|m.chat_id==chat&&m.id==id&&!m.restricted){
                    self.jump(chat,id,true);
                }else{self.alert("Исходное сообщение недоступно.");}
            },
            _=>{}
        }
        true
    }
}
