//! Message actions for TDLib 1.8.72. No I/O or account state here.
use serde_json::{json, Value};

fn extra(op: &str, chat: i64, id: i64) -> Value {
    json!({"op": op, "chat": chat, "id": id})
}

/// Pass this object as sendMessage.reply_to within the same chat and topic.
pub fn reply(to: i64) -> Value {
    json!({
        "@type": "inputMessageReplyToMessage",
        "message_id": to,
        "quote": null,
        "checklist_task_id": 0,
        "poll_option_id": ""
    })
}

pub fn edit(chat: i64, id: i64, text: &str, caption: bool) -> Value {
    let formatted = json!({"@type": "formattedText", "text": text, "entities": []});
    if caption {
        json!({
            "@type": "editMessageCaption",
            "@extra": extra("edit", chat, id),
            "chat_id": chat,
            "message_id": id,
            "reply_markup": null,
            "caption": if text.is_empty() { Value::Null } else { formatted },
            "show_caption_above_media": false
        })
    } else {
        json!({
            "@type": "editMessageText",
            "@extra": extra("edit", chat, id),
            "chat_id": chat,
            "message_id": id,
            "reply_markup": null,
            "input_message_content": {
                "@type": "inputMessageText",
                "text": formatted,
                "link_preview_options": {"@type": "linkPreviewOptions", "is_disabled": true},
                "clear_draft": false
            }
        })
    }
}

pub fn link(chat: i64, id: i64) -> Value {
    json!({
        "@type": "getMessageLink",
        "@extra": extra("link", chat, id),
        "chat_id": chat,
        "message_id": id,
        "media_timestamp": 0,
        "checklist_task_id": 0,
        "poll_option_id": "",
        "for_album": false,
        "in_message_thread": false
    })
}

pub fn delete(chat: i64, ids: &[i64], revoke: bool) -> Value {
    let mut tag = extra("delete", chat, ids.first().copied().unwrap_or_default());
    tag["ids"] = json!(ids);
    json!({
        "@type": "deleteMessages",
        "@extra": tag,
        "chat_id": chat,
        "message_ids": ids,
        "revoke": revoke
    })
}

pub fn properties(chat: i64, id: i64) -> Value {
    json!({
        "@type": "getMessageProperties",
        "@extra": extra("properties", chat, id),
        "chat_id": chat,
        "message_id": id
    })
}

/// TDLib expects the containing reply's ID, not the quoted message's ID.
pub fn replied(chat: i64, id: i64) -> Value {
    json!({
        "@type": "getRepliedMessage",
        "chat_id": chat,
        "message_id": id,
        "@extra": extra("quote", chat, id)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rights {
    pub edit: bool,
    pub delete_self: bool,
    pub delete_all: bool,
    pub reply: bool,
    pub link: bool,
}

impl Rights {
    /// These are per-message flags. The UI also checks the kind of content
    /// before editing, and only offers deletion for everyone to bots.
    pub fn parse(v: &Value) -> Self {
        if v.get("@type").is_some_and(|ty| ty != "messageProperties") {
            return Self::default();
        }
        Self {
            edit: v["can_be_edited"] == true,
            delete_self: v["can_be_deleted_only_for_self"] == true,
            delete_all: v["can_be_deleted_for_all_users"] == true,
            reply: v["can_be_replied"] == true,
            link: v["can_get_link"] == true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reply {
    pub id: i64,
    pub chat: i64,
    pub quote: String,
    pub thumb: Option<crate::media::File>,
    pub sender: i64,
    pub name: String,
    pub label: String,
}

fn number(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default()
}

// textQuote.text can be empty for quotes from rich messages. Flatten only
// the visible text nodes, never the serialized message or internal metadata.
fn rich_text(node: &Value, out: &mut String) {
    match node["@type"].as_str() {
        Some("richTexts") => {
            if let Some(parts) = node["texts"].as_array() {
                for part in parts {
                    rich_text(part, out);
                }
            }
        }
        Some("richTextSpoiler") => out.push_str("•••"),
        Some("richTextCustomEmoji") => {
            out.push_str(node["alternative_text"].as_str().unwrap_or(""))
        }
        Some("richTextMathematicalExpression") => {
            out.push_str(node["expression"].as_str().unwrap_or(""))
        }
        Some("richTextPlain") => out.push_str(node["text"].as_str().unwrap_or("")),
        _ if node["text"].is_object() => rich_text(&node["text"], out),
        _ => {}
    }
}

impl Reply {
    pub fn parse(message: &Value) -> Option<Self> {
        let target = &message["reply_to"];
        if target["@type"] != "messageReplyToMessage" {
            return None;
        }
        let source = &target["quote"];
        let mut quote = crate::rich_layout::masked(source["text"]["text"].as_str().unwrap_or(""), &source["text"]);
        if quote.is_empty() {
            if let Some(parts) = source["rich_texts"].as_array() {
                for part in parts {
                    if !quote.is_empty() {
                        quote.push('\n');
                    }
                    rich_text(part, &mut quote);
                }
            }
        }
        let origin = &target["origin"];
        let (sender, name) = match origin["@type"].as_str() {
            Some("messageOriginUser") => (number(&origin["sender_user_id"]), None),
            Some("messageOriginHiddenUser") => (0, origin["sender_name"].as_str()),
            Some("messageOriginChat") => (
                number(&origin["sender_chat_id"]),
                origin["author_signature"].as_str(),
            ),
            Some("messageOriginChannel") => (
                number(&origin["chat_id"]),
                origin["author_signature"].as_str(),
            ),
            _ => (0, None),
        };
        let media = &target["content"];
        let concealed = media["is_secret"] == true
            || media["has_spoiler"] == true
            || !message["self_destruct_type"].is_null()
            || !message["ephemeral_content"].is_null()
            || message["content"]["is_secret"] == true
            || message["restriction_info"]["restriction_reason"]
                .as_str()
                .is_some_and(|s| !s.is_empty());
        let (thumb, label) = if concealed || media["@type"].as_str().is_none() {
            (None, String::new())
        } else {
            let thumb = crate::media::Attachment::parse(media).and_then(|a| a.thumb);
            let label = if media["@type"] == "messagePhoto" {
                "Фотография".into()
            } else {
                crate::rich::preview_content_for(number(&target["chat_id"]),sender,media).chars().take(128).collect()
            };
            (thumb, label)
        };
        // Both IDs may be zero for an unknown chat. Preserve the quote and
        // never resolve an external reply against the current chat by mistake.
        Some(Self {
            id: number(&target["message_id"]),
            chat: number(&target["chat_id"]),
            quote,
            thumb,
            sender,
            name: name.unwrap_or_default().trim().into(),
            label,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_is_a_nested_object_in_the_same_chat() {
        let input = reply(42);
        assert_eq!(input["@type"], "inputMessageReplyToMessage");
        assert_eq!(input["message_id"], 42);
        assert!(input["quote"].is_null());
        assert!(input.get("@extra").is_none());
    }

    #[test]
    fn requests_keep_the_chat_and_message_ids_in_extra() {
        let chat = -1_000_123_456_789;
        let id = 4_999_999_999;
        for (request, method, op) in [
            (edit(chat, id, "Текст", false), "editMessageText", "edit"),
            (
                edit(chat, id, "Подпись", true),
                "editMessageCaption",
                "edit",
            ),
            (link(chat, id), "getMessageLink", "link"),
            (properties(chat, id), "getMessageProperties", "properties"),
            (replied(chat, id), "getRepliedMessage", "quote"),
        ] {
            assert_eq!(request["@type"], method);
            assert_eq!(request["chat_id"], chat);
            assert_eq!(request["message_id"], id);
            assert_eq!(request["@extra"], json!({"op":op,"chat":chat,"id":id}));
        }
    }

    #[test]
    fn text_and_caption_use_different_payloads() {
        let body = " Первая\nВторая 🦀 ";
        let input = edit(5, 6, body, false);
        let content = &input["input_message_content"];
        assert_eq!(content["@type"], "inputMessageText");
        assert_eq!(content["text"]["text"], body);
        assert_eq!(content["link_preview_options"]["is_disabled"], true);
        let caption = edit(5, 6, body, true);
        assert_eq!(caption["caption"], content["text"]);
        assert!(caption.get("input_message_content").is_none());
        assert_eq!(edit(5, 6, "", true).get("caption"), Some(&Value::Null));
    }

    #[test]
    fn bulk_delete_keeps_the_whole_selection_and_scope() {
        for revoke in [true, false] {
            let q = delete(-200, &[13, 14], revoke);
            assert_eq!(q["@type"], "deleteMessages");
            assert_eq!(q["chat_id"], -200);
            assert_eq!(q["message_ids"], json!([13, 14]));
            assert_eq!(q["revoke"], revoke);
            assert_eq!(
                q["@extra"],
                json!({"op":"delete","id":13,"chat":-200,"ids":[13,14]})
            );
        }
        assert_eq!(delete(1, &[], false)["@extra"]["id"], 0);
    }

    #[test]
    fn rights_are_independent_and_default_to_denied() {
        let v = json!({
            "@type":"messageProperties", "can_be_edited":true,
            "can_be_deleted_only_for_self": true, "can_be_deleted_for_all_users":false,
            "can_be_replied_in_another_chat":true, "can_get_media_timestamp_links":true
        });
        assert_eq!(
            Rights::parse(&v),
            Rights {
                edit: true,
                delete_self: true,
                ..Default::default()
            }
        );
        let v = json!({
            "@type":"messageProperties", "can_be_edited":"true",
            "can_be_deleted_for_all_users":true, "can_be_replied":true, "can_get_link":true
        });
        assert_eq!(
            Rights::parse(&v),
            Rights {
                delete_all: true,
                reply: true,
                link: true,
                ..Default::default()
            }
        );
        assert_eq!(
            Rights::parse(&json!({"@type":"error","can_be_edited":true})),
            Rights::default()
        );
        assert_eq!(Rights::parse(&Value::Null), Rights::default());
    }

    #[test]
    fn reply_keeps_external_ids_and_anonymous_quotes() {
        let mut msg = json!({"chat_id":9,"reply_to":{
            "@type":"messageReplyToMessage","chat_id":"-500","message_id":"9876543210",
            "quote":{"text":{"text":"Встреча в пятницу"}}
        }});
        assert_eq!(
            Reply::parse(&msg),
            Some(Reply {
                chat: -500,
                id: 9_876_543_210,
                quote: "Встреча в пятницу".into(),
                ..Default::default()
            })
        );
        msg["reply_to"]["chat_id"] = json!(0);
        msg["reply_to"]["message_id"] = json!(0);
        let reply = Reply::parse(&msg).unwrap();
        assert_eq!(reply.chat, 0);
        assert_eq!(reply.quote, "Встреча в пятницу");
        msg["reply_to"]["@type"] = json!("messageReplyToStory");
        assert!(Reply::parse(&msg).is_none());
        assert!(Reply::parse(&Value::Null).is_none());
    }

    #[test]
    fn external_reply_keeps_origin_and_visible_thumbnail() {
        let mut msg = json!({"reply_to":{
            "@type":"messageReplyToMessage","chat_id":-22,"message_id":5,
            "origin":{"@type":"messageOriginChannel","chat_id":-23,"author_signature":"Редактор"},
            "content":{"@type":"messagePhoto","photo":{"sizes":[
                {"width":1200,"height":920,"photo":{"id":6}},
                {"width":240,"height":180,"photo":{"id":7}}
            ]}},
            "quote":{"text":{"text":"Цитата"}}
        }});
        let r = Reply::parse(&msg).unwrap();
        assert_eq!((r.chat, r.sender, r.id), (-22, -23, 5));
        assert_eq!(r.name, "Редактор");
        assert_eq!(r.label, "Фотография");
        assert_eq!(r.thumb.unwrap().id, 7);
        assert_eq!(r.quote, "Цитата");
        msg["reply_to"]["origin"] = json!({"@type":"messageOriginHiddenUser","sender_name":"Имя"});
        msg["reply_to"]["content"]["has_spoiler"] = json!(true);
        let hidden = Reply::parse(&msg).unwrap();
        assert!(hidden.thumb.is_none() && hidden.label.is_empty());
        assert_eq!(hidden.name, "Имя");
        assert_eq!(hidden.sender, 0);
    }

    #[test]
    fn optional_and_rich_quotes() {
        let mut msg = json!({"reply_to":{
            "@type":"messageReplyToMessage","chat_id":4,"message_id":8
        }});
        assert_eq!(Reply::parse(&msg).unwrap().quote, "");
        msg["reply_to"]["quote"] = json!({"rich_texts":[
            {"@type":"richTexts","texts":[
                {"@type":"richTextBold","text":{"@type":"richTextPlain","text":"Привет "}},
                {"@type":"richTextCustomEmoji","alternative_text":"🌊"}
            ]},
            {"@type":"richTextMathematicalExpression","expression":"x+1"}
        ]});
        assert_eq!(Reply::parse(&msg).unwrap().quote, "Привет 🌊\nx+1");
    }
}
