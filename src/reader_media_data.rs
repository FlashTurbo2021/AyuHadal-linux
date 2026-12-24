//! File references from typed Instant View/story objects. No raw HTML, URLs,
//! arbitrary local filenames or automatic network access.
use crate::media::File;
use serde_json::Value;
pub const MAX_VIEW_BYTES:i64=4*1024*1024*1024;
pub const MAX_PHOTO_BYTES:i64=8*1024*1024; // existing native decoder bound
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Photo,Video,Animation,Audio,Voice,Document,Map}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Item{pub file:File,pub kind:Kind,pub width:i32,pub height:i32,pub name:String,pub can_delete:bool,pub can_download:bool}
fn dimension(v:&Value)->i32{v.as_i64().unwrap_or(0).clamp(0,32768)as i32}
fn label(v:&Value,default:&str)->String{
    let s=v.as_str().unwrap_or("").trim();
    if s.is_empty(){default.into()}else{s.chars().filter(|c|!c.is_control()).take(160).collect()}
}
pub fn file_item(raw:&Value,kind:Kind,width:i32,height:i32,name:String)->Option<Item>{
    let f=File::parse(raw)?;
    let cap=if matches!(kind,Kind::Photo|Kind::Map){MAX_PHOTO_BYTES}else{MAX_VIEW_BYTES};
    if f.size>cap||f.id<=0||f.path.len()>8192{return None}
    let can_download=raw["local"]["can_be_downloaded"]==true;
    let can_delete=raw["local"]["can_be_deleted"]==true;
    if f.path.is_empty()&&!can_download&&!f.active{return None}
    Some(Item{file:f,kind,width,height,name,can_delete,can_download})
}
pub fn photo(v:&Value,kind:Kind)->Option<Item>{
    v["sizes"].as_array()?.iter().take(100).filter_map(|s|{
        let (w,h)=(dimension(&s["width"]),dimension(&s["height"]));
        if w==0||h==0{return None}
        let item=file_item(&s["photo"],kind,w,h,"Фото".into())?;
        let crop=matches!(s["type"].as_str(),Some("a"|"b"|"c"|"d"));
        Some((item,(!crop,w as i64*h as i64)))
    }).max_by_key(|(_,rank)|*rank).map(|(item,_)|item)
}
pub fn article(v:&Value)->Option<Item>{
    let (kind,data,field,default)=match v["@type"].as_str()?{
        "pageBlockPhoto"=>return photo(&v["photo"],Kind::Photo),
        "pageBlockVideo"=>(Kind::Video,&v["video"],"video","Видео"),
        "pageBlockAnimation"=>(Kind::Animation,&v["animation"],"animation","Анимация"),
        "pageBlockAudio"=>(Kind::Audio,&v["audio"],"audio","Аудиозапись"),
        "pageBlockVoiceNote"=>(Kind::Voice,&v["voice_note"],"voice","Голосовое сообщение"),
        "pageBlockDocument"=>(Kind::Document,&v["document"],"document","Документ"),
        _=>return None
    };
    file_item(&data[field],kind,dimension(&data["width"]),dimension(&data["height"]),label(&data["file_name"],default))
}
pub fn story(v:&Value)->Option<Item>{
    match v["@type"].as_str()?{
        "storyContentPhoto"=>photo(&v["photo"],Kind::Photo),
        "storyContentVideo"=>{
            // Prefer the server-supplied H.264 alternative for native Windows
            // playback; otherwise retain the real primary video.
            let alternative=&v["alternative_video"];
            let video=&v["video"];
            let kind=if video["is_animation"]==true{Kind::Animation}else{Kind::Video};
            file_item(&alternative["video"],kind,dimension(&alternative["width"]),dimension(&alternative["height"]),"История".into())
                .or_else(||file_item(&video["video"],kind,dimension(&video["width"]),dimension(&video["height"]),"История".into()))
        }
        _=>None
    }
}
#[cfg(test)]mod tests{
    use super::*;use serde_json::json;
    #[test]fn typed_media_and_story_alternative_only(){
        let f=|id,size|json!({"@type":"file","id":id,"size":size,"local":{"can_be_downloaded":true,"can_be_deleted":true}});
        let video=json!({"@type":"storyContentVideo","video":{"video":f(1,100),"width":720,"height":1280},"alternative_video":{"video":f(2,80),"width":360,"height":640}});
        assert_eq!(story(&video).unwrap().file.id,2);
        assert!(article(&json!({"@type":"pageBlockEmbedded","html":"<script>","video":{"video":f(3,10)}})).is_none());
        let bad=json!({"@type":"pageBlockVideo","video":{"video":f(4,MAX_VIEW_BYTES+1)}});assert!(article(&bad).is_none());
        let audio=json!({"@type":"pageBlockVoiceNote","voice_note":{"voice":f(5,20)}});assert_eq!(article(&audio).unwrap().kind,Kind::Voice);
    }
}
