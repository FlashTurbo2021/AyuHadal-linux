//! Exact, portable shortcut registry. No Windows calls or account data.
use serde_json::{json,Value};
pub const CTRL:u16=0x100;
pub const SHIFT:u16=0x200;
pub const ALT:u16=0x400;
pub const DEFAULT:u16=0xffff;
const DISABLED:u16=0;
const EDIT:u8=1;
const CANVAS:u8=2;
const SEARCH:u8=4;
const ALL:u8=EDIT|CANVAS|SEARCH;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Context{Editor,Canvas,Search}
impl Context{fn mask(self)->u8{match self{Self::Editor=>EDIT,Self::Canvas=>CANVAS,Self::Search=>SEARCH}}}
macro_rules! registry{
    ($(($action:ident,$id:literal,$label:literal,$chord:expr,$ctx:expr)),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        #[repr(usize)] pub enum Action{$($action,)+}
        pub const SPECS:&[Spec]=&[$(Spec{action:Action::$action,id:$id,label:$label,chord:$chord,ctx:$ctx},)+];
    };
}
#[derive(Clone,Copy)]pub struct Spec{pub action:Action,pub id:&'static str,pub label:&'static str,chord:u16,ctx:u8}
const fn c(key:u8,mods:u16)->u16{key as u16|mods}
registry!(
    (Settings,"settings","Настройки",c(0xbc,CTRL),ALL),
    (Accounts,"accounts","Аккаунты",c(b'M',CTRL),ALL),
    (Appearance,"appearance","Оформление",c(b'D',CTRL),ALL),
    (Astra,"astra","Астра и MCP",c(b'J',CTRL),ALL),
    (Palette,"palette","Палитра действий",c(b'K',CTRL|ALT),ALL),
    (WorkPoints,"work_points","Точки возврата к работе",c(b'K',CTRL|SHIFT),CANVAS|SEARCH),
    (SearchChats,"search_chats","Поиск чатов",c(b'K',CTRL),ALL),
    (SearchMessages,"search_messages","Поиск в переписке",c(b'F',CTRL),ALL),
    (SearchGlobal,"search_global","Глобальный поиск сообщений",c(b'F',CTRL|SHIFT),ALL),
    (Folders,"folders","Папки и архив",c(b'L',CTRL),ALL),
    (Topics,"topics","Темы группы",c(b'T',CTRL),ALL),
    (Group,"group","Действия группы",c(b'G',CTRL|SHIFT),ALL),
    (Contacts,"contacts","Контакты",c(b'N',CTRL),ALL),
    (Profile,"profile","Мой профиль",c(b'P',CTRL|ALT),ALL),
    (Stream,"stream","Безопасная сцена стрима",c(b'W',CTRL|SHIFT),ALL),
    (ReadingFilter,"reading_filter","Фильтр чтения",c(b'F',CTRL|ALT),ALL),
    (ReadingAux,"reading_aux","Добавить или открыть вкладку",c(b'R',CTRL|ALT),ALL),
    (TabNext,"tab_next","Следующая вкладка",c(0x09,CTRL),ALL),
    (TabPrev,"tab_prev","Предыдущая вкладка",c(0x09,CTRL|SHIFT),ALL),
    (Lock,"lock","Заблокировать Hadal",c(b'L',CTRL|ALT),ALL),
    (Dev,"dev","Настройки Dev",c(b'D',CTRL|ALT|SHIFT),ALL),
    (LocationStop,"location_stop","Остановить геопозицию",c(b'G',CTRL|ALT),ALL),
    (Calls,"calls","Управление звонком",c(b'C',CTRL|ALT),ALL),
    (Emoji,"emoji","Эмодзи и стикеры",c(b'E',CTRL),EDIT|CANVAS),
    (Attach,"attach","Прикрепить файл",c(b'O',CTRL),EDIT|CANVAS),
    (RestoreFailed,"restore_failed","Восстановить неотправленное",c(b'R',CTRL),ALL),
    (Record,"record","Записать голосовое",c(b'R',CTRL|SHIFT),EDIT|CANVAS),
    (Refresh,"refresh","Обновить",c(0x74,0),ALL),
    (Back,"back","Назад по истории переходов",c(0x25,ALT),ALL),
    (Forward,"forward","Вперёд по истории переходов",c(0x27,ALT),ALL),
    (BackCanvas,"back_canvas","Назад (дополнительное сочетание)",c(0x08,CTRL),CANVAS),
    (Latest,"latest","К последнему сообщению",c(0x23,CTRL),CANVAS),
    (Oldest,"oldest","К началу загруженной истории",c(0x24,CTRL),CANVAS),
    (Unread,"unread","К первому непрочитанному",c(b'U',CTRL|ALT),ALL),
    (Leave,"leave","К месту ухода",c(b'H',CTRL|ALT),ALL),
    (Preview,"preview","Переключить предпросмотр ссылки",c(b'L',CTRL|SHIFT),EDIT),
    (Social,"social","Действия и команды ботов",c(b'J',CTRL|SHIFT),EDIT),
    (Inline,"inline","Поиск inline-бота",c(b'I',CTRL|SHIFT),EDIT),
    (FormatMenu,"format_menu","Меню форматирования",c(b'M',CTRL|SHIFT),EDIT),
    (Bold,"bold","Жирный",c(b'B',CTRL),EDIT),
    (Italic,"italic","Курсив",c(b'I',CTRL),EDIT),
    (Underline,"underline","Подчёркнутый",c(b'U',CTRL),EDIT),
    (Spoiler,"spoiler","Спойлер",c(b'S',CTRL),EDIT),
    (Strike,"strike","Зачёркнутый",c(b'S',CTRL|SHIFT),EDIT),
    (Mono,"mono","Моноширинный",c(b'C',CTRL|SHIFT),EDIT),
    (Code,"code","Блок кода",c(b'P',CTRL|SHIFT),EDIT),
    (Quote,"quote","Цитата",c(b'Q',CTRL|SHIFT),EDIT),
    (Link,"link","Ссылка",c(b'K',CTRL|SHIFT),EDIT),
    (Date,"date","Дата Telegram",c(b'D',CTRL|SHIFT),EDIT),
    (ClearStyle,"clear_style","Очистить стиль",0,EDIT),
    (PasteCode,"paste_code","Вставить как код",c(b'V',CTRL|SHIFT),EDIT),
    (Snippets,"snippets","Шаблоны текста",c(b'S',CTRL|ALT|SHIFT),EDIT),
    (Send,"send","Отправить сообщение",0x0d,EDIT),
    (Newline,"newline","Новая строка",c(0x0d,SHIFT),EDIT),
    (ReplyFocused,"reply_focused","Ответить на сообщение в фокусе",c(b'R',CTRL|ALT|SHIFT),CANVAS),
    (ShortcutHelp,"shortcut_help","Справка по клавишам",c(0x70,0),ALL),
    (NoticeActions,"notice_actions","Действия с уведомлениями",c(b'N',CTRL|ALT),ALL),
    (Article,"article","Статья · Markdown",c(b'A',CTRL|SHIFT),EDIT|CANVAS),
);
pub const N:usize=SPECS.len();
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Bindings(pub [u16;N]);
impl Default for Bindings{fn default()->Self{Self([DEFAULT;N])}}
pub fn spec(a:Action)->&'static Spec{&SPECS[a as usize]}
pub fn default_chord(a:Action,ctrl_enter:bool)->u16{
    if a==Action::Send&&ctrl_enter{c(0x0d,CTRL)}else{spec(a).chord}
}
impl Bindings{
    pub fn chord(&self,a:Action,ctrl_enter:bool)->u16{let value=self.0[a as usize];if value==DEFAULT{default_chord(a,ctrl_enter)}else{value}}
    pub fn action(&self,chord:u16,context:Context,ctrl_enter:bool)->Option<Action>{
        SPECS.iter().find(|s|chord!=0&&s.ctx&context.mask()!=0&&self.chord(s.action,ctrl_enter)==chord).map(|s|s.action)
    }
    pub fn conflicts(&self,a:Action,raw:u16,ctrl_enter:bool)->Vec<Action>{
        let chord=if raw==DEFAULT{default_chord(a,ctrl_enter)}else{raw};
        SPECS.iter().filter(|s|s.action!=a&&s.ctx&spec(a).ctx!=0&&chord!=0&&self.chord(s.action,ctrl_enter)==chord).map(|s|s.action).collect()
    }
    pub fn validate(&self,ctrl_enter:bool)->Result<(),String>{
        for s in SPECS{
            let raw=self.0[s.action as usize];if raw!=DEFAULT&&raw!=DISABLED{validate_chord(s.action,raw)?}
            if let Some(other)=self.conflicts(s.action,raw,ctrl_enter).first(){
                return Err(format!("Конфликт: {} / {} ({})",s.label,spec(*other).label,name(self.chord(s.action,ctrl_enter))))
            }
        }Ok(())
    }
    pub fn json(&self)->Value{
        let mut map=serde_json::Map::new();
        for s in SPECS{let raw=self.0[s.action as usize];if raw!=DEFAULT{map.insert(s.id.into(),json!(raw));}}
        Value::Object(map)
    }
    pub fn parse(v:&Value,ctrl_enter:bool)->Result<Self,String>{
        let mut out=Self::default();let map=v.as_object().ok_or("Нужен объект сочетаний.")?;
        if map.len()>N{return Err("Слишком много сочетаний.".into())}
        for (id,raw) in map{let s=SPECS.iter().find(|s|s.id==id).ok_or("Неизвестная команда в настройках клавиатуры.")?;
            let raw=raw.as_u64().and_then(|n|u16::try_from(n).ok()).ok_or("Некорректное сочетание.")?;
            // Omission is the canonical default representation.
            if raw==DEFAULT{return Err("Некорректное значение по умолчанию.".into())}
            out.0[s.action as usize]=raw;
        }
        if !map.contains_key("work_points")&&!out.conflicts(Action::WorkPoints,DEFAULT,ctrl_enter).is_empty(){out.0[Action::WorkPoints as usize]=DISABLED;}
        for action in [Action::ReplyFocused,Action::ShortcutHelp,Action::NoticeActions,Action::Article]{if !map.contains_key(spec(action).id)&&!out.conflicts(action,DEFAULT,ctrl_enter).is_empty(){out.0[action as usize]=DISABLED;}}
        out.validate(ctrl_enter)?;Ok(out)
    }
}
pub fn validate_chord(a:Action,chord:u16)->Result<(),String>{
    let key=chord&0xff;let mods=chord&!0xff;
    if mods&!(CTRL|SHIFT|ALT)!=0{return Err("Недопустимые модификаторы.".into())}
    if key==0x09{if !matches!(a,Action::TabNext|Action::TabPrev)||!matches!(mods,CTRL|0x300){return Err("Tab зарезервирован для вкладок.".into())}}else if key==0x0d {
        if !matches!(a,Action::Send|Action::Newline)||!matches!(mods,0|SHIFT|CTRL|0x300){return Err("Enter зарезервирован для отправки и переноса строки.".into())}
    }else{
        let f=(0x70..=0x7b).contains(&key);
        let alpha=(0x41..=0x5a).contains(&key)||(0x30..=0x39).contains(&key);
        let punctuation=matches!(key,0xba|0xbb|0xbc|0xbd|0xbe|0xbf|0xc0|0xdb|0xdc|0xdd|0xde);
        let nav=matches!(key,0x08|0x23|0x24|0x25|0x27);
        if !(f||alpha||punctuation||nav)||(!f&&mods&(CTRL|ALT)==0){return Err("Используй Ctrl/Alt с буквой, цифрой или знаком либо F1–F12.".into())}
        if nav&&!((a==Action::BackCanvas&&key==0x08&&mods==CTRL)||(matches!(a,Action::Back|Action::Forward)&&matches!(key,0x25|0x27)&&mods==ALT)||(matches!(a,Action::Latest|Action::Oldest)&&matches!(key,0x23|0x24)&&mods==CTRL)){
            return Err("Стандартная навигация и редактирование зарезервированы.".into())
        }
        if (mods==CTRL&&matches!(key,0x41|0x43|0x56|0x58|0x5a|0x59))||(mods==(CTRL|SHIFT)&&key==0x5a){return Err("Ctrl+A/C/V/X/Z/Y — стандартные команды редактирования.".into())}
        if (mods&ALT!=0&&key==0x73)||(key==0x79)||(mods&ALT!=0&&key==0x7b)||((mods&(CTRL|ALT))==(CTRL|ALT)&&matches!(key,0x2e)){
            return Err("Системное сочетание зарезервировано Windows.".into())
        }
        // Ctrl+Alt chords use explicitly left Alt; the dispatcher refuses AltGr.
    }
    Ok(())
}
fn keyname(key:u16)->String{match key{0x08=>"Backspace".into(),0x09=>"Tab".into(),0x0d=>"Enter".into(),0x23=>"End".into(),0x24=>"Home".into(),0x25=>"Left".into(),0x27=>"Right".into(),0x70..=0x7b=>format!("F{}",key-0x6f),0x30..=0x39|0x41..=0x5a=>char::from_u32(key as u32).unwrap().to_string(),0xba=>";".into(),0xbb=>"=".into(),0xbc=>",".into(),0xbd=>"-".into(),0xbe=>".".into(),0xbf=>"/".into(),0xc0=>"`".into(),0xdb=>"[".into(),0xdc=>"\\".into(),0xdd=>"]".into(),0xde=>"'".into(),_=>"?".into()}}
pub fn name(chord:u16)->String{
    if chord==0{return "Не назначено".into()}
    let mut out=String::new();for (mask,s) in [(CTRL,"Ctrl+"),(ALT,"Alt+"),(SHIFT,"Shift+")]{if chord&mask!=0{out.push_str(s)}}
    out.push_str(&keyname(chord&0xff));out
}
pub fn parse_chord(s:&str)->Result<u16,String>{
    let s=s.trim().to_lowercase();
    if matches!(s.as_str(),"default"|"сброс"|"по умолчанию"){return Ok(DEFAULT)}
    if matches!(s.as_str(),"off"|"нет"|"отключить"){return Ok(DISABLED)}
    let parts=s.split('+').map(str::trim).collect::<Vec<_>>();if parts.is_empty(){return Err("Введи сочетание.".into())}
    let mut mods=0;for part in &parts[..parts.len()-1]{let bit=match *part{"ctrl"|"control"=>CTRL,"shift"=>SHIFT,"alt"=>ALT,_=>return Err("Неизвестный модификатор.".into())};if mods&bit!=0{return Err("Модификатор повторяется.".into())}mods|=bit;}
    let part=parts[parts.len()-1];
    let key=(1..=0xff).find(|&n|keyname(n)!="?"&&keyname(n).eq_ignore_ascii_case(part)).ok_or("Неизвестная клавиша.")?;
    Ok(key|mods)
}
pub fn matches(s:&Spec,b:&Bindings,ctrl_enter:bool,query:&str)->bool{
    let q=query.trim().to_lowercase();if q.is_empty(){return true}
    let label=format!("{} {} {}",s.label,s.id,name(b.chord(s.action,ctrl_enter))).to_lowercase();
    q.split_whitespace().all(|term|label.contains(term))
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]
    fn article_shortcut_keeps_existing_custom_bindings() {
        let chord = parse_chord("Ctrl+Shift+A").unwrap();
        let defaults = Bindings::default();
        for context in [Context::Editor, Context::Canvas] {
            assert_eq!(defaults.action(chord, context, false), Some(Action::Article));
        }
        assert_eq!(defaults.action(chord, Context::Search, false), None);
        let old = Bindings::parse(&json!({"attach": chord}), false).unwrap();
        assert_eq!(old.chord(Action::Article, false), DISABLED);
        assert_eq!(old.action(chord, Context::Editor, false), Some(Action::Attach));
        assert_eq!(Bindings::parse(&old.json(), false).unwrap(), old);
    }
    #[test]fn defaults_exact_no_collisions(){for enter in [false,true]{let b=Bindings::default();b.validate(enter).unwrap();assert_eq!(b.action(c(b'R',CTRL),Context::Editor,enter),Some(Action::RestoreFailed));assert_eq!(b.action(c(b'R',CTRL|SHIFT),Context::Editor,enter),Some(Action::Record));assert_eq!(b.action(c(b'C',CTRL),Context::Editor,enter),None);assert_eq!(b.action(c(b'V',CTRL),Context::Editor,enter),None);assert_eq!(b.action(c(0x0d,SHIFT),Context::Editor,enter),Some(Action::Newline));}}
    #[test]fn reassign_disable_context_conflict_and_roundtrip(){let mut b=Bindings::default();let n=parse_chord("Ctrl+K").unwrap();assert_eq!(b.conflicts(Action::Palette,n,false),vec![Action::SearchChats]);b.0[Action::SearchChats as usize]=0;b.0[Action::Palette as usize]=n;b.validate(false).unwrap();assert_eq!(Bindings::parse(&b.json(),false).unwrap(),b);assert_eq!(b.action(n,Context::Search,false),Some(Action::Palette));assert_eq!(b.action(c(b'K',CTRL|ALT),Context::Search,false),None);}
    #[test]fn rejects_native_reserved_unknown_and_bad_modifier(){assert!(validate_chord(Action::Stream,parse_chord("Ctrl+C").unwrap()).is_err());assert!(validate_chord(Action::Stream,parse_chord("Alt+F4").unwrap()).is_err());assert!(parse_chord("Ctrl+Ctrl+B").is_err());assert!(Bindings::parse(&json!({"password":123}),false).is_err());}
}


#[test]fn quick_reply_and_help_respect_legacy_custom_bindings(){
 let state=Bindings::default();
 assert_eq!(state.action(c(b'R',CTRL|ALT|SHIFT),Context::Canvas,false),Some(Action::ReplyFocused));
 assert_eq!(state.action(c(b'R',CTRL|ALT|SHIFT),Context::Editor,false),None);
 assert_eq!(state.action(c(0x70,0),Context::Canvas,false),Some(Action::ShortcutHelp));
 let old=Bindings::parse(&json!({"settings":0x70}),false).unwrap();
 assert_eq!(old.action(0x70,Context::Canvas,false),Some(Action::Settings));
 assert_eq!(old.chord(Action::ShortcutHelp,false),0);
}
