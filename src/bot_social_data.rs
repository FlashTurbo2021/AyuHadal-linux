//! Bounded, pure Telegram message interaction data. All identifiers come from
//! the current TDLib response; local state never invents votes or dice results.
use serde_json::{json, Value};
use unicode_segmentation::UnicodeSegmentation;

pub fn number(v:&Value)->i64 {v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn tag(v:&Value)->&str{v["@type"].as_str().unwrap_or_default()}
pub fn text(v:&Value)->&str{v.as_str().unwrap_or_default()}
pub fn bounded(s:&str,n:usize)->String{s.chars().take(n).collect()}
pub fn plain(s:&str)->Value{json!({"@type":"formattedText","text":s,"entities":[]})}
pub fn safe_url(url:&str)->bool{
    let Some(rest)=url.strip_prefix("https://").or_else(||url.strip_prefix("http://")) else{return false};
    let authority=rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && !authority.contains('@') && !url.chars().any(|c|c.is_control()||c.is_whitespace()||c=='\\')
        && url.len()<=8192
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Button {pub row:usize,pub col:usize,pub label:String,pub kind:Value}
pub fn buttons(markup:&Value,inline:bool)->Vec<Vec<Button>>{
    if tag(markup)!=if inline{"replyMarkupInlineKeyboard"}else{"replyMarkupShowKeyboard"}{return vec![]}
    markup["rows"].as_array().into_iter().flatten().take(100).enumerate().filter_map(|(r,row)|{
        let cells=row.as_array()?.iter().take(32).enumerate().filter_map(|(c,button)|{
            let label=text(&button["text"]).to_owned();
            (!label.is_empty()&&label.encode_utf16().count()<=4096).then(||Button{row:r,col:c,label,kind:button["type"].clone()})
        }).collect::<Vec<_>>();
        (!cells.is_empty()).then_some(cells)
    }).collect()
}
pub fn button(markup:&Value,inline:bool,row:usize,col:usize)->Option<Button>{
    buttons(markup,inline).into_iter().flatten().find(|b|b.row==row&&b.col==col)
}
pub fn callback(chat:i64,id:i64,kind:&Value)->Option<Value>{
    let data=kind["data"].as_str()?;
    if tag(kind)!="inlineKeyboardButtonTypeCallback"||chat==0||id<=0||data.len()>4096{return None}
    Some(json!({"@type":"getCallbackQueryAnswer","chat_id":chat,"message_id":id,
        "payload":{"@type":"callbackQueryPayloadData","data":data},"@extra":{"op":"bot_callback","chat":chat,"id":id}}))
}
pub fn callback_password(chat:i64,id:i64,kind:&Value,password:&str)->Option<Value>{
    if tag(kind)!="inlineKeyboardButtonTypeCallbackWithPassword"||password.is_empty()||chat==0||id<=0{return None}
    let data=kind["data"].as_str()?;
    Some(json!({"@type":"getCallbackQueryAnswer","chat_id":chat,"message_id":id,
        "payload":{"@type":"callbackQueryPayloadDataWithPassword","data":data,"password":password},"@extra":{"op":"bot_callback","chat":chat,"id":id}}))
}
pub fn disabled(button:&Button)->bool{
    matches!(tag(&button.kind),"inlineKeyboardButtonTypeDisabled"|"inlineKeyboardButtonTypeBuy"|
        "keyboardButtonTypeRequestManagedBot"|"")
}
pub fn options(v:&Value)->Vec<&Value>{v["options"].as_array().into_iter().flatten().take(100).collect()}
pub fn order(poll:&Value)->Vec<usize>{
    let n=options(poll).len();
    let mut ids=Vec::new();
    if let Some(items)=poll["option_order"].as_array(){
        for o in items{let i=number(o);if i>=0&&(i as usize)<n&&!ids.contains(&(i as usize)){ids.push(i as usize);}}
    }
    for i in 0..n{if !ids.contains(&i){ids.push(i);}}
    ids
}
pub fn chosen(poll:&Value)->Vec<i32>{options(poll).iter().enumerate().filter_map(|(i,o)|(o["is_chosen"]==true).then_some(i as i32)).collect()}
pub fn stable_choices(poll:&Value,indices:&[i32])->std::collections::BTreeSet<String>{
    indices.iter().filter_map(|i|usize::try_from(*i).ok().and_then(|i|options(poll).get(i).map(|v|text(&v["id"]).to_owned()))).filter(|id|!id.is_empty()).collect()
}
pub fn stable_indices(poll:&Value,ids:&std::collections::BTreeSet<String>)->Option<Vec<i32>>{
    let mut seen=std::collections::BTreeSet::new();let mut out=vec![];
    for (i,o) in options(poll).iter().enumerate(){let id=text(&o["id"]);if id.is_empty()||!seen.insert(id){return None}if ids.contains(id){out.push(i as i32);}}
    (out.len()==ids.len()).then_some(out)
}
pub fn can_vote(poll:&Value)->bool{
    !poll["is_closed"].as_bool().unwrap_or(true)&&poll["vote_restriction_reason"].is_null()
    &&!options(poll).iter().any(|o|o["is_being_chosen"]==true)
    &&(chosen(poll).is_empty()||poll["allows_revoting"]==true)
}
pub fn poll_snapshot(v:&Value)->Option<Value>{
    if tag(v)!="poll"||number(&v["id"])==0||options(v).len()<2{return None}
    Some(v.clone())
}
pub fn vote(chat:i64,id:i64,poll:&Value,mut ids:Vec<i32>)->Option<Value>{
    ids.sort_unstable();ids.dedup();
    if chat==0||id<=0||!can_vote(poll)||ids.iter().any(|i|*i<0||*i as usize>=options(poll).len())
        ||(ids.len()>1&&poll["allows_multiple_answers"]!=true)
        ||(ids.is_empty()&&(chosen(poll).is_empty()||poll["allows_revoting"]!=true||tag(&poll["type"])=="pollTypeQuiz")){return None}
    Some(json!({"@type":"setPollAnswer","chat_id":chat,"message_id":id,"option_ids":ids,
        "@extra":{"op":"bot_poll_vote","chat":chat,"id":id}}))
}
pub fn poll_content(question:&str,options:&[String],anonymous:bool,multi:bool,quiz:Option<usize>)->Option<Value>{
    let question=question.trim();
    if question.is_empty()||question.encode_utf16().count()>300||!(2..=10).contains(&options.len())
        ||options.iter().any(|s|s.trim().is_empty()||s.encode_utf16().count()>100)
        ||quiz.is_some_and(|i|i>=options.len())||quiz.is_some()&&multi{return None}
    let mut distinct=std::collections::BTreeSet::new();
    if options.iter().any(|s|!distinct.insert(s.trim())){return None}
    let typ=if let Some(i)=quiz{json!({"@type":"inputPollTypeQuiz","correct_option_ids":[i],
        "explanation":plain(""),"explanation_media":null})}else{json!({"@type":"inputPollTypeRegular","allow_adding_options":false})};
    Some(json!({"@type":"inputMessagePoll","question":plain(question),"options":options.iter().map(|s|json!({
        "@type":"inputPollOption","text":plain(s.trim()),"media":null})).collect::<Vec<_>>(),
        "description":plain(""),"media":null,"is_anonymous":anonymous,"allows_multiple_answers":multi,
        "allows_revoting":quiz.is_none(),"members_only":false,"country_codes":[],"shuffle_options":false,
        "hide_results_until_closes":false,"type":typ,"open_period":0,"close_date":0,"is_closed":false}))
}
pub fn inline_input(s:&str)->Option<(String,String)>{
    let s=s.trim_start().strip_prefix('@')?;
    let (name,query)=s.split_once(char::is_whitespace)?;
    if !(3..=32).contains(&name.len())||!name.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_')||query.encode_utf16().count()>256{return None}
    Some((name.to_owned(),query.trim().to_owned()))
}
pub fn inline_request(bot:i64,chat:i64,query:&str,offset:&str,token:u64)->Value{
    json!({"@type":"getInlineQueryResults","bot_user_id":bot,"chat_id":chat,"user_location":null,
        "query":query,"offset":offset,"@extra":{"op":"bot_inline_results","chat":chat,"token":token}})
}
pub fn inline_result_label(v:&Value)->Option<String>{
    let kind=match tag(v){"inlineQueryResultArticle"=>"Статья","inlineQueryResultPhoto"=>"Фото",
        "inlineQueryResultAnimation"=>"GIF","inlineQueryResultSticker"=>"Стикер","inlineQueryResultVideo"=>"Видео",
        "inlineQueryResultDocument"=>"Документ","inlineQueryResultAudio"=>"Аудио","inlineQueryResultVoiceNote"=>"Голосовое",
        "inlineQueryResultContact"=>"Контакт","inlineQueryResultLocation"=>"Геопозиция","inlineQueryResultVenue"=>"Место",
        _=>return None};
    if text(&v["id"]).is_empty(){return None}
    let title=bounded(text(&v["title"]),100);
    let desc=bounded(text(&v["description"]),100);
    Some(if title.is_empty()&&desc.is_empty(){kind.into()}else{format!("{kind} · {title} {} ",desc).trim().to_owned()})
}
/// Thumbnail objects always come from TDLib's file model, never URL fetching.
/// Prefer a full-frame low-resolution photo variant instead of an original.
pub fn inline_thumbnail(v:&Value)->Option<&Value>{
    let file=match tag(v){
        "inlineQueryResultAnimation"=>&v["animation"]["thumbnail"]["file"],
        "inlineQueryResultPhoto"=>v["photo"]["sizes"].as_array()?.iter().filter(|x|{
            let f=&x["photo"];number(&f["id"])>0 && number(&f["size"]).max(number(&f["expected_size"]))<=2*1024*1024
        }).min_by_key(|x|(matches!(text(&x["type"]),"a"|"b"|"c"|"d"), number(&x["width"]).max(number(&x["height"])).abs_diff(280))).map(|x|&x["photo"])?,
        _=>return None,
    };
    (number(&file["id"])>0&&number(&file["size"]).max(number(&file["expected_size"]))<=2*1024*1024).then_some(file)
}
pub fn inline_visual(v:&Value)->bool{matches!(tag(v),"inlineQueryResultPhoto"|"inlineQueryResultAnimation")}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineHeader{Start{label:String,parameter:String},WebApp{label:String,url:String}}
pub fn inline_header(v:&Value)->Option<InlineHeader>{
    if tag(v)!="inlineQueryResultsButton"{return None}
    let label=text(&v["text"]);
    if label.is_empty() || label.chars().count()>128 || label.chars().any(|c|c.is_control()){return None}
    let kind=&v["type"];
    match tag(kind){
        "inlineQueryResultsButtonTypeStartBot"=>{
            let parameter=kind["parameter"].as_str()?;
            if parameter.len()>64||!parameter.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-')){return None}
            Some(InlineHeader::Start{label:label.into(),parameter:parameter.into()})
        },
        "inlineQueryResultsButtonTypeWebApp"=>{
            let url=text(&kind["url"]);
            (url.starts_with("https://")&&safe_url(url)).then(||InlineHeader::WebApp{label:label.into(),url:url.into()})
        },_=>None
    }
}
/// Pinned TDLib 1.8.72 uses webAppUrl inside webAppInfo/mainWebApp
/// and as the direct getWebAppUrl/getWebAppLinkUrl response. A legacy string
/// is also understood; unrelated response types never become browser sources.
pub fn web_app_url(v:&Value)->Option<&str>{
    let url=match tag(v){"webAppInfo"|"mainWebApp"=>if tag(&v["url"])=="webAppUrl"{v["url"]["url"].as_str()?}else{v["url"].as_str()?},
        "webAppUrl"|"httpUrl"=>v["url"].as_str()?,_=>return None};
    (url.starts_with("https://")&&safe_url(url)).then_some(url)
}
pub fn safe_telegram_link(url:&str)->bool{
    if url.len()>4096||url.chars().any(|c|c.is_control()||c.is_whitespace()||matches!(c,'\\'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')){return false}
    url.starts_with("https://t.me/")||url.starts_with("https://telegram.me/")||url.starts_with("http://t.me/")||url.starts_with("http://telegram.me/")||url.starts_with("tg://")
}
/// A possible Mini App link, verified later by getInternalLinkType. tg://
/// resolve supports both startapp and startattach attachment menus, or appname.
pub fn mini_link_candidate(url:&str)->bool{
    if !safe_telegram_link(url){return false}
    let marked=|query:&str|query.split('#').next().unwrap_or("").split('&').any(|p|matches!(p.split('=').next(),Some("startapp"|"startattach"|"attach"|"appname")));
    if let Some(query)=url.strip_prefix("tg://resolve?"){return marked(query)}
    let Some(rest)=url.strip_prefix("https://t.me/").or_else(||url.strip_prefix("https://telegram.me/")).or_else(||url.strip_prefix("http://t.me/")).or_else(||url.strip_prefix("http://telegram.me/"))else{return false};
    let (path,query)=rest.split_once('?').unwrap_or((rest,""));let path=path.split('#').next().unwrap_or("");
    let mut parts=path.split('/');let first=parts.next().unwrap_or("");let second=parts.next();
    let name=|s:&str|!s.is_empty()&&s.len()<=64&&s.as_bytes()[0].is_ascii_alphabetic()&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_');
    if !name(first)||parts.next().is_some(){return false}
    marked(query)||second.is_some_and(|s|name(s)&&!matches!(first,"addstickers"|"addemoji"|"addlist"|"share"|"joinchat"|"c"|"s"|"proxy"|"socks"|"addtheme"|"invoice"|"boost"|"bg"|"setlanguage"))
}
#[derive(Clone,Debug)]
pub struct MiniSwitch{pub query:String,pub types:Vec<String>}
pub fn mini_switch(v:&Value)->Option<MiniSwitch>{
    let query=v["query"].as_str()?;
    if query.encode_utf16().count()>256||query.chars().any(|c|c.is_control()){return None}
    let raw=v["chat_types"].as_array()?;if raw.len()>4{return None}
    let mut types=Vec::new();for item in raw{let t=item.as_str()?;if !matches!(t,"users"|"bots"|"groups"|"channels")||types.iter().any(|x|x==t){return None}types.push(t.to_owned())}
    Some(MiniSwitch{query:query.to_owned(),types})
}
pub fn mini_tg_url(v:&Value)->Option<String>{
    let path=v["path_full"].as_str()?;if !path.starts_with('/')||path.starts_with("//")||path.contains('\\'){return None}
    let url=format!("https://t.me{path}");safe_telegram_link(&url).then_some(url)
}
/// Each visible result retains the query ID of the exact page that produced
/// it. TDLib is allowed to return a new query ID for a subsequent offset.
#[derive(Clone,Debug)]
pub struct InlineItem{pub query:i64,pub id:String,pub label:String,pub url:String,pub visual:bool,pub thumbnail:Option<Value>}
#[derive(Default)]
pub struct InlinePages{
    pub items:Vec<InlineItem>,pub header:Option<InlineHeader>,pub next:Option<String>,pub pending:Option<(u64,String)>,
    pub status:Option<String>,pub revision:u64,seen_ids:std::collections::BTreeSet<String>,seen_offsets:std::collections::BTreeSet<String>,
}
const INLINE_CAP:usize=3000;
impl InlinePages{
    pub fn first(response:&Value)->Option<Self>{let mut p=Self::default();p.header=inline_header(&response["button"]);if !p.append(response){return None}Some(p)}
    fn append(&mut self,response:&Value)->bool{
        if tag(response)!="inlineQueryResults"{return false}
        let query=number(&response["inline_query_id"]);if query==0{return false}
        let Some(rows)=response["results"].as_array()else{return false};
        for raw in rows{
            if self.items.len()>=INLINE_CAP{break}
            let id=text(&raw["id"]);if id.is_empty()||id.len()>1024||self.seen_ids.contains(id){continue}
            if let Some(label)=inline_result_label(raw){self.seen_ids.insert(id.to_owned());self.items.push(InlineItem{query,id:id.into(),label,url:bounded(text(&raw["url"]),4096),visual:inline_visual(raw),thumbnail:inline_thumbnail(raw).cloned()});}
        }
        let off=text(&response["next_offset"]);self.next=(!off.is_empty()&&off.len()<=1024&&!self.seen_offsets.contains(off)&&self.items.len()<INLINE_CAP).then(||off.into());
        self.status=(self.items.len()>=INLINE_CAP).then(||"Слишком много результатов. Уточни запрос, чтобы продолжить поиск.".into());
        self.revision=self.revision.wrapping_add(1);true
    }
    pub fn begin(&mut self,token:u64)->Option<String>{
        if self.pending.is_some(){return None}let offset=self.next.clone()?;
        self.pending=Some((token,offset.clone()));self.status=None;self.revision=self.revision.wrapping_add(1);Some(offset)
    }
    pub fn complete(&mut self,token:u64,response:Option<&Value>)->bool{
        if !self.pending.as_ref().is_some_and(|(id,_)|*id==token){return false}
        let (_,offset)=self.pending.take().unwrap();
        if let Some(response)=response{self.seen_offsets.insert(offset.clone());if self.append(response){if self.seen_offsets.len()>=200&&self.next.is_some(){self.next=None;self.status=Some("Достигнут лимит страниц. Уточни запрос.".into());}return true}self.seen_offsets.remove(&offset);}
        self.status=Some("Не удалось загрузить продолжение. Нажми, чтобы повторить.".into());self.revision=self.revision.wrapping_add(1);true
    }
}
/// Spatial grid navigation using actual cell geometry, not linear indexes.
pub fn inline_neighbor(rects:&[[i32;4]],current:usize,dx:i32,dy:i32)->Option<usize>{
    let r=*rects.get(current)?;let center=|r:[i32;4]|(r[0]+r[2]/2,r[1]+r[3]/2);let (x,y)=center(r);
    rects.iter().copied().enumerate().filter_map(|(i,q)|{
        if i==current{return None}let (u,v)=center(q);
        if dx!=0{if q[1]!=r[1]||(u-x).signum()!=dx{return None}Some((i,(0,(u-x).abs())))}
        else if dy!=0{if (q[1]-r[1]).signum()!=dy{return None}Some((i,((v-y).abs(),(u-x).abs())))}else{None}
    }).min_by_key(|(_,key)|*key).map(|(i,_)|i)
}
pub fn inline_send(chat:i64,query_id:i64,result_id:&str)->Option<Value>{
    if chat==0||query_id==0||result_id.is_empty()||result_id.len()>1024{return None}
    Some(json!({"@type":"sendInlineQueryResultMessage","chat_id":chat,"query_id":query_id.to_string(),
        "result_id":result_id,"hide_via_bot":false,"options":{"@type":"messageSendOptions",
            "allow_paid_broadcast":false,"paid_message_star_count":0}}))
}
pub fn command_name(s:&str)->bool{
    !s.is_empty()&&s.len()<=32&&s.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'_')
}
pub fn commands(info:&Value)->Vec<(String,String)>{
    if tag(info)!="botInfo"{return vec![]}
    info["commands"].as_array().into_iter().flatten().filter_map(|v|{
        let name=text(&v["command"]);command_name(name).then(||(name.to_owned(),bounded(text(&v["description"]),128)))
    }).take(100).collect()
}
pub fn single_emoji(s:&str)->bool{
    let s=s.trim();
    s.graphemes(true).count()==1&&s.chars().any(|c|matches!(c as u32,0x1f000..=0x1faff|0x2600..=0x27bf|0x2300..=0x23ff|0x2b00..=0x2bff|0x20e3|0x00a9|0x00ae|0x2122))
}
pub fn large_emoji(s:&str,format:&Value)->bool{
    single_emoji(s)&&format["entities"].as_array().is_none_or(|a|a.is_empty())
}
pub fn dice_emoji(s:&str)->bool{
    matches!(s,"🎲"|"🎯"|"🏀"|"⚽"|"🎳"|"🎰")
}
/// Server-selected dice state. Slot-machine pieces are already full-frame
/// layers and are composed in TDLib order; never generate our own result.
pub fn dice_components(state:&Value)->Vec<&Value>{
    match tag(state){
        "diceStickersRegular"=>vec![&state["sticker"]],
        "diceStickersSlotMachine"=>vec![&state["background"],&state["lever"],&state["left_reel"],&state["center_reel"],&state["right_reel"]],
        _=>vec![],
    }
}
pub fn dice_label(value:i64)->String{
    if value>0{format!("Результат: {value}")}else{"Ожидание результата…".into()}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn safe_callback_and_fresh_button(){
        let m=json!({"@type":"replyMarkupInlineKeyboard","rows":[[
            {"text":"Нажать","type":{"@type":"inlineKeyboardButtonTypeCallback","data":"YWJj"}},
            {"text":"Неактивно","type":{"@type":"inlineKeyboardButtonTypeDisabled"}}
        ]]});
        let b=button(&m,true,0,0).unwrap();
        assert_eq!(callback(5,9,&b.kind).unwrap()["payload"]["data"],"YWJj");
        assert!(disabled(&button(&m,true,0,1).unwrap()));
        assert!(button(&m,true,1,0).is_none());
        assert!(button(&m,false,0,0).is_none());
        assert!(!safe_url("javascript:alert(1)"));
        assert!(!safe_url("https://user:pass@example.com"));
        assert!(safe_url("https://example.org/a?b=c"));
    }
    #[test]fn poll_permissions_and_quiz(){
        let mut p=json!({"@type":"poll","id":"22","is_closed":false,"allows_multiple_answers":true,"allows_revoting":true,
            "options":[{"is_chosen":true},{"is_chosen":false}],"type":{"@type":"pollTypeRegular"}});
        assert_eq!(vote(1,2,&p,vec![1,0,1]).unwrap()["option_ids"],json!([0,1]));
        assert!(vote(1,2,&p,vec![]).is_some());
        assert!(vote(1,2,&p,vec![2]).is_none());
        p["is_closed"]=json!(true);assert!(vote(1,2,&p,vec![1]).is_none());
        let opts=["Да".into(),"Нет".into()];
        let c=poll_content("Вопрос",&opts,true,false,Some(0)).unwrap();
        assert_eq!(c["type"]["correct_option_ids"],json!([0]));
        assert!(poll_content("Вопрос",&opts,true,true,Some(0)).is_none());
    }
    #[test]fn inline_null_location_and_never_implicit_paid(){
        assert_eq!(inline_input("@gif кот").unwrap(),("gif".into(),"кот".into()));
        assert!(inline_input("@bad! hello").is_none());
        assert!(inline_request(1,2,"query","",3)["user_location"].is_null());
        let q=inline_send(2,15,"result").unwrap();
        assert_eq!(q["query_id"],"15");assert_eq!(q["options"]["paid_message_star_count"],0);
        assert!(inline_send(2,0,"result").is_none());
    }
    #[test]fn emoji_and_dice_labels(){
        assert!(single_emoji("👨‍👩‍👧‍👦"));assert!(single_emoji("👍🏿"));assert!(single_emoji("🇷🇺"));
        assert!(!single_emoji("a"));assert!(!single_emoji("🎲🎲"));
        assert_eq!(dice_label(6),"Результат: 6");assert!(dice_label(0).contains("Ожидание"));
    }
    #[test]fn preserve_keyboard_text_and_unicode_order(){
        let title="Очень длинная строка".repeat(12);
        let m=json!({"@type":"replyMarkupShowKeyboard","rows":[[
            {"text":title,"type":{"@type":"keyboardButtonTypeText"}},
            {"text":"Контакт","type":{"@type":"keyboardButtonTypeRequestPhoneNumber"}}
        ]]});
        assert_eq!(button(&m,false,0,0).unwrap().label,title);
        let p=json!({"options":[{}, {},{}],"option_order":[2,0,2,100]});
        assert_eq!(order(&p),vec![2,0,1]);
        assert!(dice_emoji("🎰"));assert!(!dice_emoji("😀"));
    }
    #[test]fn command_validation_and_inline_labels(){
        let info=json!({"@type":"botInfo","commands":[{"command":"start","description":"Начать"},
            {"command":"evil command","description":"bad"},{"command":"settings_1","description":"Настройки"}]});
        assert_eq!(commands(&info).len(),2);
        let result=json!({"@type":"inlineQueryResultArticle","id":"opaque","title":"Статья","description":"Описание"});
        assert!(inline_result_label(&result).unwrap().contains("Описание"));
        let wrong=json!({"@type":"inlineQueryResultArticle","id":""});
        assert!(inline_result_label(&wrong).is_none());
    }

    #[test]fn inline_header_and_preview_are_server_objects(){
        let h=json!({"@type":"inlineQueryResultsButton","text":"Open","type":{"@type":"inlineQueryResultsButtonTypeStartBot","parameter":"a_A-1"}});
        assert_eq!(inline_header(&h),Some(InlineHeader::Start{label:"Open".into(),parameter:"a_A-1".into()}));
        let mut h=h;h["type"]["parameter"]=json!("bad space");assert!(inline_header(&h).is_none());
        h["type"]=json!({"@type":"inlineQueryResultsButtonTypeWebApp","url":"https://bot.example/app"});
        assert!(matches!(inline_header(&h),Some(InlineHeader::WebApp{..})));
        h["type"]["url"]=json!("http://bot.example/app");assert!(inline_header(&h).is_none());
        let a=json!({"@type":"inlineQueryResultAnimation","animation":{"thumbnail":{"file":{"id":12,"size":100}}}});
        assert_eq!(number(&inline_thumbnail(&a).unwrap()["id"]),12);
        let mut p=json!({"@type":"inlineQueryResultPhoto","photo":{"sizes":[{"type":"a","width":90,"height":90,"photo":{"id":1,"size":100}}, {"type":"m","width":300,"height":250,"photo":{"id":2,"size":200}}]}});
        assert_eq!(number(&inline_thumbnail(&p).unwrap()["id"]),2);
        p["photo"]["sizes"][1]["photo"]["size"]=json!(3000000);assert_eq!(number(&inline_thumbnail(&p).unwrap()["id"]),1);
    }
    #[test]fn append_pages_preserves_original_ids_and_rejects_stale_results(){
        let page=|query:i64,ids:&[&str],offset:&str|json!({"@type":"inlineQueryResults","inline_query_id":query.to_string(),"next_offset":offset,"results":ids.iter().map(|id|json!({"@type":"inlineQueryResultArticle","id":id,"title":id})).collect::<Vec<_>>()});
        let mut p=InlinePages::first(&page(10,&["a","b"],"next")).unwrap();assert_eq!(p.begin(30).as_deref(),Some("next"));assert!(p.begin(31).is_none());
        assert!(!p.complete(31,Some(&page(99,&["x"],""))));assert!(p.complete(30,Some(&page(11,&["a","c"],"next"))));
        assert_eq!(p.items.iter().map(|i|(i.id.as_str(),i.query)).collect::<Vec<_>>(),vec![("a",10),("b",10),("c",11)]);assert!(p.next.is_none());
        let mut p=InlinePages::first(&page(10,&["a"],"next")).unwrap();p.begin(20);assert!(p.complete(20,None));assert!(p.status.is_some());assert_eq!(p.begin(21).as_deref(),Some("next"));
    }
    #[test]fn spatial_grid_navigation(){let cells=[[0,0,100,100],[106,0,100,100],[212,0,100,100],[0,106,100,100],[106,106,100,100],[0,212,312,40]];
        assert_eq!(inline_neighbor(&cells,1,0,1),Some(4));assert_eq!(inline_neighbor(&cells,4,0,-1),Some(1));assert_eq!(inline_neighbor(&cells,1,1,0),Some(2));assert_eq!(inline_neighbor(&cells,2,1,0),None);assert_eq!(inline_neighbor(&cells,4,0,1),Some(5));}
    #[test]fn mini_deep_links_do_not_treat_arbitrary_pages_as_apps(){
        assert!(mini_link_candidate("https://t.me/MyBot?startapp"));
        let launch=json!({"@type":"webAppInfo","launch_id":"123","url":{"@type":"webAppUrl","url":"https://bot.example/app#signed","require_same_origin":true}});assert_eq!(web_app_url(&launch),Some("https://bot.example/app#signed"));
        let url=json!({"@type":"webAppUrl","url":"https://bot.example/app","require_same_origin":true});assert_eq!(web_app_url(&url),Some("https://bot.example/app"));
        assert!(mini_link_candidate("tg://resolve?domain=mybot&startapp=123"));assert!(mini_link_candidate("tg://resolve?domain=mybot&startattach"));assert!(mini_link_candidate("https://t.me/mybot?startattach"));
        assert_eq!(mini_tg_url(&json!({"path_full":"/user?start=abc"})).as_deref(),Some("https://t.me/user?start=abc"));assert!(mini_tg_url(&json!({"path_full":"//evil.test"})).is_none());
        assert!(mini_switch(&json!({"query":"","chat_types":[]})).is_some());assert!(mini_switch(&json!({"query":"foo","chat_types":["users","groups"]})).is_some());assert!(mini_switch(&json!({"query":"x","chat_types":["unknown"]})).is_none());
        assert!(web_app_url(&json!({"@type":"message","url":"https://bot.example/app"})).is_none());
        assert!(mini_link_candidate("https://t.me/MyBot/myapp?startapp=abc"));
        assert!(mini_link_candidate("https://t.me/MyBot/myapp"));
        for url in ["https://evil.example/MyBot/myapp","https://t.me.evil.org/MyBot/myapp","https://t.me/channel/123","https://t.me/addstickers/pack","https://t.me/MyBot?start=abc"]{assert!(!mini_link_candidate(url));}
    }
    #[test]fn dice_components_follow_server_layer_order(){
        let state=json!({"@type":"diceStickersSlotMachine","background":{"sticker":{"id":11}},
            "lever":{"sticker":{"id":12}},"left_reel":{"sticker":{"id":13}},
            "center_reel":{"sticker":{"id":14}},"right_reel":{"sticker":{"id":15}}});
        assert_eq!(dice_components(&state).iter().map(|s|number(&s["sticker"]["id"])).collect::<Vec<_>>(),[11,12,13,14,15]);
        assert!(dice_components(&Value::Null).is_empty());
    }

}
#[test]fn stable_poll_choices_follow_ids_not_previous_indices(){
    let old=json!({"options":[{"id":"a"},{"id":"b"},{"id":"c"}]});
    let draft=stable_choices(&old,&[1]);
    assert_eq!(stable_indices(&json!({"options":[{"id":"b"},{"id":"c"},{"id":"a"}]}),&draft),Some(vec![0]));
    assert_eq!(stable_indices(&json!({"options":[{"id":"c"},{"id":"a"}]}),&draft),None);
    assert_eq!(stable_indices(&json!({"options":[{"id":"b"},{"id":"b"}]}),&draft),None);
}
