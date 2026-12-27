//! Pure validated TDLib profile/preferences/report builders and page cursors.
use serde_json::{json,Value};
use crate::{live::number,media};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum SoundTarget{Scope(&'static str,bool),Chat(i64,bool)}
impl SoundTarget{pub fn field(self)->&'static str{match self{Self::Scope(_,true)|Self::Chat(_,true)=>"story_sound_id",_=>"sound_id"}}pub fn default_field(self)->&'static str{if self.field()=="story_sound_id"{"use_default_story_sound"}else{"use_default_sound"}}}
pub fn block_list(stories:bool)->Value{json!({"@type":if stories{"blockListStories"}else{"blockListMain"}})}
pub fn photo_id(v:&Value)->i64{number(&v["id"])}
pub fn photo_asset(v:&Value,full:bool)->Option<(media::File,i32,i32)>{let sizes=v["sizes"].as_array()?.iter().filter_map(|s|{let w=i32::try_from(number(&s["width"])).ok()?;let h=i32::try_from(number(&s["height"])).ok()?;let file=media::File::parse(&s["photo"])?;if w<=0||h<=0||w>8192||h>8192||file.size<=0||file.size>if full{8*1024*1024}else{2*1024*1024}{return None}Some((file,w,h))});if full{sizes.max_by_key(|(_,w,h)|i64::from(*w)*i64::from(*h))}else{sizes.min_by_key(|(_,w,h)|(*w.max(h)-96).abs())}}
pub fn status_custom(v: &Value) -> i64 {
    if v.get("@type").is_some_and(|ty| ty != "emojiStatus") { return 0 }
    let t = &v["type"];
    match t["@type"].as_str() {
        Some("emojiStatusTypeUpgradedGift") => number(&t["model_custom_emoji_id"]),
        Some("emojiStatusTypeCustomEmoji") => number(&t["custom_emoji_id"]),
        // Earlier TDLib builds placed the document id directly on emojiStatus.
        None if v.get("type").is_none() => number(&v["custom_emoji_id"]),
        _ => 0,
    }
}
pub fn reaction_custom(v:&Value)->i64{if v["@type"]=="reactionTypeCustomEmoji"{number(&v["custom_emoji_id"])}else{0}}
pub fn current_sound(v:&Value,target:SoundTarget)->Option<i64>{let settings=match target{SoundTarget::Chat(id,_) if number(&v["id"])==id=>&v["notification_settings"],SoundTarget::Chat(..)=>return None,_=>v};if matches!(target,SoundTarget::Chat(..))&&settings[target.default_field()]==true{Some(-1)}else{settings[target.field()].as_i64().or_else(||settings[target.field()].as_str()?.parse().ok())}}
pub fn sound_update(v:&Value,target:SoundTarget,before:i64,chosen:i64)->Option<Value>{if current_sound(v,target)!=Some(before){return None}match target{SoundTarget::Scope(t,_)=>{let mut settings=v.clone();let obj=settings.as_object_mut()?;obj.remove("@extra");if settings["@type"]!="scopeNotificationSettings"{return None}settings[target.field()]=json!(chosen.to_string());Some(json!({"@type":"setScopeNotificationSettings","scope":{"@type":t},"notification_settings":settings}))},SoundTarget::Chat(chat,_)=>{if number(&v["id"])!=chat{return None}let mut settings=v["notification_settings"].clone();if !settings.is_object(){return None}settings[target.default_field()]=json!(chosen==-1);if chosen!=-1{settings[target.field()]=json!(chosen.to_string());}Some(json!({"@type":"setChatNotificationSettings","chat_id":chat,"notification_settings":settings}))}}}
pub fn next_offset(offset:i64,returned:usize,total:i64,limit:usize)->i64{let next=offset.max(0).saturating_add(returned as i64);if returned>0&&(returned>=limit||next<total){next}else{0}}
pub fn report_is_ephemeral(raw:&Value)->bool{!raw["self_destruct_type"].is_null()||!raw["ephemeral_content"].is_null()||raw["content"]["is_secret"]==true||raw["self_destruct_in"].as_f64().unwrap_or(0.)>0.||raw["auto_delete_in"].as_f64().unwrap_or(0.)>0.}
pub fn report_toggle(selection:&mut Vec<(i64,bool)>,id:i64,ephemeral:bool)->bool{if id<=0{return false}if let Some(pos)=selection.iter().position(|x|x.0==id){selection.remove(pos);return true}if selection.len()>=25||(!selection.is_empty()&&(ephemeral||selection.iter().any(|x|x.1))){return false}selection.push((id,ephemeral));true}
pub fn report_context(chat:i64)->Value{json!({"chat":chat,"option":"","messages":[],"text":""})}
pub fn report_request(c:&Value)->Option<Value>{let chat=number(&c["chat"]);if chat==0{return None}let option=c["option"].as_str()?;let text=c["text"].as_str()?;let ids=c["messages"].as_array()?;if ids.len()>25||ids.iter().any(|x|number(x)<=0)||text.chars().count()>1024||option.len()>8192{return None}Some(json!({"@type":"reportChat","chat_id":chat,"option_id":option,"message_ids":ids,"text":text}))}
#[cfg(test)]mod tests{use super::*;
    #[test]
    fn custom_status_supports_legacy_documents_and_uses_the_gift_model() {
        assert_eq!(status_custom(&json!({"@type":"emojiStatus","custom_emoji_id":"-999"})), -999);
        assert_eq!(status_custom(&json!({"type":{"@type":"emojiStatusTypeUpgradedGift",
            "model_custom_emoji_id":"345","symbol_custom_emoji_id":"678"}})), 345);
        assert_eq!(status_custom(&json!({"@type":"unknown","custom_emoji_id":"456"})), 0);
        assert_eq!(status_custom(&json!({"type":{"@type":"unsupported"},"custom_emoji_id":"123"})), 0);
    }
    #[test]fn profile_photo_respects_size_dimensions_and_signed_identity(){let p=json!({"id":"-12","sizes":[{"width":96,"height":96,"photo":{"id":1,"size":500}},{"width":640,"height":640,"photo":{"id":2,"size":4*1024*1024}},{"width":9000,"height":9000,"photo":{"id":3,"size":100}}]});assert_eq!(photo_id(&p),-12);assert_eq!(photo_asset(&p,false).unwrap().0.id,1);assert_eq!(photo_asset(&p,true).unwrap().0.id,2);}
    #[test]fn sound_writes_exact_fields_and_rejects_stale_values(){let old=json!({"@type":"chat","id":5,"notification_settings":{"@type":"chatNotificationSettings","use_default_sound":true,"sound_id":"321","show_preview":true,"story_sound_id":"12"}});let t=SoundTarget::Chat(5,false);assert_eq!(current_sound(&old,t),Some(-1));let req=sound_update(&old,t,-1,99).unwrap();assert_eq!(req["notification_settings"]["sound_id"],"99");assert_eq!(req["notification_settings"]["show_preview"],true);assert_eq!(req["notification_settings"]["story_sound_id"],"12");assert!(sound_update(&old,t,0,99).is_none());assert!(sound_update(&old,SoundTarget::Chat(6,false),-1,99).is_none());let scope=json!({"@type":"scopeNotificationSettings","show_preview":true,"sound_id":"2","story_sound_id":"5","@extra":{}});let req=sound_update(&scope,SoundTarget::Scope("notificationSettingsScopeGroupChats",true),5,0).unwrap();assert_eq!(req["notification_settings"]["story_sound_id"],"0");assert_eq!(req["notification_settings"]["sound_id"],"2");assert!(req["notification_settings"].get("@extra").is_none());}
    #[test]fn report_separates_ephemeral_and_requires_valid_ids(){let mut s=vec![];assert!(report_toggle(&mut s,1,false));assert!(!report_toggle(&mut s,2,true));assert!(report_toggle(&mut s,1,false));assert!(report_toggle(&mut s,2,true));assert!(!report_toggle(&mut s,3,false));assert!(report_is_ephemeral(&json!({"auto_delete_in":2.0})));let mut c=report_context(-5);c["messages"]=json!([1,2]);c["option"]=json!("YWJj");c["text"]=json!("описание");let request=report_request(&c).unwrap();assert_eq!(request["option_id"],"YWJj");assert_eq!(request["message_ids"],json!([1,2]));c["messages"]=json!([0]);assert!(report_request(&c).is_none());}
    #[test]fn profile_page_cursor_uses_raw_count_and_stops_empty(){assert_eq!(next_offset(40,3,100,40),43);assert_eq!(next_offset(90,10,100,40),0);assert_eq!(next_offset(20,0,40,40),0);assert_eq!(status_custom(&json!({"type":{"@type":"emojiStatusTypeCustomEmoji","custom_emoji_id":"-4"}})),-4);}
}
