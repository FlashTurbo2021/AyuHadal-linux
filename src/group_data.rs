//! Request construction and privacy constraints for Telegram navigation/admin operations.
use serde_json::{json,Value};
pub fn number(v:&Value)->i64 {v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn telegram_link(input:&str)->Option<String>{
    let s=input.trim();
    if s.len()>4096 || s.chars().any(|c|c.is_control()||c.is_whitespace()||matches!(c,'\\'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')) {return None}
    if s.starts_with("tg://") {return Some(s.to_owned())}
    for prefix in ["https://t.me/","http://t.me/","t.me/","https://telegram.me/","http://telegram.me/","telegram.me/"] {
        if let Some(path)=s.strip_prefix(prefix){if !path.is_empty(){return Some(format!("https://t.me/{path}"))}}
    }
    None
}
pub fn status_allows(status:&Value,permission:&str)->bool{
    status["@type"]=="chatMemberStatusCreator" && status["is_member"]==true
    || status["@type"]=="chatMemberStatusAdministrator" && status["rights"][permission]==true
}
pub fn sender(v:&Value)->Option<(bool,i64)>{
    let (channel,id)=match v["@type"].as_str()?{
        "messageSenderUser"=>(false,number(&v["user_id"])),
        "messageSenderChat"=>(true,number(&v["chat_id"])),
        _=>return None
    };
    (id!=0).then_some((channel,id))
}

/// Keep transient transport failures distinct from a legitimately empty list.
/// Never echo server exception strings, which may contain a private query.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MemberFailure { Denied, Offline, Temporary, Missing, Unavailable }
impl MemberFailure {
    pub fn from_response(v:&Value)->Self {
        let code=number(&v["code"]);
        match v["message"].as_str().unwrap_or_default() {
            "CHAT_ADMIN_REQUIRED"|"CHANNEL_PRIVATE"|"CHAT_WRITE_FORBIDDEN"|
            "USER_BANNED_IN_CHANNEL"|"RIGHT_FORBIDDEN"|"CHAT_ACCESS_FORBIDDEN"=>Self::Denied,
            "USER_NOT_PARTICIPANT"|"MEMBER_NOT_FOUND"=>Self::Missing,
            "NETWORK_ERROR"|"CONNECTION_LOST"|"CONNECTION_FAILED"|"REQUEST_TIMEOUT"=>Self::Offline,
            _=>match code{
                401|403=>Self::Denied,
                408|500..=599=>Self::Temporary,
                _=>Self::Unavailable,
            }
        }
    }
    pub fn retry(self)->bool{matches!(self,Self::Offline|Self::Temporary)}
    pub fn label(self)->&'static str{match self{
        Self::Denied=>"Нет доступа к списку участников",
        Self::Offline=>"Нет подключения к Telegram",
        Self::Temporary=>"Не удалось обновить список",
        Self::Missing=>"Участник не найден",
        Self::Unavailable=>"Список сейчас недоступен",
    }}
}

#[cfg(test)]
mod member_failure_tests{
    use super::*;
    #[test]fn member_errors_do_not_offer_an_access_bypass(){
        for (code,message,failure,retry) in [
            (400,"CHAT_ADMIN_REQUIRED",MemberFailure::Denied,false),
            (403,"",MemberFailure::Denied,false),
            (400,"USER_NOT_PARTICIPANT",MemberFailure::Missing,false),
            (500,"NETWORK_ERROR",MemberFailure::Offline,true),
            (503,"",MemberFailure::Temporary,true),
            (429,"",MemberFailure::Unavailable,false),
        ]{
            let result=MemberFailure::from_response(&json!({"code":code,"message":message}));
            assert_eq!(result,failure);
            assert_eq!(result.retry(),retry);
        }
    }
}

/// Keep the server's raw offset independent of visible row count. The recent
/// members list can move between requests, so overlapping server rows must not
/// appear twice on forward navigation. History contains typed identities only.
pub fn member_page_rows(rows:&[Value],history:&Value)->Vec<Value>{
    use std::collections::BTreeSet;
    let mut seen=BTreeSet::new();
    for page in history.as_array().into_iter().flatten(){
        for value in page["seen"].as_array().into_iter().flatten(){
            if let Some(key)=sender(value){seen.insert(key);}
        }
    }
    rows.iter().filter(|m|m["@type"]=="chatMember"&&sender(&m["member_id"]).is_some_and(|key|seen.insert(key))).cloned().collect()
}
#[cfg(test)]
mod member_page_tests{
    use super::*;
    fn member(id:i64,chat:bool)->Value{json!({"@type":"chatMember","member_id":if chat{json!({"@type":"messageSenderChat","chat_id":id})}else{json!({"@type":"messageSenderUser","user_id":id})}})}
    #[test]fn moving_pages_deduplicate_by_typed_identity(){
        let first=(1..=100).map(|id|member(id,false)).collect::<Vec<_>>();
        let shown=member_page_rows(&first,&json!([]));assert_eq!(shown.len(),100);
        let history=json!([{"offset":0,"seen":shown.iter().map(|m|m["member_id"].clone()).collect::<Vec<_>>()}]);
        let second=vec![member(100,false),member(101,false),member(101,false),member(100,true),json!({"@type":"chatMember"})];
        assert_eq!(member_page_rows(&second,&history),vec![member(101,false),member(100,true)]);
        // Going back or changing filter truncates history; a fresh query
        // does not inherit earlier identities.
        assert_eq!(member_page_rows(&first,&json!([])),first);
    }
}
/// Chat/user namespaces are distinct even when cached IDs collide. TDLib alone
/// determines whether the member/identity is visible; never infer a person.
pub fn member_role(status:&Value)->&'static str {
    match status["@type"].as_str(){
        Some("chatMemberStatusCreator") if status["is_anonymous"]==true=>"Владелец · анонимная отправка",
        Some("chatMemberStatusCreator")=>"Владелец",
        Some("chatMemberStatusAdministrator") if status["rights"]["is_anonymous"]==true=>"Администратор · анонимная отправка",
        Some("chatMemberStatusAdministrator")=>"Администратор",
        Some("chatMemberStatusMember")=>"Участник",Some("chatMemberStatusRestricted")=>"Ограничен",
        Some("chatMemberStatusLeft")=>"Не участник",Some("chatMemberStatusBanned")=>"Заблокирован",_=>"Роль недоступна",
    }
}
/// Exact TDLib exception rule kind and corresponding member field.
pub const EXCEPTION_KINDS:[&str;4]=["userPrivacySettingRuleAllowUsers","userPrivacySettingRuleRestrictUsers","userPrivacySettingRuleAllowChatMembers","userPrivacySettingRuleRestrictChatMembers"];
pub fn exception_kind(v:&Value)->Option<&'static str>{EXCEPTION_KINDS.iter().copied().find(|k|v["@type"]==*k)}
pub fn exception_field(kind:&str)->Option<&'static str>{match kind{
    "userPrivacySettingRuleAllowUsers"|"userPrivacySettingRuleRestrictUsers"=>Some("user_ids"),
    "userPrivacySettingRuleAllowChatMembers"|"userPrivacySettingRuleRestrictChatMembers"=>Some("chat_ids"),_=>None,
}}
/// Clone and change exactly one ordered explicit rule. For a new rule, insert
/// at the top so an explicitly confirmed exception applies before broad rules.
/// Conflicting duplicate direct exceptions are rejected; remove the old one
/// explicitly first. Unknown rules and untouched relative order stay intact.
pub fn exception_edit(full:&Value,index:Option<usize>,kind:&str,id:i64,add:bool)->Option<Value>{
    let field=exception_field(kind)?;if (field=="user_ids"&&id<=0)||(field=="chat_ids"&&id>=0){return None}
    let mut rules=full["rules"].as_array()?.clone();
    if add{
        let count=rules.iter().filter(|r|exception_field(r["@type"].as_str().unwrap_or(""))==Some(field)).map(|r|r[field].as_array().map_or(0,Vec::len)).sum::<usize>();
        if count>=if field=="chat_ids"{20}else{1000}||rules.iter().any(|r|exception_field(r["@type"].as_str().unwrap_or(""))==Some(field)&&r[field].as_array().is_some_and(|ids|ids.iter().any(|i|number(i)==id))){return None}
    }
    if let Some(i)=index{
        let rule=rules.get_mut(i)?;if rule["@type"]!=kind{return None}
        let ids=rule[field].as_array_mut()?;
        if add{if ids.len()>=1000{return None}ids.push(json!(id));}
        else{let old=ids.len();ids.retain(|v|number(v)!=id);if ids.len()==old{return None}if ids.is_empty(){rules.remove(i);}}
    }else if add {
        if rules.len()>=1000{return None}
        let mut rule=json!({"@type":kind});rule[field]=json!([id]);rules.insert(0,rule);
    }else{return None}
    Some(json!({"@type":"userPrivacySettingRules","rules":rules}))
}
pub const fn all_permissions()->&'static [(&'static str,&'static str)]{&[("can_send_basic_messages","Обычные сообщения"),("can_send_audios","Аудио"),("can_send_documents","Файлы"),("can_send_photos","Фото"),("can_send_videos","Видео"),("can_send_video_notes","Видеосообщения"),("can_send_voice_notes","Голосовые"),("can_send_polls","Опросы"),("can_send_other_messages","Стикеры и GIF"),("can_add_link_previews","Предпросмотр ссылок"),("can_react_to_messages","Реакции"),("can_edit_tag","Тег участника"),("can_change_info","Данные группы"),("can_invite_users","Приглашения"),("can_pin_messages","Закрепления"),("can_create_topics","Создание тем")]}
pub fn permission_changes(before:&Value,after:&Value)->Vec<String>{all_permissions().iter().filter_map(|(key,label)|{let old=before[*key].as_bool()?;let new=after[*key].as_bool()?;(old!=new).then(||format!("{label}: {}",if new{"разрешено"}else{"запрещено"}))}).collect()}
pub const fn event_filters()->&'static [(&'static str,&'static str)]{&[("message_edits","Изменения сообщений"),("message_deletions","Удаления"),("message_pins","Закрепления"),("member_joins","Вступления"),("member_leaves","Выходы"),("member_invites","Приглашения"),("member_promotions","Назначения"),("member_restrictions","Ограничения"),("member_tag_changes","Теги"),("info_changes","Информация"),("setting_changes","Настройки"),("invite_link_changes","Пригласительные ссылки"),("video_chat_changes","Видеочаты"),("forum_changes","Темы"),("subscription_extensions","Подписки")]}
pub fn event_label(a:&Value)->&'static str{match a["@type"].as_str().unwrap_or(""){
"chatEventMessageEdited"=>"Сообщение изменено","chatEventMessageDeleted"=>"Сообщение удалено","chatEventMessagePinned"=>"Закреплено","chatEventMessageUnpinned"=>"Откреплено","chatEventPollStopped"=>"Опрос остановлен","chatEventMemberJoined"=>"Вступление","chatEventMemberJoinedByInviteLink"=>"Вступление по ссылке","chatEventMemberJoinedByRequest"=>"Принята заявка","chatEventMemberInvited"=>"Участник приглашён","chatEventMemberLeft"=>"Участник вышел","chatEventMemberPromoted"=>"Права изменены","chatEventMemberRestricted"=>"Ограничения изменены","chatEventMemberTagChanged"=>"Тег участника изменён","chatEventMemberSubscriptionExtended"=>"Подписка продлена","chatEventAvailableReactionsChanged"=>"Реакции изменены","chatEventBackgroundChanged"=>"Фон изменён","chatEventDescriptionChanged"=>"Описание изменено","chatEventEmojiStatusChanged"=>"Emoji-статус изменён","chatEventLinkedChatChanged"=>"Связанный чат изменён","chatEventLocationChanged"=>"Местоположение изменено","chatEventMessageAutoDeleteTimeChanged"=>"Таймер сообщений изменён","chatEventPermissionsChanged"=>"Общие права изменены","chatEventPhotoChanged"=>"Фото изменено","chatEventSlowModeDelayChanged"=>"Медленный режим изменён","chatEventStickerSetChanged"=>"Набор стикеров изменён","chatEventCustomEmojiStickerSetChanged"=>"Набор emoji изменён","chatEventTitleChanged"=>"Название изменено","chatEventUsernameChanged"|"chatEventActiveUsernamesChanged"=>"Адрес изменён","chatEventAccentColorChanged"|"chatEventProfileAccentColorChanged"=>"Цвет изменён","chatEventHasProtectedContentToggled"=>"Защита содержимого изменена","chatEventInvitesToggled"=>"Приглашения изменены","chatEventIsAllHistoryAvailableToggled"=>"Доступ к истории изменён","chatEventHasAggressiveAntiSpamEnabledToggled"=>"Антиспам изменён","chatEventSignMessagesToggled"|"chatEventShowMessageSenderToggled"=>"Подписи сообщений изменены","chatEventAutomaticTranslationToggled"=>"Автоперевод изменён","chatEventInviteLinkEdited"=>"Ссылка изменена","chatEventInviteLinkRevoked"=>"Ссылка отозвана","chatEventInviteLinkDeleted"=>"Ссылка удалена","chatEventVideoChatCreated"=>"Видеочат создан","chatEventVideoChatEnded"=>"Видеочат завершён","chatEventVideoChatMuteNewParticipantsToggled"=>"Режим микрофона изменён","chatEventVideoChatParticipantIsMutedToggled"=>"Микрофон участника изменён","chatEventVideoChatParticipantVolumeLevelChanged"=>"Громкость изменена","chatEventIsForumToggled"=>"Режим тем изменён","chatEventForumTopicCreated"=>"Тема создана","chatEventForumTopicEdited"=>"Тема изменена","chatEventForumTopicToggleIsClosed"=>"Тема открыта/закрыта","chatEventForumTopicToggleIsHidden"=>"Видимость темы изменена","chatEventForumTopicDeleted"=>"Тема удалена","chatEventForumTopicPinned"=>"Закрепление темы изменено",_=>"Событие Telegram (новый тип)"}}
pub fn fresh_admin(member:&Value,me:i64,right:&str)->bool{
    if me<=0||sender(&member["member_id"])!=Some((false,me)){return false}let status=&member["status"];let owner=status["@type"]=="chatMemberStatusCreator"&&status["is_member"]==true;
    match right{"owner"=>owner,"administrator"=>owner||status["@type"]=="chatMemberStatusAdministrator",_=>status_allows(status,right)}
}
/// TDLib count can be approximate; a full returned page warrants the next
/// cursor even if total_count is low. A partial page can still have results.
pub fn page_has_more(seen:i64,returned:usize,total:i64,limit:usize)->bool{returned>0&&(returned>=limit||seen.saturating_add(returned as i64)<total)}
pub fn join_request_present(v:&Value,user:i64,date:i64)->bool{user>0&&date>0&&v["requests"].as_array().is_some_and(|a|a.iter().any(|r|number(&r["user_id"])==user&&number(&r["date"])==date))}
pub fn limited_admin()->Value{
    let mut rights=json!({"@type":"chatAdministratorRights"});
    for key in ["can_manage_chat","can_change_info","can_post_messages","can_edit_messages","can_delete_messages","can_invite_users","can_restrict_members","can_pin_messages","can_manage_topics","can_promote_members","can_manage_video_chats","can_post_stories","can_edit_stories","can_delete_stories","can_manage_direct_messages","can_manage_tags","can_send_welcome_messages","is_anonymous"] {
        rights[key]=json!(key=="can_manage_chat" || key=="can_delete_messages");
    }
    json!({"@type":"chatMemberStatusAdministrator","can_be_edited":true,"rights":rights})
}

/// Local negative keys share the existing draft/receipt store without narrowing
/// Telegram's int53 thread or saved-topic identifiers.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Scope {
    pub chat:i64, pub id:i64, pub saved:bool, pub title:String, pub origin_chat:i64, pub origin_message:i64,
}
impl Scope {
    pub fn discussion(&self)->bool {
        !self.saved && self.origin_chat<0 && self.origin_chat!=self.chat && self.origin_message>0
    }
    pub fn target(&self)->Value {
        if self.saved{json!({"@type":"messageTopicSavedMessages","saved_messages_topic_id":self.id})}
        else{json!({"@type":"messageTopicThread","message_thread_id":self.id})}
    }
    pub fn history(&self,key:i32,from:i64)->Value {
        let mut req=if self.saved{json!({"@type":"getSavedMessagesTopicHistory","saved_messages_topic_id":self.id})}
        else{json!({"@type":"getMessageThreadHistory","chat_id":if self.origin_chat!=0{self.origin_chat}else{self.chat},"message_id":if self.origin_message!=0{self.origin_message}else{self.id}})};
        req["from_message_id"]=json!(from);req["offset"]=json!(0);req["limit"]=json!(45);
        req["@extra"]=json!({"op":"history","chat":self.chat,"topic":key,"from":from});req
    }
    pub fn matches(&self,target:&Value,id:i64)->bool {
        (target["@type"]==if self.saved{"messageTopicSavedMessages"}else{"messageTopicThread"} && number(&target[if self.saved{"saved_messages_topic_id"}else{"message_thread_id"}])==self.id) || !self.saved && id==self.id
    }
    pub fn pack(&self,key:i32)->Value {json!({"key":key,"chat":self.chat,"id":self.id,"saved":self.saved,"title":self.title,"origin_chat":self.origin_chat,"origin_message":self.origin_message})}
    pub fn unpack(v:&Value)->Option<(i32,Self)>{
        let key=i32::try_from(number(&v["key"])).ok()?;let chat=number(&v["chat"]);let id=number(&v["id"]);
        if key>=0||chat==0||id==0{return None}
        Some((key,Self{chat,id,saved:v["saved"]==true,title:v["title"].as_str()?.to_owned(),origin_chat:number(&v["origin_chat"]),origin_message:number(&v["origin_message"])}))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn links_only_exact_host(){
        for s in ["https://t.me/x/1","tg://resolve?domain=x","t.me/+token"] {assert!(telegram_link(s).is_some());}
        for s in ["https://t.me.evil.org/x","https://t.me@evil.org/x","https://t.me/ x","https://t.me/\\evil"]{assert!(telegram_link(s).is_none());}
    }
    #[test]fn scoped_requests_keep_int53_ids_and_never_target_chat_history(){
        let thread=Scope{chat:-1001234,id:4_543_212_123_456,saved:false,title:"Комменты".into(),origin_chat:-5,origin_message:123};
        let saved=Scope{chat:123,id:4_543_212_123_457,saved:true,title:"Избранное".into(),origin_chat:0,origin_message:0};
        assert_eq!(thread.history(-1,34)["message_id"],123);
        assert_eq!(thread.history(-1,34)["chat_id"],-5);
        assert_eq!(thread.target()["message_thread_id"],thread.id);
        assert_eq!(saved.history(-2,99)["saved_messages_topic_id"],saved.id);
        assert_eq!(saved.history(-2,99)["from_message_id"],99);
        assert!(!thread.matches(&saved.target(),34));
        assert!(thread.matches(&thread.target(),34));
        assert_eq!(Scope::unpack(&saved.pack(-2)),Some((-2,saved)));
    }
    #[test]fn privacy_exception_edits_preserve_unrelated_rules_and_reject_duplicates(){
        let original=json!({"@type":"userPrivacySettingRules","rules":[{"@type":"userPrivacySettingRuleRestrictUsers","user_ids":[11,12]},{"@type":"userPrivacySettingRuleAllowChatMembers","chat_ids":[-100]},{"@type":"userPrivacySettingRuleAllowContacts"}]});
        let next=exception_edit(&original,Some(0),EXCEPTION_KINDS[1],13,true).unwrap();
        assert_eq!(next["rules"][0]["user_ids"],json!([11,12,13]));assert_eq!(next["rules"][1],original["rules"][1]);assert_eq!(next["rules"][2],original["rules"][2]);
        assert!(exception_edit(&original,None,EXCEPTION_KINDS[0],11,true).is_none());
        let next=exception_edit(&original,Some(1),EXCEPTION_KINDS[2],-100,false).unwrap();assert_eq!(next["rules"],json!([original["rules"][0],original["rules"][2]]));
        let next=exception_edit(&original,None,EXCEPTION_KINDS[0],14,true).unwrap();assert_eq!(next["rules"][0]["user_ids"],json!([14]));assert_eq!(next["rules"][1],original["rules"][0]);
        assert!(exception_edit(&original,Some(0),EXCEPTION_KINDS[2],-100,false).is_none());
        assert!(exception_edit(&original,None,EXCEPTION_KINDS[2],14,true).is_none());
    }
    #[test]fn member_roles_preserve_unknown_and_anonymous(){assert_eq!(member_role(&json!({"@type":"futureRole"})),"Роль недоступна");assert_eq!(member_role(&json!({"@type":"chatMemberStatusAdministrator","rights":{"is_anonymous":true}})),"Администратор · анонимная отправка");}
    #[test]fn fresh_admin_and_join_request_require_exact_identity_and_membership(){let m=json!({"member_id":{"@type":"messageSenderUser","user_id":7},"status":{"@type":"chatMemberStatusAdministrator","rights":{"can_invite_users":true}}});assert!(fresh_admin(&m,7,"can_invite_users"));assert!(!fresh_admin(&m,7,"can_restrict_members"));assert!(!fresh_admin(&m,7,"owner"));assert!(!fresh_admin(&m,8,"administrator"));let queue=json!({"requests":[{"user_id":7,"date":15}]});assert!(join_request_present(&queue,7,15));assert!(!join_request_present(&queue,7,16));assert!(!join_request_present(&queue,8,15));assert!(page_has_more(0,10,15,25));assert!(page_has_more(25,25,30,25));assert!(!page_has_more(50,0,100,25));}
    #[test]fn all_permission_and_event_fields_match_pinned_tdlib(){assert_eq!(all_permissions().len(),16);assert_eq!(event_filters().len(),15);let before=json!({"can_send_basic_messages":true,"can_send_photos":true});let after=json!({"can_send_basic_messages":false,"can_send_photos":true});assert_eq!(permission_changes(&before,&after),vec!["Обычные сообщения: запрещено"]);assert_eq!(event_label(&json!({"@type":"chatEventMessageDeleted"})),"Сообщение удалено");}
    #[test]fn no_unknown_permissions_or_sender(){
        assert!(!status_allows(&json!({"@type":"chatMemberStatusMember"}),"can_manage_topics"));
        assert!(!status_allows(&json!({"@type":"chatMemberStatusCreator","is_member":false}),"can_manage_topics"));
        assert!(status_allows(&json!({"@type":"chatMemberStatusAdministrator","rights":{"can_manage_topics":true}}),"can_manage_topics"));
        assert_eq!(sender(&json!({"@type":"messageSenderChat","chat_id":-100123})),Some((true,-100123)));
        assert_eq!(limited_admin()["rights"]["can_promote_members"],false);
    }
}

/// Bounded cache of unreferenced local scope mappings. Negative local keys
/// are never reused, even after eviction or a restart; late replies from a
/// previously evicted scope cannot target a different discussion.
pub(crate) const UNUSED_SCOPE_LIMIT:usize=512;
type ScopeIdentity=(i64,i64,bool);
#[derive(Default)]
pub struct ScopeStore{
    rows:std::collections::BTreeMap<i32,Scope>,
    identities:std::collections::BTreeMap<ScopeIdentity,i32>,
    touched:std::collections::BTreeMap<i32,u64>,
    generation:u64,
    low_water:i32,
}
impl ScopeStore{
    fn identity(s:&Scope)->ScopeIdentity{(s.chat,s.id,s.saved)}
    pub fn len(&self)->usize{self.rows.len()}
    pub fn get(&self,key:&i32)->Option<&Scope>{self.rows.get(key)}
    pub fn touch(&mut self,key:i32){
        if !self.rows.contains_key(&key){return}
        self.generation=self.generation.saturating_add(1);self.touched.insert(key,self.generation);
    }
    pub fn intern(&mut self,scope:Scope)->Option<i32>{
        if scope.chat==0||scope.id==0{return None}
        let identity=Self::identity(&scope);
        let key=if let Some(&key)=self.identities.get(&identity){key}else{let key=self.low_water.checked_sub(1)?;self.low_water=key;self.identities.insert(identity,key);key};
        self.rows.insert(key,scope);self.touch(key);Some(key)
    }
    pub fn packet(&self)->Value{
        Value::Array(self.rows.iter().map(|(key,scope)|{let mut v=scope.pack(*key);v["generation"]=json!(self.touched.get(key).copied().unwrap_or_default());v}).collect())
    }
    pub fn watermark(&self)->i32{self.low_water}
    pub fn load(rows:&Value,watermark:&Value)->Self{
        let mut out=Self::default();out.low_water=watermark.as_i64().and_then(|n|i32::try_from(n).ok()).filter(|n|*n<=0).unwrap_or_default();
        for row in rows.as_array().into_iter().flatten(){
            let Some((key,scope))=Scope::unpack(row)else{continue};
            out.low_water=out.low_water.min(key);
            if out.rows.contains_key(&key){continue}
            // Migration of a legacy map: monotonically allocated negative keys
            // also encode insertion order, but explicit recency supersedes it.
            let g=row["generation"].as_u64().unwrap_or(u64::from(key.unsigned_abs()));
            out.generation=out.generation.max(g);out.touched.insert(key,g);
            out.identities.entry(Self::identity(&scope)).or_insert(key);out.rows.insert(key,scope);
        }
        out
    }
    pub fn prune(&mut self,protected:&std::collections::BTreeSet<i32>)->usize{
        let mut unused=self.rows.keys().filter(|key|!protected.contains(key)).map(|key|(*key,self.touched.get(key).copied().unwrap_or_default())).collect::<Vec<_>>();
        let count=unused.len().saturating_sub(UNUSED_SCOPE_LIMIT);
        if count==0{return 0}
        unused.sort_unstable_by_key(|(key,g)|(*g,key.unsigned_abs()));
        for (key,_) in unused.into_iter().take(count){
            self.rows.remove(&key);self.touched.remove(&key);
        }
        // Rebuild once after trimming. Legacy duplicate identities may have
        // protected aliases; never rescan the entire map for each eviction.
        self.identities.clear();for (&key,scope) in &self.rows{self.identities.entry(Self::identity(scope)).or_insert(key);}
        count
    }
}

#[cfg(test)]
mod scope_gc_tests{
    use super::*;
    fn scope(i:i64)->Scope{Scope{chat:123,id:i,saved:i%2==0,title:format!("Тема {i}"),origin_chat:123,origin_message:i}}
    #[test]fn five_thousand_scopes_preserve_references_and_key_fence(){
        let mut s=ScopeStore::default();let mut protect=std::collections::BTreeSet::new();
        for i in 1..=5000{let k=s.intern(scope(i)).unwrap();if [1,5,50,500,1000,3000].contains(&i){protect.insert(k);}}
        let old=s.watermark();assert_eq!(s.intern(scope(8)),Some(-8));assert_eq!(s.prune(&protect),5000-UNUSED_SCOPE_LIMIT-protect.len());assert_eq!(s.len(),UNUSED_SCOPE_LIMIT+protect.len());for key in &protect{assert_eq!(s.get(key).unwrap().id,i64::from(-*key))}
        assert!(s.get(&-8).is_some());assert!(s.get(&-9).is_none());
        let mut stored=ScopeStore::load(&s.packet(),&json!(s.watermark()));assert_eq!(stored.watermark(),old);
        assert!(stored.intern(scope(9)).unwrap()<old);for key in &protect{assert_eq!(stored.get(key).unwrap().id,i64::from(-*key))}
    }
    #[test]fn legacy_migration_and_evicted_minimum_never_reused(){
        let mut legacy=vec![];for i in 1..=1000{legacy.push(scope(i).pack(-i as i32));}
        let mut s=ScopeStore::load(&json!(legacy),&Value::Null);assert_eq!(s.watermark(),-1000);
        // Refresh earlier aliases so even the most negative allocated ID can
        // be evicted; the persisted fence must nevertheless remain -1000.
        for i in 1..=600{s.touch(-i)}
        s.prune(&Default::default());assert!(s.get(&-1000).is_none());
        let mut s=ScopeStore::load(&s.packet(),&json!(s.watermark()));assert_eq!(s.intern(scope(1000)),Some(-1001));
    }
}
