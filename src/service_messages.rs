//! Safe, typed display of service events and the less common message content
//! constructors in the pinned TDLib 1.8.72 schema. Never display arbitrary JSON,
//! widget HTML, passport payloads, wallet addresses or payment credentials.
use serde_json::Value;

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Special{
    pub label:String,
    pub detail:String,
    pub actors:Vec<i64>,
    pub service:bool,
    pub fallback:bool,
    pub target:i64,
}
impl Special{
    pub fn text(&self)->String{
        if self.detail.is_empty(){self.label.clone()}else{format!("{} · {}",self.label,self.detail)}
    }
}
fn number(v:&Value)->i64 {v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
fn clean(v:&Value,max:usize)->String{
    v.as_str().unwrap_or_default().chars().take(max).map(|c|if c.is_control(){' '}else{c}).collect::<String>().trim().to_owned()
}
fn count(v:&Value)->i64{number(v).clamp(0,1_000_000_000)}
fn duration(n:i64)->String{
    let n=n.max(0);
    if n==0{String::new()}else if n<60{format!("{n} сек.")}
    else if n<3600{format!("{} мин. {} сек.",n/60,n%60)}
    else if n<86400{format!("{} ч. {} мин.",n/3600,(n%3600)/60)}
    else{format!("{} дн. {} ч.",n/86400,(n%86400)/3600)}
}
fn ids(v:&Value)->Vec<i64>{v.as_array().into_iter().flatten().map(number).filter(|x|*x>0).take(8).collect()}
fn svc(label:&str)->Special{Special{label:label.into(),detail:String::new(),actors:Vec::new(),service:true,fallback:false,target:0}}
fn rare(label:&str)->Special{Special{service:false,fallback:true,..svc(label)}}
/// Native read-only cards for rare ordinary messages. No raw payloads are
/// retained, no form, network request, launch action or payment is attached.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct StaticCard{
    pub glyph:&'static str,
    pub kind:&'static str,
    pub title:String,
    pub summary:String,
    pub details:String,
}
fn safe_formatted(v:&Value,max:usize)->String{
    // Do not leak a formatted spoiler through the card, dialog preview or
    // copyable details window. A first-class interactive renderer can reveal
    // it in a later feature; this read-only card intentionally cannot.
    if v["entities"].as_array().is_some_and(|a|a.iter().any(|e|e["type"]["@type"]=="textEntityTypeSpoiler")){
        return "Скрытый текст".into()
    }
    clean(&v["text"],max)
}
fn line(v:&Value,max:usize)->String{
    clean(v,max).chars().filter(|c|!matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect()
}
fn info(glyph:&'static str,kind:&'static str,title:String,summary:String,details:String)->StaticCard{
    StaticCard{glyph,kind,title:if title.is_empty(){kind.into()}else{title},summary,details}
}
pub fn static_card(v:&Value)->Option<StaticCard>{
    if v["is_secret"]==true{return None}
    match v["@type"].as_str()?{
        "messageGame"=>{
            let g=&v["game"];let title=line(&g["title"],160);
            let about=line(&g["description"],512);let caption=safe_formatted(&g["text"],512);
            Some(info("\u{e7fc}","Игра Telegram",title,"Карточка игры · подробнее".into(),
                format!("{about}\n{caption}\n\nЗапуск игры недоступен.")))
        }
        "messageInvoice"=>{
            let p=&v["product_info"];let title=line(&p["title"],160);
            let currency=v["currency"].as_str().filter(|s|s.len()==3&&s.bytes().all(|b|b.is_ascii_uppercase())).unwrap_or("");
            let amount=number(&v["total_amount"]);let sum=if currency=="XTR"&&amount>=0{format!("{amount} ★")}
                else if currency.is_empty(){"Сумма недоступна".into()}else{format!("Валюта: {currency} (сумма не рассчитана)")};
            let desc=safe_formatted(&p["description"],512);
            Some(info("\u{e8c7}","Счёт Telegram",title,format!("{sum} · без оплаты"),
                format!("{desc}\n\n{sum}{}\nОплата и получение платных медиа отключены.",if v["is_test"]==true{"\nТестовый счёт"}else{""})))
        }
        "messageStory"=>Some(info("\u{e7c3}","История Telegram","Пересланная история".into(),
            "Открыть активную историю ›".into(),
            "История будет открыта только при подтверждённом доступе Telegram; истёкшие или удалённые истории не загружаются.".into())),
        "messageChecklist"=>{
            let list=&v["list"];let title=safe_formatted(&list["title"],160);
            let tasks=list["tasks"].as_array()?;let mut lines=Vec::new();
            let done=|t:&Value|number(&t["completion_date"])>0;
            let completed=tasks.iter().filter(|t|done(t)).count();
            for task in tasks.iter().take(100){
                let label=safe_formatted(&task["text"],512);
                lines.push(format!("{}  {}",if done(task){"✓"}else{"○"},if label.is_empty(){"Задача"}else{&label}));
            }
            if tasks.len()>100{lines.push(format!("… ещё {}",tasks.len()-100))}
            let summary=format!("Готово: {completed}/{}",tasks.len());
            lines.push(String::new());lines.push("Открыть чеклист; доступны только разрешённые Telegram действия.".into());
            Some(info("\u{e73a}","Чеклист",title,summary,lines.join("\n")))
        }
        "messageGiveaway"=>{
            let n=count(&v["winner_count"]);let summary=format!("Число победителей: {n}");
            Some(info("\u{e7bf}","Розыгрыш Telegram","Розыгрыш".into(),summary.clone(),
                format!("{summary}\n\nКарточка сведений о розыгрыше. Участие и получение призов не выполняются.")))
        }
        "messageGiveawayWinners"=>{
            let n=count(&v["winner_count"]);let summary=format!("Победителей: {n}");
            Some(info("\u{e7bf}","Результаты розыгрыша","Розыгрыш завершён".into(),summary.clone(),
                format!("{summary}\n\nКарточка результата. Имена, коды призов и платёжные данные не запрашиваются.")))
        }
        _=>None,
    }
}
pub fn describe(v:&Value)->Option<Special>{
    let tag=v["@type"].as_str().unwrap_or_default();
    let mut out=match tag {
        // Dedicated normal rendering belongs to text/media, poll, contact,
        // location and sticker modules. Don't duplicate their feature UI.
        "messageText"|"messageAnimation"|"messageAudio"|"messageDocument"|"messagePhoto"|
        "messageSticker"|"messageVideo"|"messageVideoNote"|"messageVoiceNote"|
        "messageLiveLocation"|"messageLocation"|"messageVenue"|"messageContact"|
        "messageAnimatedEmoji"|"messagePoll" => return None,
        "messageChecklist"=>rare("Список задач"),
        "messageExpiredPhoto"=>svc("Фото больше недоступно"),
        "messageExpiredVideo"=>svc("Видео больше недоступно"),
        "messageExpiredVideoNote"=>svc("Видеосообщение больше недоступно"),
        "messageExpiredVoiceNote"=>svc("Голосовое сообщение больше недоступно"),
        "messageBasicGroupChatCreate"|"messageSupergroupChatCreate"=>svc("Чат создан"),
        "messageChatChangeTitle"=>svc("Название чата изменено"),
        "messageChatChangePhoto"=>svc("Фото чата изменено"),
        "messageChatDeletePhoto"=>svc("Фото чата удалено"),
        "messageChatOwnerLeft"=>svc("Владелец покинул чат"),
        "messageChatOwnerChanged"=>svc("Владелец чата изменён"),
        "messageChatHasProtectedContentToggled"=> svc(if v["new_has_protected_content"]==true {"Защита содержимого включена"}else{"Защита содержимого снята"}),
        "messageChatHasProtectedContentDisableRequested"=>svc(if v["is_expired"]==true{"Запрос снятия защиты истёк"}else{"Запрошено снятие защиты"}),
        "messageChatAddMembers"=>svc("Добавлены участники"),
        "messageChatJoinByLink"=>svc("Участник вступил по ссылке"),
        "messageChatJoinByRequest"=>svc("Участник вступил по заявке"),
        "messageChatJoinFromCommunity"=>svc("Участник вступил из сообщества"),
        "messageChatDeleteMember"=>svc("Участник покинул чат или был удалён"),
        "messageChatAddedToCommunity"=>svc("Чат добавлен в сообщество"),
        "messageChatRemovedFromCommunity"=>svc("Чат удалён из сообщества"),
        "messageChatUpgradeTo"|"messageChatUpgradeFrom"=>svc("Группа преобразована в супергруппу"),
        "messagePinMessage"=>svc("Сообщение закреплено"),
        "messageScreenshotTaken"=>svc("Сделан снимок экрана"),
        "messageChatSetBackground"=>svc("Фон чата изменён"),
        "messageChatSetTheme"=>svc("Тема оформления чата изменена"),
        "messageChatSetMessageAutoDeleteTime"=>svc(if number(&v["message_auto_delete_time"])>0{"Автоудаление сообщений включено"}else{"Автоудаление сообщений отключено"}),
        "messageChatBoost"=>svc("Чат получил голоса поддержки"),
        "messageForumTopicCreated"=>svc("Тема форума создана"),
        "messageForumTopicEdited"=>svc("Тема форума изменена"),
        "messageForumTopicIsClosedToggled"=>svc(if v["is_closed"]==true{"Тема закрыта"}else{"Тема снова открыта"}),
        "messageForumTopicIsHiddenToggled"=>svc(if v["is_hidden"]==true{"Тема скрыта"}else{"Тема снова видна"}),
        "messageSuggestProfilePhoto"=>rare("Предложено фото профиля"),
        "messageSuggestBirthdate"=>rare("Предложено указать день рождения"),
        "messageCustomServiceAction"=>svc("Служебное событие"),
        "messageContactRegistered"=>svc("Контакт зарегистрировался в Telegram"),
        "messageCall"=>svc(if v["is_video"]==true{"Видеозвонок"}else{"Звонок"}),
        "messageGroupCall"=>svc(if v["was_missed"]==true{"Пропущенный групповой звонок"}else if v["is_active"]==true{"Активный групповой звонок"}else{"Групповой звонок завершён"}),
        "messageVideoChatScheduled"=>svc("Видеочат запланирован"),
        "messageVideoChatStarted"=>svc("Видеочат начался"),
        "messageVideoChatEnded"=>svc("Видеочат завершён"),
        "messageInviteVideoChatParticipants"=>svc("Приглашены участники видеочата"),
        "messagePollOptionAdded"=>svc("В опрос добавлен вариант"),
        "messagePollOptionDeleted"=>svc("Из опроса удалён вариант"),
        "messageChecklistTasksDone"=>svc("Обновлён список задач"),
        "messageChecklistTasksAdded"=>svc("В список добавлены задачи"),
        "messageDice"=>rare("Игральный кубик"),
        "messageGame"=>rare("Игра Telegram"),
        "messageGameScore"=>svc("Обновлён результат игры"),
        "messageStakeDice"=>rare("Игровое сообщение со ставкой"),
        "messageStory"=>rare("История Telegram"),
        "messageWidget"=>rare("Интерактивный виджет · безопасный просмотр недоступен"),
        "messageRichMessage"=>rare("Расширенное сообщение Telegram"),
        "messagePaidMedia"=>rare("Платное медиавложение"),
        "messageInvoice"=>rare("Счёт Telegram"),
        "messagePaymentSuccessful"|"messagePaymentSuccessfulBot"=>svc("Платёж выполнен"),
        "messagePaymentRefunded"=>svc("Платёж возвращён"),
        "messageGiftedPremium"=>rare("Подарена подписка Premium"),
        "messagePremiumGiftCode"=>rare("Подарочный код Premium"),
        "messageGiveawayCreated"=>svc("Розыгрыш создан"),
        "messageGiveaway"=>rare("Розыгрыш Telegram"),
        "messageGiveawayCompleted"=>svc("Розыгрыш завершён"),
        "messageGiveawayWinners"=>rare("Результаты розыгрыша"),
        "messageGiftedStars"=>rare("Подарены звёзды"),
        "messageGiftedGrams"=>rare("Подарены Grams"),
        "messageGiveawayPrizeStars"=>rare("Приз розыгрыша: звёзды"),
        "messageTonWalletTransfer"=>rare("Перевод TON"),
        "messageTonConnectRequest"=>rare("Запрос подключения TON Wallet"),
        "messageGift"=>rare("Подарок Telegram"),
        "messageUpgradedGift"=>rare("Коллекционный подарок"),
        "messageRefundedUpgradedGift"=>svc("Коллекционный подарок возвращён"),
        "messageUpgradedGiftPurchaseOffer"|"messageUpgradedGiftOnChainPurchaseOffer"=>rare("Предложение покупки подарка"),
        "messageUpgradedGiftPurchaseOfferRejected"=>svc("Предложение покупки подарка отклонено"),
        "messagePaidMessagesRefunded"=>svc("Оплата сообщений возвращена"),
        "messagePaidMessagePriceChanged"|"messageDirectMessagePriceChanged"=>svc("Изменены условия платных сообщений"),
        "messageUnpaidMessagesAllowedByLink"=>svc("Разрешены бесплатные сообщения по ссылке"),
        "messageSuggestedPostApprovalFailed"=>svc("Не удалось одобрить предложенный пост"),
        "messageSuggestedPostApproved"=>svc("Предложенный пост одобрен"),
        "messageSuggestedPostDeclined"=>svc("Предложенный пост отклонён"),
        "messageSuggestedPostPaid"=>svc("Предложенный пост оплачен"),
        "messageSuggestedPostRefunded"=>svc("Оплата предложенного поста возвращена"),
        "messageManagedBotCreated"=>svc("Создан управляемый бот"),
        "messageBotInvite"=>svc("Приглашение бота"),
        "messageUsersShared"=>svc("Контакты переданы боту"),
        "messageChatShared"=>svc("Чат передан боту"),
        "messageBotWriteAccessAllowed"=>svc("Боту разрешены сообщения"),
        "messageWebAppDataSent"|"messageWebAppDataReceived"=>svc("Переданы данные мини-приложения"),
        "messagePassportDataSent"|"messagePassportDataReceived"=>svc("Переданы данные Telegram Passport"),
        "messageProximityAlertTriggered"=>svc("Сработало уведомление о приближении"),
        "messageUnsupported"=>rare("Формат Telegram пока не поддерживается"),
        _=>{
            // A schema-new constructor is safe to identify by its type name,
            // not by serialization. Unknown data has no active controls.
            if tag.starts_with("message") && tag.len()<=72 && tag.bytes().all(|b|b.is_ascii_alphanumeric()){
                rare(&format!("Новый тип Telegram: {tag}"))
            }else{rare("Неизвестный формат сообщения")}
        }
    };
    match tag{
        "messageBasicGroupChatCreate"|"messageSupergroupChatCreate"|"messageChatChangeTitle"|"messageChatUpgradeFrom"=>out.detail=clean(&v["title"],160),
        "messageForumTopicCreated"|"messageForumTopicEdited"=>out.detail=clean(&v["name"],160),
        "messageChatAddMembers"=>{out.actors=ids(&v["member_user_ids"]);out.detail=format!("{} чел.",v["member_user_ids"].as_array().map_or(0,Vec::len));}
        "messageChatDeleteMember"=>{let id=number(&v["user_id"]);if id>0{out.actors.push(id);}}
        "messageChatOwnerChanged"|"messageChatOwnerLeft"=>{let id=number(&v["new_owner_user_id"]);if id>0{out.actors.push(id);}}
        "messageChatSetMessageAutoDeleteTime"=>out.detail=duration(number(&v["message_auto_delete_time"])),
        "messageChatBoost"=>out.detail=format!("+{}",count(&v["boost_count"])),
        "messageCustomServiceAction"=>out.detail=clean(&v["text"],240),
        "messageCall"=>{
            out.detail=match v["discard_reason"]["@type"].as_str().unwrap_or_default(){
                "callDiscardReasonMissed"=>"Пропущен".into(),"callDiscardReasonDeclined"=>"Отклонён".into(),
                "callDiscardReasonDisconnected"=>"Соединение прервано".into(),_=>duration(number(&v["duration"]))
            }
        }
        "messageGroupCall"|"messageVideoChatEnded"=>out.detail=duration(number(&v["duration"])),
        "messageInviteVideoChatParticipants"=>out.actors=ids(&v["user_ids"]),
        "messageDice"=>{
            let emoji=clean(&v["emoji"],10);
            let value=count(&v["value"]);
            out.detail=if value==0 {format!("{emoji} · результат ещё не получен")}else{format!("{emoji} · результат {value}")};
        }
        "messageGame"=>out.detail=clean(&v["game"]["title"],160),
        "messageChecklist"=>out.detail=safe_formatted(&v["list"]["title"],160),
        "messageGameScore"=>out.detail=format!("{} очков",count(&v["score"])),
        "messageInvoice"=>out.detail=clean(&v["product_info"]["title"],160),
        "messageGiveawayCompleted"|"messageGiveawayWinners"=>out.detail=format!("Победителей: {}",count(&v["winner_count"])),
        _=>{}
    }
    out.target=match tag{
        "messagePinMessage"=>number(&v["message_id"]),
        "messagePollOptionAdded"|"messagePollOptionDeleted"=>number(&v["poll_message_id"]),
        "messageChecklistTasksDone"|"messageChecklistTasksAdded"=>number(&v["checklist_message_id"]),
        "messageGameScore"=>number(&v["game_message_id"]),
        "messageSuggestedPostApprovalFailed"|"messageSuggestedPostApproved"|"messageSuggestedPostDeclined"|
        "messageSuggestedPostPaid"|"messageSuggestedPostRefunded"=>number(&v["suggested_post_message_id"]),
        "messageGiveawayCompleted"|"messageGiveawayWinners"=>number(&v["giveaway_message_id"]),
        _=>0
    }.max(0);
    Some(out)
}
pub fn safe_message_link(s:&str)->bool{
    let path=s.strip_prefix("https://t.me/").or_else(||s.strip_prefix("https://telegram.me/"));
    path.is_some_and(|p|!p.is_empty()&&!p.contains('\\')&&p.len()<=4096&&!p.chars().any(|c|c.is_control()||c.is_whitespace()))
}

#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn safe_details_and_targets(){
        let event=describe(&json!({"@type":"messageForumTopicEdited","name":"Название"})).unwrap();
        assert!(event.service);assert_eq!(event.text(),"Тема форума изменена · Название");
        let p=describe(&json!({"@type":"messagePinMessage","message_id":123})).unwrap();assert_eq!(p.target,123);
        let widget=describe(&json!({"@type":"messageWidget","html":"SECRET","chat_data":"SECRET"})).unwrap();
        assert!(widget.fallback);assert!(!widget.text().contains("SECRET"));
        let payment=describe(&json!({"@type":"messagePaymentSuccessfulBot","invoice_payload":"SECRET","telegram_payment_charge_id":"SECRET"})).unwrap();
        assert!(!payment.text().contains("SECRET"));
        let new=describe(&json!({"@type":"messageNewFutureThing","data":"SECRET"})).unwrap();
        assert_eq!(new.text(),"Новый тип Telegram: messageNewFutureThing");
        assert!(describe(&json!({"@type":"messageContact"})).is_none());
    }
    #[test]fn static_cards_preserve_metadata_without_payload_or_spoiler(){
        let c=static_card(&json!({"@type":"messageInvoice","product_info":{"title":"Demo","description":{"text":"SECRET","entities":[{"type":{"@type":"textEntityTypeSpoiler"}}]}},"currency":"XTR","total_amount":42,"start_parameter":"PRIVATE","paid_media":{"data":"PRIVATE"}})).unwrap();
        assert_eq!(c.title,"Demo");assert!(c.summary.contains("42"));assert!(!c.details.contains("SECRET"));assert!(!c.details.contains("PRIVATE"));
        let list=json!({"@type":"messageChecklist","list":{"title":{"text":"Работы"},"tasks":[{"text":{"text":"Готово"},"completion_date":1},{"text":{"text":"Ещё"},"completion_date":0}]}});
        let c=static_card(&list).unwrap();assert_eq!(c.summary,"Готово: 1/2");assert!(c.details.contains("✓  Готово")&&c.details.contains("○  Ещё"));
        assert!(static_card(&json!({"@type":"messageWidget","html":"SECRET"})).is_none());
        assert!(static_card(&json!({"@type":"messageGame","is_secret":true})).is_none());
        assert!(static_card(&json!({"@type":"messageStory","story_poster_chat_id":42,"story_id":9})).is_some());
        assert!(static_card(&json!({"@type":"messageExpiredPhoto"})).is_none());
    }
    #[test]fn external_links_are_strict(){
        assert!(safe_message_link("https://t.me/c/123/456"));
        assert!(!safe_message_link("https://t.me.evil.org/123"));
        assert!(!safe_message_link("javascript:alert(1)"));
        assert!(!safe_message_link("https://t.me/a\n"));
    }
}
