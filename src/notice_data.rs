//! Pure, fail-closed notification routing and Telegram visibility policy.
use serde_json::{json,Value};
use std::{collections::BTreeMap,time::{Duration,Instant}};
use crate::archive_data::Policy;
fn n(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub enum Scope{Private,Group,Channel}
impl Scope{
    pub const ALL:[Self;3]=[Self::Private,Self::Group,Self::Channel];
    pub fn tag(self)->&'static str{match self{Self::Private=>"notificationSettingsScopePrivateChats",Self::Group=>"notificationSettingsScopeGroupChats",Self::Channel=>"notificationSettingsScopeChannelChats"}}
    pub fn from_tag(s:&str)->Option<Self>{Self::ALL.into_iter().find(|x|x.tag()==s)}
    fn chat(v:&Value)->Option<Self>{match v["@type"].as_str()?{"chatTypePrivate"=>Some(Self::Private),"chatTypeBasicGroup"=>Some(Self::Group),"chatTypeSupergroup"=>Some(if v["is_channel"]==true{Self::Channel}else{Self::Group}),_=>None}}
}
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq,Ord,PartialOrd)]
pub enum Topic{#[default] Main,Forum(i32),Thread(i64),Saved(i64)}
impl Topic{
    pub fn parse(v:&Value)->Option<Self>{if v.is_null(){return Some(Self::Main)}match v["@type"].as_str()?{"messageTopicForum"=>i32::try_from(n(&v["forum_topic_id"])).ok().filter(|i|*i>0).map(Self::Forum),"messageTopicThread"=>Some(Self::Thread(n(&v["message_thread_id"]))).filter(|x|matches!(x,Self::Thread(i) if *i>0)),"messageTopicSavedMessages"=>Some(Self::Saved(n(&v["saved_messages_topic_id"]))).filter(|x|matches!(x,Self::Saved(i) if *i!=0)),_=>None}}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub struct Target{pub chat:i64,pub message:i64,pub topic:Topic}
impl Target{
    pub fn from_message(raw:&Value,chat:i64)->Option<Self>{let message=n(&raw["id"]);if chat==0||message<=0||n(&raw["chat_id"])!=chat||raw["is_outgoing"]==true||!crate::archive_data::message_allowed(raw){return None}Some(Self{chat,message,topic:Topic::parse(&raw["topic_id"])?})}
    pub fn matches(self,raw:&Value)->bool{Self::from_message(raw,self.chat)==Some(self)}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]enum Choice<T>{Unknown,Inherit,Value(T)}
#[derive(Clone,Copy,Debug)]struct Setting{mute:Choice<Option<Instant>>,preview:Choice<bool>}
impl Setting{
    fn parse(v:&Value,scope:bool,now:Instant)->Self{
        let mute=if !scope&&v["use_default_mute_for"]==true{Choice::Inherit}else if let Some(seconds)=v["mute_for"].as_i64().filter(|n|*n>=0){Choice::Value(if seconds==0{None}else{now.checked_add(Duration::from_secs(seconds as u64))})}else{Choice::Unknown};
        let preview=if !scope&&v["use_default_show_preview"]==true{Choice::Inherit}else if let Some(on)=v["show_preview"].as_bool(){Choice::Value(on)}else{Choice::Unknown};Self{mute,preview}
    }
}
#[derive(Clone,Copy,Debug)]struct Chat{scope:Scope,setting:Setting}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Decision{Deny,Pending,Allow{preview:bool}}
#[derive(Default)]pub struct Rules{policy:Policy,chats:BTreeMap<i64,Chat>,scopes:BTreeMap<Scope,Setting>,topics:BTreeMap<(i64,i32),Setting>}
impl Rules{
    pub fn event(&mut self,v:&Value,now:Instant){
        self.policy.event(v);match v["@type"].as_str().unwrap_or_default(){
            "chat"|"updateNewChat"=>{let c=if v["@type"]=="chat"{v}else{&v["chat"]};let id=n(&c["id"]);if let Some(scope)=Scope::chat(&c["type"]){if id!=0{self.chats.insert(id,Chat{scope,setting:Setting::parse(&c["notification_settings"],false,now)});}}},
            "updateChatNotificationSettings"=>{if let Some(c)=self.chats.get_mut(&n(&v["chat_id"])){c.setting=Setting::parse(&v["notification_settings"],false,now);}},
            "updateScopeNotificationSettings"=>{if let Some(scope)=Scope::from_tag(v["scope"]["@type"].as_str().unwrap_or_default()){self.scopes.insert(scope,Setting::parse(&v["notification_settings"],true,now));}},
            "scopeNotificationSettings"=>{if v["@extra"]["op"]=="notice_scope"{if let Some(scope)=Scope::from_tag(v["@extra"]["scope"].as_str().unwrap_or_default()){self.scopes.insert(scope,Setting::parse(v,true,now));}}},
            "forumTopic"=>{let c=n(&v["info"]["chat_id"]);let f=n(&v["info"]["forum_topic_id"]);if c!=0&&f>0&&f<=i32::MAX as i64{self.topics.insert((c,f as i32),Setting::parse(&v["notification_settings"],false,now));}},
            "updateForumTopic"=>{let c=n(&v["chat_id"]);let f=n(&v["forum_topic_id"]);if c!=0&&f>0&&f<=i32::MAX as i64{self.topics.insert((c,f as i32),Setting::parse(&v["notification_settings"],false,now));}},
            "forumTopics"=>{for t in v["topics"].as_array().into_iter().flatten().take(100){self.event(&json!({"@type":"forumTopic","info":t["info"],"notification_settings":t["notification_settings"]}),now);}},
            _=>{}
        }
    }
    pub fn denied(&self,chat:i64)->bool{self.policy.denied(chat)}
    pub fn access(&self,chat:i64)->bool{self.policy.allowed(chat)}
    fn effective(&self,chat:i64,topic:Option<i32>)->Option<(Option<Instant>,bool)>{
        let c=self.chats.get(&chat)?;let base=self.scopes.get(&c.scope);
        let topic=match topic{Some(t)=>Some(self.topics.get(&(chat,t))?),None=>None};
        let mute=match topic.map(|x|x.mute).unwrap_or(Choice::Inherit){Choice::Value(v)=>v,Choice::Unknown=>return None,Choice::Inherit=>match c.setting.mute{Choice::Value(v)=>v,Choice::Unknown=>return None,Choice::Inherit=>match base?.mute{Choice::Value(v)=>v,_=>return None}}};
        // Unknown preview never grants data exposure, even if mute is known.
        let preview=match topic.map(|x|x.preview).unwrap_or(Choice::Inherit){Choice::Value(v)=>v,Choice::Unknown=>false,Choice::Inherit=>match c.setting.preview{Choice::Value(v)=>v,Choice::Unknown=>false,Choice::Inherit=>base.is_some_and(|s|s.preview==Choice::Value(true))}};
        Some((mute,preview))
    }
    pub fn decision(&self,target:Target,settings_chat:i64,server_preview:bool,now:Instant)->Decision{
        if self.denied(target.chat)||settings_chat==0||crate::secret_data::is_secret(settings_chat){return Decision::Deny}
        if !self.access(target.chat){return Decision::Pending}
        let topic=if settings_chat==target.chat{if let Topic::Forum(t)=target.topic{Some(t)}else{None}}else{None};
        let Some((mute,preview))=self.effective(settings_chat,topic)else{return Decision::Pending};
        if mute.is_some_and(|t|t>now){Decision::Deny}else {Decision::Allow{preview:server_preview&&preview}}
    }
    /// Only metadata; never obtain history or notification content by polling.
    pub fn requests(&self,target:Target,settings_chat:i64)->Vec<Value>{let mut out=vec![];
        if let Some(req)=self.policy.verification_request(target.chat){out.push(req);}
        if !self.chats.contains_key(&settings_chat){if settings_chat!=0&&settings_chat!=target.chat&&!crate::secret_data::is_secret(settings_chat){out.push(json!({"@type":"getChat","chat_id":settings_chat}));}}
        if let Some(c)=self.chats.get(&settings_chat){if !self.scopes.contains_key(&c.scope){out.push(scope_request(c.scope));}}
        if settings_chat==target.chat{if let Topic::Forum(t)=target.topic{if !self.topics.contains_key(&(target.chat,t)){out.push(json!({"@type":"getForumTopic","chat_id":target.chat,"forum_topic_id":t}));}}}
        out
    }
}
pub fn scope_request(s:Scope)->Value{json!({"@type":"getScopeNotificationSettings","scope":{"@type":s.tag()},"@extra":{"op":"notice_scope","scope":s.tag()}})}
pub fn safe_text(text:&str,limit:usize)->String{text.chars().map(|c|if c=='\n'||c=='\r'||c=='\t'{' '}else{c}).filter(|c|!c.is_control()&&!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(limit).collect()}
/// Entries arrive oldest to newest. A group keeps the newest exact target,
/// counts other notifications from the same chat/topic, and never conflates
/// separate forum threads or desktop/in-window quiet modes.
pub fn stack(rows:&[(Target,bool)],limit:usize)->Vec<(usize,usize)>{let mut groups:Vec<(usize,usize)>=vec![];for (i,(target,quiet)) in rows.iter().enumerate().rev(){if let Some((_,count))=groups.iter_mut().find(|(idx,_)|{let (other,q)=rows[*idx];other.chat==target.chat&&other.topic==target.topic&&q==*quiet}){*count+=1;}else if groups.len()<limit{groups.push((i,1));}}groups}
pub fn details_allowed(local:bool,server:bool,rule:bool,sensitive:bool)->bool{local&&server&&rule&&!sensitive}
pub fn auth(chat:i64,text:&str)->bool{if matches!(chat,777000|489000|4244000|42777){return true}let lower=text.to_lowercase();["login code","verification code","confirmation code","one-time password","код входа","код для входа","код подтверждения","одноразовый код","код авторизации","telegram code","код телеграм","security code"].iter().any(|tag|lower.contains(tag))}
pub fn tray_count(v:&Value)->Option<u32>{(v["@type"]=="updateUnreadMessageCount"&&v["chat_list"]["@type"]=="chatListMain").then(||n(&v["unread_unmuted_count"]).clamp(0,u32::MAX as i64)as u32)}
#[cfg(test)]mod tests{
    use super::*;
    fn chat(id:i64)->Value{json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0,"notification_settings":{"use_default_mute_for":true,"use_default_show_preview":true}})}
    fn target()->Target{Target{chat:1,message:44,topic:Topic::Main}}
    #[test]fn requires_access_and_real_settings_then_mute_expiry(){let now=Instant::now();let mut r=Rules::default();assert_eq!(r.decision(target(),1,true,now),Decision::Pending);r.event(&chat(1),now);assert_eq!(r.decision(target(),1,true,now),Decision::Pending);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":60,"show_preview":true}}),now);assert_eq!(r.decision(target(),1,true,now),Decision::Deny);assert_eq!(r.decision(target(),1,true,now+Duration::from_secs(61)),Decision::Allow{preview:true});assert_eq!(r.decision(target(),1,false,now+Duration::from_secs(61)),Decision::Allow{preview:false});r.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":1,"has_protected_content":true}),now);assert_eq!(r.decision(target(),1,true,now),Decision::Deny);}
    #[test]fn explicit_topic_and_chat_overrides_and_default_mute(){let now=Instant::now();let mut r=Rules::default();r.event(&chat(1),now);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":0,"show_preview":true}}),now);let t=Target{topic:Topic::Forum(7),..target()};assert_eq!(r.decision(t,1,true,now),Decision::Pending);r.event(&json!({"@type":"updateForumTopic","chat_id":1,"forum_topic_id":7,"notification_settings":{"use_default_mute_for":false,"mute_for":0,"use_default_show_preview":false,"show_preview":false}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Allow{preview:false});r.event(&json!({"@type":"updateForumTopic","chat_id":1,"forum_topic_id":7,"notification_settings":{"use_default_mute_for":false,"mute_for":100,"use_default_show_preview":true}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Deny);}
    #[test]fn never_route_secret_expiring_protected_or_wrong_topic(){let mut v=json!({"id":44,"chat_id":1,"can_be_saved":true,"topic_id":{"@type":"messageTopicForum","forum_topic_id":2},"content":{"@type":"messageText"}});let t=Target::from_message(&v,1).unwrap();assert_eq!(t.topic,Topic::Forum(2));assert!(!t.matches(&json!({"id":44,"chat_id":1,"can_be_saved":true,"topic_id":null,"content":{"@type":"messageText"}})));v["auto_delete_in"]=json!(10.);assert!(Target::from_message(&v,1).is_none());v["auto_delete_in"]=json!(0.);v["can_be_saved"]=json!(false);assert!(Target::from_message(&v,1).is_none());v["can_be_saved"]=json!(true);v["chat_id"]=json!(crate::secret_data::chat_id(2).unwrap());assert!(Target::from_message(&v,n(&v["chat_id"])).is_none());}
    #[test]fn groups_keep_newest_message_and_distinct_topics(){let rows=[(Target{message:1,..target()},false),(Target{message:2,topic:Topic::Forum(5),..target()},false),(Target{message:3,..target()},false),(Target{message:4,topic:Topic::Forum(5),..target()},true),(Target{message:5,..target()},false)];assert_eq!(stack(&rows,3),vec![(4,3),(3,1),(1,1)]);assert_eq!(stack(&rows,1),vec![(4,3)]);}
    #[test]fn details_require_all_three_permissions_and_no_auth_codes(){assert!(details_allowed(true,true,true,false));for args in [(false,true,true,false),(true,false,true,false),(true,true,false,false),(true,true,true,true)]{assert!(!details_allowed(args.0,args.1,args.2,args.3));}assert!(auth(777000,"anything"));assert!(auth(12,"Код подтверждения: 12345"));assert!(auth(12,"Your verification CODE"));assert!(!auth(12,"обычное сообщение"));}
    #[test]fn group_membership_revoke_and_server_settings_chat(){let now=Instant::now();let mut r=Rules::default();let mut group=chat(-5);group["type"]=json!({"@type":"chatTypeSupergroup","supergroup_id":42,"is_channel":false});r.event(&group,now);r.event(&chat(1),now);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":0,"show_preview":true}}),now);let t=Target{chat:-5,..target()};assert_eq!(r.decision(t,1,true,now),Decision::Pending);r.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusMember"}}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Allow{preview:true});r.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusLeft"}}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Deny);}
    #[test]fn main_unmuted_count_only_and_sanitized_labels(){assert_eq!(tray_count(&json!({"@type":"updateUnreadMessageCount","chat_list":{"@type":"chatListMain"},"unread_count":100,"unread_unmuted_count":4})),Some(4));assert_eq!(tray_count(&json!({"@type":"updateUnreadMessageCount","chat_list":{"@type":"chatListArchive"},"unread_unmuted_count":4})),None);assert_eq!(safe_text("a\u{202e}b\nc",10),"ab c");}
}
