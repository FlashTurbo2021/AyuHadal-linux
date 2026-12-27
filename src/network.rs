//! One TDLib instance and one bounded inbox per active profile.
use crate::{
    config,
    profiles::{self, Profile},
    td,
};
use serde_json::{json, Value};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

pub use crate::conference_crypto::{CryptoMailbox,CryptoCall};
use crate::conference_crypto::CryptoWorker;

pub const NEW: u32 = 0x8000 + 124;
pub const PROMPT: u32 = NEW + 1;
type ReaderCleanup=std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<u64,i64>>>;
fn reader_confirm(cleanup:&ReaderCleanup,v:&Value){
    if v["@extra"]["op"]=="reader_media_delete"&&v["@type"]=="ok"{
        if let Some(token)=v["@extra"]["token"].as_u64(){cleanup.lock().unwrap_or_else(|e|e.into_inner()).remove(&token);}
    }
}
fn reader_cleanup_close(cleanup:&ReaderCleanup,p:&Profile,client:&td::Client){
    for _ in 0..2{
        let pending=cleanup.lock().unwrap_or_else(|e|e.into_inner()).clone();if pending.is_empty(){return}
        for (token,id) in pending{
            client.send(&json!({"@type":"cancelDownloadFile","file_id":id,"only_if_pending":false,"@extra":{"op":"reader_media_cancel","token":token}}));
            client.send(&json!({"@type":"deleteFile","file_id":id,"@extra":{"op":"reader_media_delete","token":token}}));
        }
        let until=Instant::now()+Duration::from_secs(2);
        while Instant::now()<until&&!cleanup.lock().unwrap_or_else(|e|e.into_inner()).is_empty(){
            if let Some(mut v)=client.receive(0.10){reader_confirm(cleanup,&v);config::clear_value(&mut v);}
        }
    }
    if !cleanup.lock().unwrap_or_else(|e|e.into_inner()).is_empty(){let _=profiles::reader_cleanup_notice(p,Some(true));}
}
/// Retain the predecessor even when OS thread creation fails. Moving its
/// JoinHandle directly into a rejected spawn closure would detach it and let
/// the next login start a second concurrent TDLib instance.
fn spawn_serialized(
 previous:&std::cell::RefCell<Option<JoinHandle<()>>>,
 work:impl FnOnce()+Send+'static,
 spawn:impl FnOnce(Box<dyn FnOnce()+Send>)->std::io::Result<JoinHandle<()>>,
)->std::io::Result<JoinHandle<()>>{
 let pending=std::sync::Arc::new(std::sync::Mutex::new(previous.take()));let own=pending.clone();
 let result=spawn(Box::new(move||{
  let old=own.lock().unwrap_or_else(|e|e.into_inner()).take();
  if let Some(old)=old{let _=old.join();}
  work();
 }));
 if result.is_err(){previous.replace(pending.lock().unwrap_or_else(|e|e.into_inner()).take());}
 result
}
fn publish_frontend(hwnd:isize,events:&SyncSender<Value>,wake:&crate::wake_data::Wake,value:Value)->bool{
    if let Err(e)=events.send(value){let mut unsent=e.0;config::clear_value(&mut unsent);return false;}
    if wake.arm(){unsafe{if PostMessageW(hwnd as _,NEW,0,0)==0{wake.disarm();return false;}}}true
}
pub struct Session {
    pub profile: Profile,
    sender: SyncSender<Value>,
    crypto: CryptoMailbox,
    pub receiver: Receiver<Value>,
    pub(crate) wake:std::sync::Arc<crate::wake_data::Wake>,
    staged:std::cell::RefCell<Option<Value>>,
    thread: JoinHandle<()>,
    reader_cleanup:ReaderCleanup,
    retirement:std::sync::Arc<std::sync::Mutex<Option<crate::receipts::Book>>>,
}
impl Session {
    pub fn spawn(
        hwnd: isize,
        p: Profile,
        previous: &std::cell::RefCell<Option<JoinHandle<()>>>,
    ) -> Result<Self, String> {
        let (sender, commands) = mpsc::sync_channel::<Value>(128);
        let (events, receiver) = mpsc::sync_channel::<Value>(512);
        let wake=std::sync::Arc::new(crate::wake_data::Wake::default());let producer_wake=wake.clone();
        let (crypto, crypto_worker) = crate::conference_crypto::channel();
        let profile = p.clone();
        let retirement=std::sync::Arc::new(std::sync::Mutex::new(None));
        let keep=retirement.clone();
        let reader_cleanup=ReaderCleanup::default();let reader_worker=reader_cleanup.clone();
        let thread = spawn_serialized(previous,move || {
                let report = |value: Value| -> bool {publish_frontend(hwnd,&events,&producer_wake,value)};
                if let Err(e) = connect(&p, commands, crypto_worker, &reader_worker, &report) {
                    report(json!({"@type":"localError","text":e}));
                }
                if !reader_worker.lock().unwrap_or_else(|e|e.into_inner()).is_empty(){let _=profiles::reader_cleanup_notice(&p,Some(true));}
                // Last worker-owned Arc outlives all TDLib input reads.
                drop(keep);
            },|work|thread::Builder::new().name("hadal-td".into()).spawn(work))
            .map_err(|_| "Не удалось запустить поток Telegram.")?;
        Ok(Self {
            profile,
            sender,
            crypto,
            receiver,wake,staged:std::cell::RefCell::new(None),
            thread,
            reader_cleanup,retirement,
        })
    }
    pub fn next_event(&self)->Option<Value>{self.staged.borrow_mut().take().or_else(||self.receiver.try_recv().ok())}
    pub unsafe fn finish_drain(&self,hwnd:windows_sys::Win32::Foundation::HWND,exhausted:bool){if exhausted{if PostMessageW(hwnd,NEW,0,0)==0{self.wake.disarm();}return}
        self.wake.disarm();if let Ok(item)=self.receiver.try_recv(){self.staged.replace(Some(item));if self.wake.arm()&&PostMessageW(hwnd,NEW,0,0)==0{self.wake.disarm();}}
    }
    pub fn send(&self, v: Value) -> bool {
        match self.sender.try_send(v){
            Ok(())=>true,
            Err(e)=>{
                let mut v=match e{mpsc::TrySendError::Full(v)|mpsc::TrySendError::Disconnected(v)=>v};
                if config::private_request(&v){config::clear_value(&mut v);}
                false
            }
        }
    }
    pub(crate) fn keep_reader_cleanup(&self,token:u64,id:i64){self.reader_cleanup.lock().unwrap_or_else(|e|e.into_inner()).insert(token,id);}
    pub fn crypto_mailbox(&self) -> CryptoMailbox { self.crypto.clone() }
    pub fn retire(self) -> JoinHandle<()> {
        self.crypto.close();
        drop(self.receiver);
        drop(self.sender);
        self.thread
    }
    /// TDLib can still be reading local input files after the UI disconnects.
    /// Keep the exact Book leases/snapshots until the real session thread ends.
    pub fn retire_with_uploads(self,book:crate::receipts::Book)->JoinHandle<()>{
        *self.retirement.lock().unwrap_or_else(|e|e.into_inner())=Some(book);
        self.retire()
    }
}

/// On profile retirement the UI may have queued createCall just before the
/// server allocates its ID. Track only requests initiated by this UI/session;
/// don't discard incoming calls or calls originating on any other device.
#[derive(Default)]
struct CallCleanup { pending_peer:Option<i64>, ids:std::collections::BTreeSet<i32>, rooms:std::collections::BTreeSet<i32>, pending_rooms:std::collections::BTreeSet<i32>,pending_conferences:std::collections::BTreeSet<u64>,stories:std::collections::BTreeSet<(i64,i64)> }
impl CallCleanup {
    fn before(&mut self,v:&Value){
        if matches!(v["@type"].as_str(),Some("openStory"|"closeStory")){if let (Some(chat),Some(id))=(crate::calls_data::id(&v["story_poster_chat_id"]),crate::calls_data::id(&v["story_id"])){if v["@type"]=="openStory"&&v["@extra"]["op"]=="room_story_open"{self.stories.insert((chat,id));}else if v["@type"]=="closeStory"{self.stories.remove(&(chat,id));}}}
        if v["@extra"]["op"]=="room_call"&&matches!(v["@extra"]["action"].as_str(),Some("conference_create"|"conference_join"))&&matches!(v["@type"].as_str(),Some("createGroupCall"|"joinGroupCall"))&&v["join_parameters"].is_object(){if let Some(token)=v["@extra"]["token"].as_u64().filter(|n|*n!=0){self.pending_conferences.insert(token);}return;}
        if v["@extra"]["op"]=="room_call"&&matches!(v["@type"].as_str(),Some("joinVideoChat"|"joinLiveStory")){if let Some(id)=crate::calls_data::call_id(&v["group_call_id"]){self.pending_rooms.insert(id);}return;}
        if v["@extra"]["op"]!="voice_call"{return}
        match v["@type"].as_str(){
            Some("createCall")=>self.pending_peer=crate::calls_data::id(&v["user_id"]),
            Some("acceptCall")=>{if let Some(id)=crate::calls_data::call_id(&v["call_id"]){self.ids.insert(id);}},
            _=>{}
        }
    }
    fn observed(&mut self,v:&Value){
        if v["@extra"]["op"]=="voice_call"&&v["@extra"]["action"]=="create"{
            if v["@type"]=="callId"{if let Some(id)=crate::calls_data::call_id(&v["id"]){self.ids.insert(id);}}
            if matches!(v["@type"].as_str(),Some("callId"|"error")){self.pending_peer=None;}
        }
        if v["@extra"]["op"]=="room_call"&&matches!(v["@extra"]["action"].as_str(),Some("conference_create"|"conference_join"))&&matches!(v["@type"].as_str(),Some("groupCallInfo"|"error")){if let Some(token)=v["@extra"]["token"].as_u64(){if self.pending_conferences.remove(&token)&&v["@type"]=="groupCallInfo"{if let Some(id)=crate::calls_data::call_id(&v["group_call_id"]){self.rooms.insert(id);}}}}
        if v["@extra"]["op"]=="room_call"{if let Some(id)=crate::calls_data::call_id(&v["@extra"]["group"]){if v["@extra"]["action"]=="join"&&matches!(v["@type"].as_str(),Some("text"|"error")){self.pending_rooms.remove(&id);if v["@type"]=="text"{self.rooms.insert(id);}}if matches!(v["@extra"]["action"].as_str(),Some("discard"|"conference_end"))&&(v["@type"]=="ok"||v["@type"]=="error"&&v["message"].as_str().is_some_and(|m|matches!(m,"GROUPCALL_JOIN_MISSING"|"GROUPCALL_INVALID"|"GROUPCALL_FORBIDDEN"))){self.rooms.remove(&id);}}}
        if v["@type"]=="updateGroupCall"&&v["group_call"]["is_active"]==false{if let Some(id)=crate::calls_data::call_id(&v["group_call"]["id"]){self.rooms.remove(&id);}}
        if v["@type"]=="updateCall"{
            let c=&v["call"];let Some(id)=crate::calls_data::call_id(&c["id"])else{return};
            let state=c["state"]["@type"].as_str().unwrap_or("");
            if c["is_outgoing"]==true&&self.pending_peer.is_some()&&crate::calls_data::id(&c["user_id"])==self.pending_peer{self.ids.insert(id);}
            if matches!(state,"callStateDiscarded"|"callStateError"){self.ids.remove(&id);}
        }
    }
    fn close(&mut self,client:&td::Client){
        // Bounded wait for a late createCall ID; never keep a media worker alive.
        let at=Instant::now();while (self.pending_peer.is_some()||!self.pending_rooms.is_empty()||!self.pending_conferences.is_empty())&&at.elapsed()<Duration::from_secs(3){if let Some(mut v)=client.receive(0.10){self.observed(&v);config::clear_value(&mut v);}}
        for id in self.ids.iter(){client.send(&json!({"@type":"discardCall","call_id":id,"is_disconnected":true,"invite_link":"","duration":0,"is_video":false,"connection_id":"0","@extra":"voice_cleanup"}));}
        for id in self.rooms.union(&self.pending_rooms){client.send(&json!({"@type":"leaveGroupCall","group_call_id":id,"@extra":"voice_cleanup"}));}
        for (chat,id) in self.stories.iter(){client.send(&json!({"@type":"closeStory","story_poster_chat_id":chat,"story_id":id,"@extra":"voice_cleanup"}));}
        let at=Instant::now();let mut remaining=self.ids.len()+self.rooms.union(&self.pending_rooms).count()+self.stories.len();while remaining>0&&at.elapsed()<Duration::from_millis(1500){if let Some(mut v)=client.receive(0.10){if v["@extra"]=="voice_cleanup"{remaining=remaining.saturating_sub(1);}config::clear_value(&mut v);}}
    }
}

/// Ledger contains only message identifiers of shares initiated by this
/// profile, never coordinates. It is DPAPI-protected and bound to actual
/// Telegram user ID. Stop on proper shutdown and after an interrupted restart.
#[derive(Default)]
struct LiveCleanup{
    tracker:crate::live_location_data::Cleanup,me:i64,orphans:std::collections::BTreeSet<(i64,i64)>,orphan_pending:std::collections::BTreeSet<(i64,i64)>,saved:Value,
}
impl LiveCleanup{
    fn before(&mut self,v:&Value){self.tracker.before(v,crate::date_ui::now());}
    fn persist(&mut self,p:&Profile){
        if self.me==0||p.bot{return}
        self.tracker.prune(crate::date_ui::now());
        let finals=self.tracker.finals(crate::date_ui::now());let pending=self.tracker.temporary(crate::date_ui::now());
        self.orphans.retain(|k|finals.contains(k)||pending.contains(k));self.orphan_pending.retain(|k|pending.contains(k));
        let v=json!({"me":self.me,"messages":self.tracker.values()});
        if self.saved!=v&&profiles::live_cleanup(p,Some(&v)).is_ok(){self.saved=v;}
    }
    fn verify_orphans(&self,client:&td::Client){
        for (chat,id) in self.orphans.iter().chain(self.orphan_pending.iter()){
            client.send(&json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"live_cleanup_verify","chat":chat,"id":id}}));
        }
    }
    fn observed(&mut self,p:&Profile,client:&td::Client,v:&Value){
        use crate::live_location_data as data;
        let typ=v["@type"].as_str().unwrap_or_default();
        if !p.bot&&typ=="user"&&v["@extra"]=="me"&&self.me==0{
            self.me=data::number(&v["id"]);
            if self.me>0{
                if let Ok(saved)=profiles::live_cleanup(p,None){
                    if data::number(&saved["me"])==self.me{
                        self.tracker.restore(&saved["messages"],crate::date_ui::now());
                        self.orphans.extend(self.tracker.finals(crate::date_ui::now()));self.orphan_pending.extend(self.tracker.temporary(crate::date_ui::now()));self.saved=saved;
                        self.verify_orphans(client);
                    }
                }
            }
        }
        if typ=="updateConnectionState"&&v["state"]["@type"]=="connectionStateReady"{self.verify_orphans(client);}
        let ex=&v["@extra"];let key=(data::number(&ex["chat"]),data::number(&ex["id"]));
        if ex["op"]=="live_cleanup_verify"&&(self.orphans.contains(&key)||self.orphan_pending.contains(&key)){
            if typ=="message"&&data::message_key(v)==Some(key){
                if v["sending_state"]["@type"]=="messageSendingStatePending"&&self.orphan_pending.contains(&key){
                    client.send(&data::cancel_pending(key.0,key.1,0));
                }else if data::number(&v["content"]["expires_in"])>0{client.send(&data::edit(key.0,key.1,None,"live_cleanup",0));}
                else{self.orphans.remove(&key);self.orphan_pending.remove(&key);self.tracker.remove(key);}
            }else if !self.orphan_pending.contains(&key)&&(typ=="message"||(typ=="error"&&matches!(v["code"].as_i64(),Some(400|403|404)))){
                self.orphans.remove(&key);self.tracker.remove(key);
            }
        }
        if matches!(typ,"updateMessageSendSucceeded"|"updateMessageSendFailed"){
            let m=&v["message"];let old=(data::number(&m["chat_id"]),data::number(&v["old_message_id"]));
            if self.orphan_pending.remove(&old)&&typ=="updateMessageSendSucceeded"{
                if let Some(key)=data::message_key(m){self.orphans.insert(key);client.send(&data::edit(key.0,key.1,None,"live_cleanup",0));}
            }
        }
        self.tracker.observe(v);
        if ex["op"]=="live_cleanup"&&typ=="message"&&data::stopped_message(v,key){self.orphans.remove(&key);self.orphan_pending.remove(&key);}
        self.persist(p);
    }
    fn close(&mut self,p:&Profile,client:&td::Client){
        for (chat,id) in self.tracker.temporary(crate::date_ui::now()){client.send(&crate::live_location_data::cancel_pending(chat,id,0));}
        let at=Instant::now();
        while self.tracker.pending()&&at.elapsed()<Duration::from_secs(3){
            if let Some(mut v)=client.receive(0.10){self.observed(p,client,&v);config::clear_value(&mut v);}
        }
        for (chat,id) in self.tracker.finals(crate::date_ui::now()){client.send(&crate::live_location_data::edit(chat,id,None,"live_cleanup",0));}
        let at=Instant::now();
        while !self.tracker.finals(crate::date_ui::now()).is_empty()&&at.elapsed()<Duration::from_secs(3){
            if let Some(mut v)=client.receive(0.10){self.observed(p,client,&v);config::clear_value(&mut v);}
        }
        self.persist(p);
    }
}

/// Ramp down an entirely idle receive loop, but keep the first
/// response after a request and conference crypto on the low-latency path.
#[derive(Default)]
struct IdleReceive{misses:u8}
impl IdleReceive{
    fn reset(&mut self){self.misses=0;}
    fn delay(&mut self)->Duration{self.misses=self.misses.saturating_add(1);Duration::from_millis(if self.misses<=8{25}else{50})}
}
#[test]fn idle_receive_backoff_is_bounded_and_resets(){
    let mut idle=IdleReceive::default();for _ in 0..8{assert_eq!(idle.delay(),Duration::from_millis(25));}
    for _ in 0..1000{assert_eq!(idle.delay(),Duration::from_millis(50));}
    idle.reset();assert_eq!(idle.delay(),Duration::from_millis(25));
}
fn connect(
    p: &Profile,
    commands: Receiver<Value>,
    mut crypto: CryptoWorker,
    reader_cleanup:&ReaderCleanup,
    report: &dyn Fn(Value) -> bool,
) -> Result<(), String> {
    let path = std::env::current_exe()
        .map_err(|_| "Путь к приложению недоступен.")?
        .with_file_name("tdjson.dll");
    let lease=crate::background_notice::db_lease(&p.id);
    let _database_guard=lease.lock().unwrap_or_else(|e|e.into_inner());
    let dirs = profiles::directories(p)?;
    let client = td::Client::open(&path)?;
    client.send(&json!({"@type":"getAuthorizationState"}));
    let mut initialized = false;
    let mut closed = false;
    let mut logged_out=false;
    let mut call_cleanup=CallCleanup::default();
    let mut live_cleanup=LiveCleanup::default();
    let mut idle=IdleReceive::default();
    let result = (|| -> Result<(), String> {
        loop {
            crypto.drain(|v|client.send(v));
            for _ in 0..24 {
                match commands.try_recv() {
                    Ok(v) => {
                        idle.reset();call_cleanup.before(&v);live_cleanup.before(&v);
                        if config::private_request(&v) {
                            config::send_private(&client, v);
                        } else {
                            client.send(&v);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            }
            // Frame crypto is performed by TDLib and routed directly to the media callback.
            // Avoid 100 ms idle polling during an active conference.
            let Some(mut v)=client.receive(if crypto.active(){0.002}else{0.0})else{
                if !crypto.active(){match commands.recv_timeout(idle.delay()){
                    Ok(v)=>{idle.reset();call_cleanup.before(&v);live_cleanup.before(&v);if config::private_request(&v){config::send_private(&client,v)}else{client.send(&v)}},
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected)=>return Ok(()),Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>{}
                }}continue
            };
            idle.reset();if crypto.route(&mut v){continue;}
            reader_confirm(reader_cleanup,&v);
            call_cleanup.observed(&v);live_cleanup.observed(p,&client,&v);
            let ty = v["@type"].as_str().unwrap_or("");
            let auth = if ty == "updateAuthorizationState" {
                v["authorization_state"]["@type"].as_str().unwrap_or("")
            } else {
                ty
            };
            if auth == "authorizationStateWaitTdlibParameters" {
                if !initialized {
                    config::init(&client, dirs.clone(), profiles::database_key(p)?, true)?;
                    initialized = true;
                }
                continue;
            }
            if auth=="authorizationStateLoggingOut"{logged_out=true;}
            if auth == "authorizationStateClosed" {
                closed = true;
                report(json!({"@type":"closed","logged_out":logged_out}));
                return Ok(());
            }
            if v["@extra"] == "init" && ty == "error" {
                return Err(
                    "Не удалось открыть базу TDLib. Проверь ключ профиля и вторую копию программы."
                        .into(),
                );
            }
            if !dispatch_frontend(v,report){return Ok(())}
        }
    })();
    drop(crypto);
    if !closed {
        reader_cleanup_close(reader_cleanup,p,&client);
        live_cleanup.close(p,&client);
        call_cleanup.close(&client);
        client.send(&json!({"@type":"close"}));
        let end = Instant::now();
        while end.elapsed() < Duration::from_secs(8) {
            if let Some(v) = client.receive(0.15) {
                if v["authorization_state"]["@type"] == "authorizationStateClosed" {
                    break;
                }
            }
        }
    }
    result
}

/// The exact TDLib-to-UI allowlist used by the real worker and the replay
/// fixture. Unsolicited raw responses are not forwarded unless explicitly
/// requested with @extra; updates retain their server identity.
fn frontend_event(v:&Value)->bool{
    let ty=v["@type"].as_str().unwrap_or("");
    if v["@extra"]["op"]=="notice_metadata"{return ty=="error"||crate::notice_data::metadata_reply_matches(v)}
    is_marked_update(ty) || crate::secret_data::content_open_update(ty) || !v["@extra"].is_null()
                || matches!(
                    ty,
                    "updateAuthorizationState"
                        | "updateOption"
                        | "updateMessageEphemeralContent"
                        | "updateConnectionState"
                        | "updateSecretChat"
                        | "updateNewChat"
                        | "updateChatPhoto"
                        | "updateChatEmojiStatus"
                        | "updateChatAccentColors"
                        | "updateFile"
                        | "updateMessageEdited"
                        | "updatePoll"
                        | "updateChatReplyMarkup"
                        | "updateMessageIsPinned"
                        | "updateMessageInteractionInfo"
                        | "updateChatUnreadMentionCount"
                        | "updateChatUnreadReactionCount"
                        | "updateMessageMentionRead"
                        | "updateMessageUnreadReactions"
                        | "updateNewMessage"
                        | "updateChatTitle"
                        | "updateChatPosition"
                        | "updateChatAddedToList"
                        | "updateChatRemovedFromList"
                        | "updateChatFolders"
                        | "updateChatMessageSender"
                        | "updateSavedMessagesTopic"
                        | "updateChatViewAsTopics"
                        | "updateForumTopic"
                        | "updateForumTopicInfo"
                        | "updateChatLastMessage"
                        | "updateChatReadInbox"
                        | "updateChatReadOutbox"
                        | "updateNotificationGroup"
                        | "updateNotification"
                        | "updateActiveNotifications"
                        | "updateChatNotificationSettings"
                        | "updateScopeNotificationSettings"
                        | "updateUnreadMessageCount"
                        | "updateUnreadChatCount"
                        | "updateUserFullInfo"
                        | "updateActiveEmojiReactions"
                        | "updateDefaultReactionType"
                        | "updateSavedNotificationSounds"
                        | "updateUserPrivacySettingRules"
                        | "updateWebAppMessageSent"
                        | "updateAttachmentMenuBots"
                        | "updateChatIsMarkedAsUnread"
                        | "updateChatPermissions"
                        | "updateSupergroup"
                        | "updateSupergroupFullInfo"
                        | "updateBasicGroup"
                        | "updateUser"
                        | "updateUserStatus"
                        | "updateChatAction"
                        | "updateCall"
                        | "updateNewCallSignalingData"
                        | "updateGroupCall"
                        | "updateGroupCallParticipant"
                        | "updateGroupCallParticipants"
                        | "updateGroupCallVerificationState"
                        | "updateChatVideoChat"
                        | "updateStory"
                        | "updateStoryDeleted"
                        | "updateChatActiveStories"
                        | "updateChatHasProtectedContent"
                        | "updateChatMessageAutoDeleteTime"
                        | "updateMessageSendFailed"
                        | "updateMessageSendSucceeded"
                        | "updateMessageContent"
                        | "updateDeleteMessages"
                        | "updateChatDraftMessage"
                        | "updateChatBlockList"
                        | "updateInstalledStickerSets"
                        | "updateRecentStickers"
                        | "updateFavoriteStickers"
                        | "updateSavedAnimations"
                        | "updateSpeechRecognitionTrial"
                        | "updateActiveLiveLocationMessages"
                        | "updateTrendingStickerSets"
                )
}
fn dispatch_frontend(mut v:Value,report:&dyn Fn(Value)->bool)->bool{
    if frontend_event(&v){report(v)}else{config::clear_value(&mut v);true}
}

pub fn text_request(id: i64, text: &str, request: u64) -> Value {
    json!({"@type":"sendMessage","chat_id":id,"@extra":{"op":"send","seq":request,"chat":id},
        "input_message_content":{"@type":"inputMessageText",
            "text":{"@type":"formattedText","text":text,"entities":[]},
            "link_preview_options":{"@type":"linkPreviewOptions","is_disabled":true},"clear_draft":false},
        "options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0}})
}
pub fn history(id: i64, from: i64) -> Value {
    json!({"@type":"getChatHistory","chat_id":id,"from_message_id":from,"offset":0,"limit":45,
           "only_local":false,"@extra":{"op":"history","chat":id,"from":from}})
}
pub fn auth(kind: &str, mut text: String) -> Option<Value> {
    let mut v = match kind {
        "phone" => json!({"@type":"setAuthenticationPhoneNumber","phone_number":text.trim()}),
        "bot" => json!({"@type":"checkAuthenticationBotToken","token":text.trim()}),
        "code" => json!({"@type":"checkAuthenticationCode","code":text.trim()}),
        "password" => json!({"@type":"checkAuthenticationPassword","password":text}),
        "email" => json!({"@type":"setAuthenticationEmailAddress","email_address":text.trim()}),
        "emailcode" => {
            json!({"@type":"checkAuthenticationEmailCode","code":{"@type":"emailAddressAuthenticationCode","code":text.trim()}})
        }
        _ => {
            config::wipe(&mut text);
            return None;
        }
    };
    config::wipe(&mut text);
    v["@extra"] = json!("auth");
    Some(v)
}
/// Both ends are owned by the test. No TDLib worker, files, or authentication.
#[cfg(test)]
pub(crate) fn memory_session() -> (Session, Receiver<Value>, SyncSender<Value>) {
    let (sender, commands) = mpsc::sync_channel(8);
    let (events, receiver) = mpsc::sync_channel(8);
    let (crypto, _) = crate::conference_crypto::channel();
    let session = Session {
        profile: Profile {
            id: "synthetic".into(),
            name: "Тест".into(),
            bot: false,
        },
        sender,
        crypto,
        receiver,wake:std::sync::Arc::new(crate::wake_data::Wake::default()),staged:std::cell::RefCell::new(None),
        thread: thread::spawn(|| {}),
        reader_cleanup:ReaderCleanup::default(),
        retirement:std::sync::Arc::new(std::sync::Mutex::new(None)),
    };
    (session, commands, events)
}

#[cfg(test)]
pub(crate) struct Replay{input:SyncSender<(Value,mpsc::SyncSender<bool>)>}
#[cfg(test)]
impl Replay{
    /// Ack means this value passed the real producer's dispatch step (not
    /// that it was forwarded or applied). The fixture observes UI results.
    pub fn push(&self,value:Value){
        let(tx,rx)=mpsc::sync_channel(1);self.input.send((value,tx)).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap(),"synthetic producer disconnected");
    }
}
#[cfg(test)]
pub(crate) fn replay_session(hwnd:isize,profile:Profile)->(Session,Receiver<Value>,Replay){
    let(sender,commands)=mpsc::sync_channel(128);let(events,receiver)=mpsc::sync_channel(512);
    let(input,source)=mpsc::sync_channel::<(Value,mpsc::SyncSender<bool>)>(16);
    let wake=std::sync::Arc::new(crate::wake_data::Wake::default());let producer=wake.clone();let(crypto,_)=crate::conference_crypto::channel();
    let thread=thread::Builder::new().name("hadal-synthetic-td-replay".into()).spawn(move||{
        let report=|v:Value|publish_frontend(hwnd,&events,&producer,v);
        while let Ok((v,ack))=source.recv(){let ok=dispatch_frontend(v,&report);let _=ack.send(ok);if !ok{break}}
    }).unwrap();
    (Session{profile,sender,crypto,receiver,wake,staged:std::cell::RefCell::new(None),thread,
        reader_cleanup:ReaderCleanup::default(),retirement:std::sync::Arc::new(std::sync::Mutex::new(None))},commands,Replay{input})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]fn failed_worker_spawn_does_not_detach_previous_session(){
        let(release,wait)=mpsc::sync_channel::<()>(1);
        let previous=std::cell::RefCell::new(Some(thread::spawn(move||{let _=wait.recv();})));
        let failure=spawn_serialized(&previous,||panic!("rejected worker ran"),|_|Err(std::io::Error::other("injected spawn failure")));
        assert!(failure.is_err());assert!(previous.borrow().is_some());
        let(started,observed)=mpsc::sync_channel(1);
        let next=spawn_serialized(&previous,move||{let _=started.send(());},|work|thread::Builder::new().spawn(work)).unwrap();
        let early=observed.recv_timeout(Duration::from_millis(50));
        release.send(()).unwrap();
        assert!(early.is_err());observed.recv_timeout(Duration::from_secs(2)).unwrap();next.join().unwrap();
    }
    #[test]fn reader_cleanup_ack_is_session_local_even_when_file_ids_match(){
        let old=ReaderCleanup::default();let new=ReaderCleanup::default();
        old.lock().unwrap().insert(10,45);new.lock().unwrap().insert(10,45);
        reader_confirm(&old,&json!({"@type":"ok","@extra":{"op":"reader_media_delete","token":10}}));
        assert!(old.lock().unwrap().is_empty());assert_eq!(new.lock().unwrap().get(&10),Some(&45));
    }
    #[test]fn protected_reader_cleanup_survives_retirement_until_exact_ack(){
        let pending=ReaderCleanup::default();pending.lock().unwrap().insert(10,45);pending.lock().unwrap().insert(11,46);
        let worker=pending.clone();drop(pending);
        reader_confirm(&worker,&json!({"@type":"error","@extra":{"op":"reader_media_delete","token":10}}));
        reader_confirm(&worker,&json!({"@type":"ok","@extra":{"op":"reader_media_cancel","token":10}}));
        reader_confirm(&worker,&json!({"@type":"ok","@extra":{"op":"reader_media_delete","token":999}}));
        assert_eq!(worker.lock().unwrap().len(),2);
        reader_confirm(&worker,&json!({"@type":"ok","@extra":{"op":"reader_media_delete","token":10}}));
        assert_eq!(worker.lock().unwrap().get(&11),Some(&46));assert!(!worker.lock().unwrap().contains_key(&10));
    }
    #[test]
    fn conference_retirement_tracks_only_our_join_and_actual_server_id() {
        let mut c = CallCleanup::default();
        c.before(&json!({"@type":"createGroupCall","join_parameters":{"@type":"groupCallJoinParameters"},"@extra":{"op":"room_call","action":"conference_create","token":7}}));
        assert!(c.pending_conferences.contains(&7));
        c.observed(&json!({"@type":"groupCallInfo","group_call_id":93,"@extra":{"op":"room_call","action":"conference_create","token":8}}));
        assert!(c.rooms.is_empty());
        c.observed(&json!({"@type":"groupCallInfo","group_call_id":42,"@extra":{"op":"room_call","action":"conference_create","token":7}}));
        assert!(c.pending_conferences.is_empty()); assert!(c.rooms.contains(&42));
        c.observed(&json!({"@type":"ok","@extra":{"op":"room_call","action":"discard","group":42}}));
        assert!(c.rooms.is_empty());
    }
    #[test]
    fn safe_sends() {
        let q = text_request(-3, "hello", 7);
        assert_eq!(q["chat_id"], -3);
        assert_eq!(q["options"]["paid_message_star_count"], 0);
        assert_eq!(q["input_message_content"]["text"]["text"], "hello");
        assert_eq!(history(3, 0)["only_local"], false);
        assert_eq!(
            auth("bot", "sample".into()).unwrap()["@type"],
            "checkAuthenticationBotToken"
        );
        assert_eq!(auth("password", " pw ".into()).unwrap()["password"], " pw ");
    }
}

fn is_marked_update(ty:&str)->bool{ty=="updateChatIsMarkedAsUnread"}
#[test]fn server_mark_update_forwarded_without_extra(){assert!(is_marked_update("updateChatIsMarkedAsUnread"));assert!(!is_marked_update("updateChatReadInbox"));}

#[test]
fn notification_contract_forwards_all_required_updates_and_only_tagged_replies(){
    for ty in ["updateNotificationGroup","updateNotification","updateActiveNotifications","updateChatNotificationSettings","updateScopeNotificationSettings","updateUnreadMessageCount","updateUnreadChatCount","updateChatReadInbox","updateForumTopic","updateMessageContent","updateMessageEdited","updateDeleteMessages","updateChatHasProtectedContent","updateChatMessageAutoDeleteTime","updateSupergroup","updateBasicGroup","updateNewChat","updateChatEmojiStatus"]{
        assert!(frontend_event(&json!({"@type":ty})),"notification update missing from worker contract: {ty}");
    }
    for ty in ["chat","supergroup","basicGroup","forumTopic","scopeNotificationSettings","error"]{
        assert!(!frontend_event(&json!({"@type":ty})));
    }
    for (ty,request,idfield) in [("chat","getChat","chat"),("supergroup","getSupergroup","supergroup"),("basicGroup","getBasicGroup","basic_group")]{
        let mut v=json!({"@type":ty,"id":9,"@extra":{"op":"notice_metadata","request":request}});v["@extra"][idfield]=json!(9);
        assert!(frontend_event(&v));v["id"]=json!(10);assert!(!frontend_event(&v));
    }
    let mut v=json!({"@type":"forumTopic","info":{"chat_id":9,"forum_topic_id":21},"@extra":{"op":"notice_metadata","request":"getForumTopic","chat":9,"topic":21}});
    assert!(frontend_event(&v));v["info"]["forum_topic_id"]=json!(22);assert!(!frontend_event(&v));
    assert!(frontend_event(&json!({"@type":"scopeNotificationSettings","@extra":{"op":"notice_scope","scope":"notificationSettingsScopePrivateChats"}})));
    assert!(frontend_event(&json!({"@type":"error","@extra":{"op":"notice_metadata","request":"getChat","chat":9}})));
    assert!(!frontend_event(&json!({"@type":"unknownTdlibUpdate"})));
}
