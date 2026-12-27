//! Conversions from TDLib's JSON interface (td_api.tl, 1.8.72).
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub unread: u32,
    pub preview: String,
    pub date: i64,
    pub order: i64,
    pub can_send: bool,
}

// Text is by far the common case. Rare article/service/media/card/reply
// payloads are individually allocated only when present, rather than taking
// their maximum inline size in every retained text row. Clone/eq semantics
// are identical; no media or rights metadata is dropped.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    pub forwarded:crate::text_data::ForwardOrigin,
    pub format: Value,
    pub article: Option<Box<crate::articles::Preview>>,
    pub special: Option<Box<crate::service_messages::Special>>,
    pub album_id:i64,
    pub card:Option<Box<crate::media_card::Card>>,
    pub id: i64,
    pub chat_id: i64,
    pub out: bool,
    pub text: String,
    pub date: i64,
    pub sender: i64,
    pub sender_is_chat: bool,
    pub sender_is_user: bool,
    pub channel_post: bool,
    pub channel: i64,
    pub views: i64,
    pub signature: String,
    pub sender_tag: String,
    pub pending: bool,
    pub failed: bool,
    pub protected: bool,
    pub plain: bool,
    pub attachment: Option<Box<crate::media::Attachment>>,
    pub reply: Option<Box<crate::actions::Reply>>,
    pub edited: bool,
    pub pinned: bool,
    pub reactions: Vec<(String, i64, bool)>,
    pub comments: Option<Box<Comments>>,
    pub topic: Value,
    pub restricted: bool,
    pub archive_safe: bool,
    pub local_deleted: bool,
    pub local_preview: std::sync::Arc<[u8]>,
    pub local_fallback: std::sync::Arc<[u8]>,
    pub local_article_preview: std::sync::Arc<[u8]>,
    pub local_receipt: Option<bool>,
}

/// A channel with no discussion has no reply_info. Zero replies still
/// presents a link to start the discussion.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comments {
    pub count: i64,
    pub recent: Vec<i64>,
    pub unread: bool,
}

impl Comments {
    pub fn available(info: &Value) -> bool {
        number(&info["reply_info"]["reply_count"]).is_some_and(|n| (0..=i32::MAX as i64).contains(&n))
    }

    pub fn parse(info: &Value) -> Option<Box<Self>> {
        if !Self::available(info) { return None }
        let reply = &info["reply_info"];
        let count = number(&reply["reply_count"])?;
        let mut recent = Vec::new();
        if count > 0 {
            for sender in reply["recent_replier_ids"].as_array().into_iter().flatten().take(8) {
                let id = match tag(sender) {
                    "messageSenderUser" => number(&sender["user_id"]).filter(|id| *id > 0),
                    "messageSenderChat" => number(&sender["chat_id"]).filter(|id| *id < 0),
                    _ => None,
                };
                if let Some(id) = id.filter(|id| !recent.contains(id)) {
                    recent.push(id);
                    if recent.len() == 3 || recent.len() as i64 == count { break }
                }
            }
        }
        let read = number(&reply["last_read_inbox_message_id"]).unwrap_or(0)
            .max(number(&reply["last_read_outbox_message_id"]).unwrap_or(0));
        let last = number(&reply["last_message_id"]).unwrap_or(0);
        // Zero read markers can mean "unknown" for threads we have never opened.
        let unread = count > 0 && read > 0 && last > read;
        Some(Box::new(Self { count, recent, unread }))
    }
}

impl Message {
    pub fn has_comments(&self) -> bool {
        self.channel_post && self.comments.is_some() && self.id > 0 && !self.restricted
            && !self.pending && !self.failed && !self.local_deleted
    }
}

// TDLib emits int53 as numbers and int64 as decimal strings. In particular,
// chatPosition.order can exceed the exact integer range of an f64.
fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

fn tag(v: &Value) -> &str {
    v["@type"].as_str().unwrap_or_default()
}

fn field(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

pub fn person(v: &Value) -> String {
    let kind = tag(&v["type"]);
    if kind == "userTypeDeleted" {
        return "Удалённый аккаунт".into();
    }
    let first = field(&v["first_name"]);
    let last = field(&v["last_name"]);
    match (first, last) {
        ("", "") => {}
        ("", s) | (s, "") => return s.into(),
        _ => return format!("{first} {last}"),
    }
    if let Some(name) = v["usernames"]["active_usernames"]
        .as_array()
        .and_then(|names| names.iter().map(field).find(|s| !s.is_empty()))
    {
        return format!("@{name}");
    }
    if kind == "userTypeBot" {
        "Бот".into()
    } else {
        "Пользователь".into()
    }
}

/// Main list only. Archive and folder positions are independent.
pub fn order(v: &Value) -> i64 {
    let positions = v
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(v));
    positions
        .iter()
        .find(|p| tag(&p["list"]) == "chatListMain")
        .and_then(|p| number(&p["order"]))
        .unwrap_or_default()
}

/// Chat permissions apply to regular members. Posting to a channel
/// requires a separate check of the supergroup member status.
pub fn can_send(perms: &Value, kind: &str) -> bool {
    matches!(kind, "private" | "group" | "saved" | "secret")
        && perms["can_send_basic_messages"] == true
}

/// TDLib allows group owners to control text, photo and document posting separately.
#[derive(Clone, Copy, Default)]
pub struct SendRights {
    pub text: bool,
    pub photos: bool,
    pub documents: bool,
    pub stickers: bool,
    pub videos:bool,
    pub audio:bool,
    pub voice:bool,
    pub video_note:bool,
    pub polls: bool,
}

impl SendRights {
    pub fn all(allow: bool) -> Self {
        Self {
            text: allow,
            photos: allow,
            documents: allow,
            stickers: allow,
            videos:allow,audio:allow,voice:allow,video_note:allow,
            polls: allow,
        }
    }

    pub fn permissions(v: &Value) -> Self {
        Self {
            text: v["can_send_basic_messages"] == true,
            photos: v["can_send_photos"] == true,
            documents: v["can_send_documents"] == true,
            stickers: v["can_send_other_messages"] == true,
            videos:v["can_send_videos"]==true,
            audio:v["can_send_audios"]==true,
            voice:v["can_send_voice_notes"]==true,
            video_note:v["can_send_video_notes"]==true,
            polls: v["can_send_polls"] == true,
        }
    }
}

pub fn dialog(v: &Value, me: i64) -> Option<Dialog> {
    let id = number(&v["id"]).filter(|id| *id != 0)?;
    let ty = &v["type"];
    let kind = match tag(ty) {
        "chatTypePrivate" if me > 0 && number(&ty["user_id"]) == Some(me) => "saved",
        "chatTypePrivate" => "private",
        "chatTypeBasicGroup" => "group",
        "chatTypeSupergroup" if ty["is_channel"] == true => "channel",
        "chatTypeSupergroup" => "group",
        "chatTypeSecret" => "secret",
        _ => return None,
    };
    let title = match (kind, field(&v["title"])) {
        ("saved", _) => "Избранное",
        (_, "") => "Чат без названия",
        (_, title) => title,
    };
    let last = &v["last_message"];
    let preview = if last.is_null() {
        String::new()
    } else {
        let (raw,_)=visible_content(last);
        let text=if !field(&last["restriction_info"]["restriction_reason"]).is_empty(){raw}
        else {
            let content=if last["ephemeral_content"].is_null(){&last["content"]}else{&last["ephemeral_content"]["content"]};
            crate::rich::preview_content_for(id,number(&last["sender_id"]["user_id"]).or_else(||number(&last["sender_id"]["chat_id"])).unwrap_or_default(),content)
        };
        crate::preview_privacy::redact(id,number(&last["sender_id"]["user_id"]).unwrap_or_default(),&text,&text).replace(['\n','\r','\t']," ")
    };
    Some(Dialog {
        id,
        title: title.into(),
        kind: kind.into(),
        unread: number(&v["unread_count"])
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default(),
        preview,
        date: number(&last["date"]).unwrap_or_default(),
        order: order(&v["positions"]),
        can_send: can_send(&v["permissions"], kind),
    })
}

pub fn message(v: &Value) -> Option<Message> {
    let id = number(&v["id"]).filter(|id| *id != 0)?;
    let chat_id = number(&v["chat_id"]).filter(|id| *id != 0)?;
    let from = &v["sender_id"];
    let sender = match tag(from) {
        "messageSenderUser" => number(&from["user_id"]),
        "messageSenderChat" => number(&from["chat_id"]),
        _ => None,
    }
    .unwrap_or_default();
    let origin = &v["forward_info"]["origin"];
    let source = &v["forward_info"]["source"];
    let source_id = number(&source["chat_id"]).unwrap_or_default();
    let origin_id = if tag(origin) == "messageOriginChannel" {
        number(&origin["chat_id"]).unwrap_or_default()
    } else {
        0
    };
    // A linked discussion mirrors channel posts. A regular user forwarding
    // the same post is still the sender in their own conversation.
    let channel = if v["is_channel_post"] == true {
        chat_id
    } else if tag(from) == "messageSenderChat" && sender != chat_id && sender != 0 {
        sender
    } else if chat_id < 0
        && source_id < 0
        && source_id != chat_id
        && (origin_id == source_id || sender == source_id || sender == 0 || sender == chat_id)
    {
        source_id
    } else if chat_id < 0 && (sender == 0 || sender == chat_id) && origin_id != chat_id {
        origin_id
    } else {
        0
    };
    let signature = [
        field(&v["author_signature"]),
        field(&v["import_info"]["sender_name"]),
        field(&origin["author_signature"]),
        field(&origin["sender_name"]),
        field(&source["sender_name"]),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_default()
    .to_owned();
    let state = tag(&v["sending_state"]);
    let (mut text, plain) = visible_content(v);
    let restricted = !v["self_destruct_type"].is_null()
        || !v["ephemeral_content"].is_null()
        || v["content"]["is_secret"] == true
        || !field(&v["restriction_info"]["restriction_reason"]).is_empty();
    if restricted && field(&v["restriction_info"]["restriction_reason"]).is_empty() {
        let c=if v["ephemeral_content"].is_null(){&v["content"]}else{&v["ephemeral_content"]["content"]};
        // Restricted content never retains the original spoiler entity/source.
        // Sanitize its text before discarding the metadata.
        let fmt=crate::rich::source(c,&Value::Null);
        if crate::rich_layout::has_spoiler(&fmt){ text=crate::rich::preview_content(c); }
    }
    Some(Message {
        forwarded:crate::text_data::ForwardOrigin::parse(&v["forward_info"]),
        format: if restricted {
            Value::Null
        } else {
            let mut data=crate::rich::source(&v["content"], &v["reply_markup"]);
            data["reactors"]=v["interaction_info"]["reactions"]["can_get_added_reactions"].clone();
            // A live service message is an official TDLib conference invitation;
            // only its actual chat/message identifiers are sent when explicitly selected.
            if v["content"]["@type"]=="messageGroupCall"&&v["content"]["is_active"]==true&&number(&v["content"]["unique_id"]).is_some_and(|n|n!=0){data["conference_invite"]=Value::Bool(true);}
            data
        },
        article: if restricted { None } else { crate::articles::Preview::parse(&v["content"]).map(Box::new) },
        special: if restricted { None } else { crate::service_messages::describe(&v["content"]).map(Box::new) },
        restricted,
        archive_safe: crate::archive_data::message_allowed(v),
        local_deleted:false,local_preview:Default::default(),local_fallback:Default::default(),local_article_preview:Default::default(),local_receipt:None,
        album_id:number(&v["media_album_id"]).unwrap_or_default(),
        card:if restricted{None}else{crate::media_card::Card::parse(&v["content"]).map(Box::new)},
        attachment: if restricted {
            None
        } else {
            crate::media::Attachment::parse(&v["content"]).map(Box::new)
        },
        reply: crate::actions::Reply::parse(v).map(Box::new),
        edited: number(&v["edit_date"]).unwrap_or(0) > 0,
        pinned: v["is_pinned"] == true,
        reactions: crate::social::counts(&v["interaction_info"]),
        comments: if v["is_channel_post"] == true && !restricted {
            Comments::parse(&v["interaction_info"])
        } else { None },
        topic: v["topic_id"].clone(),
        id,
        chat_id,
        out: v["is_outgoing"] == true,
        text,
        date: number(&v["date"]).unwrap_or_default(),
        sender,
        sender_is_chat: tag(from)=="messageSenderChat",
        sender_is_user: tag(from)=="messageSenderUser",
        channel_post: v["is_channel_post"]==true,
        channel,
        views: number(&v["interaction_info"]["view_count"])
            .unwrap_or_default()
            .max(0),
        signature,
        sender_tag: field(&v["sender_tag"]).to_owned(),
        pending: state == "messageSendingStatePending",
        failed: state == "messageSendingStateFailed",
        protected: v["can_be_saved"] != true || restricted,
        plain,
    })
}

// TDLib substitutes the current user's ephemeral content for the base
// message. Apply the same restrictions to list previews and open chats.
fn visible_content(message: &Value) -> (String, bool) {
    let reason = field(&message["restriction_info"]["restriction_reason"]);
    if !reason.is_empty() {
        return (reason.into(), false);
    }
    if message["ephemeral_content"].is_null() {
        content(&message["content"])
    } else {
        content(&message["ephemeral_content"]["content"])
    }
}

/// The boolean distinguishes actual text from captions and local labels.
pub fn content(v: &Value) -> (String, bool) {
    if let Some(s)=crate::service_messages::describe(v){return (s.text(),false);}
    let label = match tag(v) {
        "messageText" => return (v["text"]["text"].as_str().unwrap_or_default().into(), true),
        "messagePhoto" => "Фото",
        "messageVideo" => "Видео",
        "messageVideoNote" => "Видеосообщение",
        "messageVoiceNote" => "Голосовое сообщение",
        "messageAnimation" => "Анимация",
        "messageAudio" => "Аудио",
        "messageDocument" => "Файл",
        "messagePaidMedia" => "Платные медиа",
        "messageSticker" => "Стикер",
        "messageDice" if !field(&v["emoji"]).is_empty() => {
            return (format!("{} · {}",field(&v["emoji"]),crate::bot_social_data::dice_label(number(&v["value"]).unwrap_or(0))), false)
        }
        "messageAnimatedEmoji" if !field(&v["emoji"]).is_empty() => {
            return (field(&v["emoji"]).into(), false)
        }
        "messageExpiredPhoto"
        | "messageExpiredVideo"
        | "messageExpiredVideoNote"
        | "messageExpiredVoiceNote" => "Срок действия медиа истёк",
        "messageLocation" | "messageVenue" | "messageLiveLocation" => "Геопозиция",
        "messageContact" => "Контакт",
        "messageGame" => "Игра",
        "messagePoll" => {
            let question=&v["poll"]["question"];
            let q=crate::rich_layout::masked(field(&question["text"]),question);
            return (if q.is_empty(){"Опрос".into()}else{format!("Опрос · {q}")},false);
        }
        "messageStory" => "История",
        "messageChecklist" => "Список задач",
        "messageInvoice" => "Счёт",
        "messageCall" if v["is_video"] == true => "Видеозвонок",
        "messageCall" => "Звонок",
        "messageGroupCall" => "Групповой звонок",
        "messageVideoChatScheduled" | "messageVideoChatStarted" | "messageVideoChatEnded" => {
            "Видеочат"
        }
        "messageBasicGroupChatCreate" | "messageSupergroupChatCreate" => "Чат создан",
        "messageChatChangeTitle" => "Название чата изменено",
        "messageChatChangePhoto" | "messageChatDeletePhoto" => "Фото чата изменено",
        "messageChatAddMembers"
        | "messageChatJoinByLink"
        | "messageChatJoinByRequest"
        | "messageChatJoinFromCommunity" => "Новые участники чата",
        "messageChatDeleteMember" => "Участник покинул чат",
        "messagePinMessage" => "Сообщение закреплено",
        "messageScreenshotTaken" => "Сделан снимок экрана",
        "messageChatSetMessageAutoDeleteTime" => "Настройки автоудаления изменены",
        "messageForumTopicCreated" => "Тема создана",
        "messageForumTopicEdited" => "Тема изменена",
        "messageGift" | "messageUpgradedGift" | "messageGiftedPremium" => "Подарок",
        "messageRichMessage" => return (crate::articles::Preview::summary(&v["message"]), false),
        "messageUnsupported" | "messageWidget" | "" => {
            "Неподдерживаемое сообщение"
        }
        _ => "Служебное сообщение",
    };
    let detail = match tag(v) {
        "messageSticker" => field(&v["sticker"]["emoji"]),
        "messagePoll" => field(&v["poll"]["question"]["text"]),
        "messageChecklist" => field(&v["list"]["title"]["text"]),
        "messageDocument" if field(&v["caption"]["text"]).is_empty() => {
            field(&v["document"]["file_name"])
        }
        _ => field(&v["caption"]["text"]),
    };
    if detail.is_empty() {
        (label.into(), false)
    } else {
        (format!("{label} · {detail}"), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "@type":"message", "id":"1048576", "chat_id":-200,
            "sender_id":{"@type":"messageSenderUser","user_id":"77"},
            "date":"1234567890", "can_be_saved":true,
            "content":{"@type":"messageText","text":{"text":"Первая\nВторая 🦀"}}
        })
    }

    #[test]
    fn exact_order_is_specific_to_main_list() {
        let positions = json!([
            {"list":{"@type":"chatListFolder","chat_folder_id":2},"order":35},
            {"list":{"@type":"chatListMain"},"order":"9223372036854775806"}
        ]);
        assert_eq!(order(&positions), i64::MAX - 1);
        assert_eq!(order(&positions[1]), i64::MAX - 1);
        assert_eq!(order(&positions[0]), 0);
        assert_eq!(
            order(&json!({"list":{"@type":"chatListArchive"},"order":"5"})),
            0
        );
        assert_eq!(order(&json!([])), 0);
    }

    #[test]
    fn group_has_a_single_line_preview() {
        let chat = json!({
            "id":"-200", "title":"Студия", "type":{"@type":"chatTypeBasicGroup"},
            "unread_count":"12", "last_message":sample(),
            "permissions":{"can_send_basic_messages":true},
            "positions":[{"list":{"@type":"chatListMain"},"order":87}]
        });
        assert_eq!(
            dialog(&chat, 1).unwrap(),
            Dialog {
                id: -200,
                title: "Студия".into(),
                kind: "group".into(),
                unread: 12,
                preview: "Первая Вторая 🦀".into(),
                date: 1234567890,
                order: 87,
                can_send: true,
            }
        );
    }

    #[test]
    fn channel_requires_separate_posting_rights() {
        let mut chat = json!({
            "id":-1000000000300_i64, "title":"Новости",
            "type":{"@type":"chatTypeSupergroup","is_channel":true},
            "permissions":{"can_send_basic_messages":true}
        });
        let d = dialog(&chat, 0).unwrap();
        assert_eq!(d.kind, "channel");
        assert!(!d.can_send);
        chat["type"]["is_channel"] = json!(false);
        let d = dialog(&chat, 0).unwrap();
        assert_eq!(d.kind, "group");
        assert!(d.can_send);
        assert!(!can_send(
            &json!({"can_send_basic_messages":false}),
            "group"
        ));
        assert!(!can_send(&Value::Null, "private"));
    }

    #[test]
    fn saved_chat_is_identified_by_user_not_title() {
        let mut chat = json!({
            "id":7,"type":{"@type":"chatTypePrivate","user_id":"7"},
            "title":"Тест","last_message":null,"permissions":{"can_send_basic_messages":true}
        });
        let saved = dialog(&chat, 7).unwrap();
        assert_eq!(saved.kind, "saved");
        assert_eq!(saved.title, "Избранное");
        assert!(saved.preview.is_empty() && saved.date == 0 && saved.can_send);
        assert_eq!(dialog(&chat, 8).unwrap().kind, "private");
        chat["type"]["@type"] = json!("chatTypeSecret");
        assert_eq!(dialog(&chat, 7).unwrap().kind, "secret");
    }

    #[test]
    fn person_prefers_a_display_name_then_an_active_username() {
        assert_eq!(
            person(&json!({"first_name":" Анна ","last_name":" Сова "})),
            "Анна Сова"
        );
        let mut bot = json!({
            "type":{"@type":"userTypeBot"},
            "usernames":{"active_usernames":["helper_bot"]}
        });
        assert_eq!(person(&bot), "@helper_bot");
        bot["usernames"] = Value::Null;
        assert_eq!(person(&bot), "Бот");
        assert_eq!(
            person(&json!({"type":{"@type":"userTypeDeleted"}})),
            "Удалённый аккаунт"
        );
    }

    #[test]
    fn text_keeps_line_breaks_and_unicode() {
        assert_eq!(
            message(&sample()).unwrap(),
            Message {
                id: 1048576,
                chat_id: -200,
                out: false,
                text: "Первая\nВторая 🦀".into(),
                date: 1234567890,
                sender: 77,
                sender_is_user: true,
                pending: false,
                failed: false,
                protected: false,
                archive_safe: true,
                format: json!({"text":"Первая\nВторая 🦀","markup":null,"preview":null,"above":null,"reactors":null}),
                plain: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn channel_sender_and_outgoing_states() {
        let mut v = sample();
        v["sender_id"] = json!({"@type":"messageSenderChat","chat_id":"-801"});
        v["is_outgoing"] = json!(true);
        v["sending_state"] = json!({"@type":"messageSendingStatePending"});
        let m = message(&v).unwrap();
        assert_eq!(m.sender, -801);
        assert!(m.sender_is_chat);assert!(!m.sender_is_user);assert!(!m.channel_post);
        assert!(m.out && m.pending && !m.failed);
        v["sending_state"] = json!({"@type":"messageSendingStateFailed"});
        let m = message(&v).unwrap();
        assert!(m.out && m.failed && !m.pending);
    }

    #[test]
    fn protection_and_restrictions_also_apply_to_text() {
        let mut v = sample();
        v["can_be_saved"] = json!(false);
        assert!(message(&v).unwrap().protected);
        v["can_be_saved"] = json!(true);
        v["self_destruct_type"] = json!({"@type":"messageSelfDestructTypeTimer"});
        assert!(message(&v).unwrap().protected);
        v["self_destruct_type"] = Value::Null;
        v["restriction_info"] = json!({"restriction_reason":"Недоступно"});
        let m = message(&v).unwrap();
        assert!(m.protected && !m.plain);
        assert_eq!(m.text, "Недоступно");
        let chat = json!({"id":-200,"type":{"@type":"chatTypeBasicGroup"},"last_message":v});
        assert_eq!(dialog(&chat, 0).unwrap().preview, "Недоступно");
    }

    #[test]
    fn ephemeral_content_takes_precedence() {
        let mut v = sample();
        v["ephemeral_content"] = json!({
            "content":{"@type":"messageText","text":{"text":"Временное сообщение"}}
        });
        let m = message(&v).unwrap();
        assert_eq!(m.text, "Временное сообщение");
        assert!(m.plain && m.protected);
    }

    #[test]
    fn captions_and_actions_are_not_plain_text() {
        let photo = json!({"@type":"messagePhoto","caption":{"text":"Лето"}});
        assert_eq!(content(&photo), ("Фото · Лето".into(), false));
        for tag in [
            "messagePinMessage",
            "messageExpiredVoiceNote",
            "messageUnsupported",
            "messageFuture",
        ] {
            let (s, plain) = content(&json!({"@type":tag}));
            assert!(!plain && !s.is_empty());
        }
    }

    #[test]
    fn conference_action_only_on_active_service_message() {
        let mut v=sample();
        v["content"]=json!({"@type":"messageGroupCall","is_active":true,"unique_id":"5318325230","was_missed":false});
        let m=message(&v).unwrap();assert_eq!(m.format["conference_invite"],true);
        assert!(crate::archive_data::visible_format("x",&m.format)["conference_invite"].is_null());
        v["content"]["is_active"]=json!(false);assert!(message(&v).unwrap().format["conference_invite"].is_null());
        v["content"]["is_active"]=json!(true);v["self_destruct_type"]=json!({"@type":"messageSelfDestructTypeTimer"});assert!(message(&v).unwrap().format["conference_invite"].is_null());
    }
    #[test]
    fn ignores_missing_or_malformed_ids() {
        assert!(dialog(&Value::Null, 0).is_none());
        assert!(dialog(&json!({"id":1,"type":{"@type":"unknown"}}), 0).is_none());
        assert!(message(&json!({"id":"9223372036854775808","chat_id":1})).is_none());
        assert!(message(&json!({"id":1,"chat_id":0})).is_none());
        assert!(message(&Value::Null).is_none());
    }
}

#[cfg(test)]mod packed_message_tests{
 use super::*;
 #[test]fn ordinary_history_slots_are_compact_and_payload_clone_is_independent(){
  let slot=std::mem::size_of::<crate::model::Line>();eprintln!("Native message slot {} bytes; previous inline payload slot 1296 bytes",slot);assert!(slot<=648,"at least halve common row slot");
  let mut a=Message{attachment:Some(Box::new(crate::media::Attachment{kind:"photo".into(),caption:"original".into(),..Default::default()})),reply:Some(Box::new(crate::actions::Reply{id:7,quote:"original quote".into(),..Default::default()})),..Default::default()};let b=a.clone();assert_eq!(a,b);a.attachment.as_mut().unwrap().caption="changed".into();a.reply.as_mut().unwrap().quote="changed quote".into();assert_eq!(b.attachment.as_ref().unwrap().caption,"original");assert_eq!(b.reply.as_ref().unwrap().quote,"original quote");assert_ne!(a,b);
 }
}
