use super::*;
use serde_json::{json, Value};
pub fn source(content: &Value, markup: &Value) -> Value {
    let field = if content["@type"] == "messageText" {
        "text"
    } else {
        "caption"
    };
    let mut fmt = content[field].clone();
    if !fmt.is_object() {
        fmt = json!({});
    }
    fmt["markup"] = markup.clone();
    fmt["preview"] = content["link_preview_options"].clone();
    fmt["above"] = content["show_caption_above_media"].clone();
    if content["@type"]=="messagePoll" {
        if let Some(poll)=crate::bot_social_data::poll_snapshot(&content["poll"]){fmt["poll"]=poll;}
    } else if content["@type"]=="messageGame" {
        fmt["game_short_name"]=content["game"]["short_name"].clone();
    } else if content["@type"]=="messageDice" {
        fmt["dice"]=json!({"emoji":content["emoji"],"value":content["value"],"initial_state":content["initial_state"],"final_state":content["final_state"]});
    } else if content["@type"]=="messageAnimatedEmoji" {
        fmt["animated_emoji_kind"]=content["animated_emoji"]["sticker"]["format"]["@type"].clone();
    }
    fmt
}
/// Preview contexts do not opt into reveal. This is shared by chat rows,
/// search results, quoted excerpts and the composer bar.
pub fn preview_sensitive(message:&crate::dialogs::Message)->bool{
    let chat=message.chat_id;let sender=message.sender;
    let raw=message.format["text"].as_str().unwrap_or(&message.text);
    crate::preview_privacy::sensitive(chat,sender,raw)||(raw!=message.text&&crate::preview_privacy::sensitive(chat,sender,&message.text))
        ||message.attachment.as_ref().is_some_and(|a|a.caption!=raw&&a.caption!=message.text&&crate::preview_privacy::sensitive(chat,sender,&a.caption))
}
pub fn preview_excerpt(message:&crate::dialogs::Message,display:&str)->String{
    if preview_sensitive(message){crate::preview_privacy::HIDDEN.into()}else{crate::preview_privacy::redact(message.chat_id,message.sender,display,display)}
}
pub fn preview_message(message:&crate::dialogs::Message)->String {
    // Check the original untruncated text before spoiler masking or shortening
    // the preview; the actual body and entities are not changed.
    if preview_sensitive(message){return crate::preview_privacy::HIDDEN.into()}
    if crate::rich_layout::has_spoiler(&message.format) {
        let text=message.format["text"].as_str().unwrap_or(&message.text);
        crate::rich_layout::masked(text,&message.format)
    }else{message.text.clone()}
}
/// Existing spoiler-only projection for restricted history messages; don't
/// redact here because restricted actual message bodies use this helper too.
pub fn preview_content(content:&Value)->String {
    let (text,_)=crate::dialogs::content(content);
    let fmt=source(content,&Value::Null);
    if crate::rich_layout::has_spoiler(&fmt) {
        let raw=fmt["text"].as_str().unwrap_or(&text);
        return crate::rich_layout::masked(raw,&fmt)
    }
    text
}
pub fn preview_content_for(chat:i64,sender:i64,content:&Value)->String{
    let text=content["text"]["text"].as_str().or_else(||content["caption"]["text"].as_str()).unwrap_or_default();
    if crate::preview_privacy::sensitive(chat,sender,text){return crate::preview_privacy::HIDDEN.into()}
    let display=preview_content(content);crate::preview_privacy::redact(chat,sender,text,&display)
}
pub use crate::rich_semantics::adjust;
use crate::rich_semantics::toggle_entity;
pub unsafe fn is_rich_editor(hwnd:HWND)->bool {
    let mut name=[0u16;32];
    let len=GetClassNameW(hwnd,name.as_mut_ptr(),name.len()as i32);
    len>0 && String::from_utf16_lossy(&name[..len as usize]).to_ascii_lowercase().starts_with("richedit")
}
impl App {
    pub fn edit_request(&self, chat: i64, id: i64, body: &str, caption: bool) -> Value {
        let mut req = actions::edit(chat, id, body, caption);
        let fmt = adjust(&self.ui.borrow().editing, body);
        let m = self.model.borrow();
        if m.bot {
            req["reply_markup"] = m
                .row(id)
                .map(|r| &r.data.format["markup"])
                .unwrap_or(&fmt["markup"])
                .clone();
        }
        if caption {
            req["show_caption_above_media"] = json!(fmt["above"] == true);
            if !body.is_empty() {
                req["caption"]["entities"] = fmt["entities"].clone();
            }
        } else {
            req["input_message_content"]["text"]["entities"] = fmt["entities"].clone();
            req["input_message_content"]["link_preview_options"] = crate::articles::preview_options(&fmt, false);
        }
        req
    }
    pub unsafe fn track_text(&self) {
        if self.updating.get() {
            return;
        }
        let Ok(mut ui) = self.ui.try_borrow_mut() else {
            return;
        };
        let no_context=ui.edit.is_none()&&ui.reply.is_none()&&ui.uploads.is_empty();
        let fmt = if ui.edit.is_some() {&mut ui.editing} else {&mut ui.format};
        if fmt.is_object() {
            let snapshot=crate::editor_snapshot::read(self.editor);if fmt["text"].as_str()!=Some(snapshot.text.as_str()){*fmt=adjust(fmt,&snapshot.text);}
            if no_context&&snapshot.text.is_empty(){if let Some(o)=fmt.as_object_mut(){o.remove("_hadal_send_route");o.remove("_hadal_inline_expected_bot");o.remove("reply_quote");}}
        }
    }
    pub unsafe fn format_selection(&self,key:u16) {
        self.format_choice(match key{VK_B=>1,VK_I=>2,VK_U=>3,_=>4});
    }
    pub unsafe fn editor_context(&self,lp:isize){
        if self.locked.get()||!self.show_editor()||editor_art::is_composing(){return}
        let chat=self.model.borrow().current_id();let topic=self.current_topic();let profile=self.profile();
        let (mut a,mut b)=(0u32,0u32);
        SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        let menu=CreatePopupMenu();if menu.is_null(){return}
        let formats=CreatePopupMenu();if formats.is_null(){DestroyMenu(menu);return}
        let append=|m:HMENU,flags:u32,id:usize,label:&str|AppendMenuW(m,flags,id,accounts::wide(label).as_ptr());
        let sel=if a!=b{MF_ENABLED}else{MF_GRAYED};
        append(menu,if SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_CANUNDO,0,0)!=0{MF_ENABLED}else{MF_GRAYED},20,"Отменить");
        append(menu,MF_SEPARATOR,0,"");append(menu,sel,21,"Вырезать");append(menu,sel,22,"Копировать");append(menu,MF_ENABLED,24,"Вставить");append(menu,sel,23,"Удалить");append(menu,MF_ENABLED,26,"Выделить всё");
        append(menu,MF_ENABLED,27,"Вставить как код…");append(menu,MF_ENABLED,28,"Сниппеты…");append(menu,sel,29,"Помощь с выделенным текстом…");
        self.append_style_menu(formats,100);
        append(menu,MF_SEPARATOR,0,"");append(menu,MF_POPUP|sel,formats as usize,"Форматирование");
        let mut point=POINT{x:lp as i16 as i32,y:(lp>>16)as i16 as i32};if lp == -1 {let r=self.geo.get().editor();point=POINT{x:r.left,y:r.top};ClientToScreen(self.hwnd,&mut point);}
        let was_busy=self.busy.replace(true);let n=TrackPopupMenuEx(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON|TPM_NONOTIFY,point.x,point.y,self.hwnd,null())as usize;DestroyMenu(menu);self.busy.set(was_busy||self.locked.get());
        if n==0||self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat||self.current_topic()!=topic{return}
        SetFocus(self.editor);SendMessageW(self.editor,EM_SETSEL,a as usize,b as isize);
        match n {20=>{SendMessageW(self.editor,WM_UNDO,0,0);},21=>{SendMessageW(self.editor,WM_CUT,0,0);},22=>{SendMessageW(self.editor,WM_COPY,0,0);},23=>{SendMessageW(self.editor,WM_CLEAR,0,0);},24=>{SendMessageW(self.editor,WM_PASTE,0,0);},26=>{SendMessageW(self.editor,EM_SETSEL,0,-1);},27=>self.paste_as_code(),28=>self.snippet_menu(false),29=>self.work_help_selection(),101..=112=>self.format_choice(n-100),_=>{}}
        InvalidateRect(self.editor,null(),0);
    }
    pub(crate) unsafe fn normalized_style_selection(&self)->(String,std::ops::Range<usize>){
        let (mut a,mut b)=(0u32,0u32);
        SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        let text=get_text(self.editor);
        let (mut start,mut end)=(a as usize,b as usize);
        if !is_rich_editor(self.editor){
            let mut buf=vec![0u16;(GetWindowTextLengthW(self.editor).max(0)as usize).min(crate::text_data::EDITOR_LIMIT).saturating_mul(2)+1];
            GetWindowTextW(self.editor,buf.as_mut_ptr(),buf.len()as i32);
            let off=|n:usize|buf.iter().take(n).filter(|&&c|c!=13).count();
            start=off(start);end=off(end);
        }
        let range=if start==end{start..end}else{crate::rich_semantics::selection_range(&text,start,end)};
        (text,range)
    }
    unsafe fn append_style_menu(&self,menu:HMENU,base:usize){
        use crate::rich_semantics::{style_state,StyleState};
        let (text,range)=self.normalized_style_selection();
        let ui=self.ui.borrow();
        let fmt=adjust(if ui.edit.is_some(){&ui.editing}else{&ui.format},&text);
        let flags=if range.is_empty(){MF_GRAYED}else{MF_ENABLED};
        let mut any=false;
        for (i,label) in [(1,"Жирный"),(2,"Курсив"),(3,"Подчёркнутый"),(4,"Спойлер"),(5,"Зачёркнутый"),(6,"Моноширинный"),(7,"Блок кода"),(8,"Цитата"),(9,"Ссылка"),(10,"Сворачиваемая цитата"),(11,"Дата")]{
            let state=style_state(&fmt,range.clone(),i);
            let checked=if state==StyleState::On{MF_CHECKED}else{0};
            any|=state!=StyleState::Off;
            let label=if state==StyleState::Mixed{format!("{label} (частично)")}else{label.to_owned()};
            AppendMenuW(menu,flags|checked,base+i,accounts::wide(&label).as_ptr());
        }
        AppendMenuW(menu,MF_SEPARATOR,0,null());
        AppendMenuW(menu,if any{flags}else{MF_GRAYED},base+12,w!("Очистить стиль"));
    }
    pub unsafe fn format_menu(&self) {
        if editor_art::is_composing(){return}
        let menu=CreatePopupMenu();if menu.is_null(){return}
        self.append_style_menu(menu,0);
        let (mut a,mut b)=(0u32,0u32);
        SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        let text=get_text(self.editor);
        let r=self.geo.get().editor();
        let mut pt=POINT{x:r.left,y:r.top};ClientToScreen(self.hwnd,&mut pt);
        let busy=self.busy.replace(true);
        let n=TrackPopupMenuEx(menu,TPM_RETURNCMD|TPM_NONOTIFY,pt.x,pt.y,self.hwnd,null()) as usize;
        DestroyMenu(menu);self.busy.set(busy||self.locked.get());
        if n!=0&&!self.locked.get()&&get_text(self.editor)==text{
            SetFocus(self.editor);SendMessageW(self.editor,EM_SETSEL,a as usize,b as isize);
            self.format_choice(n);
        }
    }
    pub unsafe fn format_choice(&self,choice:usize) {
        if editor_art::is_composing(){return}
        let (text,range)=self.normalized_style_selection();
        if range.is_empty(){return}
        let profile=self.profile();let chat=self.model.borrow().current_id();let topic=self.current_topic();
        let (start,end)=(range.start,range.end);
        let remove={
            let ui=self.ui.borrow();
            let fmt=adjust(if ui.edit.is_some(){&ui.editing}else{&ui.format},&text);
            choice==12||(choice!=11&&crate::rich_semantics::style_state(&fmt,range.clone(),choice)==crate::rich_semantics::StyleState::On)
        };
        if remove{
            let mut ui=self.ui.borrow_mut();
            let fmt=if ui.edit.is_some(){&mut ui.editing}else{&mut ui.format};
            *fmt=adjust(fmt,&text);
            crate::rich_semantics::clear_styles(fmt,range,if choice==12{None}else{Some(choice)});
            drop(ui);self.apply_editor_format();self.sync_draft_later();self.redraw();return
        }
        if choice==11 {
            let existing={
                let ui=self.ui.borrow();
                let fmt=if ui.edit.is_some(){&ui.editing}else{&ui.format};
                fmt["entities"].as_array().into_iter().flatten()
                    .find(|e|e["type"]["@type"]=="textEntityTypeDateTime"&&live::number(&e["offset"])==start as i64&&live::number(&e["length"])==(end-start)as i64)
                    .and_then(|e|crate::date_data::DateEntity::parse(&e["type"]))
            };
            self.busy.set(true);
            let chosen=crate::date_ui::choose(self.hwnd,existing);
            self.busy.set(self.locked.get());
            if let Some(date)=chosen{
                if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat||self.current_topic()!=topic||get_text(self.editor)!=text{return}
                if date.is_some(){
                    let current={
                        let ui=self.ui.borrow();
                        adjust(if ui.edit.is_some(){&ui.editing}else{&ui.format},&text)
                    };
                    let conflict=crate::rich_semantics::date_conflicts(&current,start,end);
                    if conflict.spoiler{self.alert("Дата не совмещается со спойлером в Telegram. Сначала сними спойлер, если текст не нужно скрывать.");return}
                    if conflict.quote_boundary{self.alert("Выбери текст целиком внутри или вне цитаты.");return}
                    if conflict.other&&!self.approve("Заменить форматирование?","Telegram не разрешает вкладывать другие форматы в дату. Оформление выбранного фрагмента будет заменено.","Применить дату"){return}
                    if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat||self.current_topic()!=topic||get_text(self.editor)!=text{return}
                }
                let mut ui=self.ui.borrow_mut();
                let fmt=if ui.edit.is_some(){&mut ui.editing}else{&mut ui.format};
                *fmt=adjust(fmt,&text);
                crate::rich_semantics::replace_date(fmt,start,end,date);
                drop(ui);
                self.apply_editor_format();
                self.sync_draft_later();
                self.redraw();
            }
            return;
        }
        let conflict={
            let ui=self.ui.borrow();
            let fmt=adjust(if ui.edit.is_some(){&ui.editing}else{&ui.format},&text);
            crate::rich_semantics::overlaps_date(&fmt,start,end,matches!(choice,8|10))
        };
        if conflict{self.alert("Дата Telegram несовместима с этим форматированием. Чтобы убрать дату, выбери «Дата» → «Убрать дату».");return}
        let kind=match choice {
            1=>"textEntityTypeBold",2=>"textEntityTypeItalic",3=>"textEntityTypeUnderline",
            4=>"textEntityTypeSpoiler",5=>"textEntityTypeStrikethrough",6=>"textEntityTypeCode",
            7=>"textEntityTypePreCode",8=>"textEntityTypeBlockQuote",9=>"textEntityTypeTextUrl",10=>"textEntityTypeExpandableBlockQuote",_=>return
        };
        let mut ty=json!({"@type":kind});
        if choice==9||choice==7 {
            self.busy.set(true);
            let answer=modal::prompt(self.hwnd,if choice==9{"Адрес ссылки"}else{"Язык кода"},if choice==9{"https://example.org"}else{"Например: rust"},false,if choice==9{4096}else{64});
            self.busy.set(self.locked.get());
            let Some(answer)=answer else {return};
            if self.locked.get()||self.profile()!=profile||self.model.borrow().current_id()!=chat||self.current_topic()!=topic||get_text(self.editor)!=text{return}
            if choice==9 {
                if !crate::links::safe_http(&answer){self.alert("Допустимы только безопасные HTTP/HTTPS ссылки.");return}
                ty["url"]=json!(answer);
            }else if answer.is_empty(){ty=json!({"@type":"textEntityTypePre"});}else{ty["language"]=json!(answer);}
        }
        let mut ui=self.ui.borrow_mut();
        let fmt=if ui.edit.is_some(){&mut ui.editing}else{&mut ui.format};
        *fmt=adjust(fmt,&text);
        if matches!(choice,7|9){crate::rich_semantics::clear_styles(fmt,start..end,Some(choice));}
        toggle_entity(fmt,start,end,ty);
        drop(ui);
        self.apply_editor_format();
        self.sync_draft_later();
        self.redraw();
    }
    /// RichEdit's styles are a presentation of TDLib entities, not a second
    /// authoritative document. Keep input, selection, IME and original Unicode.
    pub unsafe fn apply_editor_format(&self) {
        use windows::Win32::UI::Controls::RichEdit::*;
        if !is_rich_editor(self.editor)||editor_art::is_composing(){return}
        let Ok(ui)=self.ui.try_borrow()else{return};
        let fmt=if ui.edit.is_some(){&ui.editing}else{&ui.format};
        let text=get_text(self.editor);
        let list=if fmt["text"].as_str()==Some(text.as_str()){
            fmt["entities"].as_array().cloned().unwrap_or_default()
        }else{Vec::new()};
        drop(ui);
        let theme=view::theme();
        let (mut a,mut b)=(0u32,0u32);
        SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        let mut scroll=POINT{x:0,y:0};
        let has_scroll=SendMessageW(self.editor,EM_GETSCROLLPOS,0,(&mut scroll as *mut POINT)as isize)!=0;
        let old=self.updating.replace(true);
        let event=SendMessageW(self.editor,EM_GETEVENTMASK,0,0);
        SendMessageW(self.editor,EM_SETEVENTMASK,0,0);
        let visible=IsWindowVisible(self.editor)!=0;
        if visible{SendMessageW(self.editor,WM_SETREDRAW,0,0);}
        SendMessageW(self.editor,EM_SETBKGNDCOLOR,0,rgb(theme.base)as isize);
        let mut base=CHARFORMAT2W::default();
        base.Base.cbSize=std::mem::size_of::<CHARFORMAT2W>()as u32;
        base.Base.dwMask=CFM_BOLD|CFM_ITALIC|CFM_UNDERLINE|CFM_STRIKEOUT|CFM_COLOR|CFM_BACKCOLOR|CFM_FACE|CFM_SIZE;
        base.Base.dwEffects=CFE_AUTOBACKCOLOR;
        base.Base.crTextColor=windows::Win32::Foundation::COLORREF(rgb(theme.ink));
        base.Base.yHeight=240;
        for (i,u) in "Segoe UI".encode_utf16().enumerate(){base.Base.szFaceName[i]=u;}
        SendMessageW(self.editor,EM_SETCHARFORMAT,SCF_ALL as usize,(&base as *const CHARFORMAT2W)as isize);
        SendMessageW(self.editor,EM_SETCHARFORMAT,SCF_DEFAULT as usize,(&base as *const CHARFORMAT2W)as isize);
        let len=text.encode_utf16().count();
        for entity in list {
            let start=live::number(&entity["offset"]);
            let end=start.saturating_add(live::number(&entity["length"]));
            if start<0||end<=start||end as usize>len{continue}
            let mut cf=CHARFORMAT2W::default();
            cf.Base.cbSize=std::mem::size_of::<CHARFORMAT2W>()as u32;
            match entity["type"]["@type"].as_str().unwrap_or("") {
                "textEntityTypeBold"=>{cf.Base.dwMask=CFM_BOLD;cf.Base.dwEffects=CFE_BOLD;},
                "textEntityTypeItalic"|"textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote"=>{cf.Base.dwMask=CFM_ITALIC;cf.Base.dwEffects=CFE_ITALIC;},
                "textEntityTypeUnderline"=>{cf.Base.dwMask=CFM_UNDERLINE;cf.Base.dwEffects=CFE_UNDERLINE;},
                "textEntityTypeStrikethrough"=>{cf.Base.dwMask=CFM_STRIKEOUT;cf.Base.dwEffects=CFE_STRIKEOUT;},
                "textEntityTypeSpoiler"=>{cf.Base.dwMask=CFM_BACKCOLOR;cf.crBackColor=windows::Win32::Foundation::COLORREF(rgb(0x555555));},
                "textEntityTypeCode"|"textEntityTypePre"|"textEntityTypePreCode"=>{cf.Base.dwMask=CFM_FACE;for (i,u) in "Consolas".encode_utf16().enumerate(){cf.Base.szFaceName[i]=u;}},
                "textEntityTypeTextUrl"|"textEntityTypeUrl"|"textEntityTypeMention"|"textEntityTypeDateTime"=>{cf.Base.dwMask=CFM_UNDERLINE|CFM_COLOR;cf.Base.dwEffects=CFE_UNDERLINE;cf.Base.crTextColor=windows::Win32::Foundation::COLORREF(rgb(0x83c5ff));},
                _=>continue
            }
            SendMessageW(self.editor,EM_SETSEL,start as usize,end as isize);
            SendMessageW(self.editor,EM_SETCHARFORMAT,SCF_SELECTION as usize,(&cf as *const CHARFORMAT2W)as isize);
        }
        SendMessageW(self.editor,EM_SETSEL,a as usize,b as isize);
        if has_scroll{SendMessageW(self.editor,EM_SETSCROLLPOS,0,(&scroll as *const POINT)as isize);}
        SendMessageW(self.editor,EM_SETEVENTMASK,0,event);
        if visible{SendMessageW(self.editor,WM_SETREDRAW,1,0);}
        InvalidateRect(self.editor,null(),1);
        self.updating.set(old);
    }
}

#[cfg(test)]
pub unsafe fn verify_format_menu(a:&App){
    let text="Первая 😀\n\nТретья 👩‍💻";
    a.update_input(&accounts::wide(text));
    let bold_end="Первая 😀".encode_utf16().count();
    SendMessageW(a.editor,EM_SETSEL,0,bold_end as isize);
    a.format_choice(1);
    let menu=CreatePopupMenu();assert!(!menu.is_null());
    a.append_style_menu(menu,100);
    assert_ne!(GetMenuState(menu,101,MF_BYCOMMAND)&MF_CHECKED,0);
    assert_eq!(GetMenuState(menu,112,MF_BYCOMMAND)&MF_GRAYED,0);
    DestroyMenu(menu);
    SendMessageW(a.editor,EM_SETSEL,0,(bold_end+2) as isize);
    let menu=CreatePopupMenu();assert!(!menu.is_null());
    a.append_style_menu(menu,100);
    assert_eq!(GetMenuState(menu,101,MF_BYCOMMAND)&MF_CHECKED,0);
    let mut label=[0u16;128];
    let len=GetMenuStringW(menu,101,label.as_mut_ptr(),label.len()as i32,MF_BYCOMMAND);
    assert!(String::from_utf16_lossy(&label[..len.max(0)as usize]).contains("частично"));
    DestroyMenu(menu);
    a.format_choice(12);assert_eq!(get_text(a.editor),text);
    let (mut start,mut end)=(0u32,0u32);
    SendMessageW(a.editor,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut start as *mut u32)as usize,(&mut end as *mut u32)as isize);
    assert_eq!((start,end),(0,(bold_end+2)as u32));
    assert!(!a.ui.borrow().format["entities"].as_array().unwrap().iter().any(|e|e["type"]["@type"]=="textEntityTypeBold"));
    // IME composition must not trigger the style operation.
    editor_art::composing(true);
    a.format_choice(1);
    editor_art::composing(false);
    assert_eq!(get_text(a.editor),text);
    assert!(a.ui.borrow().format["entities"].as_array().unwrap().is_empty());
}
