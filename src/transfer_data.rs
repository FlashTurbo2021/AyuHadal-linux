//! Bounded profile-local metadata and plain-text document decoding.
use serde_json::{Value,json};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Phase{Queued,Download,Verify,Save,Cancelling,Done,Error,Cancelled,Unknown}
impl Phase{
 pub fn key(self)->&'static str{match self{Self::Queued=>"queued",Self::Cancelling=>"cancelling",Self::Download=>"download",Self::Verify=>"verify",Self::Save=>"save",Self::Done=>"done",Self::Error=>"error",Self::Cancelled=>"cancelled",Self::Unknown=>"unknown"}}
 pub fn label(self)->&'static str{match self{Self::Queued=>"Ожидание TDLib",Self::Cancelling=>"Отмена запрошена",Self::Download=>"Загрузка",Self::Verify=>"Проверка доступа / ожидание диалога",Self::Save=>"Сохранение",Self::Done=>"Завершено",Self::Error=>"Ошибка",Self::Cancelled=>"Отменено",Self::Unknown=>"Неизвестно"}}
 pub fn terminal(self)->bool{matches!(self,Self::Done|Self::Error|Self::Cancelled|Self::Unknown)}
 fn parse(s:&str)->Option<Self>{Some(match s{"queued"=>Self::Queued,"cancelling"=>Self::Cancelling,"download"=>Self::Download,"verify"=>Self::Verify,"save"=>Self::Save,"done"=>Self::Done,"error"=>Self::Error,"cancelled"=>Self::Cancelled,"unknown"=>Self::Unknown,_=>return None})}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Row{pub key:u64,pub chat:i64,pub message:i64,pub file:i64,pub name:String,pub title:String,pub date:i64,pub goal:String,pub phase:Phase,pub path:String,pub bytes:u64,pub total:u64}
impl Row{
 pub fn packet(&self)->Value{json!([self.key,self.chat,self.message,self.file,self.name,self.title,self.date,self.goal,self.phase.key(),self.path,self.bytes,self.total])}
 pub fn load(v:&Value)->Option<Self>{let r=Self{key:v[0].as_u64()?,chat:v[1].as_i64()?,message:v[2].as_i64()?,file:v[3].as_i64()?,name:v[4].as_str()?.chars().take(256).collect(),title:v[5].as_str()?.chars().take(180).collect(),date:v[6].as_i64()?,goal:v[7].as_str()?.into(),phase:Phase::parse(v[8].as_str()?)?,path:v[9].as_str()?.into(),bytes:v[10].as_u64()?,total:v[11].as_u64()?};
 if r.valid()&&r.phase.terminal(){Some(r)}else{None}}
 pub fn valid(&self)->bool{self.key>0&&self.chat!=0&&!crate::secret_data::is_secret(self.chat)&&self.message>0&&self.file>0&&self.path.len()<=8192&&matches!(self.goal.as_str(),"fetch"|"save"|"copy"|"view"|"listen"|"preview")}
 pub fn found(&self,query:&str,date:&str)->bool{let text=format!("{} {} {} {} {} {}",self.name,self.title,date,self.status(),purpose(&self.goal),self.goal).to_lowercase();query.to_lowercase().split_whitespace().all(|q|text.contains(q))}
}
pub fn purpose(goal: &str) -> &'static str {
    match goal {
        "save" => "Сохранить",
        "copy" => "Скопировать изображение",
        "view" => "Открыть в галерее",
        "listen" => "Прослушать",
        "preview" => "Открыть текст",
        "fetch" => "Загрузить в кэш",
        _ => "Передача",
    }
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КиБ", "МиБ", "ГиБ", "ТиБ"];
    let mut unit = 0;
    let mut value = n as f64;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        unit += 1;
        value /= 1024.0;
    }
    if unit == 0 { format!("{n} Б") } else { format!("{value:.1} {}", UNITS[unit]).replace('.', ",") }
}

impl Row {
    pub fn status(&self) -> &'static str {
        if self.phase != Phase::Done {
            return if self.phase == Phase::Unknown && self.goal == "save" && !self.path.is_empty() {
                "Сохранение прервано · можно проверить файл"
            } else { self.phase.label() }
        }
        match self.goal.as_str() {
            "save" => "Сохранено в файл",
            "copy" => "Скопировано в буфер",
            "preview" => "Текст открыт",
            // The player and WIC decoder may still fail after receiving a valid file.
            "view" => "Загружено для просмотра",
            "listen" => "Загружено для прослушивания",
            _ => "Загружено в кэш",
        }
    }

    pub fn progress(&self) -> String {
        if self.total == 0 {
            if self.bytes == 0 { "Размер неизвестен".to_owned() } else { bytes(self.bytes) }
        } else if self.phase == Phase::Done {
            bytes(self.total)
        } else {
            format!("{} из {}", bytes(self.bytes), bytes(self.total))
        }
    }

    pub fn can_check_local(&self) -> bool {
        self.phase == Phase::Unknown && self.goal == "save" && !self.path.is_empty()
    }

    pub fn interrupted(&mut self) {
        if self.goal != "save" || self.phase != Phase::Save { self.path.clear(); }
        self.phase = Phase::Unknown;
    }
}

pub fn insert(rows:&mut Vec<Row>,r:Row){if !r.valid()||!r.phase.terminal(){return}rows.retain(|x|x.key!=r.key);rows.insert(0,r);rows.truncate(128);}
pub fn load(v:&Value)->Vec<Row>{v.as_array().into_iter().flatten().take(128).filter_map(Row::load).collect()}
pub const MAX_PREVIEW:usize=2*1024*1024;
pub fn text_extension(name:&str)->bool{matches!(name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),"txt"|"log"|"md"|"json")}
pub fn risky_extension(name:&str)->bool{!matches!(name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),"txt"|"log"|"md"|"json"|"pdf"|"png"|"jpg"|"jpeg"|"gif"|"webp"|"bmp"|"tiff"|"avif"|"mp4"|"mkv"|"webm"|"wav"|"mp3"|"ogg"|"flac"|"aac"|"m4a"|"csv"|"zip"|"7z"|"rar"|"docx"|"xlsx"|"pptx"|"odt"|"ods")}
pub fn decode(bytes:&[u8])->Result<String,&'static str>{
 if bytes.len()>MAX_PREVIEW{return Err("Документ превышает лимит предпросмотра 2 МиБ.")}
 let s=if bytes.starts_with(&[0xff,0xfe])||bytes.starts_with(&[0xfe,0xff]){
  if bytes.len()%2!=0{return Err("Неполный UTF-16.")}
  let little=bytes[0]==0xff;let units=bytes[2..].chunks_exact(2).map(|c|if little{u16::from_le_bytes([c[0],c[1]])}else{u16::from_be_bytes([c[0],c[1]])}).collect::<Vec<_>>();
  String::from_utf16(&units).map_err(|_|"Некорректный UTF-16.")?
 }else{std::str::from_utf8(bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(bytes)).map_err(|_|"Поддерживается UTF-8 или UTF-16 с BOM.")?.to_owned()};
 if s.chars().any(|c|c.is_control()&&!matches!(c,'\n'|'\r'|'\t')){return Err("Файл содержит двоичные или управляющие данные.")}
 normalize(s)
}
fn normalize(s:String)->Result<String,&'static str>{
 if s.chars().any(|c|c.is_control()&&!matches!(c,'\n'|'\r'|'\t')){return Err("Файл содержит двоичные или управляющие данные.")}
 // Win32 EDIT expects CRLF; maintain literal text, no Markdown/JSON/HTML parsing.
 Ok(s.replace("\r\n","\n").replace('\r',"\n").replace('\n',"\r\n"))
}
/// Legacy Cyrillic text is never guessed automatically: caller must offer it
/// explicitly after Unicode decoding fails.
pub fn decode_1251(bytes:&[u8])->Result<String,&'static str>{
 if bytes.len()>MAX_PREVIEW{return Err("Документ превышает лимит предпросмотра 2 МиБ.")}
 const MAP:[char;64]=['Ђ','Ѓ','‚','ѓ','„','…','†','‡','€','‰','Љ','‹','Њ','Ќ','Ћ','Џ','ђ','‘','’','“','”','•','–','—','\0','™','љ','›','њ','ќ','ћ','џ',' ','Ў','ў','Ј','¤','Ґ','¦','§','Ё','©','Є','«','¬','\u{ad}','®','Ї','°','±','І','і','ґ','µ','¶','·','ё','№','є','»','ј','Ѕ','ѕ','ї'];
 let mut s=String::with_capacity(bytes.len());for &b in bytes{let c=match b{0..=127=>b as char,128..=191=>MAP[(b-128)as usize],192..=255=>char::from_u32(0x410+(b-192)as u32).unwrap()};s.push(c);}
 normalize(s)
}
pub fn find_utf16(text:&str,query:&str,after:u32)->Option<(u32,u32)>{
 if query.is_empty(){return None}let text=text.encode_utf16().collect::<Vec<_>>();let query=query.encode_utf16().collect::<Vec<_>>();
 let at=after as usize;let found=text.windows(query.len()).enumerate().skip(at.min(text.len())).find(|(_,w)|*w==query.as_slice()).or_else(||text.windows(query.len()).enumerate().take(at.min(text.len())).find(|(_,w)|*w==query.as_slice()))?;
 Some((found.0 as u32,(found.0+query.len())as u32))
}
#[cfg(test)]
mod tests{
 use super::*;
 fn row()->Row{Row{key:1,chat:2,message:3,file:4,name:"server.log".into(),title:"Разработка".into(),date:1700000000,goal:"save".into(),phase:Phase::Done,path:"C:/server.log".into(),bytes:20,total:20}}
 #[test]fn history_terminal_and_scope(){let mut rows=Vec::new();let mut r=row();r.phase=Phase::Download;insert(&mut rows,r);assert!(rows.is_empty());let r=row();insert(&mut rows,r.clone());assert_eq!(load(&json!([r.packet()])),rows);assert!(r.found("server Разработка","14.11.2023"));assert!(r.found("2023","14.11.2023"));assert!(!r.found("wrong","2023"));let mut r=r;r.chat=crate::secret_data::chat_id(42).unwrap();insert(&mut rows,r);assert_eq!(rows.len(),1);}
 #[test]fn literal_bounded_text(){assert_eq!(decode(b"**text**\n<script>").unwrap(),"**text**\r\n<script>");assert_eq!(decode(&[0xff,0xfe,0x16,4]).unwrap(),"Ж");assert!(decode(b"a\0b").is_err());assert!(decode(&vec![b'a';MAX_PREVIEW+1]).is_err());assert!(decode(&[0xff]).is_err());}
 #[test]fn explicit_legacy_cyrillic(){assert!(decode(&[0xcf,0xf0,0xe8,0xe2,0xe5,0xf2]).is_err());assert_eq!(decode_1251(&[0xcf,0xf0,0xe8,0xe2,0xe5,0xf2]).unwrap(),"Привет");assert!(decode_1251(&[0x98]).is_err());}
 #[test]fn search_utf16_wraps(){assert_eq!(find_utf16("a😀x\r\nx","x",0),Some((3,4)));assert_eq!(find_utf16("a😀x\r\nx","x",4),Some((6,7)));assert_eq!(find_utf16("a😀x\r\nx","x",7),Some((3,4)));}
 #[test]fn explicit_open_risk(){assert!(text_extension("source.JSON"));assert!(!text_extension("source.html"));assert!(risky_extension("payload.EXE"));assert!(risky_extension("script.js"));assert!(risky_extension("unknown.bin"));assert!(!risky_extension("notes.txt"));}
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    #[test]
    fn interrupted_save_keeps_only_the_requested_destination() {
        let mut row = Row { key: 1, chat: 2, message: 3, file: 4, name: "file".into(), title: "chat".into(),
            date: 1, goal: "save".into(), phase: Phase::Save, path: "chosen.local".into(), bytes: 42, total: 4096 };
        row.interrupted();
        let recovered = Row::load(&row.packet()).unwrap();
        assert!(recovered.can_check_local());
        assert_eq!(recovered.path, "chosen.local");
        row.goal = "view".into();
        row.phase = Phase::Download;
        row.interrupted();
        assert!(row.path.is_empty());
        assert!(!row.can_check_local());
        assert_eq!(bytes(1024), "1,0 КиБ");
        assert_eq!(bytes(5242880), "5,0 МиБ");
        row.phase = Phase::Done;
        assert_ne!(row.status(), "Завершено");
        assert!(row.found("галерее", ""));
    }
}
