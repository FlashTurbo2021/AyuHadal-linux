//! Authoritative group administration using TDLib. Every mutating operation
//! refreshes own membership and checks the target snapshot before writing.
use super::*;
use crate::group_data::{all_permissions,permission_changes,event_label,event_filters,fresh_admin,page_has_more,join_request_present};
use unicode_segmentation::UnicodeSegmentation;
const PAGE:i32=25;

#[cfg(test)]
mod tests{
    use super::*;
    fn message(text:&str)->Value{
        json!({"id":3,"chat_id":-777,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":text,"entities":[]}}})
    }
    #[test]fn edit_past_one_thousand_shows_grapheme_context(){
        let prefix="👩‍💻".repeat(1020);
        let summary=edit_summary(&format!("{prefix}утро"),&format!("{prefix}вечер"));
        assert!(summary.contains("Сокращено")&&summary.contains("1021"));
        assert!(summary.contains("утро")&&summary.contains("вечер"));
        assert!(summary.contains("…👩‍💻"));
        assert!(edit_summary("а",&"б".repeat(1002)).ends_with('…'));
    }
    #[test]fn event_never_reveals_deleted_protected_or_spoiler_text(){
        let mut a=json!({"@type":"chatEventMessageEdited","old_message":message("тайна"),"new_message":message("новое")});
        assert!(admin_message_summary(&a,-777,true).is_none());
        assert!(admin_message_summary(&a,-778,false).is_none());
        a["old_message"]["can_be_saved"]=json!(false);
        assert!(admin_message_summary(&a,-777,false).is_none());
        a["old_message"]["can_be_saved"]=json!(true);
        a["old_message"]["content"]["text"]["entities"]=json!([{"offset":0,"length":5,"type":{"@type":"textEntityTypeSpoiler"}}]);
        let view=admin_message_summary(&a,-777,false).unwrap();
        assert!(view.contains("новое")&&!view.contains("тайна"));
        assert!(admin_message_summary(&json!({"@type":"chatEventMessageDeleted","message":message("тайна")}),-777,false).is_none());
    }
}

fn excerpt(value:&str,start:usize,limit:usize)->(String,bool){
    let mut parts=value.graphemes(true).skip(start);
    let mut text=if start>0{"…".to_owned()}else{String::new()};
    text.extend(parts.by_ref().take(limit));
    let more=parts.next().is_some();
    if more{text.push('…');}
    (text,start>0||more)
}

/// Compare the two already-masked strings. Moving the window over raw text
/// before masking would expose spoilers and invalidate UTF-16 offsets.
fn edit_summary(old:&str,new:&str)->String{
    if old==new{return "Видимый текст не изменился.".into()}
    let same=old.graphemes(true).zip(new.graphemes(true)).take_while(|(a,b)|a==b).count();
    let long=old.graphemes(true).nth(1000).is_some()||new.graphemes(true).nth(1000).is_some();
    let start=if long{same.saturating_sub(64)}else{0};
    let limit=if long{224}else{1000};
    let (a,left)=excerpt(old,start,limit);
    let (b,right)=excerpt(new,start,limit);
    let note=if left||right{format!("Сокращено · первое отличие на позиции {}\n\n",same+1)}else{String::new()};
    format!("{note}До\n{a}\n\nПосле\n{b}")
}

fn admin_message_summary(action:&Value,chat:i64,protected:bool)->Option<String>{
    if protected||chat==0{return None}
    let text=|v:&Value|dialogs::message(v)
        .filter(|m|m.chat_id==chat&&!m.restricted&&!m.protected&&m.archive_safe&&!m.local_deleted)
        .map(|m|rich_layout::masked(&m.text,&m.format));
    match action["@type"].as_str()?{
        "chatEventMessageEdited"=>{
            let old=&action["old_message"];
            let new=&action["new_message"];
            if number(&old["id"])!=number(&new["id"]){return None}
            Some(edit_summary(&text(old)?,&text(new)?))
        },
        "chatEventMessagePinned"|"chatEventMessageUnpinned"=>{
            let (value,short)=excerpt(&text(&action["message"])?,0,1000);
            Some(if short{format!("Сокращено\n{value}")}else{value})
        },
        // Deletions and unknown payloads never reveal message content.
        _=>None,
    }
}
fn local_stamp(ts:i64)->String{if ts==0{"—".into()}else{live::time(ts)+" · "+live::day(ts).map(|(y,m,d)|format!("{d:02}.{m:02}.{y}")).unwrap_or_default().as_str()}}
fn invite_state(v:&Value)->&'static str{if v["is_revoked"]==true{"Отозвана"}else if number(&v["expiration_date"])>0&&number(&v["expiration_date"])<=date_ui::now(){"Истекла"}else{"Действует"}}
impl App {
    fn admin_current(&self,chat:i64)->bool{self.group_account().is_some()&&self.model.borrow().current_id()==Some(chat)}
    fn admin_request(&self,request:Value,op:&str,data:Value)->bool{let sent=self.group_request(request,op,data);if !sent{unsafe{self.alert("Нет подключения к Telegram. Операция не отправлена.");}}sent}
    fn admin_checked(&self,chat:i64,right:&str,request:Value,op:&str,extra:Value){let Some(me)=self.group_account()else{return};if !self.admin_current(chat){return}self.admin_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":me}}),"admin_rights",json!({"chat":chat,"right":right,"request":request,"next":op,"data":extra}));}
    unsafe fn admin_confirm(&self,chat:i64,title:&str,detail:&str,label:&str)->bool{let profile=self.profile();let yes=self.approve(title,detail,label);yes&&self.profile()==profile&&self.admin_current(chat)}
    unsafe fn admin_prompt(&self,title:&str,hint:&str,max:usize)->Option<String>{if self.busy.replace(true){return None}let me=self.group_account();let profile=self.profile();let target=self.model.borrow().current_id();let r=modal::prompt(self.hwnd,title,hint,false,max);self.busy.set(self.locked.get());if self.group_account()!=me||self.profile()!=profile||self.model.borrow().current_id()!=target{return None}r}
    unsafe fn admin_create_link(&self,chat:i64){
        let Some(name)=self.admin_prompt("Название ссылки","До 32 символов; можно оставить пустым",32)else{return};
        let duration=[0i64,3600,86400,7*86400,30*86400];let rows=vec![(1,"Без срока".into()),(2,"1 час".into()),(3,"1 день".into()),(4,"7 дней".into()),(5,"30 дней".into()),(6,"Другой срок в часах…".into())];let n=self.gmenu(&rows);let seconds=if n==6{let Some(d)=self.admin_prompt("Срок ссылки","Часы до истечения срока; положительное целое число",8).and_then(|s|s.trim().parse::<i64>().ok()).filter(|d|*d>0)else{return};let Some(seconds)=d.checked_mul(3600)else{return};seconds}else{let Some(d)=n.checked_sub(1).and_then(|i|duration.get(i)).copied()else{return};d};
        let mode=self.gmenu(&[(1,"Вступление сразу".into()),(2,"Требуется одобрение администратора".into())]);if mode==0{return}
        let limit=if mode==2{0}else{let Some(n)=self.admin_prompt("Ограничение участников","0 — без лимита; 1–99999 — лимит",5).and_then(|s|s.trim().parse::<i32>().ok()).filter(|n|(0..=99999).contains(n))else{self.alert("Недопустимый лимит.");return};n};
        let expiry=if seconds==0{0}else{let Some(v)=date_ui::now().checked_add(seconds).and_then(|x|i32::try_from(x).ok())else{self.alert("Срок выходит за допустимый диапазон Telegram.");return};v};
        let detail=format!("Название: {}\nСрок: {}\nЛимит: {}\nОдобрение: {}",if name.is_empty(){"Без названия"}else{&name},if expiry==0{"Без срока".into()}else{local_stamp(expiry as i64)},if limit==0{"Без лимита".into()}else{limit.to_string()},if mode==2{"Да"}else{"Нет"});
        if self.admin_confirm(chat,"Создать пригласительную ссылку?",&detail,"Создать"){self.admin_checked(chat,"can_invite_users",json!({"@type":"createChatInviteLink","chat_id":chat,"name":name,"expiration_date":expiry,"member_limit":limit,"creates_join_request":mode==2}),"admin_link_created",json!({"chat":chat}));}
    }
    fn admin_links(&self,chat:i64,creator:i64,revoked:bool,date:i64,link:&str,seen:i64){self.admin_checked(chat,"can_invite_users",json!({"@type":"getChatInviteLinks","chat_id":chat,"creator_user_id":creator,"is_revoked":revoked,"offset_date":date,"offset_invite_link":link,"limit":PAGE}),"admin_links_page",json!({"chat":chat,"creator":creator,"revoked":revoked,"date":date,"link":link,"seen":seen}));}
    unsafe fn admin_link_list_mode(&self,chat:i64,creator:i64){let mode=self.gmenu(&[(1,"Действующие и истёкшие".into()),(2,"Отозванные".into())]);if mode>0{self.admin_links(chat,creator,mode==2,0,"",0);}}
    unsafe fn admin_show_link(&self,chat:i64,v:&Value,can_revoke:bool){
        let origin=self.profile();let Some(link)=v["invite_link"].as_str().filter(|s|s.starts_with("https://t.me/")||s.starts_with("https://telegram.me/"))else{return};let ttl=number(&v["expiration_date"]);let detail=format!("{}\n{}\nСоздана: {}\nСрок: {}\nУчастники: {} / {}\nЗаявки: {}",v["name"].as_str().unwrap_or(""),invite_state(v),local_stamp(number(&v["date"])),if ttl==0{"Без срока".into()}else{local_stamp(ttl)},number(&v["member_count"]),if number(&v["member_limit"])==0{"∞".into()}else{number(&v["member_limit"]).to_string()},number(&v["pending_join_request_count"]));
        self.busy.set(true);modal::confirm(self.hwnd,"Пригласительная ссылка",&format!("{}\n{}",detail,link),"Закрыть");self.busy.set(self.locked.get());if self.profile()!=origin||!self.admin_current(chat){return}
        let mut rows=vec![(1,"Скопировать ссылку".into())];if can_revoke&&v["is_revoked"]!=true{rows.push((2,"Отозвать ссылку…".into()));if v["creates_join_request"]==true{rows.push((3,"Заявки по ссылке".into()));}}
        match self.gmenu(&rows){1=>{if let Err(e)=file_ui::clipboard(self.hwnd,link){self.alert(&e)}},2 if can_revoke&&v["is_revoked"]!=true=>{if self.admin_confirm(chat,"Отозвать ссылку?","Telegram запретит новым участникам вступать по этой ссылке. У основной ссылки появится новый адрес.","Отозвать"){self.admin_checked(chat,"can_invite_users",json!({"@type":"getChatInviteLink","chat_id":chat,"invite_link":link}),"admin_revoke_check",json!({"chat":chat,"link":link}));}},3 if v["creates_join_request"]==true&&v["is_revoked"]!=true=>self.admin_join_requests(chat,link,"",Value::Null,0),_=>{}}
    }
    fn admin_join_requests(&self,chat:i64,link:&str,query:&str,offset:Value,seen:i64){self.admin_checked(chat,"can_invite_users",json!({"@type":"getChatJoinRequests","chat_id":chat,"invite_link":link,"query":query,"offset_request":offset,"limit":PAGE}),"admin_join_page",json!({"chat":chat,"link":link,"query":query,"offset":offset,"seen":seen}));}
    unsafe fn admin_event_choose(&self,chat:i64){
        let specs=event_filters();let mut filter=json!({"@type":"chatEventLogFilters"});for (k,_) in specs{filter[k]=json!(true)};
        loop{let mut rows=vec![(1,"Показать последние действия".into()),(2,"Выбрать все / снять все".into())];rows.extend(specs.iter().enumerate().map(|(i,(k,label))|(i+10,format!("{} {label}",if filter[*k]==true{"✓"}else{"○"}))));let n=self.gmenu(&rows);match n{0=>return,1=>break,2=>{let any=specs.iter().any(|(k,_)|filter[*k]!=true);for (k,_) in specs{filter[k]=json!(any);}},_=>if let Some((k,_))=n.checked_sub(10).and_then(|i|specs.get(i)){filter[*k]=json!(filter[*k]!=true);}}}
        if !specs.iter().any(|(k,_)|filter[*k]==true){self.alert("Выберите хотя бы один тип событий.");return}
        let Some(query)=self.admin_prompt("Поиск по журналу","Введите запрос или оставьте пустым",128)else{return};self.admin_log(chat,&query,&filter,0);
    }
    fn admin_log(&self,chat:i64,query:&str,filter:&Value,from:i64){self.admin_checked(chat,"administrator",json!({"@type":"getChatEventLog","chat_id":chat,"query":query,"from_event_id":from.to_string(),"limit":PAGE,"filters":filter,"user_ids":[]}),"admin_event_page",json!({"chat":chat,"query":query,"filter":filter,"from":from}));}
    unsafe fn admin_event_detail(&self,event:&Value){
        let a=&event["action"];
        let title=event_label(a);
        let who=sender(&event["member_id"]).map(|(c,id)|self.group_identity_title(c,id)).unwrap_or_else(||"Участник недоступен".into());
        let mut body=format!("{}\n{}",who,local_stamp(number(&event["date"])));
        let Some(chat)=self.model.borrow().current_id()else{return};
        let profile=self.profile();
        let protected=||self.model.borrow().selected().is_none_or(|c|c.private);
        let summary=admin_message_summary(a,chat,protected());
        if let Some(text)=&summary{body.push_str("\n\n");body.push_str(text);}
        match a["@type"].as_str().unwrap_or(""){
            "chatEventSlowModeDelayChanged"=>body.push_str(&format!("\n{} → {} сек.",number(&a["old_slow_mode_delay"]),number(&a["new_slow_mode_delay"]))),
            "chatEventMessageAutoDeleteTimeChanged"=>body.push_str(&format!("\n{} → {} сек.",number(&a["old_message_auto_delete_time"]),number(&a["new_message_auto_delete_time"]))),
            "chatEventPermissionsChanged"=>for (key,label) in all_permissions(){if a["old_permissions"][key]!=a["new_permissions"][key]{body.push_str(&format!("\n{label}: {}",if a["new_permissions"][key]==true{"разрешено"}else{"запрещено"}));}},
            "chatEventMemberPromoted"|"chatEventMemberRestricted"|"chatEventMemberSubscriptionExtended"=>body.push_str(&format!("\n{} → {}",member_role(&a["old_status"]),member_role(&a["new_status"]))),
            "chatEventTitleChanged"=>body.push_str(&format!("\n{} → {}",a["old_title"].as_str().unwrap_or(""),a["new_title"].as_str().unwrap_or(""))),
            "chatEventDescriptionChanged"=>body.push_str(&format!("\nДо: {}\nПосле: {}",a["old_description"].as_str().unwrap_or(""),a["new_description"].as_str().unwrap_or(""))),
            "chatEventMemberTagChanged"=>body.push_str(&format!("\n{}\n{} → {}",self.group_identity_title(false,number(&a["user_id"])),a["old_tag"].as_str().unwrap_or(""),a["new_tag"].as_str().unwrap_or(""))),
            "chatEventMemberInvited"=>body.push_str(&format!("\n{} · {}",self.group_identity_title(false,number(&a["user_id"])),member_role(&a["status"]))),
            "chatEventMemberJoinedByRequest"=>body.push_str(&format!("\nОдобрено: {}",self.group_identity_title(false,number(&a["approver_user_id"])))),
            "chatEventInviteLinkEdited"|"chatEventInviteLinkRevoked"|"chatEventInviteLinkDeleted"=>{let l=if a["invite_link"].is_object(){&a["invite_link"]}else{&a["new_invite_link"]};body.push_str(&format!("\nСсылка: {} · {}",l["name"].as_str().unwrap_or("Без названия"),invite_state(l)));},
            "chatEventLinkedChatChanged"=>body.push_str(&format!("\n{} → {}",number(&a["old_linked_chat_id"]),number(&a["new_linked_chat_id"]))),
            "chatEventUsernameChanged"=>body.push_str(&format!("\n{} → {}",a["old_username"].as_str().unwrap_or(""),a["new_username"].as_str().unwrap_or(""))),
            "chatEventActiveUsernamesChanged"=>{let names=|key:&str|a[key].as_array().into_iter().flatten().filter_map(|s|s.as_str()).collect::<Vec<_>>().join(", ");body.push_str(&format!("\n{} → {}",names("old_usernames"),names("new_usernames")));},
            "chatEventHasProtectedContentToggled"|"chatEventInvitesToggled"|"chatEventIsAllHistoryAvailableToggled"|"chatEventHasAggressiveAntiSpamEnabledToggled"|"chatEventSignMessagesToggled"|"chatEventShowMessageSenderToggled"|"chatEventAutomaticTranslationToggled"|"chatEventIsForumToggled"|"chatEventVideoChatMuteNewParticipantsToggled"|"chatEventVideoChatParticipantIsMutedToggled"=>{for (_,val) in a.as_object().into_iter().flatten(){if let Some(b)=val.as_bool(){body.push_str(if b{"\nВключено"}else{"\nВыключено"});}}},
            "chatEventForumTopicCreated"|"chatEventForumTopicToggleIsClosed"|"chatEventForumTopicToggleIsHidden"|"chatEventForumTopicDeleted"=>body.push_str(&format!("\n{}",a["topic_info"]["name"].as_str().unwrap_or("Тема"))),
            "chatEventForumTopicEdited"|"chatEventForumTopicPinned"=>body.push_str(&format!("\n{} → {}",a["old_topic_info"]["name"].as_str().unwrap_or("—"),a["new_topic_info"]["name"].as_str().unwrap_or("—"))),
            "chatEventVideoChatParticipantVolumeLevelChanged"=>body.push_str(&format!("\nГромкость: {}",number(&a["volume_level"]))),
            _=>{}
        }
        let guard=||self.admin_current(chat)&&self.profile()==profile&&(summary.is_none()||!protected());
        self.busy.set(true);
        modal::guarded_text(self.hwnd,title,&body,"Закрыть",&guard);
        self.busy.set(self.locked.get());
    }
    pub(super) unsafe fn admin_menu_action(&self,chat:i64,choice:usize,status:&Value){match choice{
        30=>self.admin_checked(chat,"can_restrict_members",json!({"@type":"getChat","chat_id":chat}),"admin_permissions",json!({"chat":chat})),
        31=>{let group=self.model.borrow().selected().map_or(0,|c|c.supergroup);if group>0{self.admin_checked(chat,"can_restrict_members",json!({"@type":"getSupergroupFullInfo","supergroup_id":group}),"admin_slow",json!({"chat":chat,"group":group}));}},
        32=>self.admin_create_link(chat),33=>{let me=self.model.borrow().me;self.admin_link_list_mode(chat,me);},
        34 if status["@type"]=="chatMemberStatusCreator"=>self.admin_checked(chat,"owner",json!({"@type":"getChatInviteLinkCounts","chat_id":chat}),"admin_link_creators",json!({"chat":chat})),
        35=>{let Some(q)=self.admin_prompt("Заявки на вступление","Имя пользователя или пустой запрос",128)else{return};self.admin_join_requests(chat,"",&q,Value::Null,0);},36=>self.admin_event_choose(chat),_=>{}
    }}
    pub(super) unsafe fn admin_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["kind"].as_str().unwrap_or_default();if !op.starts_with("admin_"){return false}let chat=number(&ex["chat"]);if !self.admin_current(chat){return true}
        match op{
            "admin_rights"=>{let right=ex["right"].as_str().unwrap_or("");let valid=self.group_account().is_some_and(|me|fresh_admin(v,me,right));if !valid{self.alert("Telegram больше не предоставляет необходимые права.");return true}if ex["request"]["@type"]=="createChatInviteLink"&&number(&ex["request"]["expiration_date"])>0&&number(&ex["request"]["expiration_date"])<=date_ui::now(){self.alert("Выбранный срок ссылки уже истёк. Повторите создание.");return true}let mut data=ex["data"].clone();data["actor_status"]=v["status"].clone();if let Some(next)=ex["next"].as_str(){self.admin_request(ex["request"].clone(),next,data);}},
            "admin_permissions"=>{if v["type"]["is_channel"]==true||number(&v["id"])!=chat||!v["permissions"].is_object(){return true}let before=v["permissions"].clone();let mut after=before.clone();loop{let mut rows=vec![(1,"Сохранить изменения…".into())];rows.extend(all_permissions().iter().enumerate().map(|(i,(key,label))|(i+10,format!("{} {label}",if after[*key]==true{"✓"}else{"○"}))));let n=self.gmenu(&rows);if n==0||!self.admin_current(chat){return true}if n==1{break}if let Some((key,_))=n.checked_sub(10).and_then(|i|all_permissions().get(i)){after[*key]=json!(after[*key]!=true);}}
                let changes=permission_changes(&before,&after);if changes.is_empty(){return true}if self.admin_confirm(chat,"Изменить общие права группы?",&changes.join("\n"),"Сохранить"){self.admin_checked(chat,"can_restrict_members",json!({"@type":"getChat","chat_id":chat}),"admin_permissions_check",json!({"chat":chat,"before":before,"after":after}));}},
            "admin_permissions_check"=>{if number(&v["id"])!=chat||v["permissions"]!=ex["before"]{self.alert("Права группы изменились. Заново откройте настройки.");return true}self.admin_request(json!({"@type":"setChatPermissions","chat_id":chat,"permissions":ex["after"]}),"admin_done",json!({"chat":chat}));},
            "admin_slow"=>{let old=number(&v["slow_mode_delay"]);let values=[0,5,10,30,60,300,900,3600];let rows=values.iter().enumerate().map(|(i,d)|(i+1,format!("{} {}",if *d==old{"✓"}else{"○"},if *d==0{"Выключен".into()}else{format!("{d} сек.")}))).collect::<Vec<_>>();let n=self.gmenu(&rows);let Some(delay)=n.checked_sub(1).and_then(|i|values.get(i)).copied()else{return true};if delay!=old&&self.admin_confirm(chat,"Изменить медленный режим?",&format!("{old} → {delay} сек."),"Сохранить"){self.admin_checked(chat,"can_restrict_members",json!({"@type":"getSupergroupFullInfo","supergroup_id":ex["group"]}),"admin_slow_check",json!({"chat":chat,"old":old,"new":delay}));}},
            "admin_slow_check"=>{if number(&v["slow_mode_delay"])!=number(&ex["old"]){self.alert("Медленный режим изменился. Повторите выбор.");}else{self.admin_request(json!({"@type":"setChatSlowModeDelay","chat_id":chat,"slow_mode_delay":ex["new"]}),"admin_done",json!({"chat":chat}));}},
            "admin_link_created"=>{self.alert("Telegram создал ссылку.");self.admin_show_link(chat,v,true);},
            "admin_link_creators"=>{let choices=v["invite_link_counts"].as_array().map(Vec::as_slice).unwrap_or_default();let rows=choices.iter().enumerate().map(|(i,c)|(1000+i,format!("{} · {} / {}",self.group_identity_title(false,number(&c["user_id"])),number(&c["invite_link_count"]),number(&c["revoked_invite_link_count"])))).collect::<Vec<_>>();if let Some(c)=self.gmenu(&rows).checked_sub(1000).and_then(|i|choices.get(i)){self.admin_link_list_mode(chat,number(&c["user_id"]));}},
            "admin_links_page"=>{let links=v["invite_links"].as_array().map(Vec::as_slice).unwrap_or_default();if links.is_empty(){self.alert("Других ссылок нет.");return true}let mut rows=links.iter().enumerate().map(|(i,l)|(i+1,format!("{} · {} · {}",l["name"].as_str().filter(|s|!s.is_empty()).unwrap_or(if l["is_primary"]==true{"Основная"}else{"Без названия"}),invite_state(l),number(&l["member_count"])))).collect::<Vec<_>>();if page_has_more(number(&ex["seen"]),links.len(),number(&v["total_count"]),PAGE as usize){rows.push((90,"Следующая страница".into()));}if number(&ex["date"])!=0{rows.push((91,"В начало списка".into()));}let n=self.gmenu(&rows);if n==90{if let Some(last)=links.last(){let d=number(&last["date"]);let l=last["invite_link"].as_str().unwrap_or("");if d!=number(&ex["date"])||l!=ex["link"].as_str().unwrap_or(""){self.admin_links(chat,number(&ex["creator"]),ex["revoked"]==true,d,l,number(&ex["seen"]).saturating_add(links.len() as i64));}}}else if n==91{self.admin_links(chat,number(&ex["creator"]),ex["revoked"]==true,0,"",0);}else if let Some(l)=n.checked_sub(1).and_then(|i|links.get(i)){self.admin_checked(chat,"can_invite_users",json!({"@type":"getChatInviteLink","chat_id":chat,"invite_link":l["invite_link"]}),"admin_link_view",json!({"chat":chat,"link":l["invite_link"]}));}},
            "admin_link_view"=>{if v["invite_link"]==ex["link"]{self.admin_show_link(chat,v,number(&v["creator_user_id"])==self.group_account().unwrap_or(0)||ex["actor_status"]["@type"]=="chatMemberStatusCreator");}},
            "admin_revoke_check"=>{if v["invite_link"]!=ex["link"]||v["is_revoked"]==true{self.alert("Ссылка уже отозвана или недоступна.");}else if number(&v["creator_user_id"])==self.group_account().unwrap_or(0)||ex["actor_status"]["@type"]=="chatMemberStatusCreator"{self.admin_request(json!({"@type":"revokeChatInviteLink","chat_id":chat,"invite_link":ex["link"]}),"admin_link_revoked",json!({"chat":chat}));}},
            "admin_link_revoked"=>{self.alert("Telegram отозвал ссылку.");if let Some(new)=v["invite_links"].as_array().and_then(|a|a.iter().find(|l|l["is_primary"]==true&&l["is_revoked"]!=true)){self.admin_show_link(chat,new,true);}},
            "admin_join_page"=>{let requests=v["requests"].as_array().map(Vec::as_slice).unwrap_or_default();if requests.is_empty(){self.alert("Заявок нет.");return true}let mut rows=requests.iter().enumerate().map(|(i,r)|(i+1,format!("{} · {}",self.group_identity_title(false,number(&r["user_id"])),local_stamp(number(&r["date"])) ))).collect::<Vec<_>>();if page_has_more(number(&ex["seen"]),requests.len(),number(&v["total_count"]),PAGE as usize){rows.push((90,"Следующая страница".into()));}if !ex["offset"].is_null(){rows.push((91,"В начало списка".into()));}let n=self.gmenu(&rows);if n==90{if let Some(last)=requests.last().filter(|r|**r!=ex["offset"]){self.admin_join_requests(chat,ex["link"].as_str().unwrap_or(""),ex["query"].as_str().unwrap_or(""),last.clone(),number(&ex["seen"]).saturating_add(requests.len() as i64));}}else if n==91{self.admin_join_requests(chat,ex["link"].as_str().unwrap_or(""),ex["query"].as_str().unwrap_or(""),Value::Null,0);}else if let Some(r)=n.checked_sub(1).and_then(|i|requests.get(i)){let who=self.group_identity_title(false,number(&r["user_id"]));let detail=format!("{who}\n{}\n{}",local_stamp(number(&r["date"])),r["bio"].as_str().unwrap_or(""));self.alert(&detail);if !self.admin_current(chat)||self.group_account()!=Some(number(&ex["me"])){return true}let decision=self.gmenu(&[(1,"Принять заявку…".into()),(2,"Отклонить заявку…".into())]);if decision>0&&self.admin_confirm(chat,if decision==1{"Принять заявку?"}else{"Отклонить заявку?"},&who,"Подтвердить"){self.admin_checked(chat,"can_invite_users",json!({"@type":"getChatJoinRequests","chat_id":chat,"invite_link":ex["link"],"query":ex["query"],"offset_request":ex["offset"],"limit":PAGE}),"admin_join_check",json!({"chat":chat,"user":r["user_id"],"date":r["date"],"approve":decision==1}));}}},
            "admin_join_check"=>{if join_request_present(v,number(&ex["user"]),number(&ex["date"])){self.admin_request(json!({"@type":"processChatJoinRequest","chat_id":chat,"user_id":ex["user"],"approve":ex["approve"]}),"admin_done",json!({"chat":chat}));}else{self.alert("Выбранная заявка больше не найдена. Обновите список.");}},
            "admin_event_page"=>{let events=v["events"].as_array().map(Vec::as_slice).unwrap_or_default();if events.is_empty(){self.alert("Событий по фильтру нет.");return true}loop {let mut rows=events.iter().enumerate().map(|(i,e)|{let who=sender(&e["member_id"]).map(|(c,id)|self.group_identity_title(c,id)).unwrap_or_else(||"Участник недоступен".into());(i+1,format!("{} · {} · {}",event_label(&e["action"]),who,live::time(number(&e["date"]))))}).collect::<Vec<_>>();if events.last().is_some_and(|e|number(&e["id"])>0&&number(&e["id"])!=number(&ex["from"])){rows.push((90,"Более ранние события".into()));}if number(&ex["from"])!=0{rows.push((91,"К последним событиям".into()));}let n=self.gmenu(&rows);if n==91{self.admin_log(chat,ex["query"].as_str().unwrap_or(""),&ex["filter"],0);break}if n==90{if let Some(last)=events.last(){let id=number(&last["id"]);if id>0&&id!=number(&ex["from"]){self.admin_log(chat,ex["query"].as_str().unwrap_or(""),&ex["filter"],id);}}break}let Some(e)=n.checked_sub(1).and_then(|i|events.get(i))else{break};if !self.admin_current(chat){break}self.admin_checked(chat,"administrator",json!({"@type":"getChatEventLog","chat_id":chat,"query":ex["query"],"from_event_id":number(&ex["from"]).to_string(),"limit":PAGE,"filters":ex["filter"],"user_ids":[]}),"admin_event_detail",json!({"chat":chat,"id":e["id"],"query":ex["query"],"filter":ex["filter"],"from":ex["from"]}));break}},
            "admin_event_detail"=>{if let Some(event)=v["events"].as_array().and_then(|a|a.iter().find(|e|number(&e["id"])==number(&ex["id"]))){self.admin_event_detail(event);if self.admin_current(chat)&&self.group_account()==Some(number(&ex["me"]))&&self.gmenu(&[(1,"Вернуться к списку".into())])==1{self.admin_log(chat,ex["query"].as_str().unwrap_or(""),&ex["filter"],number(&ex["from"]));}}else{self.alert("Событие больше недоступно. Обновите журнал.");}},
            "admin_done"=>if v["@type"]=="ok"{self.alert("Изменение подтверждено Telegram.");},_=>{}
        }true
    }
}
