//! TDLib 1.8.72 media values. No transfers start while parsing an update.
use serde_json::{json, Value};
use std::io::{BufReader, Read, Seek, SeekFrom};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct File {
    pub _temp: Option<std::sync::Arc<crate::paste::Temporary>>,
    pub id: i64,
    pub size: i64,
    pub path: String,
    pub active: bool,
    pub downloaded: i64,
    pub uploading: bool,
    pub uploaded: i64,
}

fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default().max(0)
}

fn dimension(v: &Value) -> i32 {
    number(v).try_into().unwrap_or_default()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

impl File {
    pub fn parse(v: &Value) -> Option<Self> {
        let id = v["id"].as_i64()?;
        if !(1..=i32::MAX as i64).contains(&id)
            || !matches!(v["@type"].as_str(), None | Some("file"))
        {
            return None;
        }
        let local = &v["local"];
        let remote = &v["remote"];
        let size = number(&v["size"]);
        let completed = local["is_downloading_completed"] == true;
        Some(Self {
            _temp: None,
            id,
            size: if size == 0 {
                number(&v["expected_size"])
            } else {
                size
            },
            path: if completed {
                text(&local["path"]).to_owned()
            } else {
                String::new()
            },
            active: !completed && local["is_downloading_active"] == true,
            downloaded: number(&local["downloaded_size"]),
            uploading: remote["is_uploading_active"] == true,
            uploaded: number(&remote["uploaded_size"]),
        })
    }
}

/// TDLib-recognized speech, not a locally inferred transcript.
#[derive(Debug,Clone,PartialEq,Eq,Default)]
pub enum Speech { #[default] None, Pending(String), Text(String), Error(String) }
impl Speech {
    pub fn parse(v:&Value)->Self{
        let clean=|key:&str|v[key].as_str().unwrap_or_default().chars().filter(|c|*c=='\n'||*c=='\t'||!c.is_control()).take(16384).collect::<String>();
        match v["@type"].as_str(){
            Some("speechRecognitionResultPending")=>Self::Pending(clean("partial_text")),
            Some("speechRecognitionResultText")=>Self::Text(clean("text")),
            Some("speechRecognitionResultError")=>Self::Error(speech_error(&v["error"])),
            _=>Self::None,
        }
    }
}
pub fn speech_error(v:&Value)->String{
    let code=v["code"].as_i64().unwrap_or_default();
    // Do not display raw server text/possibly private payloads; preserve actionable category.
    let reason=v["message"].as_str().unwrap_or_default();
    if code==429||reason.contains("FLOOD")||reason.contains("LIMIT"){"Лимит распознавания Telegram. Проверь квоту и время сброса.".into()}
    else if reason.contains("PREMIUM"){"Для этого голосового сообщения Telegram требует Premium.".into()}
    else if code==403{"Telegram не разрешил распознать речь в этом сообщении.".into()}
    else{format!("Telegram не смог распознать речь (код {code}).")}
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attachment {
    pub file: File,
    pub thumb: Option<File>,
    // Display label only. Always use file.path to open a completed download.
    pub name: String,
    pub kind: String,
    pub width: i32,
    pub height: i32,
    pub caption: String,
    pub editable_caption: bool,
    pub sticker_set: i64,
    pub sticker_webp: bool,
    pub sticker_webm: bool,
    pub duration:i32,
    pub spoiler:bool,
    pub sticker_tgs: bool,
    pub speech:Speech,
    pub waveform:Vec<u8>,
    pub emoji_sound:Option<File>,
}

/// TDLib JSON bytes are base64; each consecutive value is a packed
/// little-endian five-bit sample. Never invent amplitudes for missing data.
pub(crate) fn decode_waveform(encoded:&str)->Vec<u8>{
    let Some(bytes)=crate::calls_data::b64_decode(encoded,256)else{return Vec::new()};
    let mut samples=Vec::with_capacity(bytes.len()*8/5);
    for i in 0..bytes.len()*8/5{let bit=i*5;let q=u16::from(bytes[bit/8])|(u16::from(*bytes.get(bit/8+1).unwrap_or(&0))<<8);samples.push(((q>>(bit%8))&31)as u8);}
    samples
}
pub(crate) fn pack_waveform(samples:&[u8;100])->[u8;63]{
    let mut bytes=[0u8;63];for (i,&sample) in samples.iter().enumerate(){let bit=i*5;let word=u16::from(sample.min(31))<<(bit%8);bytes[bit/8]|=word as u8;if bit/8+1<bytes.len(){bytes[bit/8+1]|=(word>>8)as u8;}}
    bytes
}
fn photo_files(photo: &Value) -> Option<(File, Option<File>, i32, i32)> {
    // Don't assume TDLib orders the JPEG variants. Prefer a full-frame thumbnail
    // over a cropped square, then the longest edge nearest to 350 logical px.
    let variants = photo["sizes"].as_array()?.iter().filter_map(|s| {
        let w = dimension(&s["width"]);
        let h = dimension(&s["height"]);
        let crop = matches!(text(&s["type"]), "a" | "b" | "c" | "d");
        Some((File::parse(&s["photo"])?, w, h, crop))
    });
    let (main, w, h, _) = variants
        .clone()
        .max_by_key(|(f, w, h, crop)| (!crop, i64::from(*w) * i64::from(*h), f.size))?;
    let thumb = variants
        .min_by_key(|(f, w, h, crop)| {
            let side = *w.max(h);
            (*crop, (side - 350).abs(), f.path.is_empty(), f.size)
        })
        .map(|v| v.0);
    Some((main, thumb, w, h))
}

impl Attachment {
    pub fn is_video(&self) -> bool {
        self.sticker_webm || matches!(self.kind.as_str(), "video" | "video_note"|"animation")
    }

    pub fn is_sticker(&self)->bool {matches!(self.kind.as_str(),"sticker"|"animated_emoji"|"custom_emoji")}

    pub fn can_have_speech(&self)->bool{matches!(self.kind.as_str(),"voice"|"video_note")}
    pub fn is_audio(&self)->bool{matches!(self.kind.as_str(),"voice"|"audio")}
    pub(crate) fn inline_playable(&self)->bool{self.is_audio()||self.kind=="video_note"}
    pub fn viewable(&self) -> bool {
        self.kind == "photo" || self.is_video()
    }

    pub fn parse(content: &Value) -> Option<Self> {
        // Secret/ephemeral media are not retained. Ordinary spoilers retain
        // geometry and identity but every transfer/view path is reveal-gated.
        if content["is_secret"] == true {
            return None;
        }
        let ty = text(&content["@type"]);
        let caption = text(&content["caption"]["text"]).to_owned();
        if matches!(ty, "messagePhoto" | "messageChatChangePhoto") {
            let (file, thumb, width, height) = photo_files(&content["photo"])?;
            return Some(Self {
                file,
                thumb,
                width,
                height,
                caption,
                name: "Фото.jpg".into(),
                kind: "photo".into(),
                editable_caption: ty == "messagePhoto",
                sticker_set:0,
                sticker_webp:false,
                sticker_webm:false,
                duration:0,spoiler:content["has_spoiler"]==true,
                sticker_tgs:false,speech:Speech::None,waveform:Vec::new(),emoji_sound:None,
            });
        }

        if matches!(ty, "messageSticker" | "messageAnimatedEmoji") {
            let data = if ty=="messageSticker" { &content["sticker"] } else { &content["animated_emoji"]["sticker"] };
            let st=crate::stickers::Sticker::parse(data)?;
            return Some(Self{
                file: st.file, thumb: st.thumb,
                name: if st.emoji.is_empty(){"◈".into()}else{st.emoji},
                kind: if st.custom!=0 {"custom_emoji"} else if ty=="messageAnimatedEmoji" {"animated_emoji"} else {"sticker"}.into(),
                width: st.width,height: st.height,sticker_set:st.set,sticker_webp:st.webp,sticker_webm:st.webm,sticker_tgs:st.tgs,
                caption:String::new(), editable_caption:false,
                duration:0,spoiler:false,speech:Speech::None,waveform:Vec::new(),
                emoji_sound:if ty=="messageAnimatedEmoji"{File::parse(&content["animated_emoji"]["sound"]).filter(|f|f.size>0&&f.size<=2*1024*1024)}else{None},
            });
        }
        let (kind, container, field, fallback) = match ty {
            "messageVideo" => ("video", "video", "video", "Видео.mp4"),
            "messageAnimation" => ("animation", "animation", "animation", "Анимация"),
            "messageDocument" => ("document", "document", "document", "Документ"),
            "messageAudio" => ("audio", "audio", "audio", "Аудио"),
            "messageVoiceNote" => ("voice", "voice_note", "voice", "Голосовое сообщение"),
            "messageVideoNote" => ("video_note", "video_note", "video", "Видеосообщение.mp4"),
            _ => return None,
        };
        let data = &content[container];
        let file = File::parse(&data[field])?;
        let preview = if kind == "audio" {
            &data["album_cover_thumbnail"]
        } else {
            &data["thumbnail"]
        };
        let thumb = File::parse(&preview["file"]);
        let side = dimension(&data["length"]);
        let edge = |key: &str| match dimension(&data[key]) {
            0 if side > 0 => side,
            0 => dimension(&preview[key]),
            value => value,
        };
        let name = text(&data["file_name"])
            .rsplit(['/', '\\'])
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| data["title"].as_str().filter(|s| !s.is_empty()))
            .unwrap_or(fallback);
        Some(Self {
            file,
            thumb,
            caption,
            name: name.replace(['\r', '\n', '\0'], " "),
            kind: kind.into(),
            width: edge("width"),
            height: edge("height"),
            // Only indicates whether this message type supports captions.
            // Editing still requires the user's message permissions.
            editable_caption: kind != "video_note",
            sticker_set:0,
            sticker_webp:false,
                sticker_webm:false,
                duration:dimension(&data["duration"]),
                spoiler:content["has_spoiler"]==true,
                sticker_tgs:false,speech:if matches!(kind,"voice"|"video_note"){Speech::parse(&data["speech_recognition_result"])}else{Speech::None},
                waveform:if kind=="voice"{decode_waveform(text(&data["waveform"]))}else{Vec::new()},emoji_sound:None,
        })
    }
}

pub fn avatar(chat_photo: &Value) -> Option<File> {
    File::parse(&chat_photo["small"])
}

pub fn download(id: i64, priority: i32) -> Value {
    json!({
        "@type":"downloadFile", "file_id":id, "priority":priority.clamp(1,32),
        "offset":0, "limit":0, "synchronous":false,
        "@extra":{"op":"download","file":id}
    })
}

pub fn cancel(id: i64) -> Value {
    json!({"@type":"cancelDownloadFile","file_id":id,"only_if_pending":false,
           "@extra":{"op":"cancel_download","file":id}})
}

#[cfg(test)]
pub fn upload(chat:i64,path:&str,caption:&str,photo:bool,seq:u64,reply:i64)->Value{
    let (width,height)=photo_size(path).unwrap_or_default();
    crate::media_input::request(chat,path,caption,if photo{crate::media_input::Kind::Photo}else{crate::media_input::Kind::Document},
        crate::media_input::Info{width,height,..Default::default()},false,seq,reply)
}

/// Read only the header of a local image the user has selected for upload.
pub fn photo_size(path: &str) -> Option<(i32, i32)> {
    if path.starts_with(r"\\") || path.starts_with("//") {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    image_size(&mut BufReader::new(file))
}

fn image_size(reader: &mut (impl Read + Seek)) -> Option<(i32, i32)> {
    let mut b = [0u8; 30];
    reader.read_exact(&mut b[..10]).ok()?;
    let le = |b: &[u8]| i32::from(u16::from_le_bytes([b[0], b[1]]));
    let (w, h) = if b.starts_with(b"\xff\xd8") {
        reader.seek(SeekFrom::Start(2)).ok()?;
        jpeg_size(reader)?
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        (le(&b[6..]), le(&b[8..]))
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        reader.read_exact(&mut b[10..24]).ok()?;
        if &b[12..16] != b"IHDR" {
            return None;
        }
        (
            i32::from_be_bytes(b[16..20].try_into().ok()?),
            i32::from_be_bytes(b[20..24].try_into().ok()?),
        )
    } else if b.starts_with(b"BM") {
        reader.read_exact(&mut b[10..26]).ok()?;
        (
            i32::from_le_bytes(b[18..22].try_into().ok()?),
            i32::from_le_bytes(b[22..26].try_into().ok()?).checked_abs()?,
        )
    } else if b.starts_with(b"RIFF") {
        reader.read_exact(&mut b[10..]).ok()?;
        if &b[8..12] != b"WEBP" {
            return None;
        }
        match &b[12..16] {
            b"VP8X" => {
                let edge = |i: usize| 1 + le(&b[i..]) + (i32::from(b[i + 2]) << 16);
                (edge(24), edge(27))
            }
            b"VP8 " if b[23..26] == [0x9d, 1, 0x2a] => {
                (le(&b[26..]) & 0x3fff, le(&b[28..]) & 0x3fff)
            }
            b"VP8L" if b[20] == 0x2f => {
                let dims = i32::from_le_bytes(b[21..25].try_into().ok()?);
                (1 + (dims & 0x3fff), 1 + ((dims >> 14) & 0x3fff))
            }
            _ => return None,
        }
    } else {
        return None;
    };
    (w > 0 && h > 0).then_some((w, h))
}

fn jpeg_size(reader: &mut (impl Read + Seek)) -> Option<(i32, i32)> {
    // Skip APP/EXIF payloads without allocating them, up to 256 markers.
    for _ in 0..256 {
        let mut marker = [0u8; 2];
        reader.read_exact(&mut marker).ok()?;
        if marker[0] != 0xff {
            return None;
        }
        for _ in 0..16 {
            if marker[1] != 0xff {
                break;
            }
            reader.read_exact(&mut marker[1..]).ok()?;
        }
        match marker[1] {
            0xff | 0x00 | 0xd9 | 0xda => return None,
            0x01 | 0xd0..=0xd8 => continue,
            _ => {}
        }
        let mut len = [0u8; 2];
        reader.read_exact(&mut len).ok()?;
        let skip = u16::from_be_bytes(len).checked_sub(2)?;
        if matches!(marker[1],0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if skip < 5 {
                return None;
            }
            let mut size = [0; 5];
            reader.read_exact(&mut size).ok()?;
            let h = u16::from_be_bytes([size[1], size[2]]);
            let w = u16::from_be_bytes([size[3], size[4]]);
            return Some((w.into(), h.into()));
        }
        reader.seek(SeekFrom::Current(skip.into())).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_progress_and_avatar() {
        let mut file = json!({"@type":"file","id":7,"size":0,"expected_size":555,
            "local":{"path":"partial","is_downloading_active":true,"downloaded_size":42},
            "remote":{"is_uploading_active":true,"uploaded_size":155}});
        let f = File::parse(&file).unwrap();
        assert_eq!((f.id, f.size, f.downloaded, f.uploaded), (7, 555, 42, 155));
        assert!(f.active && f.uploading && f.path.is_empty());
        file["local"]["is_downloading_completed"] = json!(true);
        file["local"]["path"] = json!("done");
        let avatar = avatar(&json!({"small":file,"big":{"id":8}})).unwrap();
        assert_eq!(avatar.path, "done");
        assert!(!avatar.active);
        assert!(File::parse(&json!({"id":0})).is_none());
    }

    #[test]
    fn select_photo_and_respect_visibility() {
        let mut content = json!({"@type":"messagePhoto","caption":{"text":"Облака"},
            "photo":{"sizes":[
                {"width":1600,"height":900,"photo":{"id":2}},
                {"width":320,"height":180,"photo":{"id":1}},
                {"width":350,"height":350,"type":"b","photo":{"id":3}},
                {"width":80,"height":45,"photo":{"id":4}}]}});
        let photo = Attachment::parse(&content).unwrap();
        assert_eq!(
            (
                photo.width,
                photo.height,
                photo.file.id,
                photo.thumb.unwrap().id
            ),
            (1600, 900, 2, 1)
        );
        assert!(photo.editable_caption && photo.caption == "Облака");
        content["is_secret"] = json!(true);
        assert!(Attachment::parse(&content).is_none());
        content["is_secret"] = json!(false);
        content["has_spoiler"] = json!(true);
        assert!(Attachment::parse(&content).unwrap().spoiler);
    }

    #[test]
    fn viewable_media() {
        let mut content = json!({"@type":"messageVideo","video":{
            "width":1280,"height":720,"video":{"id":12},"thumbnail":{"file":{"id":13}}}});
        let video = Attachment::parse(&content).unwrap();
        assert!(video.viewable() && video.is_video());
        assert_eq!(
            (video.width, video.height, video.thumb.unwrap().id),
            (1280, 720, 13)
        );
        content["has_spoiler"] = json!(true);
        assert!(Attachment::parse(&content).unwrap().spoiler);
        content["has_spoiler"] = json!(false);
        content["is_secret"] = json!(true);
        assert!(Attachment::parse(&content).is_none());
    }

    #[test]
    fn nested_files() {
        let video_note = Attachment::parse(&json!({"@type":"messageVideoNote","video_note":{
            "length":512,"video":{"id":1},"thumbnail":{"file":{"id":2}}}}))
        .unwrap();
        assert_eq!(video_note.kind, "video_note");
        assert!(video_note.viewable() && video_note.is_video());
        assert!(!video_note.editable_caption);
        assert_eq!(
            (
                video_note.width,
                video_note.height,
                video_note.thumb.unwrap().id
            ),
            (512, 512, 2)
        );
        let voice =
            Attachment::parse(&json!({"@type":"messageVoiceNote","voice_note":{"voice":{"id":3}}}))
                .unwrap();
        assert_eq!(voice.kind, "voice");
        assert!(!voice.viewable());
        let doc=Attachment::parse(&json!({"@type":"messageDocument","document":{"document":{"id":4},"file_name":"dir/file.txt"}})).unwrap();
        assert_eq!(doc.name, "file.txt");
        assert!(Attachment::parse(&json!({"@type":"messageText"})).is_none());
    }

    #[test]
    fn generate_requests_only() {
        let down = download(23, 99);
        assert_eq!(down["priority"], 32);
        assert_eq!(down["synchronous"], false);
        assert_eq!(down["@extra"], json!({"op":"download","file":23}));
        assert_eq!(cancel(23)["only_if_pending"], false);
        let doc = upload(-5, "demo.txt", "Текст", false, 123, 14);
        assert_eq!(
            doc["input_message_content"]["document"]["document"]["path"],
            "demo.txt"
        );
        assert_eq!(doc["input_message_content"]["caption"]["text"], "Текст");
        assert_eq!(doc["@extra"], json!({"op":"send","seq":123,"chat":-5}));
        assert_eq!(doc["reply_to"]["message_id"], 14);
        let photo = upload(-5, "", "", true, 124, 0);
        assert_eq!(
            photo["input_message_content"]["photo"]["photo"]["@type"],
            "inputFileLocal"
        );
        assert!(photo.get("reply_to").is_none());
    }

    #[test]
    fn image_headers_only() {
        let size = |bytes: &[u8]| image_size(&mut std::io::Cursor::new(bytes));
        assert_eq!(
            size(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\x80\0\0\x01\xe0"),
            Some((640, 480))
        );
        assert_eq!(
            size(b"\xff\xd8\xff\xe1\0\x04XX\xff\xc2\0\x0b\x08\x01\xe0\x02\x80"),
            Some((640, 480))
        );
        assert_eq!(size(b"GIF89a\x80\x02\xe0\x01"), Some((640, 480)));
        assert_eq!(size(b"\xff\xd8\xff\xe1\0\x01XXXX"), None);
        assert_eq!(size(b""), None);
    }
}


#[cfg(test)]mod recognition_tests{
    use super::*;
    #[test]fn recognized_only_for_real_notes(){
        let a=Attachment::parse(&json!({"@type":"messageVoiceNote","voice_note":{"voice":{"id":7},"speech_recognition_result":{"@type":"speechRecognitionResultPending","partial_text":"частичный"}}})).unwrap();
        assert_eq!(a.speech,Speech::Pending("частичный".into()));assert!(a.can_have_speech());
        let a=Attachment::parse(&json!({"@type":"messageVideoNote","video_note":{"video":{"id":8},"speech_recognition_result":{"@type":"speechRecognitionResultText","text":"готово"}}})).unwrap();
        assert_eq!(a.speech,Speech::Text("готово".into()));
        assert!(matches!(Speech::parse(&json!({"@type":"speechRecognitionResultError","error":{"code":429,"message":"FLOOD_WAIT"}})),Speech::Error(e) if e.contains("Лимит")));
        assert!(Attachment::parse(&json!({"@type":"messageVoiceNote","is_secret":true,"voice_note":{"voice":{"id":7}}})).is_none());
    }
}


#[cfg(test)]mod authorized_sound_tests{
    use super::*;
    #[test]fn wire_sound_keeps_the_exact_typed_file_only_for_animated_emoji(){
        let mut v=json!({"@type":"messageAnimatedEmoji","animated_emoji":{"sticker":{"sticker":{"id":51},"width":96,"height":96,"emoji":"😀","format":{"@type":"stickerFormatTgs"}},"sound":{"@type":"file","id":52,"size":44,"local":{"is_downloading_completed":false}}}});
        let a=Attachment::parse(&v).unwrap();assert_eq!(a.file.id,51);assert_eq!(a.emoji_sound.as_ref().unwrap().id,52);assert_eq!(a.kind,"animated_emoji");assert!(a.emoji_sound.unwrap().path.is_empty());
        v["animated_emoji"]["sound"]["size"]=json!(2*1024*1024+1);assert!(Attachment::parse(&v).unwrap().emoji_sound.is_none());
        v["animated_emoji"]["sound"]["size"]=json!(44);v["is_secret"]=json!(true);assert!(Attachment::parse(&v).is_none());
        let a=Attachment::parse(&json!({"@type":"messageVoiceNote","voice_note":{"voice":{"id":9},"waveform":"HwQ="}})).unwrap();assert_eq!(a.waveform,vec![31,0,1]);assert!(a.emoji_sound.is_none());
    }
}
