//! TDLib 1.8.72 requests and response readers for the message menu. No I/O.
use serde_json::{json, Value};

const ROW_SIZE: usize = 6;
pub const PAID_KEY:&str="paid:stars";

pub fn available(chat: i64, id: i64) -> Value {
    json!({
        "@type":"getMessageAvailableReactions", "chat_id":chat, "message_id":id,
        "row_size":ROW_SIZE, "@extra":{"op":"available","chat":chat,"id":id}
    })
}

pub fn custom_id(key: &str)->Option<i64> {
    key.strip_prefix("custom:")?.parse::<i64>().ok().filter(|n|*n!=0)
}
fn emoji(item: &Value) -> Option<String> {
    let kind = &item["type"];
    match kind["@type"].as_str()? {
        "reactionTypeEmoji"=>kind["emoji"].as_str().filter(|s|!s.trim().is_empty()).map(str::to_owned),
        "reactionTypeCustomEmoji"=>{
            let id=kind["custom_emoji_id"].as_i64().or_else(||kind["custom_emoji_id"].as_str()?.parse().ok())?;
            (id!=0).then(||format!("custom:{id}"))
        }
        _=>None,
    }
}

/// Keep TDLib's order across the three overlapping lists.
pub fn all_candidates(v: &Value, premium:bool) -> Vec<String> {
    let mut row = Vec::with_capacity(ROW_SIZE);
    if !v["unavailability_reason"].is_null() {
        return row;
    }
    for field in ["top_reactions", "recent_reactions", "popular_reactions"] {
        let Some(items) = v[field].as_array() else {
            continue;
        };
        for item in items {
            let Some(s) = emoji(item) else { continue };
            if (item["needs_premium"] == false || premium) && !row.iter().any(|e| e == &s) {
                row.push(s);
                if row.len() == 512 {
                    return row;
                }
            }
        }
    }
    row
}
/// The default is never substituted. A custom reaction may be absent from
/// the three recommendation lists but explicitly allowed by the server.
pub fn quick_allowed(v:&Value,key:&str,premium:bool)->bool{
    if v["@type"]!="availableReactions"||!v["unavailability_reason"].is_null()||key.is_empty(){return false}
    all_candidates(v,premium).iter().any(|v|v==key)||premium&&custom_id(key).is_some()&&v["allow_custom_emoji"]==true
}
#[cfg(test)]
pub fn candidates(v:&Value)->Vec<String>{all_candidates(v,false).into_iter().take(ROW_SIZE).collect()}
pub fn paid_available(v:&Value)->bool{
    v["unavailability_reason"].is_null()&&["top_reactions","recent_reactions","popular_reactions"].iter()
        .flat_map(|key|v[*key].as_array().into_iter().flatten())
        .any(|r|r["type"]["@type"]=="reactionTypePaid")
}

/// An existing choice can be removed even when new reactions are unavailable.
pub fn counts(interaction_info: &Value) -> Vec<(String, i64, bool)> {
    let Some(items) = interaction_info["reactions"]["reactions"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            // The aggregate is server authoritative; is_chosen is only the
            // current user's tint, never a filter for somebody else's reaction.
            let s = if item["type"]["@type"]=="reactionTypePaid"{PAID_KEY.to_owned()}else{emoji(item)?};
            let n = item["total_count"].as_i64().or_else(||item["total_count"].as_str()?.parse().ok()).filter(|&n| n > 0)?;
            Some((s, n, item["is_chosen"] == true))
        })
        .collect()
}

pub fn react(chat: i64, id: i64, emoji: &str, remove: bool) -> Value {
    // Paid reactions require the separate Stars confirmation flow.
    if emoji==PAID_KEY{return Value::Null;}
    let mut request = json!({
        "@type":if remove { "removeMessageReaction" } else { "addMessageReaction" },
        "chat_id":chat, "message_id":id,
        "reaction_type":if let Some(id)=custom_id(emoji) {
            json!({"@type":"reactionTypeCustomEmoji","custom_emoji_id":id.to_string()})
        } else {json!({"@type":"reactionTypeEmoji","emoji":emoji})},
        "@extra":{"op":"react","chat":chat,"id":id}
    });
    if !remove {
        request["is_big"] = json!(false);
        request["update_recent_reactions"] = json!(true);
    }
    request
}

/// Shared pin. The caller checks messageProperties.can_be_pinned for both actions.
pub fn pin(chat: i64, id: i64, remove: bool) -> Value {
    let mut request = json!({
        "@type":if remove { "unpinChatMessage" } else { "pinChatMessage" },
        "chat_id":chat, "message_id":id,
        "@extra":{"op":"pin","chat":chat,"id":id}
    });
    if !remove {
        request["disable_notification"] = json!(true);
        request["only_for_self"] = json!(false);
    }
    request
}

/// Reject an invalid batch instead of silently forwarding a subset.
/// The caller checks can_be_forwarded for each message and skips null requests.
pub fn forward(chat: i64, ids: &[i64], target: i64) -> Value {
    if !(1..=100).contains(&ids.len()) {
        return Value::Null;
    }
    let mut ordered = ids.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    json!({
        "@type":"forwardMessages", "chat_id":target, "topic_id":null,
        "from_chat_id":chat, "message_ids":ordered,
        "options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},
        "send_copy":false, "remove_caption":false,
        "@extra":{"op":"forward","chat":chat,"id":ids[0]}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]fn quick_reaction_uses_exact_server_available_default(){let v=json!({"@type":"availableReactions","top_reactions":[{"type":{"@type":"reactionTypeEmoji","emoji":"👍"},"needs_premium":false}],"allow_custom_emoji":true,"unavailability_reason":null});assert!(quick_allowed(&v,"👍",false));assert!(!quick_allowed(&v,"❤️",true));assert!(!quick_allowed(&v,"custom:123",false));assert!(quick_allowed(&v,"custom:123",true));let mut denied=v.clone();denied["unavailability_reason"]=json!({"@type":"unavailable"});assert!(!quick_allowed(&denied,"👍",true));assert!(!quick_allowed(&json!({"top_reactions":v["top_reactions"]}),"👍",true));}
    fn free(s: &str) -> Value {
        json!({"@type":"availableReaction","type":{"@type":"reactionTypeEmoji","emoji":s},"needs_premium":false})
    }

    #[test]
    fn row_contains_six_distinct_free_emoji_in_priority_order() {
        let request = available(-20, 7);
        assert_eq!(request["row_size"], 6);
        assert_eq!(
            request["@extra"],
            json!({"op":"available","chat":-20,"id":7})
        );
        let mut premium = free("🌟");
        premium["needs_premium"] = json!(true);
        let mut response = json!({
            "@type":"availableReactions",
            "top_reactions":[premium, free("❤️"), free("👍"),
                {"type":{"@type":"reactionTypePaid"},"needs_premium":false}],
            "recent_reactions":[free("❤️"),free("🔥"),
                {"type":{"@type":"reactionTypeCustomEmoji","custom_emoji_id":"123"},"needs_premium":false}],
            "popular_reactions":[free("😊"),free("🎉"),free("👏"),free("🐳")]
        });
        assert_eq!(candidates(&response), ["❤️", "👍", "🔥", "custom:123", "😊", "🎉"]);
        response["unavailability_reason"] =
            json!({"@type":"reactionUnavailabilityReasonRestricted"});
        assert!(candidates(&response).is_empty());
        assert!(candidates(&json!({"@type":"error"})).is_empty());
    }

    #[test]
    fn counts_keep_own_choices_even_outside_the_picker() {
        let info = json!({"reactions":{"reactions":[
            {"type":{"@type":"reactionTypeEmoji","emoji":"👍"},"total_count":12,"is_chosen":true},
            {"type":{"@type":"reactionTypePaid"},"total_count":2,"is_chosen":false},
            {"type":{"@type":"reactionTypeCustomEmoji"},"total_count":9,"is_chosen":true},
            {"type":{"@type":"reactionTypeEmoji","emoji":"🔥"},"total_count":1,"is_chosen":false}
        ]}});
        assert_eq!(
            counts(&info),
            [("👍".into(), 12, true), (PAID_KEY.into(), 2, false), ("🔥".into(), 1, false)]
        );
        assert!(counts(&Value::Null).is_empty());
        assert!(counts(&json!({"reactions":null})).is_empty());
    }

    #[test]fn foreign_only_counts_and_custom_and_payout_safeguard(){let info=json!({"reactions":{"reactions":[{"type":{"@type":"reactionTypeEmoji","emoji":"❤️"},"total_count":81,"is_chosen":false},{"type":{"@type":"reactionTypeCustomEmoji","custom_emoji_id":"123456789012345"},"total_count":7,"is_chosen":false},{"type":{"@type":"reactionTypePaid"},"total_count":23,"is_chosen":true},{"type":{"@type":"reactionTypeEmoji","emoji":"🔥"},"total_count":0,"is_chosen":false}]}});assert_eq!(counts(&info),vec![("❤️".into(),81,false),("custom:123456789012345".into(),7,false),(PAID_KEY.into(),23,true)]);assert!(react(1,2,PAID_KEY,false).is_null());assert!(react(1,2,PAID_KEY,true).is_null());}

    #[test]
    fn remove_operations_omit_add_only_fields() {
        let add = react(-4, 9, "👍", false);
        assert_eq!(add["@type"], "addMessageReaction");
        assert_eq!(add["is_big"], false);
        assert_eq!(add["update_recent_reactions"], true);
        let remove = react(-4, 9, "👍", true);
        assert_eq!(
            remove,
            json!({
                "@type":"removeMessageReaction","chat_id":-4,"message_id":9,
                "reaction_type":{"@type":"reactionTypeEmoji","emoji":"👍"},
                "@extra":{"op":"react","chat":-4,"id":9}
            })
        );
        assert_eq!(react(-4,9,"custom:123",true)["reaction_type"],
            json!({"@type":"reactionTypeCustomEmoji","custom_emoji_id":"123"}));
        let silent = pin(-4, 9, false);
        assert_eq!(silent["@type"], "pinChatMessage");
        assert_eq!(silent["disable_notification"], true);
        assert_eq!(silent["only_for_self"], false);
        assert_eq!(
            pin(-4, 9, true),
            json!({
                "@type":"unpinChatMessage","chat_id":-4,"message_id":9,
                "@extra":{"op":"pin","chat":-4,"id":9}
            })
        );
    }

    #[test]
    fn forward_preserves_attribution_and_never_authorizes_payment() {
        let req = forward(-4, &[9, 2, 9, 6], 5);
        assert_eq!(req["@type"], "forwardMessages");
        assert_eq!(req["chat_id"], 5);
        assert_eq!(req["from_chat_id"], -4);
        assert_eq!(req["message_ids"], json!([2, 6, 9]));
        assert_eq!(req["@extra"], json!({"op":"forward","chat":-4,"id":9}));
        assert_eq!(req["send_copy"], false);
        assert_eq!(req["remove_caption"], false);
        assert_eq!(req["options"]["allow_paid_broadcast"], false);
        assert_eq!(req["options"]["paid_message_star_count"], 0);
        assert!(forward(-4, &[], 5).is_null());
        assert!(forward(-4, &[1; 101], 5).is_null());
    }
    #[test]fn full_picker_keeps_paid_separate_and_premium_explicit(){
        let p=json!({"@type":"availableReactions","top_reactions":[
            {"type":{"@type":"reactionTypePaid"},"needs_premium":false},
            {"type":{"@type":"reactionTypeCustomEmoji","custom_emoji_id":"123"},"needs_premium":true},
            free("👍")
        ]});
        assert!(paid_available(&p));
        assert_eq!(all_candidates(&p,false),vec!["👍".to_string()]);
        assert_eq!(all_candidates(&p,true),vec!["custom:123".to_string(),"👍".to_string()]);
    }

}
