//! Central shortcut dispatch; native edits keep clipboard, selection and IME.
use super::*;
use crate::hotkey_data::{self as data,Action,Context,CTRL,SHIFT,ALT,DEFAULT};

thread_local!{static IME_OWNER:Cell<HWND>=const{Cell::new(null_mut())};}
pub fn composition(hwnd:HWND,active:bool){
    IME_OWNER.with(|owner|{
        if active{owner.set(hwnd);editor_art::composing(true)}
        else if owner.get()==hwnd{owner.set(null_mut());editor_art::composing(false)}
    })
}
unsafe fn key_chord(key:u16)->u16{
    key | if GetKeyState(VK_CONTROL as i32)<0{CTRL}else{0}
        |if GetKeyState(VK_SHIFT as i32)<0{SHIFT}else{0}
        |if GetKeyState(VK_MENU as i32)<0{ALT}else{0}
}
impl App{
    pub fn shortcut_label(&self,action:Action)->String{let p=self.preferences.get();data::name(p.hotkeys.chord(action,p.ctrl_enter))}
    unsafe fn shortcut_context(&self,focus:HWND)->Option<Context>{
        if focus==self.editor{Some(Context::Editor)}else if focus==self.search{Some(Context::Search)}else if focus==self.hwnd{Some(Context::Canvas)}else{None}
    }
    unsafe fn shortcut_candidate(&self,key:u16,focus:HWND)->Option<Action>{
        if editor_art::is_composing()||GetKeyState(VK_RMENU as i32)<0||GetKeyState(VK_LWIN as i32)<0||GetKeyState(VK_RWIN as i32)<0{return None}
        let s=self.preferences.get();s.hotkeys.action(key_chord(key),self.shortcut_context(focus)?,s.ctrl_enter)
    }
    pub unsafe fn shortcut_syskey(&self,key:u16,focus:HWND)->bool{self.shortcut_candidate(key,focus).is_some()}
    pub unsafe fn shortcut_repeat_blocked(&self,key:u16,focus:HWND)->bool{
        self.shortcut_candidate(key,focus).is_some_and(|a|a!=Action::Newline)
    }
    pub unsafe fn shortcut_key(&self,key:u16,focus:HWND)->Option<bool>{
        // The system reports an AltGr chord as Ctrl+Alt on many layouts.
        // Never consume it (or an IME composition) as a Hadal shortcut.
        if editor_art::is_composing() || GetKeyState(VK_RMENU as i32)<0||GetKeyState(VK_LWIN as i32)<0||GetKeyState(VK_RWIN as i32)<0{return Some(false)}
        self.shortcut_dispatch(key_chord(key),focus)
    }
    pub unsafe fn shortcut_dispatch(&self,chord:u16,focus:HWND)->Option<bool>{
        let context=self.shortcut_context(focus)?;
        let s=self.preferences.get();
        let Some(action)=s.hotkeys.action(chord,context,s.ctrl_enter)else{
            // A remapped/disabled Shift+Enter must not still insert a line via
            // the old RichEdit default. Plain Enter keeps ordinary multiline
            // editing whenever it is not the configured Send command.
            if context==Context::Editor&&!editor_art::is_composing()&&chord&ALT==0{
                if chord&0xff==VK_RETURN&&chord&(CTRL|SHIFT)!=0{return Some(true)}
                // RichEdit has independent native bold/italic/underline
                // accelerators. Do not let an old disabled/remapped chord
                // change presentation without updating Telegram entities.
                if chord&CTRL!=0&&matches!(chord&0xff,VK_B|VK_I|VK_U){return Some(true)}
            }
            return None
        };
        if self.locked.get()||self.busy.get()||editor_art::is_composing(){return Some(false)}
        if self.picker_open()&&!matches!(action,Action::Emoji|Action::Lock|Action::Stream){return Some(false)}
        if self.panel.open()&&!matches!(action,Action::Settings|Action::Accounts|Action::Appearance|Action::Astra|Action::Lock|Action::Stream|Action::NoticeActions|Action::ShortcutHelp){return Some(false)}
        if self.contact_is_open()&&!matches!(action,Action::Settings|Action::Lock|Action::Stream|Action::NoticeActions){return Some(false)}
        if self.ui.borrow().zoom.is_some()&&!matches!(action,Action::Lock|Action::Stream){return Some(false)}
        if context==Context::Editor&&matches!(action,Action::Send|Action::Newline|Action::PasteCode|Action::Snippets|Action::Bold|Action::Italic|Action::Underline|Action::Spoiler|Action::Strike|Action::Mono|Action::Code|Action::Quote|Action::Link|Action::Date|Action::ClearStyle|Action::FormatMenu|Action::Social|Action::Inline|Action::Preview)&&!self.show_editor(){return Some(false)}
        match action {
            Action::Settings=>{if self.contact_is_open(){self.contact_close();}if self.panel.open(){self.close_settings()}else{self.show_settings(self.panel.last_tab())}},
            Action::Accounts=>self.accounts(),
            Action::Appearance=>self.show_settings(settings::LOOK),
            Action::Astra=>self.show_settings(settings::ASTRA),
            Action::Palette=>self.command_palette(""),
            Action::WorkPoints=>self.command_palette("Точки работы"),
            Action::SearchChats=>{if !self.search_control_available(){return Some(false)}SetFocus(self.search);SendMessageW(self.search,EM_SETSEL,0,-1);},
            Action::SearchMessages=>self.search_messages(false),
            Action::SearchGlobal=>self.search_messages(true),
            Action::Folders=>self.folder_menu(),
            Action::Topics=>if self.forum_active(){self.show_topics(!self.nav.open.get())},
            Action::Group=>self.group_menu(),
            Action::Contacts=>self.open_contacts(),
            Action::Profile=>self.open_own_profile(),
            Action::Stream=>self.reading_safe_scene_toggle(),
            Action::ReadingFilter=>self.reading_filter_menu(),
            Action::ReadingAux=>self.chat_tabs_menu(),
            Action::TabNext=>self.chat_tabs_cycle(false),
            Action::TabPrev=>self.chat_tabs_cycle(true),
            Action::Lock=>if self.privacy.enabled(){if self.panel.open(){self.close_settings();}self.lock_app()},
            Action::Dev=>self.dev_settings(),
            Action::LocationStop=>if self.live_location_active(){self.live_location_stop()},
            Action::Calls=>self.call_menu(),
            Action::Emoji=>if self.show_editor(){self.picker_toggle()},
            Action::Attach=>if self.show_editor(){self.pick_file()},
            Action::Article=>if self.markdown_available(){self.open_markdown_editor()},
            Action::RestoreFailed=>self.restore_failed(),
            Action::Record=>if self.show_editor(){self.record_start(crate::media_input::Kind::Voice)},
            Action::Refresh=>{let retry=self.model.borrow().selected().is_some_and(|c|c.retry.is_some());if retry{self.retry_page();self.redraw()}else{self.refresh()}},
            Action::Back|Action::BackCanvas=>self.jump_back(),
            Action::Forward=>self.jump_forward(),
            Action::Latest=>self.history_latest(true),
            Action::Oldest=>self.history_scroll_delta(2_000_000),
            Action::Unread=>self.history_first_unread(),
            Action::Leave=>self.history_leave(),
            Action::Preview=>self.toggle_link_preview(),
            Action::Social=>self.social_composer_menu(),
            Action::Inline=>self.inline_search(),
            Action::FormatMenu=>self.format_menu(),
            Action::Bold=>self.format_choice(1),
            Action::Italic=>self.format_choice(2),
            Action::Underline=>self.format_choice(3),
            Action::Spoiler=>self.format_choice(4),
            Action::Strike=>self.format_choice(5),
            Action::Mono=>self.format_choice(6),
            Action::Code=>self.format_choice(7),
            Action::Quote=>self.format_choice(8),
            Action::Link=>self.format_choice(9),
            Action::Date=>self.format_choice(11),
            Action::ClearStyle=>self.format_choice(12),
            Action::PasteCode=>self.paste_as_code(),
            Action::Snippets=>self.snippet_menu(false),
            Action::ReplyFocused=>{if let Some(id)=crate::accessibility::focused_message(self){self.quick_reply_begin(id);}},
            Action::ShortcutHelp=>self.shortcut_help(),
            Action::NoticeActions=>self.notice_action_menu(),
            Action::Send=>self.local_send(),
            Action::Newline=>{
                // Native multiline control handles its conventional Enter
                // path; remapped chords use the same undoable text insertion.
                if chord&0xff==VK_RETURN&&chord&ALT==0&&chord&CTRL==0{return Some(false)}
                SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_REPLACESEL,1,w!("\r\n")as isize);
            }
        }
        Some(true)
    }
    unsafe fn shortcut_popup(&self,items:&[(usize,String)])->usize{
        let old=self.busy.replace(true);let g=self.geo.get();let n=popup::show(self.hwnd,items,g.s(g.side+18),g.s(130));self.busy.set(old||self.locked.get());
        if self.locked.get(){0}else{n}
    }
    unsafe fn shortcut_prompt(&self,title:&str,hint:&str,max:usize)->Option<String>{
        let old=self.busy.replace(true);let result=modal::prompt(self.hwnd,title,hint,false,max);self.busy.set(old||self.locked.get());if self.locked.get(){None}else{result}
    }
    fn shortcut_help_entries(&self)->Vec<(usize,String)>{
        let current=self.preferences.get();
        let mut rows=vec![(1,"Настроить сочетания…".to_owned()),(0,String::new())];
        for spec in data::SPECS {
            let key=data::name(current.hotkeys.chord(spec.action,current.ctrl_enter));
            rows.push((3000+spec.action as usize,format!("{}  ·  {key}",spec.label)));
        }
        rows
    }
    pub(crate) unsafe fn shortcut_help(&self){
        if self.locked.get() || self.busy.get(){return}
        match self.shortcut_popup(&self.shortcut_help_entries()) {
            1=>self.shortcut_settings(),
            n if n>=3000=>if let Some(spec)=data::SPECS.get(n-3000){
                self.shortcut_editor(spec.id.to_owned());
            },
            _=>{}
        }
    }
    pub unsafe fn shortcut_settings(&self){
        self.shortcut_editor(String::new());
    }
    unsafe fn shortcut_editor(&self,mut query:String){
        if self.locked.get(){return}
        loop {
            let current=self.preferences.get();
            let mut entries=vec![(1,"Найти команду или сочетание…".into()),(2,"Сбросить все сочетания…".into())];
            for spec in data::SPECS.iter().filter(|s|data::matches(s,&current.hotkeys,current.ctrl_enter,&query)){
                entries.push((3000+spec.action as usize,format!("{}  ·  {}",data::name(current.hotkeys.chord(spec.action,current.ctrl_enter)),spec.label)));
            }
            if entries.len()==2{entries.push((3,"Ничего не найдено".into()));}
            let n=self.shortcut_popup(&entries);
            if n==0{return}
            if n==1{let Some(q)=self.shortcut_prompt("Поиск сочетаний","Название действия или Ctrl+Shift+R, например",120)else{continue};query=q;continue}
            if n==2{
                if self.approve("Сбросить горячие клавиши?","Все собственные сочетания будут заменены исходными. Режим отправки Enter/Ctrl+Enter сохранится.","Сбросить"){
                    let mut next=self.preferences.get();next.hotkeys=Default::default();
                    if let Err(e)=profiles::save_settings(next){self.alert(&e)}else{self.apply_settings(next)}
                }continue
            }
            let Some(spec)=n.checked_sub(3000).and_then(|i|data::SPECS.get(i))else{continue};
            let old=data::name(current.hotkeys.chord(spec.action,current.ctrl_enter));
            let hint=format!("Сейчас: {old}\nВведи новое сочетание (Ctrl+Shift+R), «нет» для отключения или «сброс».");
            let Some(answer)=self.shortcut_prompt(spec.label,&hint,60)else{continue};
            let raw=match data::parse_chord(&answer){Ok(n)=>n,Err(e)=>{self.alert(&e);continue}};
            if raw!=DEFAULT&&raw!=0{if let Err(e)=data::validate_chord(spec.action,raw){self.alert(&e);continue}}
            let mut next=self.preferences.get();
            let conflicts=next.hotkeys.conflicts(spec.action,raw,next.ctrl_enter);
            if !conflicts.is_empty(){
                let labels=conflicts.iter().map(|a|data::spec(*a).label).collect::<Vec<_>>().join(", ");
                if !self.approve("Конфликт сочетаний",&format!("Это сочетание уже используется: {labels}. Отключить прежнее назначение и переназначить?"),"Переназначить"){continue}
                if self.locked.get()||self.preferences.get()!=next{continue}
                for other in conflicts{next.hotkeys.0[other as usize]=0;}
            }
            next.hotkeys.0[spec.action as usize]=raw;
            if let Err(e)=profiles::save_settings(next){self.alert(&e)}else{self.apply_settings(next)}
        }
    }
}

#[cfg(test)]
pub unsafe fn verify_dispatch(a:&App){
    let prior=a.preferences.get();let old_text=get_text(a.editor);
    let note="Тест 😀";
    a.update_input(&accounts::wide(note));editor_end(a.editor);
    let mut next=prior;
    next.hotkeys.0[Action::Newline as usize]=CTRL|SHIFT|VK_RETURN;
    next.hotkeys.0[Action::Bold as usize]=CTRL|SHIFT|b'B' as u16;
    next.hotkeys.validate(next.ctrl_enter).unwrap();
    a.preferences.set(next);
    let rows=a.shortcut_help_entries();
    assert_eq!(rows.len(),data::SPECS.len()+2);
    assert_eq!(rows[0].1,"Настроить сочетания…");
    assert!(rows.iter().any(|(id,name)|*id==3000+Action::Newline as usize&&name.ends_with("Ctrl+Shift+Enter")));
    assert!(rows.iter().any(|(id,name)|*id==3000+Action::Bold as usize&&name.ends_with("Ctrl+Shift+B")));
    // The real dispatcher recognizes the new chord and suppresses the old
    // RichEdit behavior without generating any send or opening any session.
    assert_eq!(a.shortcut_dispatch(SHIFT|VK_RETURN,a.editor),Some(true));
    assert_eq!(get_text(a.editor),note);
    assert_eq!(a.shortcut_dispatch(CTRL|SHIFT|VK_RETURN,a.editor),Some(true));
    assert_eq!(get_text(a.editor),format!("{note}\n"));
    assert_eq!(a.shortcut_dispatch(CTRL|VK_B,a.editor),Some(true));
    assert_eq!(a.shortcut_dispatch(CTRL|VK_C,a.editor),None);
    assert_eq!(a.shortcut_dispatch(CTRL|VK_V,a.editor),None);
    let after=get_text(a.editor);
    editor_art::composing(true);
    assert_eq!(a.shortcut_dispatch(CTRL|SHIFT|VK_RETURN,a.editor),Some(false));
    editor_art::composing(false);
    assert_eq!(get_text(a.editor),after);
    a.preferences.set(prior);a.update_input(&accounts::wide(&old_text));
}
