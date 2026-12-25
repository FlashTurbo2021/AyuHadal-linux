//! Pure, fail-closed notification routing and Telegram visibility policy.
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};
use crate::archive_data::Policy;
fn n(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub enum Scope{Private,Group,Channel}
impl Scope{
    pub const ALL:[Self;3]=[Self::Private,Self::Group,Self::Channel];
    pub fn tag(self)->&'static str{match self{Self::Private=>"notificationSettingsScopePrivateChats",Self::Group=>"notificationSettingsScopeGroupChats",Self::Channel=>"notificationSettingsScopeChannelChats"}}
    pub fn from_tag(s:&str)->Option<Self>{Self::ALL.into_iter().find(|x|x.tag()==s)}
    fn chat(v:&Value)->Option<Self>{match v["@type"].as_str()?{"chatTypePrivate"|"chatTypeSecret"=>Some(Self::Private),"chatTypeBasicGroup"=>Some(Self::Group),"chatTypeSupergroup"=>Some(if v["is_channel"]==true{Self::Channel}else{Self::Group}),_=>None}}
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
    // Server notification identity, not authorization to read or persist content.
    pub fn event_identity(raw:&Value,chat:i64)->Option<Self>{let message=n(&raw["id"]);if chat==0||message<=0||n(&raw["chat_id"])!=chat||raw["is_outgoing"]!=false{return None}Some(Self{chat,message,topic:Topic::parse(&raw["topic_id"])?})}
    pub fn matches(self,raw:&Value)->bool{Self::from_message(raw,self.chat)==Some(self)}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]enum Choice<T>{Unknown,Inherit,Value(T)}
#[derive(Clone,Copy,Debug)]struct Setting{mute:Choice<Option<Instant>>,preview:Choice<bool>}
impl Setting{
    fn parse(v:&Value,scope:bool,now:Instant)->Self{
        let mute=if !scope&&v["use_default_mute_for"]==true{Choice::Inherit}else if let Some(seconds)=v["mute_for"].as_i64().filter(|n|(0..=i32::MAX as i64).contains(n)){if seconds==0{Choice::Value(None)}else{now.checked_add(Duration::from_secs(seconds as u64)).map_or(Choice::Unknown,|t|Choice::Value(Some(t)))}}else{Choice::Unknown};
        let preview=if !scope&&v["use_default_show_preview"]==true{Choice::Inherit}else if let Some(on)=v["show_preview"].as_bool(){Choice::Value(on)}else{Choice::Unknown};Self{mute,preview}
    }
}
#[derive(Clone,Copy,Debug)]struct Chat{scope:Scope,setting:Setting}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Decision{Deny,Pending,Allow{preview:bool}}
#[derive(Default)]pub struct Rules{policy:Policy,chats:BTreeMap<i64,Chat>,scopes:BTreeMap<Scope,Setting>,topics:BTreeMap<(i64,i32),Setting>}
impl Rules{
    pub fn event(&mut self,v:&Value,now:Instant){
        if v["@extra"]["op"]=="notice_metadata"&&!metadata_reply_matches(v){return}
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
    pub(crate) fn background_cache_full(&self)->bool{self.policy.notice_cache_size().saturating_add(self.chats.len()).saturating_add(self.topics.len())>8192}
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
        if target.chat==0||settings_chat==0||self.policy.access_revoked(target.chat)||self.policy.access_revoked(settings_chat){return Decision::Deny}
        if !self.policy.notice_member(target.chat)||!self.chats.contains_key(&target.chat){return Decision::Pending}
        let topic=if settings_chat==target.chat{if let Topic::Forum(t)=target.topic{Some(t)}else{None}}else{None};
        let Some((mute,preview))=self.effective(settings_chat,topic)else{return Decision::Pending};
        if mute.is_some_and(|t|t>now){Decision::Deny}else {Decision::Allow{preview:server_preview&&preview&&self.access(target.chat)}}
    }
    /// Only metadata; never obtain history or notification content by polling.
    pub fn requests(&self,target:Target,settings_chat:i64)->Vec<Value>{let mut out=vec![];
        if let Some(req)=self.policy.notice_verification_request(target.chat){out.push(req);}
        if !self.chats.contains_key(&settings_chat){if settings_chat!=0&&settings_chat!=target.chat{out.push(json!({"@type":"getChat","chat_id":settings_chat}));}}
        if let Some(c)=self.chats.get(&settings_chat){if !self.scopes.contains_key(&c.scope){out.push(scope_request(c.scope));}}
        if settings_chat==target.chat{if let Topic::Forum(t)=target.topic{if !self.topics.contains_key(&(target.chat,t)){out.push(json!({"@type":"getForumTopic","chat_id":target.chat,"forum_topic_id":t}));}}}
        // The worker forwards responses only when @extra is present.
        // Retain a stable operation + exact metadata identity so cold chats,
        // group membership and forum mute checks never silently disappear.
        for request in &mut out{if request["@extra"].is_null(){
            request["@extra"]=json!({"op":"notice_metadata","request":request["@type"],"chat":request["chat_id"],"supergroup":request["supergroup_id"],"basic_group":request["basic_group_id"],"topic":request["forum_topic_id"]});
        }}
        out
    }
}
pub(crate) fn metadata_reply_matches(v:&Value)->bool{
    let e=&v["@extra"];
    match e["request"].as_str().unwrap_or_default(){
        "getChat"=>v["@type"]=="chat"&&n(&e["chat"])!=0&&n(&v["id"])==n(&e["chat"]),
        "getSupergroup"=>v["@type"]=="supergroup"&&n(&e["supergroup"])>0&&n(&v["id"])==n(&e["supergroup"]),
        "getBasicGroup"=>v["@type"]=="basicGroup"&&n(&e["basic_group"])>0&&n(&v["id"])==n(&e["basic_group"]),
        "getForumTopic"=>v["@type"]=="forumTopic"&&n(&e["chat"])!=0&&n(&v["info"]["chat_id"])==n(&e["chat"])&&n(&e["topic"])>0&&n(&v["info"]["forum_topic_id"])==n(&e["topic"]),
        _=>false,
    }
}
pub fn scope_request(s:Scope)->Value{json!({"@type":"getScopeNotificationSettings","scope":{"@type":s.tag()},"@extra":{"op":"notice_scope","scope":s.tag()}})}
pub fn safe_text(text:&str,limit:usize)->String{text.chars().map(|c|if c=='\n'||c=='\r'||c=='\t'{' '}else{c}).filter(|c|!c.is_control()&&!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).take(limit).collect()}
/// Entries arrive oldest to newest. A group keeps the newest exact target,
/// counts other notifications from the same chat/topic, and never conflates
/// separate forum threads or desktop/in-window quiet modes.
pub fn stack(rows:&[(Target,bool)],limit:usize)->Vec<(usize,usize)>{let mut groups:Vec<(usize,usize)>=vec![];for (i,(target,quiet)) in rows.iter().enumerate().rev(){if let Some((_,count))=groups.iter_mut().find(|(idx,_)|{let (other,q)=rows[*idx];other.chat==target.chat&&other.topic==target.topic&&q==*quiet}){*count+=1;}else if groups.len()<limit{groups.push((i,1));}}groups}
pub fn details_allowed(local:bool,server:bool,rule:bool,sensitive:bool)->bool{local&&server&&rule&&!sensitive}
pub fn auth(chat:i64,text:&str)->bool{crate::preview_privacy::sensitive(chat,0,text)}

/// Daily local-time interval, with explicit distinction for overnight ranges.
/// Equal endpoints are rejected (off is represented by None, not 24 hours).
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct QuietHours{pub start:u16,pub end:u16}
impl QuietHours{
    pub fn new(start:u16,end:u16)->Option<Self>{(start<1440&&end<1440&&start!=end).then_some(Self{start,end})}
    pub fn parse(s:&str)->Option<Self>{let (a,b)=s.split_once('-').or_else(||s.split_once('–')).or_else(||s.split_once('—'))?;fn minute(x:&str)->Option<u16>{let (h,m)=x.trim().split_once(':')?;if h.is_empty()||m.len()!=2||h.len()>2||!h.bytes().chain(m.bytes()).all(|v|v.is_ascii_digit()){return None}let h=h.parse::<u16>().ok()?;let m=m.parse::<u16>().ok()?;(h<24&&m<60).then_some(h*60+m)}Self::new(minute(a)?,minute(b)?)}
    pub fn active(self,minute:u16)->bool{if minute>=1440{return true}if self.start<self.end{(self.start..self.end).contains(&minute)}else{minute>=self.start||minute<self.end}}
    pub fn display(self)->String{format!("{:02}:{:02}–{:02}:{:02}",self.start/60,self.start%60,self.end/60,self.end%60)}
}
/// Zero means no automatic expiry. The setting controls Hadal's own
/// popup, not the Windows notification-center history.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct PopupTime(u16);
impl Default for PopupTime { fn default()->Self { Self(30) } }
impl PopupTime {
    pub const OPTIONS:[u16;6]=[5,15,30,60,120,0];
    pub fn from_seconds(seconds:u16)->Option<Self>{Self::OPTIONS.contains(&seconds).then_some(Self(seconds))}
    pub fn seconds(self)->u16{self.0}
    pub fn display(self)->String{if self.0==0{"До взаимодействия".into()}else{format!("{} сек.",self.0)}}
    pub fn remaining(self,age:Duration)->Option<Duration>{
        (self.0!=0).then(||Duration::from_secs(u64::from(self.0)).saturating_sub(age))
    }
    pub fn alive(self,age:Duration)->bool{self.remaining(age).is_none_or(|left|!left.is_zero())}
}
const FILTER_LIMIT:usize=4096;
fn valid_chat(id:i64)->bool{id!=0&&!crate::secret_data::is_secret(id)}
/// Profile-local settings, serialized only inside the existing encrypted
/// Resume. No chat names/text or event content are persisted here.
#[derive(Clone,Debug,PartialEq,Eq)]pub struct Prefs{
    pub enabled:bool,pub stream:bool,pub content:bool,pub quiet:Option<QuietHours>,pub only_selected:bool,pub grouped_tray:bool,pub signal:bool,pub system:bool,pub quick_reply:bool,pub diagnostic:bool,pub popup_time:PopupTime,
    modes:BTreeMap<i64,u8>,selected:BTreeSet<i64>,
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct LocalDelivery{pub popup:Option<bool>,pub tray:bool}
impl Default for Prefs{fn default()->Self{Self{enabled:true,stream:false,content:false,quiet:None,only_selected:false,grouped_tray:false,signal:false,system:true,quick_reply:false,diagnostic:false,popup_time:PopupTime::default(),modes:BTreeMap::new(),selected:BTreeSet::new()}}}
impl Prefs{
    pub fn parse(v:&Value)->Self{
        let modes=v["modes"].as_object().into_iter().flatten().filter_map(|(id,n)|{let id=id.parse::<i64>().ok()?;let mode=u8::try_from(n.as_u64()?).ok()?;(valid_chat(id)&&mode<=2).then_some((id,mode))}).take(FILTER_LIMIT).collect();
        let selected=v["selected"].as_array().into_iter().flatten().map(n).filter(|id|valid_chat(*id)).take(FILTER_LIMIT).collect();
        let quiet=v["quiet"]["start"].as_u64().zip(v["quiet"]["end"].as_u64()).and_then(|(a,b)|QuietHours::new(u16::try_from(a).ok()?,u16::try_from(b).ok()?));
        Self{enabled:v["enabled"].as_bool().unwrap_or(v["enabled"].is_null())&&(v["quiet"].is_null()||quiet.is_some()),stream:v["stream"]==true,content:v["content"]==true,quiet,only_selected:v["only_selected"]==true,grouped_tray:v["grouped_tray"]==true,signal:v["signal"]==true,system:v["system"].as_bool().unwrap_or(v["system"].is_null()),quick_reply:v["quick_reply"]==true,diagnostic:v["diagnostic"]==true,popup_time:v["popup_seconds"].as_u64().and_then(|n|u16::try_from(n).ok()).and_then(PopupTime::from_seconds).unwrap_or_default(),modes,selected}
    }
    pub fn value(&self)->Value{json!({"enabled":self.enabled,"stream":self.stream,"content":self.content,"modes":self.modes,"quiet":self.quiet.map(|q|json!({"start":q.start,"end":q.end})),"only_selected":self.only_selected,"selected":self.selected,"grouped_tray":self.grouped_tray,"signal":self.signal,"system":self.system,"quick_reply":self.quick_reply,"diagnostic":self.diagnostic,"popup_seconds":self.popup_time.seconds()})}
    pub fn signal_for(&self,chat:i64,server_silent:bool,minute:u16,foreground:bool)->bool{self.signal&&self.delivery(chat,server_silent,minute,foreground).popup==Some(false)}
    pub fn mode(&self,chat:i64)->u8{self.modes.get(&chat).copied().unwrap_or_default()}
    pub fn set_mode(&mut self,chat:i64,mode:u8)->bool{if !valid_chat(chat)||mode>2{return false}if mode==0{self.modes.remove(&chat);return true}if !self.modes.contains_key(&chat)&&self.modes.len()>=FILTER_LIMIT{return false}self.modes.insert(chat,mode);true}
    pub fn chosen(&self,chat:i64)->bool{self.selected.contains(&chat)}
    pub fn selected(&self)->impl Iterator<Item=i64>+'_ {self.selected.iter().copied()}
    pub fn count(&self)->usize{self.selected.len()}
    pub fn toggle(&mut self,chat:i64)->bool{if !valid_chat(chat){return false}if self.selected.remove(&chat){return true}if self.selected.len()>=FILTER_LIMIT{return false}self.selected.insert(chat);true}
    pub fn active(&self)->bool{self.enabled||self.grouped_tray}
    /// Local preferences may only suppress or downgrade events after server
    /// rules. Quiet hours prevent all banner presentation, but a configured
    /// silent grouped indicator can still count eligible live events.
    pub fn delivery(&self,chat:i64,server_silent:bool,local_minute:u16,foreground:bool)->LocalDelivery{
        if self.stream||chat==0||self.only_selected&&!self.chosen(chat)||self.mode(chat)>=2{return LocalDelivery::default()}
        let mode=self.mode(chat);let quiet=server_silent||mode==1;
        let popup=if self.enabled&&!self.quiet.is_some_and(|q|q.active(local_minute))&&(mode!=1||foreground){Some(quiet)}else{None};
        LocalDelivery{popup,tray:self.grouped_tray&&mode==0}
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]pub struct GroupCount{pub groups:u32,pub events:u32}
/// A count of actually admitted events retained in the current session.
/// Group by exact conversation/topic; never count a server aggregate as an
/// individual notification and never combine separate forum threads.
pub fn grouped_counts(targets:impl IntoIterator<Item=Target>)->GroupCount{let mut groups=BTreeSet::new();let mut messages=BTreeSet::new();for t in targets{groups.insert((t.chat,t.topic));messages.insert(t);}GroupCount{groups:groups.len().min(u32::MAX as usize) as u32,events:messages.len().min(u32::MAX as usize) as u32}}
pub fn tray_count(v:&Value)->Option<u32>{(v["@type"]=="updateUnreadMessageCount"&&v["chat_list"]["@type"]=="chatListMain").then(||n(&v["unread_unmuted_count"]).clamp(0,u32::MAX as i64)as u32)}
#[cfg(test)]mod tests{
    use super::*;
    fn chat(id:i64)->Value{json!({"@type":"chat","id":id,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"message_auto_delete_time":0,"notification_settings":{"use_default_mute_for":true,"use_default_show_preview":true}})}
    fn target()->Target{Target{chat:1,message:44,topic:Topic::Main}}
    #[test]fn requires_access_and_real_settings_then_mute_expiry(){let now=Instant::now();let mut r=Rules::default();assert_eq!(r.decision(target(),1,true,now),Decision::Pending);r.event(&chat(1),now);assert_eq!(r.decision(target(),1,true,now),Decision::Pending);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":60,"show_preview":true}}),now);assert_eq!(r.decision(target(),1,true,now),Decision::Deny);assert_eq!(r.decision(target(),1,true,now+Duration::from_secs(61)),Decision::Allow{preview:true});assert_eq!(r.decision(target(),1,false,now+Duration::from_secs(61)),Decision::Allow{preview:false});r.event(&json!({"@type":"updateChatHasProtectedContent","chat_id":1,"has_protected_content":true}),now);assert_eq!(r.decision(target(),1,true,now+Duration::from_secs(61)),Decision::Allow{preview:false});assert!(!r.access(1));}
    #[test]fn explicit_topic_and_chat_overrides_and_default_mute(){let now=Instant::now();let mut r=Rules::default();r.event(&chat(1),now);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":0,"show_preview":true}}),now);let t=Target{topic:Topic::Forum(7),..target()};assert_eq!(r.decision(t,1,true,now),Decision::Pending);r.event(&json!({"@type":"updateForumTopic","chat_id":1,"forum_topic_id":7,"notification_settings":{"use_default_mute_for":false,"mute_for":0,"use_default_show_preview":false,"show_preview":false}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Allow{preview:false});r.event(&json!({"@type":"updateForumTopic","chat_id":1,"forum_topic_id":7,"notification_settings":{"use_default_mute_for":false,"mute_for":100,"use_default_show_preview":true}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Deny);}
    #[test]fn never_route_secret_expiring_protected_or_wrong_topic(){let mut v=json!({"id":44,"chat_id":1,"can_be_saved":true,"topic_id":{"@type":"messageTopicForum","forum_topic_id":2},"content":{"@type":"messageText"}});let t=Target::from_message(&v,1).unwrap();assert_eq!(t.topic,Topic::Forum(2));assert!(!t.matches(&json!({"id":44,"chat_id":1,"can_be_saved":true,"topic_id":null,"content":{"@type":"messageText"}})));v["auto_delete_in"]=json!(10.);assert!(Target::from_message(&v,1).is_none());v["auto_delete_in"]=json!(0.);v["can_be_saved"]=json!(false);assert!(Target::from_message(&v,1).is_none());v["can_be_saved"]=json!(true);v["chat_id"]=json!(crate::secret_data::chat_id(2).unwrap());assert!(Target::from_message(&v,n(&v["chat_id"])).is_none());}
    #[test]fn groups_keep_newest_message_and_distinct_topics(){let rows=[(Target{message:1,..target()},false),(Target{message:2,topic:Topic::Forum(5),..target()},false),(Target{message:3,..target()},false),(Target{message:4,topic:Topic::Forum(5),..target()},true),(Target{message:5,..target()},false)];assert_eq!(stack(&rows,3),vec![(4,3),(3,1),(1,1)]);assert_eq!(stack(&rows,1),vec![(4,3)]);}
    #[test]fn details_require_all_three_permissions_and_no_auth_codes(){assert!(details_allowed(true,true,true,false));for args in [(false,true,true,false),(true,false,true,false),(true,true,false,false),(true,true,true,true)]{assert!(!details_allowed(args.0,args.1,args.2,args.3));}assert!(auth(777000,"anything"));assert!(auth(12,"Код подтверждения: 12345"));assert!(auth(12,"Your verification CODE"));assert!(!auth(12,"обычное сообщение"));}
    #[test]fn group_membership_revoke_and_server_settings_chat(){let now=Instant::now();let mut r=Rules::default();let mut group=chat(-5);group["type"]=json!({"@type":"chatTypeSupergroup","supergroup_id":42,"is_channel":false});r.event(&group,now);r.event(&chat(1),now);r.event(&json!({"@type":"updateScopeNotificationSettings","scope":{"@type":Scope::Private.tag()},"notification_settings":{"mute_for":0,"show_preview":true}}),now);let t=Target{chat:-5,..target()};assert_eq!(r.decision(t,1,true,now),Decision::Pending);r.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusMember"}}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Allow{preview:true});r.event(&json!({"@type":"updateSupergroup","supergroup":{"id":42,"status":{"@type":"chatMemberStatusLeft"}}}),now);assert_eq!(r.decision(t,1,true,now),Decision::Deny);}
    #[test]fn main_unmuted_count_only_and_sanitized_labels(){assert_eq!(tray_count(&json!({"@type":"updateUnreadMessageCount","chat_list":{"@type":"chatListMain"},"unread_count":100,"unread_unmuted_count":4})),Some(4));assert_eq!(tray_count(&json!({"@type":"updateUnreadMessageCount","chat_list":{"@type":"chatListArchive"},"unread_unmuted_count":4})),None);assert_eq!(safe_text("a\u{202e}b\nc",10),"ab c");}
}
#[cfg(test)]mod local_tests{
    use super::*;
    #[test]fn absent_default_on_preserves_explicit_legacy_off(){assert!(Prefs::default().enabled);assert!(Prefs::parse(&Value::Null).enabled);assert!(Prefs::parse(&json!({})).enabled);assert!(!Prefs::parse(&json!({"enabled":false})).enabled);assert!(!Prefs::parse(&json!({"enabled":"invalid"})).enabled);assert!(!Prefs::default().content);assert!(!Prefs::default().signal);}
    #[test]fn quiet_hours_local_midnight_edges(){let night=QuietHours::parse("22:00–07:00").unwrap();assert_eq!(night.display(),"22:00–07:00");for m in [1320,1439,0,419]{assert!(night.active(m))}for m in [420,1000,1319]{assert!(!night.active(m))}let day=QuietHours::parse("9:00-17:30").unwrap();assert!(day.active(540));assert!(day.active(1049));assert!(!day.active(1050));for s in ["25:00-08:00","22:99-08:00","7:1-8:00","22:00-22:00","bad"]{assert!(QuietHours::parse(s).is_none())}}
    #[test]fn local_delivery_never_enables_disabled_or_nonselected(){let mut p=Prefs{enabled:true,grouped_tray:true,only_selected:true,quiet:QuietHours::parse("22:00-07:00"),..Default::default()};assert_eq!(p.delivery(12,false,800,true),LocalDelivery::default());p.toggle(12);assert_eq!(p.delivery(12,false,1330,true),LocalDelivery{popup:None,tray:true});assert_eq!(p.delivery(12,false,800,false),LocalDelivery{popup:Some(false),tray:true});assert_eq!(p.delivery(12,true,800,false),LocalDelivery{popup:Some(true),tray:true});assert_eq!(p.delivery(12,true,800,true),LocalDelivery{popup:Some(true),tray:true});p.set_mode(12,1);assert_eq!(p.delivery(12,false,800,true),LocalDelivery{popup:Some(true),tray:false});p.set_mode(12,2);assert_eq!(p.delivery(12,false,800,true),LocalDelivery::default());p.set_mode(12,0);p.stream=true;assert_eq!(p.delivery(12,false,800,true),LocalDelivery::default());}
    #[test]fn old_profile_compatible_and_filter_persisted_separately(){let old=Prefs::parse(&json!({"enabled":true,"content":true,"modes":{"123":1,"17":99}}));assert!(!old.only_selected&&!old.grouped_tray&&old.quiet.is_none());assert_eq!(old.mode(123),1);assert_eq!(old.mode(17),0);let mut p=old;p.only_selected=true;p.grouped_tray=true;p.quiet=QuietHours::parse("22:00-06:00");assert!(p.toggle(123));assert!(!p.toggle(crate::secret_data::chat_id(5).unwrap()));let data=p.value();assert_eq!(Prefs::parse(&data),p);assert!(!Prefs::parse(&Value::Null).chosen(123));assert!(!Prefs::parse(&json!({"enabled":true,"quiet":{"start":9999,"end":120}})).enabled);}
    #[test]fn real_event_grouper_deduplicates_messages_and_topics(){let a=Target{chat:-4,message:1,topic:Topic::Forum(7)};let b=Target{message:2,..a};let c=Target{topic:Topic::Forum(8),message:3,..a};assert_eq!(grouped_counts([a,a,b,c]),GroupCount{groups:2,events:3});assert_eq!(grouped_counts([]),GroupCount::default());}
}
/// Physical-pixel placement constrained to the one monitor's work area. All
/// rectangles use right/bottom exclusive, so negative monitor origins work.
pub fn clamp_banner(work:[i32;4],x:i32,y:i32,w:i32,h:i32,margin:i32)->Option<[i32;4]>{
    let [l,t,r,b]=work;let margin=margin.max(0);let l=l.checked_add(margin)?;let r=r.checked_sub(margin)?;let t=t.checked_add(margin)?;let b=b.checked_sub(margin)?;
    if w<=0||h<=0||r.checked_sub(l)?<w||b.checked_sub(t)?<h{return None}let x=x.clamp(l,r.checked_sub(w)?);let y=y.clamp(t,b.checked_sub(h)?);Some([x,y,x.checked_add(w)?,y.checked_add(h)?])
}
pub fn banner_overlap(a:[i32;4],b:[i32;4])->bool{a[0]<b[2]&&b[0]<a[2]&&a[1]<b[3]&&b[1]<a[3]}
#[cfg(test)]mod geometry_tests{use super::*;#[test]fn negative_monitor_and_dpi_scaled_dimensions(){let area=[-1920,0,0,1040];let r=clamp_banner(area,-100,1000,522,165,20).unwrap();assert_eq!(r,[-542,855,-20,1020]);assert!(!banner_overlap(r,[-542,690,-20,855]));assert!(banner_overlap(r,[-542,800,-20,900]));assert_eq!(clamp_banner([0,0,200,100],0,0,500,130,10),None);}}

#[test]fn notification_signal_is_opt_in_and_respects_silence(){
    let mut p=Prefs{enabled:true,..Default::default()};
    assert!(!p.signal_for(1,false,800,true));
    p.signal=true;
    assert!(p.signal_for(1,false,800,true));
    assert!(Prefs::parse(&p.value()).signal);
    assert!(!p.signal_for(1,true,800,true));
    p.set_mode(1,1);
    assert!(!p.signal_for(1,false,800,true));
    p.set_mode(1,0);p.quiet=QuietHours::parse("12:00-14:00");
    assert!(!p.signal_for(1,false,800,true));
    p.quiet=None;p.stream=true;
    assert!(!p.signal_for(1,false,800,true));
}
#[test]fn protected_and_secret_events_remain_generic(){
 let now=Instant::now();let mut r=Rules::default();let secret=crate::secret_data::chat_id(42).unwrap();
 let ordinary=json!({"@type":"chat","id":9,"type":{"@type":"chatTypePrivate"},"has_protected_content":true,"message_auto_delete_time":60,"notification_settings":{"use_default_mute_for":false,"mute_for":0,"show_preview":true}});
 r.event(&ordinary,now);
 let raw=json!({"id":10,"chat_id":9,"is_outgoing":false,"can_be_saved":false,"auto_delete_in":60,"content":{"@type":"messageText","text":{"text":"hidden"}}});
 let target=Target::event_identity(&raw,9).unwrap();assert!(Target::from_message(&raw,9).is_none());
 assert_eq!(r.decision(target,9,true,now),Decision::Allow{preview:false});assert!(!r.access(9));
 let mut sc=ordinary;sc["id"]=json!(secret);sc["type"]=json!({"@type":"chatTypeSecret","secret_chat_id":42});r.event(&sc,now);
 let target=Target{chat:secret,message:1,topic:Topic::Main};assert_eq!(r.decision(target,secret,true,now),Decision::Allow{preview:false});assert!(!r.access(secret));assert!(Prefs::default().delivery(secret,true,800,false).popup.is_some());
}

/// Only metadata for ordinary alerts actually accepted by Windows. The
/// durable record contains no body, title, sender, emoji, or secret/TTL media.
/// Its opaque token is needed to distinguish a user-dismissed OS card from
/// deliberate application hide/lock. Nothing in this packet marks a chat read.
pub(crate) const CENTER_TTL:i64=2*60*60;
const CENTER_LIMIT:usize=128;
pub(crate) type NoticeKey=(i64,i64);
#[derive(Clone,Debug,PartialEq,Eq)]
pub(crate) struct CenterMeta{
    pub key:NoticeKey,pub target:Target,pub settings:i64,pub at:i64,pub token:String,pub restore:bool,pub silent:bool,
}
impl CenterMeta{
    pub fn packet(&self)->Value{
        let topic=match self.target.topic{Topic::Main=>Value::Null,Topic::Forum(t)=>json!({"@type":"messageTopicForum","forum_topic_id":t}),Topic::Thread(t)=>json!({"@type":"messageTopicThread","message_thread_id":t}),Topic::Saved(t)=>json!({"@type":"messageTopicSavedMessages","saved_messages_topic_id":t})};
        json!({"group":self.key.0,"notification":self.key.1,"chat":self.target.chat,"message":self.target.message,"topic":topic,"settings":self.settings,"at":self.at,"token":self.token,"restore":self.restore,"silent":self.silent})
    }
    fn parse(v:&Value,now:i64)->Option<Self>{
        let row=Self{key:(n(&v["group"]),n(&v["notification"])),target:Target{chat:n(&v["chat"]),message:n(&v["message"]),topic:Topic::parse(&v["topic"])?},settings:n(&v["settings"]),at:v["at"].as_i64()?,token:v["token"].as_str()?.into(),restore:v["restore"].as_bool()?,silent:v["silent"].as_bool()?};
        (row.key.0>0&&row.key.1>0&&row.target.chat!=0&&row.target.message>0&&!crate::secret_data::is_secret(row.target.chat)&&!matches!(row.target.topic,Topic::Saved(_))&&row.settings!=0&&row.at>0&&now>=row.at&&now.saturating_sub(row.at)<CENTER_TTL&&crate::mcp_scope::transaction(&row.token)).then_some(row)
    }
}
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub(crate) struct CenterLedger{pub rows:BTreeMap<NoticeKey,CenterMeta>}
impl CenterLedger{
    pub fn packet(&self)->Value{json!({"version":1,"rows":self.rows.values().map(CenterMeta::packet).collect::<Vec<_>>()})}
    pub fn parse(v:&Value,now:i64)->Option<Self>{
        if v.is_null(){return Some(Self::default())}let rows=v["rows"].as_array()?;if v["version"]!=1||rows.len()>CENTER_LIMIT{return None}
        let mut out=Self::default();for row in rows{if let Some(row)=CenterMeta::parse(row,now){if out.rows.insert(row.key,row).is_some(){return None}}}Some(out)
    }
    pub fn insert(&mut self,row:CenterMeta){if self.rows.len()>=CENTER_LIMIT&&!self.rows.contains_key(&row.key){if let Some(old)=self.rows.values().min_by_key(|r|(r.at,r.key)).map(|r|r.key){self.rows.remove(&old);}}self.rows.insert(row.key,row);}
    /// If Windows was able to report its actual card tags, missing tags are
    /// authoritative dismissals. A failed query must not invent a dismissal
    /// during the live session, but cannot authorize a resurrection on boot.
    pub fn boot(&mut self,tags:Option<&BTreeSet<String>>){
        self.rows.retain(|_,r|r.restore||tags.is_some_and(|tags|tags.contains(&r.token[..16])));
        for r in self.rows.values_mut(){r.restore=true;}
    }
    pub fn snapshot(&mut self,active:&BTreeMap<NoticeKey,Target>){self.rows.retain(|key,row|active.get(key)==Some(&row.target));}
}
pub(crate) fn snapshot_ids(v:&Value)->Option<BTreeMap<NoticeKey,Target>>{
    if v["@type"]!="updateActiveNotifications"{return None}
    let mut out=BTreeMap::new();for g in v["groups"].as_array()?{let group=n(&g["id"]);let chat=n(&g["chat_id"]);if group<=0{continue}
        for item in g["notifications"].as_array().into_iter().flatten(){let id=n(&item["id"]);if id<=0||item["type"]["@type"]!="notificationTypeNewMessage"{continue}if let Some(t)=Target::event_identity(&item["type"]["message"],chat){out.insert((group,id),t);}}
    }Some(out)
}
#[cfg(test)]
mod center_ledger_tests{
    use super::*;
    fn row(id:i64)->CenterMeta{CenterMeta{key:(3,id),target:Target{chat:8,message:id*100,topic:Topic::Main},settings:8,at:100,token:format!("{id:032x}"),restore:false,silent:false}}
    #[test]fn no_old_dismissed_card_or_unrelated_snapshot_replay(){
        let mut l=CenterLedger::default();let a=row(1);let mut b=row(2);b.token="ab".repeat(16);l.insert(a.clone());l.insert(b.clone());
        let surviving=BTreeSet::from([b.token[..16].to_owned()]);l.boot(Some(&surviving));assert!(!l.rows.contains_key(&a.key));assert_eq!(l.rows.len(),1);
        let mut restored=CenterLedger::parse(&l.packet(),101).unwrap();restored.snapshot(&BTreeMap::from([(a.key,a.target),(b.key,b.target),(row(3).key,row(3).target)]));assert_eq!(restored.rows.keys().copied().collect::<Vec<_>>(),vec![b.key]);assert!(restored.rows[&b.key].restore);
        assert!(CenterLedger::parse(&l.packet(),100+CENTER_TTL).unwrap().rows.is_empty());
    }
    #[test]fn intentional_hide_preserved_without_os_tag_and_exact_snapshot(){
        let mut l=CenterLedger::default();let mut b=row(2);b.restore=true;l.insert(b.clone());l.boot(None);assert_eq!(l.rows.len(),1);let wrong=Target{message:99,..b.target};l.snapshot(&BTreeMap::from([(b.key,wrong)]));assert!(l.rows.is_empty());
    }
}

#[test]
fn cold_metadata_request_has_stable_exact_worker_tag(){
 let now=Instant::now();let t=Target{chat:123,message:44,topic:Topic::Main};let mut r=Rules::default();
 let requests=r.requests(t,123);assert_eq!(requests.len(),1);let tag=requests[0]["@extra"].clone();assert_eq!(tag["op"],"notice_metadata");assert_eq!(tag["chat"],123);
 let mut v=json!({"@type":"chat","id":124,"type":{"@type":"chatTypePrivate"},"has_protected_content":false,"notification_settings":{"use_default_mute_for":false,"mute_for":0},"@extra":tag});
 r.event(&v,now);assert_eq!(r.decision(t,123,false,now),Decision::Pending);assert!(!r.access(124));
 v["@extra"]=requests[0]["@extra"].clone();v["id"]=json!(123);r.event(&v,now);assert_eq!(r.decision(t,123,false,now),Decision::Allow{preview:false});
}

#[test]fn popup_time_migration_and_deadline(){
    for raw in [json!({}),json!({"popup_seconds":-1}),json!({"popup_seconds":4294967296u64}),json!({"popup_seconds":7})]{assert_eq!(Prefs::parse(&raw).popup_time.seconds(),30);}
    for seconds in PopupTime::OPTIONS {let p=Prefs{popup_time:PopupTime::from_seconds(seconds).unwrap(),..Default::default()};assert_eq!(Prefs::parse(&p.value()),p);if seconds>0{assert!(p.popup_time.alive(Duration::from_millis(u64::from(seconds)*1000-1)));assert!(!p.popup_time.alive(Duration::from_secs(seconds as u64)));}else{assert!(p.popup_time.alive(Duration::from_secs(86400)));assert_eq!(p.popup_time.remaining(Duration::ZERO),None);}}
}
