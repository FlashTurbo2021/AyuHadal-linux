//! Per-account, in-memory send receipts. No message bodies for keyed sends.
use crate::{interaction::Upload, text_data::SendMode};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_ACTIVE: usize = 128;
const MAX_KEYS: usize = 4096;
const MAX_EARLY: usize = MAX_ACTIVE * 2;
// Delayed replies from a previous Book must not match a newly allocated send.
static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct FailedSend {
    pub mode: SendMode,
    pub chat: i64,
    pub topic: i32,
    pub text: String,
    pub reply: Option<i64>,
    pub format: Value,
    seq: u64,
}
struct Send {
    article_locks: crate::article_media::Locks,
    mode: SendMode,
    format: Value,
    reply: Option<i64>,
    topic: i32,
    seq: u64,
    chat: i64,
    temporary: Option<i64>,
    key: Option<String>,
    draft: Option<String>,
    upload: Option<(Upload, Option<i64>)>,
}

pub struct FailedUpload {
    pub mode: SendMode,
    pub format: Value,
    pub topic: i32,
    pub file: Upload,
    pub caption: String,
    pub reply: Option<i64>,
}

struct Early {
    chat: i64,
    temporary: i64,
    through: u64,
    sent: bool,
}

#[derive(Default)]
pub struct Book {
    active: Vec<Send>,
    done: HashMap<String, &'static str>,
    early: VecDeque<Early>,
    failed_uploads: Vec<(i64, FailedUpload)>,
    pub failures: Vec<FailedSend>,
    completed:Vec<(i64,bool)>,
}

impl Book {
    pub(crate) fn scope_keys(&self,out:&mut std::collections::BTreeSet<i32>){
        out.extend(self.active.iter().map(|s|s.topic).chain(self.failures.iter().map(|s|s.topic)).chain(self.failed_uploads.iter().map(|(_,s)|s.topic)).filter(|n|*n<0));
    }
    pub fn take_completed(&mut self)->Vec<(i64,bool)>{std::mem::take(&mut self.completed)}
    pub(crate) fn hold_article(&mut self, seq:u64, files:crate::article_media::Locks) {
        if let Some(s)=self.active.iter_mut().find(|s|s.seq==seq) {s.article_locks=files;}
    }
    pub fn format(&mut self, seq: u64, fmt: Value) {
        if let Some(s) = self.active.iter_mut().find(|s| s.seq == seq) {
            s.format = fmt;
        }
    }
    pub fn take_failures(&mut self) -> Vec<FailedSend> {
        self.failures.sort_by_key(|s| s.seq);
        std::mem::take(&mut self.failures)
    }
    pub fn reply(&mut self, seq: u64, id: i64) {
        if let Some(s) = self.active.iter_mut().find(|s| s.seq == seq) {
            s.reply = Some(id)
        }
    }
    pub(crate) fn upload_pending_count(&self)->usize{
        self.active.iter().filter(|s|s.upload.is_some()&&!crate::secret_data::is_secret(s.chat)).count()
    }
    pub fn pending(&self) -> usize {
        self.active.len()
    }
    pub fn temp_holds(&self)->std::collections::BTreeMap<String,Upload>{self.active.iter().filter_map(|s|s.upload.as_ref().map(|(f,_)|f)).filter(|f|f.temp.is_some()).map(|f|(f.path.clone(),f.clone())).collect()}
    pub fn checkpoint(&self) -> Result<Value, String> {
        let mut rows = Vec::new();
        for s in &self.active {
            let file = s
                .upload
                .as_ref()
                .map(|(f, _)| crate::resume::pack(f))
                .transpose()?;
            rows.push(serde_json::json!({"chat":s.chat,"topic":s.topic,"mode":s.mode.packet(),"temp":s.temporary,"key":s.key,"text":s.draft,"format":s.format,"reply":s.reply.or_else(||s.upload.as_ref()?.1),"file":file}));
        }
        let mut keys = serde_json::Map::new();
        for (k, v) in &self.done {
            keys.insert(k.clone(), Value::from(*v));
        }
        for s in &self.active {
            if let Some(k) = &s.key {
                keys.insert(k.clone(), Value::from("unknown"));
            }
        }
        Ok(serde_json::json!({"rows":rows,"keys":keys}))
    }
    pub fn restore_keys(&mut self, v: &Value) {
        if let Some(keys) = v.as_object() {
            for (k, state) in keys {
                self.done.insert(
                    k.clone(),
                    match state.as_str() {
                        Some("sent") => "sent",
                        Some("failed") => "failed",
                        _ => "unknown",
                    },
                );
            }
        }
    }

    pub fn allocate(&mut self, chat: i64, key: Option<&str>, text: &str) -> Result<u64, String> {
        if let Some(k) = key {
            if k.is_empty() || k.len() > 256 {
                return Err("Недопустимый ключ отправки.".into());
            }
            if self.status(k).is_some() {
                return Err("Ключ отправки уже использован. Проверьте статус отправки.".into());
            }
            // Never evict a known key and allow a silent replay within this session.
            if self.done.len() + self.active.iter().filter(|s| s.key.is_some()).count() >= MAX_KEYS
            {
                return Err("Достигнут предел ключей отправки в текущем сеансе.".into());
            }
        } else if text.len() > 64 * 1024 {
            return Err("Текст сообщения слишком длинный.".into());
        }
        if self.active.len() >= MAX_ACTIVE {
            return Err("Слишком много сообщений ожидает подтверждения.".into());
        }
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        self.active.push(Send {
            article_locks:Default::default(),
            mode: SendMode::Normal,
            format: Value::Null,
            reply: None,
            topic: 0,
            seq,
            chat,
            temporary: None,
            key: key.map(str::to_owned),
            draft: (key.is_none() && !text.is_empty()).then(|| text.to_owned()),
            upload: None,
        });
        Ok(seq)
    }

    pub fn record_mode(&mut self, extra: &Value, mode: SendMode) {
        let single = extra["seq"].as_u64();
        let album = extra["seqs"].as_array().into_iter().flatten().filter_map(Value::as_u64);
        for seq in single.into_iter().chain(album) {
            if let Some(send) = self.active.iter_mut().find(|s| s.seq == seq) {
                send.mode = mode;
            }
        }
    }

    pub fn set_topic(&mut self, seq: u64, topic: i32) {
        if let Some(send) = self.active.iter_mut().find(|s| s.seq == seq) {
            send.topic = topic;
        }
    }
    pub fn destination(&mut self,seq:u64,chat:i64,display:i32,target:&Value){
        if let Some(send)=self.active.iter_mut().find(|s|s.seq==seq){
            send.topic=if target["@type"]=="messageTopicForum" {crate::text_data::num(&target["forum_topic_id"]).and_then(|n|i32::try_from(n).ok()).unwrap_or(display)}else{display};
            if !send.format.is_object(){send.format=serde_json::json!({});}
            send.format["_hadal_send_route"]=serde_json::json!({"chat":chat,"display":display,"target":target});
        }
    }
    pub fn allocate_upload(
        &mut self,
        chat: i64,
        file: Upload,
        caption: &str,
        reply: Option<i64>,
    ) -> Result<u64, String> {
        let seq = self.allocate(chat, None, caption)?;
        self.active.last_mut().unwrap().upload = Some((file, reply));
        Ok(seq)
    }

    pub fn take_failed_uploads(&mut self) -> Vec<(i64, FailedUpload)> {
        std::mem::take(&mut self.failed_uploads)
    }

    /// Only roll back a local queue failure, never an accepted TDLib send.
    pub fn cancel(&mut self, seq: u64) {
        if let Some(i) = self
            .active
            .iter()
            .position(|s| s.seq == seq && s.temporary.is_none())
        {
            let chat = self.active.swap_remove(i).chat;
            self.prune(chat);
        }
    }

    pub fn status(&self, key: &str) -> Option<&'static str> {
        if let Some(&state) = self.done.get(key) {
            return Some(state);
        }
        let send = self.active.iter().find(|s| s.key.as_deref() == Some(key))?;
        Some(if send.temporary.is_some() {
            "pending"
        } else {
            "queued"
        })
    }

    pub fn update(&mut self, v: &Value) -> Option<()> {
        match v["@type"].as_str()? {
            "message" | "error" if v["@extra"]["op"] == "send" => {
                let extra = &v["@extra"];
                let chat = extra["chat"].as_i64()?;
                let seq = extra["seq"].as_u64()?;
                let i = self
                    .active
                    .iter()
                    .position(|s| s.seq == seq && s.chat == chat && s.temporary.is_none())?;
                if v["@type"] == "error" {
                    return self.finish(i, false);
                }
                if v.get("chat_id").is_some_and(|id| id.as_i64() != Some(chat)) {
                    return None;
                }
                let state = &v["sending_state"];
                if state.is_null() {
                    return self.finish(i, true);
                }
                match state["@type"].as_str()? {
                    "messageSendingStateFailed" => self.finish(i, false),
                    "messageSendingStatePending" => {
                        let temporary = v["id"].as_i64()?;
                        if let Some(pos) = self.early.iter().position(|e| {
                            e.chat == chat && e.temporary == temporary && seq <= e.through
                        }) {
                            let event = self.early.remove(pos)?;
                            return self.finish(i, event.sent);
                        }
                        self.active[i].temporary = Some(temporary);
                        self.prune(chat);
                        None
                    }
                    _ => None,
                }
            }
            "updateMessageSendSucceeded" | "updateMessageSendFailed" => {
                let chat = v["message"]["chat_id"].as_i64()?;
                let temporary = v["old_message_id"].as_i64()?;
                let sent = v["@type"] == "updateMessageSendSucceeded";
                self.delivery(chat, temporary, sent, false)
            }
            "updateDeleteMessages" if v["from_cache"] != true => {
                let chat = v["chat_id"].as_i64()?;
                if !self.active.iter().any(|s| s.chat == chat) {
                    return None;
                }
                // TDLib may delete unsent messages instead of reporting send failure.
                // A batch belongs to one chat. Preserve all manual drafts in send order.
                for id in v["message_ids"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_i64)
                {
                    self.delivery(chat, id, false, true);
                }
                None
            }
            _ => None,
        }
    }

    fn delivery(&mut self, chat: i64, temporary: i64, sent: bool, deletion: bool) -> Option<()> {
        if let Some(i) = self
            .active
            .iter()
            .position(|s| s.chat == chat && s.temporary == Some(temporary))
        {
            return self.finish(i, sent);
        }
        // A bulk history deletion must not evict known send results.
        if deletion && self.early.len() == MAX_EARLY {
            return None;
        }
        // Retain an early update only for this chat's already allocated sends.
        let through = self
            .active
            .iter()
            .filter(|s| s.chat == chat && s.temporary.is_none())
            .map(|s| s.seq)
            .max()?;
        if !self
            .early
            .iter()
            .any(|e| e.chat == chat && e.temporary == temporary)
        {
            if self.early.len() == MAX_EARLY {
                self.early.pop_front();
            }
            self.early.push_back(Early {
                chat,
                temporary,
                through,
                sent,
            });
        }
        None
    }

    fn prune(&mut self, chat: i64) {
        let first = self
            .active
            .iter()
            .filter(|s| s.chat == chat && s.temporary.is_none())
            .map(|s| s.seq)
            .min();
        self.early
            .retain(|e| e.chat != chat || first.is_some_and(|seq| seq <= e.through));
    }

    fn finish(&mut self, i: usize, sent: bool) -> Option<()> {
        let send = self.active.swap_remove(i);
        if sent{self.completed.push((send.chat,send.upload.is_some()));}
        self.prune(send.chat);
        if let Some(key) = send.key {
            self.done.insert(key, if sent { "sent" } else { "failed" });
        } else if !sent {
            if let Some((file, reply)) = send.upload {
                self.failed_uploads.push((
                    send.chat,
                    FailedUpload {
                        mode: send.mode,
                        format: send.format,
                        topic: send.topic,
                        file,
                        caption: send.draft.unwrap_or_default(),
                        reply,
                    },
                ));
                return None;
            }
            self.failures.push(FailedSend {
                mode: send.mode,
                chat: send.chat,
                topic: send.topic,
                text: send.draft.or_else(||send.format["_hadal_remote"].is_object().then(String::new))?,
                reply: send.reply,
                format: send.format,
                seq: send.seq,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn confirmed_own_transfer_only_once(){let mut b=Book::default();let seq=b.allocate(11,None,"hello").unwrap();b.update(&pending(seq,11,55));b.update(&event(11,55,true));b.update(&event(11,55,true));b.update(&event(22,66,true));assert_eq!(b.take_completed(),vec![(11,false)]);assert!(b.take_completed().is_empty());}
    #[test]
    fn failed_upload_keeps_path_caption_and_reply_even_after_pending() {
        let mut b = Book::default();
        let file = Upload {
            temp: None,
            recent_lock:None,recent_digest:None,
            path: "image.png".into(),
            name: "image.png".into(),
            photo: true,
            can_photo: true,
            kind:crate::media_input::Kind::Photo,info:Default::default(),spoiler:false,strip_metadata:false,conversion:None,caption:None,
        };
        let seq = b.allocate_upload(11, file.clone(), "", None).unwrap();
        b.update(&json!({"@type":"error","@extra":{"op":"send","seq":seq,"chat":11}}));
        let seq = b.allocate_upload(21, file, "caption", Some(6)).unwrap();
        b.update(&pending(seq, 21, 99));
        assert_eq!(b.update(&event(21, 99, false)), None);
        let failed = b.take_failed_uploads();
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].0, 11);
        assert!(failed[0].1.caption.is_empty());
        assert_eq!(failed[1].0, 21);
        assert_eq!(failed[1].1.caption, "caption");
        assert_eq!(failed[1].1.file.path, "image.png");
        assert_eq!(failed[1].1.reply, Some(6));
        assert!(b.take_failed_uploads().is_empty());
    }

    fn pending(seq: u64, chat: i64, id: i64) -> Value {
        json!({"@type":"message","id":id,"chat_id":chat,
            "@extra":{"op":"send","seq":seq,"chat":chat},
            "sending_state":{"@type":"messageSendingStatePending"}})
    }

    fn event(chat: i64, id: i64, sent: bool) -> Value {
        let kind = if sent {
            "updateMessageSendSucceeded"
        } else {
            "updateMessageSendFailed"
        };
        json!({"@type":kind, "message":{"chat_id":chat,"id":700}, "old_message_id":id})
    }

    #[test]
    fn keys_are_global_per_book_and_never_expose_text() {
        let mut b = Book::default();
        let seq = b.allocate(-9, Some("k"), "body").unwrap();
        assert!(b.active[0].draft.is_none());
        assert_eq!(b.status("k"), Some("queued"));
        let error = b.allocate(88, Some("k"), "body").unwrap_err();
        assert!(!error.contains("body"));
        b.update(&pending(seq, -9, 12));
        b.cancel(seq);
        b.update(&event(88, 12, true));
        assert_eq!(b.status("k"), Some("pending"));
        b.update(&event(-9, 12, true));
        assert_eq!(b.status("k"), Some("sent"));
        assert_eq!(b.allocate(-9, Some("k"), "other").unwrap_err(), error);
        assert!(b.active.is_empty());
    }

    #[test]
    fn early_and_out_of_order_updates_restore_only_failed_manual_send_once() {
        let mut b = Book::default();
        let first = b.allocate(5, None, "draft").unwrap();
        let second = b.allocate(5, Some("key"), "unused").unwrap();
        assert_eq!(b.update(&event(5, 1, false)), None);
        b.update(&event(5, 2, true));
        b.update(&pending(second, 5, 2));
        assert_eq!(b.status("key"), Some("sent"));
        b.update(&pending(first, 5, 1));
        assert_eq!(b.take_failures()[0].text, "draft");
        assert_eq!(b.update(&event(5, 1, false)), None);
        assert!(b.early.is_empty() && b.active.is_empty());
    }

    #[test]
    fn cancellation_failure_and_duplicate_replies() {
        let mut b = Book::default();
        let seq = b.allocate(1, Some("key"), "a").unwrap();
        b.cancel(seq);
        assert_eq!(b.status("key"), None);
        let retry = b.allocate(1, Some("key"), "b").unwrap();
        let error = |id| json!({"@type":"error","@extra":{"op":"send","seq":id,"chat":1}});
        b.update(&error(seq));
        assert_eq!(b.status("key"), Some("queued"));
        assert_eq!(b.update(&error(retry)), None);
        assert_eq!(b.status("key"), Some("failed"));
        assert!(b.allocate(1, Some("key"), "c").is_err());
        let manual = b.allocate(1, None, "local").unwrap();
        b.update(&error(manual));
        assert_eq!(b.take_failures()[0].text, "local");
        assert_eq!(b.update(&error(manual)), None);
    }

    #[test]
    fn ordinary_manual_failure_and_immediate_success() {
        let mut b = Book::default();
        let manual = b.allocate(2, None, "test").unwrap();
        b.update(&pending(manual, 2, 1));
        b.update(&event(2, 1, false));
        assert_eq!(b.take_failures()[0].text, "test");
        let seq = b.allocate(2, Some("done"), "a").unwrap();
        let mut reply = pending(seq, 2, 4);
        reply["sending_state"] = Value::Null;
        b.update(&reply);
        assert_eq!(b.status("done"), Some("sent"));
    }

    #[test]
    fn deletion_is_failure_only_for_matching_temporary_ids_outside_cache() {
        let mut b = Book::default();
        let delete = |cache| {
            json!({"@type":"updateDeleteMessages","chat_id":5,
                                    "message_ids":[3,2,1,1,17],"from_cache":cache})
        };
        let first = b.allocate(5, None, "one").unwrap();
        let keyed = b.allocate(5, Some("k"), "not a draft").unwrap();
        let last = b.allocate(5, None, "two").unwrap();
        let other = b.allocate(6, Some("other"), "x").unwrap();
        b.update(&pending(first, 5, 1));
        b.update(&pending(keyed, 5, 2));
        b.update(&pending(last, 5, 3));
        b.update(&pending(other, 6, 2));
        assert_eq!(b.update(&delete(true)), None);
        assert_eq!(b.status("k"), Some("pending"));
        b.update(&delete(false));
        assert_eq!(
            b.take_failures()
                .into_iter()
                .map(|f| f.text)
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(b.update(&delete(false)), None);
        assert_eq!(b.status("k"), Some("failed"));
        assert_eq!(b.status("other"), Some("pending"));
        assert_eq!(b.active.len(), 1);
    }

    #[test]
    fn early_deletion_can_only_match_a_preexisting_queued_send() {
        let mut b = Book::default();
        let seq = b.allocate(7, Some("a"), "x").unwrap();
        b.update(&json!({"@type":"updateDeleteMessages","chat_id":7,"message_ids":[11,12]}));
        let later = b.allocate(7, Some("b"), "y").unwrap();
        b.update(&pending(later, 7, 12));
        b.update(&pending(seq, 7, 11));
        assert_eq!(b.status("a"), Some("failed"));
        assert_eq!(b.status("b"), Some("pending"));
        assert!(b.early.is_empty());
    }
}
#[test]fn remote_media_and_exact_destination_survive_immediate_failure(){
    let mut book=Book::default();let seq=book.allocate(-1,None,"").unwrap();book.format(seq,serde_json::json!({"_hadal_remote":{"kind":"sticker","content":{"@type":"inputMessageSticker"}}}));let t=serde_json::json!({"@type":"messageTopicForum","forum_topic_id":7});
    book.destination(seq,-1,0,&t);book.reply(seq,5);let saved=book.checkpoint().unwrap();assert_eq!(saved["rows"][0]["topic"],7);assert_eq!(saved["rows"][0]["format"]["_hadal_send_route"]["target"],t);
    book.update(&serde_json::json!({"@type":"error","@extra":{"op":"send","seq":seq,"chat":-1}}));let failed=book.take_failures();assert_eq!(failed.len(),1);assert_eq!(failed[0].topic,7);assert_eq!(failed[0].reply,Some(5));assert_eq!(failed[0].format["_hadal_remote"]["kind"],"sticker");
}
#[test]fn remote_media_late_failure_retains_original_typed_payload(){
    let mut book=Book::default();let seq=book.allocate(2,None,"").unwrap();
    let payload=serde_json::json!({"kind":"inline","bot":123,"name":"somebot","query":"synthetic","query_id":"456","result":"x"});
    book.format(seq,serde_json::json!({"_hadal_remote":payload}));book.destination(seq,2,0,&Value::Null);
    book.update(&serde_json::json!({"@type":"message","id":88,"chat_id":2,"sending_state":{"@type":"messageSendingStatePending"},"@extra":{"op":"send","seq":seq,"chat":2}}));
    book.update(&serde_json::json!({"@type":"updateMessageSendFailed","old_message_id":88,"message":{"id":89,"chat_id":2}}));
    let failed=book.take_failures();assert_eq!(failed.len(),1);assert_eq!(failed[0].format["_hadal_remote"],payload);
}
