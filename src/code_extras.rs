//! Explicit local code and snippet actions, scoped to the active draft.
use super::*;
use crate::code_extras_data as data;
use serde_json::{json,Value};
use std::ops::Range;
#[derive(Clone)]
struct Draft { profile:Option<profiles::Profile>,me:i64,chat:Option<i64>,topic:i32,target:Value,body:String,range:Range<usize>,format:Value }
impl App {
    unsafe fn extra_draft(&self)->Option<Draft>{
        if self.locked.get()||self.busy.get()||!self.show_editor()||editor_art::is_composing(){return None}
        let (body,range)=self.normalized_style_selection();
        let ui=self.ui.borrow();if ui.edit.is_some()||!ui.forward.is_empty()||ui.recording.is_some(){return None}
        let m=self.model.borrow();if m.stream{return None}Some(Draft{profile:self.profile(),me:m.me,chat:m.current_id(),topic:self.current_topic(),target:self.current_topic_target(),body,range,format:ui.format.clone()})
    }
    unsafe fn extra_current(&self,d:&Draft)->bool{
        !self.locked.get()&&!self.model.borrow().stream&&self.show_editor()&&self.profile()==d.profile&&self.model.borrow().me==d.me&&self.model.borrow().current_id()==d.chat&&self.current_topic()==d.topic&&self.current_topic_target()==d.target&&get_text(self.editor)==d.body&&self.ui.borrow().edit.is_none()&&self.ui.borrow().recording.is_none()&&self.ui.borrow().format==d.format
    }
    unsafe fn extra_insert(&self,d:&Draft,insert:&str,code:bool){
        if !self.extra_current(d){return}
        let Some(r)=data::bytes(&d.body,d.range.start,d.range.end)else{return};
        let mut body=d.body.clone();body.replace_range(r,insert);
        if body.encode_utf16().count()>text_data::EDITOR_LIMIT{self.alert("Вставка превышает предел редактора.");return}
        let start=d.range.start;let end=start+insert.encode_utf16().count();
        let mut fmt=rich::adjust(&d.format,&d.body);
        let delta=insert.encode_utf16().count() as i64-(d.range.end-d.range.start)as i64;
        let mut next=Vec::new();
        for e in fmt["entities"].as_array().into_iter().flatten(){
            let a=live::number(&e["offset"]);let b=a+live::number(&e["length"]);
            if a<0||b<=a{continue}
            if b<=start as i64{next.push(e.clone());}else if a>=d.range.end as i64{let mut e=e.clone();e["offset"]=json!(a+delta);next.push(e);}
            else{
                // Refuse to silently strip a hidden or collapsed disclosure.
                if matches!(e["type"]["@type"].as_str(),Some("textEntityTypeSpoiler"|"textEntityTypeExpandableBlockQuote")){self.alert("Сначала выбери позицию вне скрытого текста.");return}
                // Preserve unaffected bold/italic/underlined/struck fragments;
                // atomic links/dates/custom emojis cannot be split.
                if matches!(e["type"]["@type"].as_str(),Some("textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough")){
                    if a<start as i64{let mut v=e.clone();v["length"]=json!(start as i64-a);next.push(v);}
                    if b>d.range.end as i64{let mut v=e.clone();v["offset"]=json!(end);v["length"]=json!(b-d.range.end as i64);next.push(v);}
                }
            }
        }
        fmt["text"]=json!(body);fmt["entities"]=json!(next);
        // Existing unaffected entities have already been preserved by the exact splice.
        // Code is an explicit TDLib entity, not Markdown interpretation.
        if code{
            if let Some(es)=fmt["entities"].as_array_mut(){es.retain(|e|{let a=live::number(&e["offset"]);let b=a+live::number(&e["length"]);b<=start as i64||a>=end as i64});}
            rich_semantics::toggle_entity(&mut fmt,start,end,json!({"@type":"textEntityTypePre"}));
        }
        self.ui.borrow_mut().format=fmt;
        self.update_input(&accounts::wide(&body));self.sync_draft_later();self.redraw();
        let sel=if code{end..end}else{data::placeholder(insert).map(|p|start+p.start..start+p.end).unwrap_or(end..end)};
        let native=|n:usize|if rich::is_rich_editor(self.editor){n}else{n+body.encode_utf16().take(n).filter(|c|*c==10).count()};
        SetFocus(self.editor);SendMessageW(self.editor,EM_SETSEL,native(sel.start),native(sel.end)as isize);
    }
    pub unsafe fn paste_as_code(&self){
        let Some(d)=self.extra_draft()else{return};
        let raw=match clipboard_text(self.hwnd){Ok(s)=>s,Err(e)=>{self.alert(e);return}};
        let (masked,n)=data::mask(&raw);
        self.busy.set(true);
        let text=if n>0{
            let g=self.geo.get();let r=g.editor();
            let choice=popup::show(self.hwnd,&[(1,format!("Маскировать найденные фрагменты ({n})")),(2,"Оставить исходный текст".into())],r.left,r.top);
            match choice{1=>masked,2=>raw,_=>{self.busy.set(self.locked.get());return}}
        }else{raw};
        if !self.extra_current(&d){self.busy.set(self.locked.get());return}
        let ok=modal::guarded_confirm(self.hwnd,"Вставить как код — предпросмотр (не отправляет)",&format!("Проверка локальная; не гарантирует обнаружение всех секретов.\n\n{text}"),"Вставить в черновик",&||self.extra_current(&d));
        self.busy.set(self.locked.get());if ok{self.extra_insert(&d,&text,true)}
    }
    pub unsafe fn snippet_menu(&self,command:bool){
        let Some(mut d)=self.extra_draft()else{return};
        if command {if d.body.trim()!="/snippet"{return}d.range=0..d.body.encode_utf16().count();}
        let Some(p)=d.profile.clone().filter(|_|d.me>0)else{self.alert("Сниппеты доступны после входа в профиль.");return};
        let loaded=match profiles::snippet_store(&p,d.me,None){Ok(v)=>v,Err(e)=>{self.alert(&e);return}};
        let mut list:Vec<data::Snippet>=if loaded.is_null(){vec![]}else{match data::decode(&loaded){Some(v)=>v,_=>{self.alert("Коллекция сниппетов повреждена; изменения запрещены.");return}}};
        let g=self.geo.get();let r=g.editor();
        self.busy.set(true);
        let mut menu=vec![(1,"Создать сниппет…".into())];for (i,s) in list.iter().enumerate(){menu.push((6000+i,s.name.clone()));}
        let selected=popup::show(self.hwnd,&menu,r.left,r.top);
        if selected==0||!self.extra_current(&d){self.busy.set(self.locked.get());return}
        let index=selected.checked_sub(6000).filter(|i|*i<list.len());
        if let Some(i)=index{
            let action=popup::show(self.hwnd,&[(1,"Вставить в черновик".into()),(2,"Редактировать…".into()),(3,"Удалить…".into())],r.left,r.top);
            if action==1 {self.busy.set(self.locked.get());self.extra_insert(&d,&list[i].body,false);return}
            if action==3{if modal::guarded_confirm_danger(self.hwnd,"Удалить локальный сниппет?",&list[i].name,"Удалить",&||self.extra_current(&d)){list.remove(i);}else{self.busy.set(self.locked.get());return}}
            else if action==2{
                let Some(name)=modal::guarded_multiline(self.hwnd,"Название","Название сниппета",&list[i].name,64,&||self.extra_current(&d))else{self.busy.set(self.locked.get());return};
                let Some(body)=modal::guarded_multiline(self.hwnd,"Сниппет","Текст. {{имя}} — заполнитель, выделяемый в черновике.",&list[i].body,16384,&||self.extra_current(&d))else{self.busy.set(self.locked.get());return};
                list[i]=data::Snippet{name:name.trim().to_owned(),body:data::normalize(&body)};
            }else{self.busy.set(self.locked.get());return}
        }else if selected==1{
            let Some(name)=modal::prompt(self.hwnd,"Название сниппета","Локальное имя",false,64)else{self.busy.set(self.locked.get());return};
            let Some(body)=modal::guarded_multiline(self.hwnd,"Сниппет","Текст. {{имя}} — заполнитель, выделяемый в черновике.","",16384,&||self.extra_current(&d))else{self.busy.set(self.locked.get());return};
            list.push(data::Snippet{name:name.trim().to_owned(),body:data::normalize(&body)});
        }else{self.busy.set(self.locked.get());return}
        self.busy.set(self.locked.get());
        if !self.extra_current(&d){return}
        if !data::valid(&list){self.alert("Имя должно быть уникальным и непустым; до 64 сниппетов, текст до 8192 символов.");return}
        if let Err(e)=profiles::snippet_store(&p,d.me,Some(&data::encode(&list))){self.alert(&e);return}
        self.alert("Локальная коллекция сохранена. Чтобы вставить текст, снова открой сниппеты.");
    }
    pub fn code_expanded(&self,msg:&dialogs::Message)->bool{self.ui.borrow().expanded_code.get(&msg.id)==Some(&rich_semantics::fingerprint(&msg.format))}
    pub unsafe fn code_toggle(&self,msg:&dialogs::Message){
        self.nav_preserve_anchor();let expanded=self.code_expanded(msg);
        let mut ui=self.ui.borrow_mut();if expanded{ui.expanded_code.remove(&msg.id);}else{if ui.expanded_code.len()>=512{ui.expanded_code.clear();}ui.expanded_code.insert(msg.id,rich_semantics::fingerprint(&msg.format));}drop(ui);self.redraw();
    }
    pub unsafe fn code_block_action(&self,msg:&dialogs::Message,search:bool,x:i32,y:i32){
        if !self.code_access(msg){return}
        let blocks=data::blocks(&msg.format);if blocks.is_empty(){return}
        self.busy.set(true);
        let index=if blocks.len()==1{Some(0)}else{let menu=blocks.iter().enumerate().map(|(i,b)|(6000+i,format!("Блок {} · {} знаков",i+1,b.end-b.start))).collect::<Vec<_>>();popup::show(self.hwnd,&menu,self.geo.get().s(x),self.geo.get().s(y)).checked_sub(6000).filter(|i|*i<blocks.len())};
        let Some(index)=index else{self.busy.set(self.locked.get());return};
        let query=if search{modal::prompt(self.hwnd,"Поиск внутри блока","Точная строка (с учётом регистра)",false,256).filter(|s|!s.is_empty())}else{None};
        self.busy.set(self.locked.get());if search&&query.is_none(){return}
        if !self.code_access(msg){return}
        let fingerprint=rich_semantics::fingerprint(&msg.format);
        let demo=self.model.borrow().demo;
        if demo{
            if let Some(text)=data::block_text(&msg.format,index){self.code_block_result(text,query.as_deref(),msg.chat_id,msg.id,fingerprint);}
        }else{self.request_batch(&[msg.id],selection::Purpose::CodeBlock{index,fingerprint,query});}
    }
    pub fn code_access(&self,msg:&dialogs::Message)->bool{
        let m=self.model.borrow();!self.locked.get()&&!m.stream&&m.current_id()==Some(msg.chat_id)&&m.selected().is_some_and(|c|!c.private)&&!msg.protected&&!msg.restricted&&!msg.local_deleted&&!msg.pending&&!msg.failed&&m.row(msg.id).is_some_and(|r|r.data==*msg)
    }
    pub unsafe fn code_block_result(&self,text:&str,query:Option<&str>,chat:i64,id:i64,fingerprint:u64){
        let profile=self.profile();let topic=self.current_topic();
        let guard=||{
            if self.locked.get()||self.profile()!=profile||self.current_topic()!=topic{return false}
            let m=self.model.borrow();!m.stream&&m.current_id()==Some(chat)&&m.selected().is_some_and(|c|!c.private)&&m.row(id).is_some_and(|r|!r.data.protected&&!r.data.restricted&&!r.data.local_deleted&&rich_semantics::fingerprint(&r.data.format)==fingerprint)
        };
        if !guard(){return}
        if let Some(q)=query{
            let result=data::find(text,q);self.busy.set(true);
            modal::rich_preview(self.hwnd,"Результаты поиска в блоке",&result,&Value::Null,None,None,&guard);
            self.busy.set(self.locked.get());
        }else if let Err(e)=file_ui::clipboard(self.hwnd,text){self.alert(&e)}
    }
}

unsafe fn clipboard_text(hwnd:HWND)->Result<String,&'static str>{
    use windows_sys::Win32::System::{DataExchange::*,Memory::*};
    const BAD:&str="В буфере нет подходящего текста (максимум 65536 UTF-16 знаков).";
    if OpenClipboard(hwnd)==0{return Err("Буфер обмена занят.")}
    struct Close;impl Drop for Close{fn drop(&mut self){unsafe{CloseClipboard();}}}let _close=Close;
    let h=GetClipboardData(13);if h.is_null(){return Err(BAD)}
    let n=GlobalSize(h)/2;if n==0||n>text_data::EDITOR_LIMIT*2+1{return Err(BAD)}
    let p=GlobalLock(h);if p.is_null(){return Err(BAD)}
    let buf=std::slice::from_raw_parts(p.cast::<u16>(),n);
    let result=buf.iter().position(|x|*x==0).and_then(|i|String::from_utf16(&buf[..i]).ok()).map(|s|data::normalize(&s)).filter(|s|!s.is_empty()&&s.encode_utf16().count()<=text_data::EDITOR_LIMIT).ok_or(BAD);
    GlobalUnlock(h);result
}

#[cfg(test)]
impl App {
    /// Native composer path, synthetic local source (no real clipboard reads).
    pub unsafe fn test_code_extras(&self){
        self.ui.borrow_mut().format=Value::Null;
        self.update_input(&accounts::wide("prefix suffix"));
        SendMessageW(self.editor,EM_SETSEL,7,7);
        let d=self.extra_draft().unwrap();
        let (mask,n)=data::mask("TOKEN=synthetic\nlet x=1;");
        assert_eq!(n,1);
        self.extra_insert(&d,&mask,true);
        let text=get_text(self.editor);assert_eq!(text,format!("prefix {mask}suffix"));
        let fmt=self.ui.borrow().format.clone();assert_eq!(data::block_text(&fmt,0),Some(mask.as_str()));
        // No call to submit; current draft only, with real TDLib pre entity.
        let d=self.extra_draft().unwrap();self.extra_insert(&d,"{{name}}",false);
        let mut a=0u32;let mut b=0u32;SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        assert_eq!(b-a,8);
        let d=self.extra_draft().unwrap();self.update_input(&accounts::wide("changed route/draft"));self.extra_insert(&d,"must not insert",false);assert_eq!(get_text(self.editor),"changed route/draft");
        self.ui.borrow_mut().format=Value::Null;self.update_input(&accounts::wide(""));
    }
}
