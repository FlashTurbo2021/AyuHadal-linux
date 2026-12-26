//! Text, quote and send contracts shared by native UI and host tests.
use serde_json::{json,Value};
use unicode_segmentation::UnicodeSegmentation;
use std::ops::Range;
pub const EDITOR_LIMIT:usize=65_536;
pub const OPTIONS: [&str;8] = [
    "message_text_length_max", "message_caption_length_max", "message_reply_quote_length_max",
    "rich_message_text_length_max", "rich_message_block_count_max", "rich_message_depth_max",
    "rich_message_table_column_count_max", "rich_message_media_count_max",
];
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Limits {
    pub text:usize, pub caption:usize, pub quote:usize,
    pub article:usize, pub blocks:usize, pub depth:usize, pub columns:usize, pub media:usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {text:4096,caption:1024,quote:1024,article:32768,blocks:500,depth:16,columns:20,media:50}
    }
}
impl Limits{
    pub fn update(&mut self,name:&str,v:&Value)->bool{
        if v["@type"]!="optionValueInteger"{return false}
        let Some(n)=num(&v["value"]).and_then(|n|usize::try_from(n).ok()).filter(|n|*n>0)else{return false};
        // Explicit local input cap; don't claim a higher size than this UI can retain.
        let n=n.min(EDITOR_LIMIT);
        match name {
            "message_text_length_max"=>self.text=n,
            "message_caption_length_max"=>self.caption=n,
            "message_reply_quote_length_max"=>self.quote=n,
            "rich_message_text_length_max"=>self.article=n,
            "rich_message_block_count_max"=>self.blocks=n.min(512),
            "rich_message_depth_max"=>self.depth=n.min(20),
            "rich_message_table_column_count_max"=>self.columns=n.min(24),
            "rich_message_media_count_max"=>self.media=n.min(50),
            _=>return false
        }
        true
    }
}
pub fn num(v:&Value)->Option<i64>{v.as_i64().or_else(||v.as_str()?.parse().ok())}
/// Exact server-supplied topic, not the signed local navigation key. A
/// discussion root may have no topic_id of its own.
/// TDLib MessageId scheduled server marker is 0b100 (low three bits).
/// Never cancel a temporary/ordinary ID which could resolve to a sent message.
pub fn scheduled_server_id(id:i64)->bool{id>0&&id&7==4}
pub fn cancellable_scheduled(id:i64,state:&Value,now:i64)->bool{
    scheduled_server_id(id)&&match state["@type"].as_str(){
        Some("messageSchedulingStateSendAtDate")=>num(&state["send_date"]).is_some_and(|ts|ts>now+5),
        Some("messageSchedulingStateSendWhenOnline"|"messageSchedulingStateSendWhenVideoProcessed")=>true,
        _=>false
    }
}
/// A queued server event may overtake the properties result while a modal
/// dialog pumps the UI. Invalidate the current list/operation on any observed
/// non-cache mutation of a scheduled server ID in this chat. No attempt is
/// made to translate the old ID to the delivered ordinary message.
pub fn schedule_invalidated(event:&Value,chat:i64)->bool{
    let id=|v:&Value|num(v).is_some_and(scheduled_server_id);
    match event["@type"].as_str(){
        Some("updateDeleteMessages")=>event["from_cache"]==false&&num(&event["chat_id"])==Some(chat)&&event["message_ids"].as_array().is_some_and(|ids|ids.iter().any(id)),
        Some("updateMessageSendSucceeded"|"updateMessageSendFailed")=>num(&event["message"]["chat_id"])==Some(chat)&&id(&event["old_message_id"]),
        Some("updateMessageContent"|"updateMessageEdited")=>num(&event["chat_id"])==Some(chat)&&id(&event["message_id"]),
        _=>false,
    }
}
#[cfg(test)]mod scheduled_mutation_tests{
    use super::*;
    #[test]fn no_late_properties_action_after_observed_scheduled_mutation(){
        assert!(schedule_invalidated(&json!({"@type":"updateMessageSendSucceeded","old_message_id":1028,"message":{"id":2048,"chat_id":7}}),7));
        let deletion=json!({"@type":"updateDeleteMessages","chat_id":7,"from_cache":false,"message_ids":[1028]});
        assert!(schedule_invalidated(&deletion,7));assert!(!schedule_invalidated(&deletion,8));
        assert!(!schedule_invalidated(&json!({"@type":"updateDeleteMessages","chat_id":7,"from_cache":true,"message_ids":[1028]}),7));
        assert!(!schedule_invalidated(&json!({"@type":"updateMessageContent","chat_id":7,"message_id":2048}),7));
        assert!(schedule_invalidated(&json!({"@type":"updateMessageEdited","chat_id":7,"message_id":1028}),7));
    }
}
pub fn in_topic(target:&Value,msg:&Value)->bool{
    if target.is_null(){return true}
    let actual=&msg["topic_id"];
    match target["@type"].as_str(){
        Some("messageTopicForum")=>num(&target["forum_topic_id"]).is_some_and(|id|id>0&&actual["@type"]==target["@type"]&&num(&actual["forum_topic_id"])==Some(id)),
        Some("messageTopicThread")=>num(&target["message_thread_id"]).is_some_and(|id|id>0&&(num(&msg["id"])==Some(id)||(actual["@type"]==target["@type"]&&num(&actual["message_thread_id"])==Some(id)))),
        Some("messageTopicSavedMessages")=>num(&target["saved_messages_topic_id"]).is_some_and(|id|id!=0&&actual["@type"]==target["@type"]&&num(&actual["saved_messages_topic_id"])==Some(id)),
        _=>false,
    }
}
/// Pick newest valid scoped candidate at or before the requested timestamp.
pub fn dated_candidate<'a>(rows:&'a [Value],chat:i64,target:&Value,when:i64)->Option<&'a Value>{
    rows.iter().filter(|m|m["@type"]=="message"&&num(&m["chat_id"])==Some(chat)&&num(&m["id"]).is_some_and(|id|id>0)&&num(&m["date"]).is_some_and(|d|d>0&&d<=when)&&in_topic(target,m))
        .max_by_key(|m|(num(&m["date"]),num(&m["id"])))
}
fn entity_range(e:&Value)->Option<Range<usize>>{
    let a=usize::try_from(num(&e["offset"])?).ok()?;
    let b=a.checked_add(usize::try_from(num(&e["length"])?).ok()?)?;
    (b>a).then_some(a..b)
}
pub fn overlaps(a:&Range<usize>,b:&Range<usize>)->bool{a.start<b.end&&a.end>b.start}
fn splittable(kind:&str)->bool{
    matches!(kind,"textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough"|"textEntityTypeSpoiler"|"textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote"|"textEntityTypeCode"|"textEntityTypePre"|"textEntityTypePreCode")
}
/// UTF-16 to UTF-8 conversion never rounds into a surrogate.
fn byte_at(text:&str,pos:usize)->Option<usize>{
    let mut at=0;
    for (byte,c) in text.char_indices(){
        if at==pos{return Some(byte)}
        at+=c.len_utf16();
        if at>pos{return None}
    }
    (at==pos).then_some(text.len())
}
pub fn source_text(fmt:&Value)->&str{fmt["text"].as_str().unwrap_or_default()}
/// Slice formatted text in UTF-16. Splittable styles are clipped; semantic
/// objects (dates, custom emojis, text URLs) may not be cut in half.
pub fn slice(fmt:&Value,start:usize,end:usize)->Result<Value,String>{
    let text=source_text(fmt);
    let from=byte_at(text,start).ok_or("Недопустимое начало выделения.")?;
    let to=byte_at(text,end).ok_or("Недопустимый конец выделения.")?;
    if to<=from{return Err("Пустая часть сообщения.".into())}
    let mut entities=Vec::new();
    for e in fmt["entities"].as_array().into_iter().flatten(){
        let Some(r)=entity_range(e)else{continue};
        if !overlaps(&r,&(start..end)){continue}
        let a=r.start.max(start);let b=r.end.min(end);
        if (a!=r.start||b!=r.end)&&!splittable(e["type"]["@type"].as_str().unwrap_or("")){
            return Err("Сущность форматирования пересекает границу части.".into());
        }
        let mut item=e.clone();item["offset"]=json!(a-start);item["length"]=json!(b-a);entities.push(item);
    }
    let mut out=fmt.clone();
    out["text"]=json!(&text[from..to]);out["entities"]=json!(entities);
    if start!=0{out.as_object_mut().map(|o|o.remove("reply_quote"));}
    Ok(out)
}
#[derive(Clone,Debug)]
pub struct Chunk{pub start:usize,pub end:usize,pub format:Value}
/// Preferred cuts at whitespace, then grapheme boundaries, never inside a
/// non-splittable entity. Preserve exact Unicode and whitespace in every part.
pub fn split(fmt:&Value,first:usize,rest:usize)->Result<Vec<Chunk>,String>{
    let text=source_text(fmt);
    if text.is_empty(){return Ok(Vec::new())}
    if first==0||rest==0{return Err("Лимит Telegram недоступен.".into())}
    let mut at=0;
    let boundaries=text.graphemes(true).map(|g|{at+=g.encode_utf16().count();(at,g.chars().all(char::is_whitespace))}).collect::<Vec<_>>();
    let total=at;
    let atomic=fmt["entities"].as_array().into_iter().flatten().filter(|e|!splittable(e["type"]["@type"].as_str().unwrap_or(""))).filter_map(entity_range).collect::<Vec<_>>();
    let safe=|pos:usize|!atomic.iter().any(|r|r.start<pos&&pos<r.end);
    let mut out=Vec::new();let mut start=0;
    while start<total {
        let cap=start.saturating_add(if out.is_empty(){first}else{rest}).min(total);
        let mut last=None;let mut preferred=None;
        for &(end,space) in boundaries.iter().skip_while(|(end,_)|*end<=start).take_while(|(end,_)|*end<=cap){
            if safe(end) {last=Some(end);if space&&end>=start+(cap-start)/2{preferred=Some(end);}}
        }
        let end=if cap==total&&safe(total){total}else{preferred.or(last).ok_or("Одна сущность или символ длиннее лимита. Отправь текст файлом.")?};
        out.push(Chunk{start,end,format:slice(fmt,start,end)?});start=end;
        if out.len()>128{return Err("Слишком много частей; отправь текст файлом.".into())}
    }
    // TDLib rejects an empty/blank message. An isolated whitespace segment
    // can't be sent unchanged, therefore only offer file for this rare case.
    if out.iter().any(|part|source_text(&part.format).trim().is_empty()){return Err("Пробельная часть не может быть отдельным сообщением. Отправь текст файлом.".into())}
    Ok(out)
}
pub fn quote(fmt:&Value,start:usize,end:usize,limit:usize)->Result<Value,String>{
    if end<=start||end-start>limit{return Err(format!("Выдели фрагмент до {limit} единиц UTF-16."))}
    let mut at=0;let mut boundary=vec![0];
    for g in source_text(fmt).graphemes(true){at+=g.encode_utf16().count();boundary.push(at);}
    if !boundary.contains(&start)||!boundary.contains(&end){return Err("Выбери целые символы и эмодзи.".into())}
    if crate::rich_semantics::spoiler_ranges(source_text(fmt),fmt).iter().any(|r|overlaps(r,&(start..end))){
        return Err("Нельзя цитировать скрытый спойлер.".into())
    }
    let mut allowed=fmt.clone();
    allowed["entities"].as_array_mut().expect("formattedText").retain(|e|matches!(e["type"]["@type"].as_str().unwrap_or(""),
        "textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough"|"textEntityTypeSpoiler"|"textEntityTypeCustomEmoji"|"textEntityTypeDateTime"));
    let part=slice(&allowed,start,end)?;
    Ok(json!({"@type":"inputTextQuote","text":{"@type":"formattedText","text":part["text"],"entities":part["entities"]},"rich_texts":[],"position":start}))
}
/// Native read-only EDIT normalizes every newline to CRLF. Convert its
/// selected offsets back to the original UTF-16 stream without guessing.
pub fn edit_offset(text:&str,display_offset:usize)->Option<usize>{
    let mut raw=0;let mut display=0;let mut chars=text.chars().peekable();
    while let Some(c)=chars.next(){
        if display==display_offset{return Some(raw)}
        if c=='\r'||c=='\n'{
            let n=if c=='\r'&&chars.peek()==Some(&'\n'){chars.next();2}else{1};
            if display+2>display_offset{return None}
            raw+=n;display+=2;
        }else{
            let n=c.len_utf16();
            if display+n>display_offset{return None}
            raw+=n;display+=n;
        }
    }
    (display==display_offset).then_some(raw)
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum SendMode{#[default]Normal,Silent,At(i32)}
impl SendMode{
    /// Null denotes an ordinary draft without a pending mode choice.
    pub fn packet(self) -> Value {
        match self { Self::Normal => Value::Null, Self::Silent => json!("silent"), Self::At(t) => json!(t) }
    }
    pub fn restore(v: &Value) -> Option<Self> {
        if v == "silent" { return Some(Self::Silent); }
        v.as_i64().and_then(|t| i32::try_from(t).ok()).map(Self::At)
    }
    pub fn valid_at(self,now:i64)->bool{
        match self{Self::At(t)=>i64::from(t)>now&&i64::from(t)<=now.saturating_add(367*86_400),_=>true}
    }
    pub fn apply(self,request:&mut Value){
        if request["options"].is_null(){request["options"]=json!({"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0});}
        if self==Self::Silent{request["options"]["disable_notification"]=json!(true);}
        if let Self::At(t)=self{request["options"]["scheduling_state"]=json!({"@type":"messageSchedulingStateSendAtDate","send_date":t,"repeat_period":0});}
    }
}
#[derive(Clone,Debug,PartialEq,Eq,Default)]
pub enum ForwardOrigin{
    #[default]None,User(i64),Hidden(String),Chat(i64,String),Channel(i64,i64,String),Unknown,
}
impl ForwardOrigin{
    pub fn parse(v:&Value)->Self{
        if v.is_null(){return Self::None}
        let src=&v["origin"];
        let name=|field:&str|src[field].as_str().unwrap_or_default().trim().chars().filter(|c|!c.is_control()).take(128).collect::<String>();
        match src["@type"].as_str(){
            Some("messageOriginUser")=>num(&src["sender_user_id"]).filter(|id|*id>0).map(Self::User).unwrap_or(Self::Unknown),
            Some("messageOriginHiddenUser")=>Self::Hidden(name("sender_name")),
            Some("messageOriginChat")=>num(&src["sender_chat_id"]).filter(|id|*id!=0).map(|id|Self::Chat(id,name("author_signature"))).unwrap_or(Self::Unknown),
            Some("messageOriginChannel")=>num(&src["chat_id"]).filter(|id|*id!=0).map(|id|Self::Channel(id,num(&src["message_id"]).unwrap_or(0),name("author_signature"))).unwrap_or(Self::Unknown),
            _=>Self::Unknown,
        }
    }
}
/// Preserve a recurring scheduled message's server repeat period when moving it.
/// The backend requires null to edit a video-processing state (send now).
pub fn reschedule_state(old:&Value,when:Option<i32>,now:i64)->Option<Value>{
    if !matches!(old["@type"].as_str(),Some("messageSchedulingStateSendAtDate"|"messageSchedulingStateSendWhenOnline"|"messageSchedulingStateSendWhenVideoProcessed")){return None}
    let Some(when)=when else{return Some(Value::Null)};
    if i64::from(when)<=now+5||old["@type"]=="messageSchedulingStateSendWhenVideoProcessed"{return None}
    let repeat=if old["@type"]=="messageSchedulingStateSendAtDate"{num(&old["repeat_period"]).unwrap_or(0).clamp(0,i32::MAX as i64)}else{0};
    Some(serde_json::json!({"@type":"messageSchedulingStateSendAtDate","send_date":when,"repeat_period":repeat}))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn limits_follow_options_and_remain_bounded(){
        let mut l=Limits::default();
        assert!(l.update(OPTIONS[1],&json!({"@type":"optionValueInteger","value":"2048"})));
        assert_eq!(l.caption,2048);
        assert!(l.update(OPTIONS[0],&json!({"@type":"optionValueInteger","value":999999})));
        assert_eq!(l.text,EDITOR_LIMIT);
        assert!(!l.update(OPTIONS[0],&json!({"@type":"optionValueInteger","value":0})));
    }
    #[test]fn split_preserves_text_entities_and_atomic_clusters(){
        let s="😀 bold wrap ❤️ end link";
        let f=json!({"text":s,"entities":[{"offset":3,"length":9,"type":{"@type":"textEntityTypeBold"}},{"offset":20,"length":4,"type":{"@type":"textEntityTypeTextUrl","url":"https://example.test"}}]});
        let chunks=split(&f,8,8).unwrap();
        assert_eq!(chunks.iter().map(|c|source_text(&c.format)).collect::<String>(),s);
        assert!(chunks.iter().all(|c|source_text(&c.format).encode_utf16().count()<=8));
        assert_eq!(chunks.iter().filter(|c|c.format["entities"].as_array().unwrap().iter().any(|e|e["type"]["@type"]=="textEntityTypeTextUrl")).count(),1);
    }
    #[test]fn exact_quote_offset_and_allowed_entities(){
        let f=json!({"text":"👋 quote end","entities":[{"offset":3,"length":5,"type":{"@type":"textEntityTypeBold"}},{"offset":3,"length":5,"type":{"@type":"textEntityTypeTextUrl","url":"https://example.test"}}]});
        let q=quote(&f,3,8,10).unwrap();
        assert_eq!(q["position"],3);assert_eq!(q["text"]["text"],"quote");
        assert_eq!(q["text"]["entities"].as_array().unwrap().len(),1);
        assert!(quote(&f,1,8,10).is_err());
        let mut hidden=f.clone();hidden["entities"][0]["type"]["@type"]=json!("textEntityTypeSpoiler");
        assert!(quote(&hidden,3,8,10).is_err());
    }
    #[test]fn scheduling_and_hidden_origin_are_explicit(){
        let mut req=json!({"options":{"allow_paid_broadcast":false,"paid_message_star_count":0}});
        SendMode::At(123).apply(&mut req);
        assert_eq!(req["options"]["scheduling_state"]["repeat_period"],0);
        assert_eq!(req["options"]["scheduling_state"]["send_date"],123);
        assert!(!SendMode::At(123).valid_at(123));
        assert_eq!(ForwardOrigin::parse(&json!({"origin":{"@type":"messageOriginHiddenUser","sender_name":"Hidden"},"source":{"chat_id":123}})),ForwardOrigin::Hidden("Hidden".into()));
    }
    #[test]fn native_edit_offsets_map_crlf_emoji_without_guessing(){
        let text="а\n👩‍💻б";
        assert_eq!(edit_offset(text,0),Some(0));assert_eq!(edit_offset(text,2),None);
        assert_eq!(edit_offset(text,3),Some(2));
        let end=text.encode_utf16().count()+1;
        assert_eq!(edit_offset(text,end),Some(end-1));
        let f=json!({"text":text,"entities":[]});
        assert!(quote(&f,2,4,20).is_err());
        assert_eq!(quote(&f,2,7,20).unwrap()["text"]["text"],"👩‍💻");
    }
}

#[cfg(test)]
mod scope_tests{
    use super::*;
    #[test]fn scopes_keep_real_int53_ids_not_local_keys(){
        let thread=json!({"@type":"messageTopicThread","message_thread_id":4567890123456i64});
        let saved=json!({"@type":"messageTopicSavedMessages","saved_messages_topic_id":"4567890123457"});
        let forum=json!({"@type":"messageTopicForum","forum_topic_id":12});
        let row=|id,target|json!({"@type":"message","id":id,"chat_id":3,"date":100,"topic_id":target});
        assert!(in_topic(&thread,&row(1,thread.clone())));
        assert!(in_topic(&thread,&row(4567890123456i64,Value::Null)));
        assert!(!in_topic(&thread,&row(2,Value::Null)));
        assert!(!in_topic(&thread,&row(2,saved.clone())));
        assert!(in_topic(&saved,&row(3,json!({"@type":"messageTopicSavedMessages","saved_messages_topic_id":4567890123457i64}))));
        assert!(!in_topic(&saved,&row(4567890123457i64,Value::Null)));
        assert!(in_topic(&forum,&row(4,forum.clone())));
        assert!(!in_topic(&forum,&row(4,thread.clone())));
        assert!(in_topic(&Value::Null,&row(4,thread)));
    }
    #[test]fn dated_seek_ignores_wrong_scope_chat_and_future_rows(){
        let target=json!({"@type":"messageTopicForum","forum_topic_id":3});
        let rows=vec![
          json!({"@type":"message","id":22,"chat_id":1,"date":250,"topic_id":target}),
          json!({"@type":"message","id":19,"chat_id":2,"date":149,"topic_id":target}),
          json!({"@type":"message","id":20,"chat_id":1,"date":149,"topic_id":{"@type":"messageTopicForum","forum_topic_id":4}}),
          json!({"@type":"message","id":11,"chat_id":1,"date":125,"topic_id":target}),
          json!({"@type":"message","id":8,"chat_id":1,"date":100,"topic_id":target}),
        ];
        assert_eq!(dated_candidate(&rows,1,&target,150).unwrap()["id"],11);
        assert!(dated_candidate(&rows,1,&target,90).is_none());
    }
}

#[cfg(test)] mod schedule_edit_tests{use super::*;#[test]fn move_recurring_and_send_now(){let old=serde_json::json!({"@type":"messageSchedulingStateSendAtDate","send_date":200,"repeat_period":86400});assert_eq!(reschedule_state(&old,Some(300),100).unwrap()["repeat_period"],86400);assert_eq!(reschedule_state(&old,None,100),Some(Value::Null));assert!(reschedule_state(&old,Some(100),100).is_none());let video=serde_json::json!({"@type":"messageSchedulingStateSendWhenVideoProcessed"});assert!(reschedule_state(&video,Some(300),100).is_none());assert_eq!(reschedule_state(&video,None,100),Some(Value::Null));}}
#[test]fn cancellation_never_targets_ordinary_or_local_message_id(){
    let online=json!({"@type":"messageSchedulingStateSendWhenOnline"});assert!(cancellable_scheduled(1028,&online,1234));assert!(!cancellable_scheduled(1024,&online,1234));assert!(!cancellable_scheduled(-4,&online,1234));assert!(!cancellable_scheduled(1029,&online,1234));
    let date=json!({"@type":"messageSchedulingStateSendAtDate","send_date":1240});assert!(cancellable_scheduled(1028,&date,1234));assert!(!cancellable_scheduled(1028,&date,1235));
    assert!(cancellable_scheduled(1028,&json!({"@type":"messageSchedulingStateSendWhenVideoProcessed"}),1234));
}
