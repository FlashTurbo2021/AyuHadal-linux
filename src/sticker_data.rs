//! Pure TDLib sticker parsing and request construction.
use crate::media::File;
use serde_json::{json,Value};
pub fn number(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct Sticker {
    pub set: i64,
    pub custom: i64,
    pub needs_repainting:bool,
    pub file: File,
    pub remote:String,
    pub thumb: Option<File>,
    pub emoji: String,
    pub webp: bool,
    pub webm: bool,
    pub tgs: bool,
    pub width: i32,
    pub height: i32,
}
impl Sticker {
    pub fn parse(v: &Value) -> Option<Self> {
        let file = File::parse(&v["sticker"])?;
        let custom = if v["full_type"]["@type"] == "stickerFullTypeCustomEmoji" {
            number(&v["full_type"]["custom_emoji_id"])
        } else { 0 };
        Some(Self {
            set: number(&v["set_id"]),
            custom,
            needs_repainting:custom!=0&&v["full_type"]["needs_repainting"]==true,
            file,
            remote:v["sticker"]["remote"]["id"].as_str().filter(|s|s.len()<=4096).unwrap_or_default().into(),
            thumb: File::parse(&v["thumbnail"]["file"]),
            emoji: v["emoji"].as_str().unwrap_or("").chars().take(64).collect(),
            webp: v["format"]["@type"] == "stickerFormatWebp",
            webm: v["format"]["@type"] == "stickerFormatWebm",
            tgs: v["format"]["@type"] == "stickerFormatTgs",
            width: number(&v["width"]).clamp(0, 2048) as i32,
            height: number(&v["height"]).clamp(0, 2048) as i32,
        })
    }
    pub fn preview(&self) -> Option<&File> {
        if self.webp { Some(&self.file) } else { self.thumb.as_ref() }
    }
}

pub fn send_request(chat: i64, sticker: &Sticker, seq: u64) -> Value {
    json!({"@type":"sendMessage","chat_id":chat,
        "options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},
        "input_message_content":{"@type":"inputMessageSticker","sticker":{"@type":"inputSticker",
            "sticker":{"@type":"inputFileId","id":sticker.file.id},"thumbnail":null,
            "width":sticker.width,"height":sticker.height},"emoji":sticker.emoji},
        "@extra":{"op":"send","seq":seq,"chat":chat,"sticker":true}})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn preserves_sticker_file_and_custom_id(){
        let v=json!({"id":"922337203685477580","set_id":"123","width":512,"height":512,"emoji":"🐙",
            "format":{"@type":"stickerFormatWebp"},"full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":"1234567890123456789"},
            "sticker":{"id":21},"thumbnail":{"file":{"id":44}}});
        let st=Sticker::parse(&v).unwrap();
        assert_eq!(st.custom,1234567890123456789);
        let q=send_request(22,&st,99);
        assert_eq!(q["input_message_content"]["@type"],"inputMessageSticker");
        assert_eq!(q["input_message_content"]["sticker"]["sticker"]["id"],21);
    }
    #[test] fn custom_ids_follow_payload_not_position(){
        let ids=[111i64,222,333];
        let response=serde_json::json!({"stickers":[
            {"sticker":{"id":3},"full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":"333"}},
            {"sticker":{"id":1},"full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":"111"}}]});
        let found:Vec<_>=response["stickers"].as_array().unwrap().iter().filter_map(Sticker::parse).collect();
        let mapping=ids.map(|id|found.iter().find(|st|st.custom==id).map(|st|st.file.id));
        assert_eq!(mapping,[Some(1),None,Some(3)]);
    }
}


/// Trending uses a positional offset (TDLib may return fewer entries than
/// requested); archive uses the last real server pack ID. Advance only on
/// genuine new items so duplicate pages cannot cause an infinite request loop.
pub fn catalog_next(trending:bool,old:i64,last:i64,raw:usize,added:usize,loaded:usize,total:i64)->(i64,bool){
    let cursor=if trending{old.saturating_add(raw as i64)}else{last};
    let more=cursor!=old&&raw>0&&added>0&&loaded<1024&&(total<=0||(loaded as i64)<total);
    (cursor,more)
}
#[cfg(test)]mod catalog_tests{
    use super::*;
    #[test]fn short_pages_archive_and_duplicate_guard(){
        assert_eq!(catalog_next(true,30,888,9,9,39,100),(39,true));
        assert_eq!(catalog_next(false,733,911,4,3,17,20),(911,true));
        assert_eq!(catalog_next(false,733,733,4,0,17,20),(733,false));
        assert_eq!(catalog_next(true,30,999,4,4,34,34),(34,false));
    }
}
#[cfg(test)]mod tint_tests{use super::*;#[test]fn repainting_from_custom_full_type_only(){let mut v=json!({"sticker":{"id":42},"full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":"7","needs_repainting":true}});assert!(Sticker::parse(&v).unwrap().needs_repainting);v["full_type"]["@type"]=json!("stickerFullTypeRegular");assert!(!Sticker::parse(&v).unwrap().needs_repainting);}}
