//! Per-window message actions. Every selection is bound to the active chat.
use super::*;
use crate::{dialogs::Message, live::number, transfers::Goal};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
pub const MENU_TIMER: usize = crate::timer_ids::MENU;
pub const MENU_READY: u32 = WM_APP + 144;
#[derive(Clone, Copy)]
pub struct Hit {
    pub id: i64,
    pub rect: [i32; 4],
    pub media: Option<[i32; 4]>,
}
fn mouse_reply_edge([left,top,w,h]:[i32;4],x:i32,y:i32)->bool{
    w>=45&&h>=34&&(top+6..top+h-16).contains(&y)&&((left+2..left+12).contains(&x)||(left+w-12..left+w-2).contains(&x))
}
#[test]fn quick_mouse_reply_only_bare_edges(){assert!(mouse_reply_edge([100,100,150,60],105,130));assert!(mouse_reply_edge([100,100,150,60],245,130));assert!(!mouse_reply_edge([100,100,150,60],150,130));assert!(!mouse_reply_edge([100,100,150,60],105,104));assert!(!mouse_reply_edge([100,100,30,20],105,110));}
fn contains([x, y, w, h]: [i32; 4], left: i32, top: i32) -> bool {
    (x..x + w).contains(&left) && (y..y + h).contains(&top)
}
#[derive(Clone)]
pub struct Edit {
    pub id: i64,
    pub draft: String,
    pub caption: bool,
    pub sending: bool,
}
#[derive(Clone)]
pub struct Upload {
    pub recent_lock: Option<std::sync::Arc<crate::file_tools::LockedFile>>,
    pub recent_digest: Option<[u8;32]>,
    pub temp: Option<std::sync::Arc<crate::paste::Temporary>>,
    pub path: String,
    pub name: String,
    pub photo: bool,
    pub can_photo: bool,
    pub kind:crate::media_input::Kind,
    pub info:crate::media_input::Info,
    pub spoiler:bool,
    pub strip_metadata:bool,
    pub conversion:Option<crate::media_input::VideoQuality>,
    pub caption:Option<Value>,
}
impl Upload{
    pub fn same_selection(&self,other:&Self)->bool{
        self.path==other.path&&self.recent_digest==other.recent_digest&&match(&self.recent_lock,&other.recent_lock){
            (Some(a),Some(b))=>std::sync::Arc::ptr_eq(a,b),(None,None)=>true,_=>false
        }
    }
    pub fn same_configuration(&self,other:&Self)->bool{self.same_selection(other)&&self.photo==other.photo&&self.spoiler==other.spoiler&&self.strip_metadata==other.strip_metadata&&self.conversion==other.conversion&&self.caption==other.caption}
    pub fn verify_bytes(&self)->Result<(),String>{
        let guard=self.recent_lock.as_ref().ok_or("Вложение восстановлено без проверки. В меню вложений выбери «Проверить восстановленные» или выбери файл заново.")?;
        if !guard.matches_path(&self.path){return Err("Файл изменился или недоступен. Выбери его заново.".into())}
        if self.temp.is_none()&&guard.digest().is_none(){return Err(if guard.failed(){"Не удалось проверить SHA-256. Удали вложение и выбери файл заново."}else{"Идёт проверка SHA-256 выбранного файла. Дождись её завершения и повтори отправку."}.into())}
        if self.recent_digest.is_some()&&guard.digest()!=self.recent_digest{return Err("SHA-256 вложения не совпадает. Выбери файл заново.".into())}
        Ok(())
    }
    pub fn actual_kind(&self)->crate::media_input::Kind{
        if self.conversion.is_some(){crate::media_input::Kind::Video}else if self.photo{self.kind}else{crate::media_input::Kind::Document}
    }
}
struct Request {
    chat: i64,
    id: i64,
    x: i32,
    y: i32,
    need_props: bool,
    need_reactions: bool,
    emoji: Vec<String>,
    custom_reactions:bool,
    paid_reactions:bool,
}
#[derive(Clone,Debug,PartialEq,Eq)]
struct QuickPress{profile:String,chat:i64,topic:Value,id:i64,version:u64}
#[derive(Clone)]
struct QuickReaction{target:QuickPress,key:String,token:u64,started:std::time::Instant,applying:bool}
static QUICK_SERIAL:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);
#[derive(Default, Clone)]
struct Perm {
    basic: actions::Rights,
    forward: bool,
    copy:bool,
    copy_secret:bool,
    pin: bool,
    viewers: bool,
    report: bool,
}
#[derive(Default)]
pub struct State {
    pub reaction_sync:crate::reaction_sync::State,
    pub(crate) discussion: Option<crate::group_ui::discussion::Pending>,
    pub send_mode:crate::text_data::SendMode,
    pub recovered_mode: Option<crate::text_data::SendMode>,
    pub scheduled_token:u64,
    pub saved_tags_token:u64,
    pub viewers:crate::message_viewers::State,
    pub pins:crate::pinned_ui::State,
    pub translation:Option<crate::translation::Pending>,
    pub chat_stats:crate::chat_stats::State,
    pub archive_hits:Vec<([i32;4],i64)>,
    pub day_token:u64,
    pub origin_token:u64,
    pub day_hits:Vec<([i32;4],(u16,u16,u16))>,
    pub origin_hits:Vec<([i32;4],crate::text_data::ForwardOrigin)>,
    pub bot_social:crate::bot_social::State,
    pub history: crate::history::Cache,
    pub unread_jump:Option<crate::unread::Jump>,
    pub unread_mark:Option<(i64,i32,i64)>,
    pub unread_hits:Vec<([i32;4],crate::unread::Kind)>,
    pub article_hits: Vec<([i32; 4], i64)>,
    pub(crate) article_parts: Vec<crate::post_body::Hit>,
    pub(crate) article_locks: crate::article_media::Locks,
    pub speech_hits:Vec<([i32;4],i64)>,
    pub article_pending: Option<(u64, i64, i64, String, u64, String)>,
    pub(crate) rich_pending: Option<crate::article_compose::Pending>,
    pub expanded_code:HashMap<i64,u64>,
    pub format: Value,
    pub recovery_reply:Option<crate::recovery_reply::Check>,
    pub editing: Value,
    pub split_files: bool,
    pub quote_hits: Vec<([i32; 4], i64, i64)>,
    pub hits: Vec<Hit>,
    pub quick_text_hits:Vec<([i32;4],i64)>,
    quick_press:Option<QuickPress>,
    quick_reply_press:Option<QuickPress>,
    quick_reaction:Option<QuickReaction>,
    quick_reply:Option<(u64,i64,Value,i64,std::time::Instant,Option<String>,u64,bool)>,
    pub links: Vec<crate::links::Link>,
    pub revealed: HashMap<i64,(u64,BTreeSet<crate::rich_semantics::Disclosure>)>,
    pub media_revealed:HashMap<i64,(i64,i64)>,
    pub spoiler_hits: Vec<(RECT,i64,u64,crate::rich_semantics::Disclosure)>,
    pub spoiler_covers: Vec<crate::spoiler::Cover>,
    pub date_hits: Vec<crate::date_ui::Hit>,
    pub text_effects_interval: u32,
    pub shares: Vec<(i64, [i32; 4])>,
    pub quotes: HashMap<i64, Option<Message>>,
    pub quote_pending:HashMap<i64,u64>,
    pub quote_targets:HashMap<i64,(i64,i64)>,
    pub quote_invalid:BTreeSet<(i64,i64)>,
    pub quote_revalidate:BTreeSet<(i64,i64)>,
    quick: Option<i64>,
    pub selected: BTreeSet<i64>,
    pub selection_issues: BTreeSet<i64>,
    pub batch: Option<crate::selection::Batch>,
    pub batch_verified: HashMap<i64,crate::selection::Verified>,
    pub forward_restore: BTreeSet<i64>,
    pub forward_send: Option<crate::selection::ForwardSend>,
    pub delete_send: Option<(i64,std::time::Instant)>,
    pub reply: Option<i64>,
    pub edit: Option<Edit>,
    pub uploads: Vec<Upload>,
    pub recording:Option<crate::record_ui::Recorder>,
    pub route: Option<crate::route::Route>,
    pub forward: Vec<i64>,
    pub zoom: Option<i64>,
    rights: HashMap<i64, Perm>,
    menu: Option<Request>,
}
impl State {
    pub fn clear_hits(&mut self) {
        self.reaction_sync.clear_frame();
        self.history.clear_note_hits();
        self.hits.clear();
        self.quick_text_hits.clear();
        self.archive_hits.clear();
        self.unread_hits.clear();
        self.bot_social.hits.clear();
        self.article_hits.clear();self.article_parts.clear();self.speech_hits.clear();
        self.quote_hits.clear();
        self.day_hits.clear();
        self.origin_hits.clear();
        self.links.clear();
        self.spoiler_hits.clear();
        self.spoiler_covers.clear();
        self.date_hits.clear();
        self.shares.clear();
    }
    pub fn link_at_pixels(&self, x:i32,y:i32) -> Option<&crate::links::Link> {
        self.links
            .iter()
            .find(|l| {
                (l.rect.left..l.rect.right).contains(&x) && (l.rect.top..l.rect.bottom).contains(&y)
            })
    }
    pub fn forward_at(&self, x: i32, y: i32) -> Option<i64> {
        self.shares
            .iter()
            .find(|(_, r)| contains(*r, x, y))
            .map(|p| p.0)
    }
    pub fn share_allowed(&self, id: i64) -> bool {
        self.rights.get(&id).is_none_or(|p| p.forward)
    }
    pub fn bar(&self) -> bool {
        self.reply.is_some()
            || self.recording.is_some()
            || self.edit.is_some()
            || !self.uploads.is_empty()
            || !self.forward.is_empty()
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        // In a partially deleted album, the live bubble surrounds archived
        // tiles. Do not route a click on one to a neighbouring live message.
        if self.archive_hits.iter().any(|(r,_)|contains(*r,x,y)){return None}
        self.hits.iter().find(|h| contains(h.rect, x, y)).copied()
    }
    fn permission(&self, m: &Model, msg: &Message) -> Perm {
        if m.demo {
            return Perm {
                basic: actions::Rights {
                    edit: msg.out,
                    delete_self: true,
                    delete_all: false,
                    reply: true,
                    link: false,
                },
                forward: false,
                copy:false,copy_secret:false,
                pin: false, viewers:false, report:false,
            };
        }
        self.rights.get(&msg.id).cloned().unwrap_or_default()
    }
    pub(crate) fn can_copy(&self,ids:&[i64],secret:bool)->bool{
        !ids.is_empty()&&ids.iter().all(|id|self.batch_verified.get(id)
            .map(|p|if secret{p.copy_secret}else{p.copy})
            .unwrap_or_else(||self.rights.get(id).is_some_and(|p|if secret{p.copy_secret}else{p.copy})))
    }
    pub(crate) fn can_forward_attributed(&self,ids:&[i64])->bool{
        !ids.is_empty()&&ids.iter().all(|id|self.batch_verified.get(id)
            .map(|p|p.forward)
            .unwrap_or_else(||self.rights.get(id).is_some_and(|p|p.forward)))
    }
    fn batch(&self, _m: &Model, id: i64) -> Vec<i64> {
        if self.selected.contains(&id) {
            self.selected.iter().copied().collect()
        } else {
            vec![id]
        }
    }
    pub(crate) fn caps(&self, m: &Model, ids: &[i64]) -> (bool, bool, bool) {
        let Some(c) = m.selected() else {
            return (false, false, false);
        };
        let mut local = !m.bot && c.supergroup == 0;
        let mut all = !ids.is_empty();
        let mut forward = !c.private && !ids.is_empty();
        for id in ids {
            if let Some(v)=self.batch_verified.get(id) {
                local &= v.delete_local; all &= v.delete_all; forward &= v.forward||v.copy||v.copy_secret;
            } else if let Some(r)=m.row(*id) {
                let p=self.permission(m,&r.data);
                local &= p.basic.delete_self;all &= p.basic.delete_all;forward &= (p.forward||p.copy||p.copy_secret) && !r.data.protected && !r.data.restricted;
            } else { return (false,false,false); }
        }
        (local, all, forward)
    }
}
pub(crate) fn copy_text(msg: &Message) -> Option<String> {
    if msg.protected {
        return None;
    }
    if msg.plain {
        return Some(crate::rich_layout::masked(msg.format["text"].as_str().unwrap_or(&msg.text),&msg.format));
    }
    msg.attachment
        .as_ref()
        .map(|a| a.caption.as_str())
        .filter(|s| !s.is_empty())
        .map(|s|crate::rich_layout::masked(s,&msg.format))
}
impl App {
    pub unsafe fn redraw(&self) {
        if self.locked.get(){crate::rich_layout::release_text_rasters();if let Ok(mut b)=self.backing.try_borrow_mut(){b.release();}}
        if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.history.invalidate();}
        InvalidateRect(self.hwnd, null(), 0);
    }
    pub unsafe fn refresh_ui(&self) {
        self.sync_motion();
        self.input_visible();
        self.schedule_resize();
        self.redraw();
    }
    pub unsafe fn discard_context(&self) {
        self.file_tip_hide();
        KillTimer(self.hwnd, MENU_TIMER);
        self.ui.borrow_mut().menu = None;
        self.ui.borrow_mut().quick = None;
    }
    pub unsafe fn reset_interaction(&self) {
        KillTimer(self.hwnd, MENU_TIMER);
        KillTimer(self.hwnd,crate::timer_ids::PINNED);KillTimer(self.hwnd,crate::timer_ids::VIEWERS);KillTimer(self.hwnd,crate::timer_ids::TRANSLATION);KillTimer(self.hwnd,crate::timer_ids::CHAT_STATS);
        self.picker_close();
        self.audio_stop();
        // A chat switch resets view-local controls, not the TDLib session's
        // reference-counted openChat ownership or outstanding acknowledgement.
        let open=std::mem::take(&mut self.ui.borrow_mut().reaction_sync.open);
        let mut next=State::default();next.reaction_sync.open=open;self.ui.replace(next);
        self.hide_gallery();
    }
    pub unsafe fn dismiss(&self) -> bool {
        if self.ui.borrow().recording.is_some(){self.record_request_close();return true}
        let mut ui = self.ui.borrow_mut();
        let mut restore = None;
        if ui.menu.take().is_some() {
            KillTimer(self.hwnd, MENU_TIMER);
        } else if ui.zoom.take().is_some() {
        } else if ui.batch.is_some() {
            ui.batch=None;
        } else if !ui.forward.is_empty() {
            if ui.forward_send.is_some() { return true; }
            ui.forward.clear();
            ui.route = None;
            let restore=std::mem::take(&mut ui.forward_restore);
            ui.selected.extend(restore);
            ui.batch_verified.clear();
        } else if !ui.selected.is_empty() {
            ui.selected.clear();ui.selection_issues.clear();
        } else if ui.edit.is_none() && ui.uploads.pop().is_some() {
            self.resume.borrow_mut().attachment_removed(ui.uploads.len());
        } else if let Some(edit) = ui.edit.take() {
            ui.editing = Value::Null;
            restore = Some(edit.draft);
        } else if ui.reply.take().is_none() {
            return false;
        }else if let Some(o)=ui.format.as_object_mut(){o.remove("reply_quote");o.remove("_hadal_send_route");}
        drop(ui);
        if self.ui.borrow().zoom.is_none() {
            self.hide_gallery();
        }
        if let Some(old) = restore {
            self.update_input(&accounts::wide(&old));
        }
        self.refresh_ui();
        self.viewed();
        true
    }
    pub unsafe fn toggle_selection(&self, id: i64) {
        if !self.ui.borrow().forward.is_empty() {
            return;
        }
        if self.model.borrow().row(id).is_none_or(|r|r.data.pending||r.data.failed) {
            return;
        }
        self.ui.borrow_mut().batch=None;
        let added = {
            let mut ui = self.ui.borrow_mut();
            ui.selection_issues.remove(&id);
            if !ui.selected.remove(&id) {
                if ui.selected.len() >= 100 {
                    drop(ui);
                    self.alert("Можно выделить до 100 сообщений.");
                    return;
                }
                ui.selected.insert(id);
                true
            } else {
                false
            }
        };
        if added {
            if let Some(chat) = self.model.borrow().current_id() {
                self.send(actions::properties(chat, id));
            }
        }
        self.refresh_ui();
    }
    pub unsafe fn context(&self, x: i32, y: i32) {
        if self.busy.get() {
            return;
        }
        let g = self.geo.get();
        let archived={let ui=self.ui.borrow();ui.archive_hits.iter().find(|(r,_)|contains(*r,x,y)).map(|(_,id)|*id)};
        if let Some(id)=archived{let chat=self.model.borrow().current_id();if let Some(chat)=chat{self.archive_deleted_context(chat,id,x,y);}return}
        let row = {
            let ui = self.ui.borrow();
            if let Some(id) = ui.zoom {
                Some(id)
            } else if y >= HEAD && y < g.h - BOTTOM - g.extra - (if ui.bar() { 48 } else { 0 }) - self.sender_strip() {
                ui.hit(x, y).map(|h| h.id)
            } else {
                None
            }
        };
        let Some(id) = row else {
            return;
        };
        let (chat, bot, demo, pending) = {
            let m = self.model.borrow();
            let Some(line) = m.row(id) else {
                return;
            };
            (
                line.data.chat_id,
                m.bot,
                m.demo,
                line.data.pending || line.data.failed,
            )
        };
        let need_props = !demo && !pending && self.send(actions::properties(chat, id));
        let need_reactions = !demo && !pending && !bot && self.send(social::available(chat, id));
        self.ui.borrow_mut().menu = Some(Request {
            chat,
            id,
            x,
            y,
            need_props,
            need_reactions,
            emoji: vec![],
            custom_reactions:false,
            paid_reactions:false,
        });
        if need_props || need_reactions {
            SetTimer(self.hwnd, MENU_TIMER, 380, None);
        } else {
            self.open_menu();
        }
    }
    pub unsafe fn open_menu(&self) {
        KillTimer(self.hwnd, MENU_TIMER);
        let request = self.ui.borrow_mut().menu.take();
        let Some(Request {
            chat,
            id,
            x,
            y,
            mut emoji,
            custom_reactions,
            paid_reactions,
            ..
        }) = request
        else {
            return;
        };
        if self.busy.get() || IsWindowEnabled(self.hwnd) == 0 {
            return;
        }
        let (msg, perm, private, write, ids, can_delete, can_forward, selected, demo, bot) = {
            let m = self.model.borrow();
            let Some(r) = m.row(id).filter(|r| r.data.chat_id == chat) else {
                return;
            };
            let ui = self.ui.borrow();
            let ids = ui.batch(&m, id);
            let (own, all, forward) = ui.caps(&m, &ids);
            (
                r.data.clone(),
                ui.permission(&m, &r.data),
                m.selected().unwrap().private,
                m.can_write(),
                ids,
                own || all || ui.selected.contains(&id),
                forward || (ui.selected.contains(&id) && !m.selected().unwrap().private),
                ui.selected.contains(&id),
                m.demo,
                m.bot,
            )
        };
        let mut items: Vec<(usize, String)> = Vec::new();
        if ids.len() == 1 {
            let code=crate::code_extras_data::blocks(&msg.format);
            if crate::code_extras_data::collapse(&msg.format).is_some()&&!msg.local_deleted&&!msg.restricted&&!self.model.borrow().stream {
                items.push((4480,if self.code_expanded(&msg){"Свернуть код".into()}else{"Развернуть код".into()}));
            }
            if !code.is_empty()&&self.code_access(&msg){items.push((4481,"Поиск внутри блока…".into()));items.push((4482,"Копировать блок".into()));}
            if demo {
                emoji = ["👍", "❤️", "🔥", "😄", "👏", "💯"]
                    .map(str::to_string)
                    .to_vec();
            }
            if !bot {
                for (s, _, mine) in &msg.reactions {
                    if *mine && s!=social::PAID_KEY && !emoji.contains(s) {
                        emoji.insert(0, s.clone());
                    }
                }
                if !demo {if let Some(preferred)=self.preferred_reaction(){if let Some(i)=emoji.iter().position(|r|*r==preferred){let value=emoji.remove(i);emoji.insert(0,value);}}}
                if !demo && !msg.pending && !msg.failed && !msg.restricted {
                    items.push((4380,if chat==self.model.borrow().me{"Метки…".into()}else{"Ещё реакции…".into()}));
                    if paid_reactions{items.push((4383,"Платная реакция · Stars…".into()));}
                    if msg.format["reactors"]==true {items.push((4381,"Кто отреагировал".into()));}
                }
            }
            if perm.basic.edit && crate::bot_social::poll(&msg).is_some_and(|p|p["is_closed"]==false){
                items.push((4382,"Закрыть опрос".into()));
            }
            if !demo && !bot && self.model.borrow().selected().is_some_and(|c|c.real.as_ref().is_some_and(|d|d.kind=="channel")) {
                items.push((17,"Открыть комментарии".into()));
            }
            if !demo && !bot && chat==self.model.borrow().me && !msg.protected {
                items.push((18,"Открыть оригинал".into()));
            }
            if self.archive_has_edits(chat,id){items.push((4410,"История редактирования".into()));}
            if perm.viewers && msg.out && !self.model.borrow().stream && !msg.restricted {items.push((4405,"Кто прочитал".into()));}
            if perm.report&&!demo&&!bot&&!self.model.borrow().stream&&!msg.pending&&!msg.failed{items.push((4413,"Пожаловаться на сообщение…".into()));}
            if write && perm.basic.reply {
                items.push((1, format!("Ответить · {}",self.shortcut_label(crate::hotkey_data::Action::ReplyFocused))));
            }
            if write
                && perm.basic.edit
                && (msg.plain || msg.article.as_ref().is_some_and(|p|p.rich.is_some()) || msg.attachment.as_ref().is_some_and(|a| a.editable_caption))
            {
                items.push((
                    2,
                    if msg.article.as_ref().is_some_and(|p|p.rich.is_some()) {
                        "Изменить статью…"
                    } else if msg.plain {
                        "Изменить"
                    } else {
                        "Изменить подпись"
                    }
                    .into(),
                ));
            }
            if !msg.restricted && !msg.protected && !private && !self.model.borrow().stream {
                if msg.special.as_ref().is_some_and(|s|s.fallback) && perm.basic.link {
                    items.push((4350,"Открыть доступное в Telegram".into()));
                }
                if !demo&&!bot&&!msg.local_deleted&&!msg.pending&&!msg.failed&&msg.format["conference_invite"]==true{
                    items.push((4352,"Присоединиться к E2E-конференции…".into()));
                }
                if msg.special.as_ref().is_some_and(|s|s.target>0){
                    items.push((4351,"Перейти к связанному сообщению".into()));
                }
            }
            if perm.pin {
                items.push((
                    12,
                    if msg.pinned {
                        "Открепить"
                    } else {
                        "Закрепить"
                    }
                    .into(),
                ));
            }
            if let Some(a) = &msg.attachment {
                if !self.media_visible(&msg){
                    items.push((4370,"Показать скрытое медиа".into()));
                }else{
                let (local, active) = self.transfer_state(&a.file);
                if let Some(label)=self.speech_menu_label(&msg){items.push((4371,label));}
                if a.is_sticker() && a.sticker_set != 0 && !msg.protected {
                    items.push((16,"Открыть набор".into()));
                }
                if a.viewable() {
                    let label = if a.is_video() {
                        "Открыть видео"
                    } else {
                        "Открыть фото"
                    };
                    items.push((11, label.into()));
                }
                if active {
                    items.push((9, "Отменить загрузку".into()));
                } else if !local && !private && !msg.protected {
                    items.push((8, "Загрузить".into()));
                }
                if !private && !msg.protected {
                    if msg.archive_safe&&!a.spoiler&&crate::transfer_data::text_extension(&a.name)&&self.file_tools_allowed(chat){items.push((4460,"Просмотр текста…".into()));}
                    items.push((7, "Сохранить как…".into()));
                    if a.kind == "photo" {
                        items.push((10, "Копировать изображение".into()));
                    }
                }
                }
            }
        }
        if !private
            && ids.iter().all(|i| {
                self.model
                    .borrow()
                    .row(*i)
                    .is_none_or(|r| copy_text(&r.data).is_some())
            })
        {
            items.push((3, "Копировать текст".into()));
            if ids.len() == 1 {
                items.push((15, "Выделить часть текста…".into()));
                if perm.basic.reply {items.push((1601,"Ответить с цитатой…".into()));}
            }
        }
        if ids.len()==1&&self.translation_available(&msg){items.push((4472,"Перевести…".into()));}
        if !private&&ids.iter().all(|i|self.model.borrow().row(*i).is_none_or(|r|!r.data.protected&&!r.data.restricted&&!r.data.local_deleted)){items.push((1610,"Копировать превью · без спойлеров и кодов входа".into()));}
        if ids.len() == 1 && perm.basic.link {
            items.push((4, "Копировать ссылку на сообщение".into()));
            if !private&&!demo&&!msg.protected&&!msg.restricted&&!msg.local_deleted&&!self.model.borrow().stream&&self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.work.prefs.values().any(|p|!p.tasks.is_empty())){items.push((4491,"Связать с локальной задачей…".into()));}
        }
        if can_forward {
            items.push((13, "Переслать".into()));
        }
        if can_delete {
            items.push((
                5,
                if ids.len() == 1 {
                    "Удалить".into()
                } else {
                    format!("Удалить ({})", ids.len())
                },
            ));
        }
        if !items.is_empty() {
            items.push((0, String::new()));
        }
        items.push((
            6,
            if selected {
                "Снять выделение"
            } else {
                "Выделить"
            }
            .into(),
        ));
        if selected {
            if !demo&&!bot&&!private&&self.selection_export_allowed(chat){items.push((4671,"Экспорт выбранных…".into()));}
            items.push((14, "Очистить выделение".into()));
        }
        // A visible separator divides message actions, copying/exporting and
        // destructive/selection actions. IDs keep the same authorization paths.
        let mut copy=vec![];let mut ending=vec![];let mut primary=vec![];
        for item in items{match item.0{0=>{},3|4|7|10|15|1610|4482|4671=>copy.push(item),5|6|14=>ending.push(item),_=>primary.push(item)}}
        for group in [copy,ending]{if !group.is_empty(){if !primary.is_empty(){primary.push((0,String::new()));}primary.extend(group);}}
        let items=primary;
        let g = self.geo.get();
        self.busy.set(true);
        let scope=(self.profile(),self.current_topic_target());
        // Demo conversations have no TDLib chat_id (current_id is None).
        // Bind their local menu to the actual selected demo conversation,
        // never relax the exact server-chat guard for signed-in accounts.
        let demo_index=demo.then(||self.model.borrow().active);
        let reaction_keys=if ids.len()==1&&!bot {&emoji[..emoji.len().min(6)]}else{&[]};
        let action = popup::message(self, &items, reaction_keys, g.s(x), g.s(y));
        self.busy.set(false);
        let same_chat={let m=self.model.borrow();if let Some(index)=demo_index{m.demo&&m.active==index}else{!m.demo&&m.current_id()==Some(chat)}};
        if action == 0 || IsWindow(self.hwnd) == 0 || self.locked.get() || (self.profile(),self.current_topic_target())!=scope || !same_chat {
            return;
        }
        let current = self
            .model
            .borrow()
            .row(id)
            .filter(|r| r.data.chat_id == chat)
            .map(|r| r.data.clone());
        let Some(msg) = current else {
            return;
        };
        match action {
            4480=>{if !self.locked.get()&&!msg.restricted&&!msg.local_deleted&&!self.model.borrow().stream{self.code_toggle(&msg);}},
            4481=>self.code_block_action(&msg,true,x,y),
            4482=>self.code_block_action(&msg,false,x,y),
            4671=>self.export_selected(&ids,chat,x,y),
            4405=>self.show_message_viewers(id),
            4410=>self.show_archive_versions(chat,id),
            4413=>self.report_message(chat,id),
            17 => self.discussion(id),
            18 => self.saved_origin(id),
            4350 => {
                let allowed=!msg.protected && !msg.restricted && msg.special.as_ref().is_some_and(|s|s.fallback)
                    && !self.model.borrow().stream && self.model.borrow().selected().is_some_and(|c|!c.private);
                if allowed {
                    let mut req=actions::link(chat,id);
                    req["@extra"]["op"]=serde_json::json!("special_open");
                    self.send(req);
                }
            }
            4351 => if let Some(s)=msg.special.filter(|s|s.target>0) {self.jump(chat,s.target,true);},
            4352 => {
                let m=self.model.borrow();let allowed=!m.stream&&!m.demo&&!m.bot&&!msg.local_deleted&&!msg.pending&&!msg.failed&&!msg.restricted&&!msg.protected&&msg.format["conference_invite"]==true&&m.current_id()==Some(chat)&&m.selected().is_some_and(|c|!c.private);drop(m);
                if allowed{self.open_conference_message(chat,id);}
            }
            2 if perm.basic.edit && msg.article.as_ref().is_some_and(|p|p.rich.is_some())=>self.open_rich_message(msg.id,true),
            1 | 2 => self.compose_on(&msg, action == 2),
            3 => self.copy_messages(&ids),
            1610 => if self.model.borrow().demo{let text={let m=self.model.borrow();ids.iter().map(|id|m.row(*id).filter(|r|!r.data.protected&&!r.data.restricted&&!r.data.local_deleted).map(|r|crate::notice_data::safe_text(&crate::rich::preview_message(&r.data),320))).collect::<Option<Vec<_>>>()};if let Some(lines)=text{if let Err(e)=file_ui::clipboard(self.hwnd,&lines.join("\r\n\r\n")){self.alert(&e);}}}else{self.request_batch(&ids,crate::selection::Purpose::CopyPreview)},
            1601 => self.select_quote(&msg),
            4472=>self.translation_start(&msg,x,y),
            15 => {
                if !self.model.borrow().selected().is_none_or(|c| c.private) {
                    if let Some(text) = copy_text(&msg) {
                        self.busy.set(true);
                        modal::confirm(
                            self.hwnd,
                            "Выдели фрагмент и нажми Ctrl+C",
                            &text,
                            "Закрыть",
                        );
                        self.busy.set(false);
                    }
                }
            }
            4 => {
                self.send(actions::link(chat, id));
            }
            5 => self.confirm_delete(&ids, x, y),
            6 => {
                self.ui.borrow_mut().zoom = None;
                self.toggle_selection(id);
            }
            4460=>self.attachment_action(&msg,Goal::Preview),
            7 => self.attachment_action(&msg, Goal::Save),
            8 => self.attachment_action(&msg, Goal::Fetch),
            9 => {
                if let Some(a) = msg.attachment {
                    self.cancel_file(a.file.id);
                }
            }
            10 => self.attachment_action(&msg, Goal::Copy),
            11 => self.attachment_action(&msg, Goal::View),
            4370 => {self.reveal_media(&msg);},
            4371 => self.speech_action(&msg),
            4380 => self.reaction_picker(chat,id,emoji.clone(),custom_reactions),
            4381 => {if msg.format["reactors"]==true{self.reactor_request(chat,id,"");}},
            4382 => self.stop_poll(chat,id,perm.basic.edit),
            4383 => self.paid_reaction(chat,id),
            16 => if let Some(a)=msg.attachment.as_ref().filter(|a|a.is_sticker() && !msg.protected) {
                self.open_sticker_pack(a.sticker_set,a.kind=="custom_emoji");
            },
            12 => {
                let verb = if msg.pinned {
                    "Открепить"
                } else {
                    "Закрепить"
                };
                if self.approve(
                    verb,
                    &format!("{verb} это сообщение для участников чата?"),
                    verb,
                ) && self.model.borrow().current_id() == Some(chat)
                {
                    self.send(social::pin(chat, id, msg.pinned));
                }
            }
            4491=>self.work_link_selected(id),
            13 => self.prepare_forward(ids),
            14 => {
                {let mut ui=self.ui.borrow_mut();ui.selected.clear();ui.selection_issues.clear();ui.batch=None;}
                self.refresh_ui();
            }
            100..=105 => {
                if let Some(s) = emoji.get(action - 100) {
                    let remove = msg.reactions.iter().any(|(e, _, mine)| s == e && *mine);
                    if demo {
                        let mut m = self.model.borrow_mut();
                        let i = m.active;
                        if let Some(r) = m.chats[i].recent.iter_mut().find(|r| r.data.id == id) {
                            if remove {
                                r.data.reactions.retain(|(e, _, _)| e != s);
                            } else {
                                r.data.reactions.push((s.clone(), 1, true));
                            }
                        }
                        drop(m);
                        self.redraw();
                    } else {
                        self.send(social::react(chat, id, s, remove));
                    }
                }
            }
            _ => {}
        }
    }
    pub(crate) unsafe fn approve(&self, title: &str, text: &str, button: &str) -> bool {
        self.busy.set(true);
        let approved = modal::confirm(self.hwnd, title, text, button);
        self.busy.set(self.locked.get());
        approved&&!self.locked.get()
    }
    pub(crate) unsafe fn approve_danger(&self,title:&str,text:&str,button:&str)->bool{
        self.busy.set(true);
        let approved=modal::confirm_danger(self.hwnd,title,text,button);
        self.busy.set(self.locked.get());
        approved&&!self.locked.get()
    }
    pub unsafe fn copy_messages(&self, ids: &[i64]) {
        if !self.model.borrow().demo {self.request_batch(ids,crate::selection::Purpose::Copy);return;}
        let text = {
            let m = self.model.borrow();
            if m.selected().is_none_or(|c| c.private) {
                return;
            }
            ids.iter()
                .map(|&id| m.row(id).and_then(|r| copy_text(&r.data)))
                .collect::<Option<Vec<_>>>()
                .map(|v| v.join("\r\n\r\n"))
        };
        if let Some(s) = text.filter(|s| !s.is_empty()) {
            if let Err(e) = file_ui::clipboard(self.hwnd, &s) {
                self.alert(&e);
            } else {
                self.ui.borrow_mut().selected.retain(|id|!ids.contains(id));
                self.refresh_ui();
            }
        } else {
            self.alert("Копирование доступно для текста и подписей без защиты содержимого.");
        }
    }
    pub unsafe fn confirm_delete(&self, ids: &[i64], x: i32, y: i32) {
        if !self.model.borrow().demo {self.request_batch(ids,crate::selection::Purpose::Delete{x,y});return;}
        if ids.is_empty() {
            return;
        }
        let (chat, local, all, demo) = {
            let m = self.model.borrow();
            let (l, a, _) = self.ui.borrow().caps(&m, ids);
            (m.current_id(), l, a, m.demo)
        };
        if !local && !all {
            self.alert("Удаление этих сообщений сейчас недоступно.");
            return;
        }
        let all = if all && local {
            let g = self.geo.get();
            self.busy.set(true);
            let choice = popup::show(
                self.hwnd,
                &[(5, "Удалить у меня".into()), (15, "Удалить у всех".into())],
                g.s(x),
                g.s(y),
            );
            self.busy.set(false);
            if choice == 0 {
                return;
            }
            choice == 15
        } else {
            all
        };
        let scope = if demo {
            "в демочате"
        } else if all {
            "у всех"
        } else {
            "только у меня"
        };
        if !self.approve_danger(
            "Удалить сообщения",
            &format!(
                "Удалить {scope} выбранные сообщения ({})?\n\nОтменить удаление будет нельзя.",
                ids.len()
            ),
            "Удалить",
        ) {
            return;
        }
        if self.model.borrow().current_id() != chat || self.model.borrow().demo != demo {
            return;
        }
        if let Some(chat) = chat {
            if !self.send(actions::delete(chat, ids, all)) {
                self.alert("Не удалось поставить удаление в очередь.");
            }
        } else if demo {
            let mut m = self.model.borrow_mut();
            let i = m.active;
            m.chats[i].recent.retain(|r| !ids.contains(&r.data.id));
            drop(m);
            self.ui.borrow_mut().selected.retain(|id|!ids.contains(id));
            self.reconcile_ui();
        }
        self.refresh_ui();
    }
    pub unsafe fn prepare_forward(&self, ids: Vec<i64>) {
        if !self.model.borrow().demo {self.request_batch(&ids,crate::selection::Purpose::Forward);return;}
        self.show_topics(false);
        if !self.ui.borrow().caps(&self.model.borrow(), &ids).2 {
            self.alert("Пересылка выбранных сообщений недоступна.");
            return;
        }
        {
            let mut ui = self.ui.borrow_mut();
            ui.route = None;
            ui.forward = ids;
            ui.selected.clear();ui.selection_issues.clear();
            ui.zoom = None;
        }
        self.refresh_ui();
    }
    pub unsafe fn reconcile_ui(&self) {
        let detached = self.gallery_detached_message();
        let m = self.model.borrow();
        let mut ui = self.ui.borrow_mut();
        let missing = |id: i64| m.row(id).is_none();
        let had_bar = ui.bar() || ui.zoom.is_some();
        ui.rights.retain(|i, _| !missing(*i));
        ui.quotes.retain(|i, _| !missing(*i));
        ui.quote_pending.retain(|i,_|!missing(*i));
        ui.quote_targets.retain(|i,_|!missing(*i));
        if ui
            .zoom
            .is_some_and(|id| Some(id) != detached && m.row(id).is_none_or(|r| r.data.attachment.is_none()))
        {
            ui.zoom = None;
        }
        let now = ui.bar() || ui.zoom.is_some();
        drop(ui);
        drop(m);
        if self.ui.borrow().zoom.is_none() {
            self.hide_gallery();
        }
        if now != had_bar {
            self.sync_motion();
        }
    }
    fn quick_reply_message(&self,id:i64)->Option<Message>{
        let m=self.model.borrow();let ui=self.ui.borrow();
        if self.locked.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||self.picker_open()||m.stream||!m.can_write()||ui.recording.is_some()||ui.edit.is_some()||!ui.forward.is_empty()||!ui.selected.is_empty()||ui.zoom.is_some()||ui.batch.is_some(){return None}
        m.row(id).filter(|r|!r.data.pending&&!r.data.failed&&!r.data.local_deleted&&!r.data.restricted&&r.data.id>0).map(|r|r.data.clone())
    }
    pub(crate) unsafe fn quick_reply_begin(&self,id:i64){self.quick_reply_scoped(id,false)}
    unsafe fn quick_reply_scoped(&self,id:i64,mouse:bool){
        let Some(msg)=self.quick_reply_message(id)else{return};
        if self.model.borrow().demo{self.compose_on(&msg,false);return}
        let topic=self.current_topic_target();let token=QUICK_SERIAL.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        self.ui.borrow_mut().quick_reply=Some((token,msg.chat_id,topic.clone(),id,std::time::Instant::now(),self.profile().map(|p|p.id),crate::rich_layout::fingerprint(&msg.format),mouse));
        let mut req=actions::properties(msg.chat_id,id);req["@extra"]=serde_json::json!({"op":"quick_reply","token":token});
        if !self.send(req){self.ui.borrow_mut().quick_reply=None;self.alert("Не удалось проверить разрешение ответа.");}
    }
    unsafe fn quick_reply_event(&self,v:&Value)->bool{
        if v["@extra"]["op"]!="quick_reply"{return false}
        let pending=self.ui.borrow().quick_reply.clone();let Some((token,chat,topic,id,at,profile,version,mouse))=pending else{return true};
        if v["@extra"]["token"].as_u64()!=Some(token){return true}
        self.ui.borrow_mut().quick_reply=None;
        if at.elapsed().as_secs()>15||self.profile().map(|p|p.id)!=profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic_target()!=topic||if mouse{!self.preferences.get().quick_reply_mouse}else{crate::accessibility::focused_message(self)!=Some(id)}{return true}
        if v["@type"]!="messageProperties"||!actions::Rights::parse(v).reply{self.alert("Ответ на это сообщение недоступен.");return true}
        if let Some(msg)=self.quick_reply_message(id){if msg.chat_id==chat&&crate::rich_layout::fingerprint(&msg.format)==version&&(!mouse||Self::quick_reply_mouse_plain(&msg)){self.compose_on(&msg,false);}}true
    }
    pub unsafe fn action_event(&self, v: &Value) -> bool {
        if self.quick_reply_event(v){return true;}
        if self.quick_reaction_event(v)||self.unread_event(v) || self.batch_event(v) || self.article_event(v) { return true; }
        let ex = &v["@extra"];
        let op = ex["op"].as_str().unwrap_or("");
        let chat = number(&ex["chat"]);
        let id = number(&ex["id"]);
        let err = v["@type"] == "error";
        let current = self.model.borrow().current_id() == Some(chat);
        match op {
            "quote" => {self.quote_response(v);return true;}
            "properties" | "available" => {
                if !current || self.model.borrow().row(id).is_none() {
                    return true;
                }
                let mut ui = self.ui.borrow_mut();
                if op == "properties" {
                    ui.rights.insert(
                        id,
                        Perm {
                            basic: actions::Rights::parse(v),
                            forward: v["can_be_forwarded"] == true,
                            copy:v["can_be_copied"]==true,
                            copy_secret:v["can_be_copied_to_secret_chat"]==true,
                            pin: v["can_be_pinned"] == true,
                            viewers:v["can_get_viewers"]==true,
                            report:v["can_report_chat"]==true,
                        },
                    );
                    if ui.quick == Some(id) {
                        ui.quick = None;
                        drop(ui);
                        self.prepare_forward(vec![id]);
                        return true;
                    }
                }
                if let Some(q) = ui.menu.as_mut().filter(|q| q.id == id && q.chat == chat) {
                    if op == "properties" {
                        q.need_props = false;
                    } else {
                        q.need_reactions = false;
                        q.emoji = social::all_candidates(v,self.premium_reactions());
                        q.custom_reactions=v["allow_custom_emoji"]==true && self.premium_reactions();
                        q.paid_reactions=crate::social::paid_available(v);
                    }
                    if !q.need_props && !q.need_reactions {
                        PostMessageW(self.hwnd, MENU_READY, 0, 0);
                    }
                }
            }
            "special_open" => {
                let allowed=current && !self.model.borrow().stream && self.model.borrow().selected().is_some_and(|c|!c.private)
                    && self.model.borrow().row(id).is_some_and(|r|!r.data.restricted && !r.data.protected && r.data.special.as_ref().is_some_and(|s|s.fallback));
                if allowed {
                    if let Some(url)=v["link"].as_str().filter(|s|crate::service_messages::safe_message_link(s)){
                        if self.approve("Открыть в Telegram?",url,"Открыть")
                            && self.model.borrow().current_id()==Some(chat)
                            && !self.model.borrow().stream
                            && self.model.borrow().selected().is_some_and(|c|!c.private)
                            && self.model.borrow().row(id).is_some_and(|r|!r.data.restricted&&!r.data.protected){
                            let opened=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(url).as_ptr(),null(),null(),SW_SHOWNORMAL);
                            if opened as isize<=32 {self.alert("Не удалось открыть ссылку Telegram.");}
                        }
                    }else{self.alert("Telegram не предоставил безопасную ссылку на сообщение.");}
                }
            }
            "link" => {
                if current {
                    if let Some(link) = v["link"]
                        .as_str()
                        .filter(|s| s.starts_with("https://") || s.starts_with("tg://"))
                    {
                        if let Err(e) = file_ui::clipboard(self.hwnd, link) {
                            self.alert(&e);
                        }
                    } else {
                        self.alert("Для этого сообщения Telegram не предоставил ссылку.");
                    }
                }
            }
            "edit" => {
                let editing = current
                    && self
                        .ui
                        .borrow()
                        .edit
                        .as_ref()
                        .is_some_and(|e| e.id == id && e.sending);
                if editing {self.ui.borrow_mut().article_locks.clear();}
                if err && v["message"] != "MESSAGE_NOT_MODIFIED" {
                    if editing {
                        if let Some(e) = &mut self.ui.borrow_mut().edit {
                            e.sending = false;
                        }
                    }
                    if !self.busy.get() {
                        self.alert("Не удалось изменить сообщение. Проверь срок редактирования и права в чате.");
                    }
                } else {
                    if editing {
                        let old = {let mut ui=self.ui.borrow_mut();ui.editing=Value::Null;ui.edit.take().map(|e|e.draft)};
                        if let Some(text) = old {
                            self.update_input(&accounts::wide(&text));
                        }
                    }
                    if !err {
                        self.model.borrow_mut().handle(v);
                    }
                }
            }
            "delete" => {
                if self.ui.borrow().delete_send.as_ref().is_some_and(|(source,_)|*source==chat){
                    self.ui.borrow_mut().delete_send=None;
                }
                if err {
                    self.alert("Telegram не разрешил удалить выбранные сообщения.");
                } else if let Some(ids) = ex["ids"].as_array() {
                    self.quote_source_event(&serde_json::json!({"@type":"updateDeleteMessages","chat_id":chat,"message_ids":ids,"from_cache":v["from_cache"],"is_permanent":v["is_permanent"]}));
                    let mut m = self.model.borrow_mut();
                    for i in ids {
                        m.forget_message(chat, number(i));
                    }
                    drop(m);
                    if current {
                        self.ui.borrow_mut().selected.retain(|id|!ids.iter().any(|i|number(i)==*id));
                    }
                }
            }
            "pin" | "react" | "forward" => {
                if err
                    || v["messages"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(Value::is_null))
                {
                    if !self.busy.get() {
                        self.alert(match op {
                            "pin" => "Не удалось изменить закрепление в этом чате.",
                            "react" => "Эта реакция сейчас недоступна.",
                            _ => "Не все сообщения удалось переслать. Проверь чат получателя.",
                        });
                    }
                } else if op == "forward" {
                    self.model.borrow_mut().handle(v);
                }
            }
            _ => return false,
        }
        true
    }
    pub fn media_visible(&self,msg:&Message)->bool{
        if msg.restricted{return false}
        let Some(a)=msg.attachment.as_ref()else{return false};
        !a.spoiler||(!self.model.borrow().stream&&self.ui.borrow().media_revealed.get(&msg.id)==Some(&(msg.chat_id,a.file.id)))
    }
    pub unsafe fn reveal_media(&self,msg:&Message)->bool{
        let Some(a)=msg.attachment.as_ref()else{return false};
        if !a.spoiler||self.media_visible(msg){return false}
        if !msg.restricted&&!self.model.borrow().stream{
            let mut ui=self.ui.borrow_mut();
            if ui.media_revealed.len()>=180{ui.media_revealed.clear();}
            ui.media_revealed.insert(msg.id,(msg.chat_id,a.file.id));
            drop(ui);self.redraw();
        }
        true
    }
    pub(crate) fn quick_plain(msg:&Message)->bool{msg.id>0&&msg.plain&&!msg.text.is_empty()&&!msg.pending&&!msg.failed&&!msg.local_deleted&&!msg.protected&&!msg.restricted&&msg.archive_safe&&msg.attachment.is_none()&&msg.card.is_none()&&msg.special.is_none()&&msg.article.is_none()&&!crate::rich_layout::has_spoiler(&msg.format)&&!crate::secret_data::is_secret(msg.chat_id)}
    fn quick_context(&self,target:&QuickPress)->Option<Message>{
        if self.locked.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||self.picker_open()||self.profile().as_ref().map(|p|p.id.as_str())!=Some(target.profile.as_str()){return None}
        let m=self.model.borrow();if m.demo||m.bot||m.stream||!m.ready||m.current_id()!=Some(target.chat){return None}let chat=m.selected()?;if chat.private||chat.real.as_ref().is_some_and(|d|d.kind=="secret")||chat.forum.target()!=target.topic{return None}
        let ui=self.ui.borrow();if !ui.selected.is_empty()||!ui.forward.is_empty()||ui.batch.is_some()||ui.zoom.is_some()||ui.recording.is_some(){return None}
        let msg=&m.row(target.id)?.data;if msg.chat_id!=target.chat||!Self::quick_plain(msg)||crate::rich_layout::fingerprint(&msg.format)!=target.version{return None}Some(msg.clone())
    }
    unsafe fn quick_target_at(&self,x:i32,y:i32,px:i32,py:i32)->Option<QuickPress>{
        if GetKeyState(VK_CONTROL as i32)<0||GetKeyState(VK_SHIFT as i32)<0||GetKeyState(VK_MENU as i32)<0||self.locked.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||self.picker_open()||self.call_control_hit(x,y)||self.pinned_hit(x,y){return None}
        let g=self.geo.get();if x<g.side||y<HEAD||y>=g.h-BOTTOM-g.extra{return None}
        let profile=self.profile()?.id;let m=self.model.borrow();if m.demo||m.stream||m.bot||!m.ready{return None}let chat=m.selected()?;let chat_id=m.current_id()?;if chat.private||chat.real.as_ref().is_some_and(|d|d.kind=="secret"){return None}
        let ui=self.ui.borrow();if !ui.selected.is_empty()||!ui.forward.is_empty()||ui.batch.is_some()||ui.zoom.is_some()||ui.recording.is_some()||ui.menu.is_some(){return None}
        // The history renderer registers only clipped plaintext rectangles.
        // Explicit hit tests still disallow interactive overlays that may
        // overlap that rectangle (e.g. floating unread button).
        let pixel=(px,py);if ui.link_at_pixels(px,py).is_some()||ui.spoiler_hits.iter().any(|(r,_,_,_)|(r.left..r.right).contains(&pixel.0)&&(r.top..r.bottom).contains(&pixel.1))||ui.date_hits.iter().any(|h|(h.rect.left..h.rect.right).contains(&pixel.0)&&(h.rect.top..h.rect.bottom).contains(&pixel.1))||ui.archive_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.bot_social.hits.iter().any(|h|contains(h.rect,x,y))||ui.unread_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.day_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.quote_hits.iter().any(|(r,_,_)|contains(*r,x,y))||ui.origin_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.article_parts.iter().any(|h|contains(h.rect,x,y))||ui.article_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.forward_at(x,y).is_some(){return None}
        let id=ui.quick_text_hits.iter().find(|(r,_)|contains(*r,x,y)).map(|(_,id)|*id)?;let msg=&m.row(id)?.data;if msg.chat_id!=chat_id||!Self::quick_plain(msg){return None}
        Some(QuickPress{profile,chat:chat_id,topic:chat.forum.target(),id,version:crate::rich_layout::fingerprint(&msg.format)})
    }
    fn quick_reply_mouse_plain(msg:&Message)->bool{msg.id>0&&msg.plain&&!msg.pending&&!msg.failed&&!msg.restricted&&!msg.local_deleted&&msg.attachment.is_none()&&msg.card.is_none()&&msg.special.is_none()&&msg.article.is_none()&&!crate::secret_data::is_secret(msg.chat_id)}
    unsafe fn quick_reply_target_at(&self,x:i32,y:i32,px:i32,py:i32)->Option<QuickPress>{
        if !self.preferences.get().quick_reply_mouse||GetKeyState(VK_CONTROL as i32)<0||GetKeyState(VK_SHIFT as i32)<0||GetKeyState(VK_MENU as i32)<0||self.locked.get()||self.busy.get()||self.panel.open()||self.contact_is_open()||self.picker_open()||self.call_control_hit(x,y)||self.pinned_hit(x,y)||self.history_nav_hit(x,y)||self.chat_tabs_hit(x,y)||self.reading_filter_hit(x,y){return None}
        let g=self.geo.get();if x<g.side||y<HEAD||y>=g.h-BOTTOM-g.extra{return None}
        let profile=self.profile()?.id;let m=self.model.borrow();if m.demo||!m.ready||m.stream||!m.can_write(){return None}let chat=m.selected()?;let chat_id=m.current_id()?;
        if chat.private||crate::secret_data::is_secret(chat_id){return None}
        let ui=self.ui.borrow();if ui.recording.is_some()||ui.edit.is_some()||!ui.forward.is_empty()||!ui.selected.is_empty()||ui.zoom.is_some()||ui.batch.is_some()||ui.menu.is_some(){return None}
        let hit=ui.hit(x,y)?;if hit.media.is_some(){return None}
        if !mouse_reply_edge(hit.rect,x,y){return None}
        if ui.quick_text_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.link_at_pixels(px,py).is_some()||ui.spoiler_hits.iter().any(|(r,_,_,_)|(r.left..r.right).contains(&px)&&(r.top..r.bottom).contains(&py))||ui.date_hits.iter().any(|r|(r.rect.left..r.rect.right).contains(&px)&&(r.rect.top..r.rect.bottom).contains(&py))||ui.bot_social.hits.iter().any(|r|contains(r.rect,x,y))||ui.unread_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.day_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.quote_hits.iter().any(|(r,_,_)|contains(*r,x,y))||ui.origin_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.article_parts.iter().any(|h|contains(h.rect,x,y))||ui.article_hits.iter().any(|(r,_)|contains(*r,x,y))||ui.forward_at(x,y).is_some(){return None}
        let msg=&m.row(hit.id)?.data;if msg.chat_id!=chat_id||!Self::quick_reply_mouse_plain(msg){return None}
        Some(QuickPress{profile,chat:chat_id,topic:chat.forum.target(),id:hit.id,version:crate::rich_layout::fingerprint(&msg.format)})
    }
    pub unsafe fn quick_reaction_press(&self,x:i32,y:i32,px:i32,py:i32){let press=self.quick_target_at(x,y,px,py);let reply=self.quick_reply_target_at(x,y,px,py);let mut ui=self.ui.borrow_mut();ui.quick_press=press;ui.quick_reply_press=reply;}
    pub unsafe fn quick_reaction_double(&self,x:i32,y:i32,px:i32,py:i32){
        let reply=self.ui.borrow_mut().quick_reply_press.take();if let Some(target)=self.quick_reply_target_at(x,y,px,py).filter(|t|reply.as_ref()==Some(t)){self.ui.borrow_mut().quick_press=None;self.quick_reply_scoped(target.id,true);return}
        let first=self.ui.borrow_mut().quick_press.take();let Some(target)=self.quick_target_at(x,y,px,py)else{return};if first.as_ref()!=Some(&target){return}
        let Some(key)=self.preferred_reaction()else{self.alert("Выберите быструю реакцию: Настройки → Аккаунты → Настройки Telegram.");return};if self.ui.borrow().quick_reaction.as_ref().is_some_and(|r|r.started.elapsed()<std::time::Duration::from_secs(30)){return}
        let token=QUICK_SERIAL.fetch_add(1,std::sync::atomic::Ordering::Relaxed);let mut req=social::available(target.chat,target.id);req["row_size"]=serde_json::json!(25);req["@extra"]=serde_json::json!({"op":"quick_reaction_available","chat":target.chat,"id":target.id,"token":token,"profile":target.profile});
        if self.send(req){self.ui.borrow_mut().quick_reaction=Some(QuickReaction{target,key,token,started:std::time::Instant::now(),applying:false});}else{self.alert("Нет подключения к Telegram.");}
    }
    unsafe fn quick_reaction_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");if !matches!(op,"quick_reaction_available"|"quick_reaction_result"){return false}
        let token=ex["token"].as_u64();let pending={let mut ui=self.ui.borrow_mut();if ui.quick_reaction.as_ref().is_some_and(|r|Some(r.token)==token&&r.target.profile==ex["profile"].as_str().unwrap_or("")&&r.target.chat==number(&ex["chat"])&&r.target.id==number(&ex["id"])){ui.quick_reaction.take()}else{None}};
        let Some(mut pending)=pending else{return true};let Some(msg)=self.quick_context(&pending.target)else{return true};
        if pending.applying{if op=="quick_reaction_result"&&v["@type"]=="error"{self.alert("Telegram не разрешил быструю реакцию.");}return true}
        if op!="quick_reaction_available"||pending.started.elapsed()>std::time::Duration::from_secs(15)||self.preferred_reaction().as_deref()!=Some(pending.key.as_str()){return true}
        if !social::quick_allowed(v,&pending.key,self.premium_reactions()){if !self.busy.get(){self.alert("Эта быстрая реакция недоступна для сообщения.");}return true}
        let remove=msg.reactions.iter().any(|(key,_,own)|*own&&key==&pending.key);let mut req=social::react(msg.chat_id,msg.id,&pending.key,remove);req["@extra"]=serde_json::json!({"op":"quick_reaction_result","chat":msg.chat_id,"id":msg.id,"token":pending.token,"profile":pending.target.profile});
        if self.send(req){pending.applying=true;pending.started=std::time::Instant::now();self.ui.borrow_mut().quick_reaction=Some(pending);}else{self.alert("Нет подключения к Telegram.");}
        true
    }
    #[cfg(test)]
    pub unsafe fn history_click(&self,x:i32,y:i32)->bool{
        let g=self.geo.get();self.history_click_pixel(x,y,g.s(x),g.s(y))
    }
    pub unsafe fn history_click_pixel(&self, x: i32, y: i32,px:i32,py:i32) -> bool {
        let g = self.geo.get();
        if self.ui.borrow().zoom.is_some() {
            self.dismiss();
            return true;
        }
        if y >= g.h - BOTTOM - g.extra && !self.ui.borrow().selected.is_empty() {
            let ids: Vec<_> = self.ui.borrow().selected.iter().copied().collect();
            let cells=crate::composer_geometry::selection_cells(g.axis().1,g.h-BOTTOM-g.extra);
            if let Some(i)=cells.iter().position(|r|crate::composer_geometry::contains(*r,x,y)) {
                match 3-i {
                    0 => {
                        {let mut ui=self.ui.borrow_mut();ui.selected.clear();ui.selection_issues.clear();ui.batch=None;}
                        self.refresh_ui();
                    }
                    1 => self.confirm_delete(&ids, x, y),
                    2 => self.prepare_forward(ids),
                    _ => self.copy_messages(&ids),
                }
            }
            return true;
        }
        if self.ui.borrow().recording.is_some() && x >= g.side && y >= g.h - BOTTOM - g.extra - 48 {
            self.record_click(x, y);
            return true;
        }
        if self.ui.borrow().bar()
            && (g.h - BOTTOM - g.extra - 48..g.h - BOTTOM - g.extra).contains(&y)
        {
            if !(g.axis().0..g.axis().1).contains(&x){return true}
            let combined={let ui=self.ui.borrow();ui.reply.is_some()&&!ui.uploads.is_empty()&&ui.edit.is_none()&&ui.forward.is_empty()};
            if combined{
                let [reply,close_reply,files,close_files]=crate::composer_geometry::combined_bar(g.axis().0,g.axis().1,g.h-BOTTOM-g.extra-48);
                if contains(close_reply,x,y){let mut ui=self.ui.borrow_mut();ui.reply=None;ui.format["reply_quote"]=serde_json::Value::Null;ui.format["_hadal_send_route"]=serde_json::Value::Null;drop(ui);self.refresh_ui();}
                else if contains(files,x,y){self.files_menu(x,y);}
                else if contains(close_files,x,y){self.ui.borrow_mut().uploads.pop();self.refresh_ui();}
                else if contains(reply,x,y){let id=self.ui.borrow().reply;let chat=self.model.borrow().current_id();if let (Some(chat),Some(id))=(chat,id){self.jump_same_topic(chat,id,self.current_topic());}}
                return true
            }

            if x >= g.axis().1 - 58 {
                self.dismiss();
            } else {
                let (files, reply) = {
                    let ui = self.ui.borrow();
                    (!ui.uploads.is_empty() && ui.edit.is_none(),
                     ui.reply.filter(|_| ui.edit.is_none() && ui.forward.is_empty()))
                };
                if files {
                    self.files_menu(x, y);
                } else if let Some(id) = reply {
                    let chat = self.model.borrow().current_id();
                    if let Some(chat) = chat { self.jump_same_topic(chat, id, self.current_topic()); }
                }
            }
            return true;
        }
        if y >= g.h - BOTTOM - g.extra {
            let notifications = crate::compose_view::channel_notifications(g, &self.model.borrow(), &self.ui.borrow());
            if notifications.is_some_and(|r| contains(r, x, y)) {
                let chat = self.model.borrow().current_id();
                if let Some(chat) = chat { self.notice_menu(chat, x, y); }
                return true;
            }
            let tool: Option<crate::compose_view::Tool> = crate::compose_view::tool_at(self, x, y);
            if let Some(tool) = tool {
                tool.invoke(self);
                return true;
            }
            if crate::composer_geometry::contains(g.composer().attach,x,y) && self.show_editor() {
                self.attach_actions(x,y);
                return true;
            }
            return false;
        }
        if self.ui.borrow().recording.is_some(){return true;}
        if y >= HEAD && self.ui.borrow().selected.is_empty() && GetKeyState(VK_CONTROL as i32) >= 0
        {
            if self.social_history_click(x,y) {return true;}
            if self.unread_click(x,y) || self.article_part_click(x,y) || self.article_click(x,y) { return true; }
            let day=self.ui.borrow().day_hits.iter().find(|(r,_)|contains(*r,x,y)).map(|(_,d)|*d);
            if let Some(day)=day{self.history_calendar(day);return true;}
            let origin=self.ui.borrow().origin_hits.iter().find(|(r,_)|contains(*r,x,y)).map(|(_,o)|o.clone());
            if let Some(origin)=origin{self.open_origin(origin);return true;}
            let reply = self
                .ui
                .borrow()
                .quote_hits
                .iter()
                .find(|(rect, _, _)| contains(*rect, x, y))
                .copied();
            if let Some((_, chat, id)) = reply {
                self.jump(chat, id, true);
                return true;
            }
            let share = self.ui.borrow().forward_at(x, y);
            if let Some(id) = share {
                if let Some(chat) = self.model.borrow().current_id() {
                    if self.send(actions::properties(chat, id)) {
                        self.ui.borrow_mut().quick = Some(id);
                    }
                }
                return true;
            }
            let reveal=self.ui.borrow().spoiler_hits.iter().find(|(r,_,_,_)|
                (r.left..r.right).contains(&px)&&(r.top..r.bottom).contains(&py)).map(|(_,id,key,disclosure)|(*id,*key,*disclosure));
            if let Some((id,key,disclosure))=reveal {
                if !self.model.borrow().stream {
                    let mut ui=self.ui.borrow_mut();
                    if ui.revealed.len()>=180 {ui.revealed.clear();}
                    let entry=ui.revealed.entry(id).or_insert_with(||(key,Default::default()));
                    if entry.0!=key{*entry=(key,Default::default());}
                    entry.1.insert(disclosure);
                    drop(ui);
                    if let Some(chat)=self.model.borrow().selected(){chat.anchor.set(chat.visible.get());}
                    self.redraw();
                }
                return true;
            }
            let date=self.ui.borrow().date_hits.iter().find(|h|
                (h.rect.left..h.rect.right).contains(&px)&&(h.rect.top..h.rect.bottom).contains(&py)).cloned();
            if let Some(hit)=date{self.inspect_date(hit);return true;}
            let link=self.ui.borrow().link_at_pixels(px,py).cloned();
            if let Some(link)=link{
                self.open_text_link(link);
                return true;
            }
        }
        let hit = self.ui.borrow().hit(x, y);
        let Some(hit) = hit else { return true };
        if GetKeyState(VK_CONTROL as i32) < 0 || !self.ui.borrow().selected.is_empty() {
            self.toggle_selection(hit.id);
        } else if hit.media.is_some_and(|r| contains(r, x, y)) {
            let item = self.model.borrow().row(hit.id).map(|r| r.data.clone());
            if let Some(msg) = item {
                if msg.card.is_some(){self.media_card_action(&msg);return true;}
                if let Some(a) = &msg.attachment {
                    if self.reveal_media(&msg){return true}
                    if !self.media_visible(&msg){return true}
                    let rect=hit.media.unwrap();
                    let speech_hit=self.ui.borrow().speech_hits.iter().any(|(r,id)|*id==msg.id&&contains(*r,x,y));
                    if speech_hit{self.speech_action(&msg);return true}
                    if a.inline_playable(){
                        let rect=self.ui.borrow().history.note_rect(msg.id).unwrap_or(rect);
                        self.audio_action(&msg,rect,x,y);
                        return true;
                    }
                    if a.is_sticker() {
                        if a.kind=="animated_emoji" {self.animated_click(&msg);}
                        else if !msg.protected && a.sticker_set!=0 {
                            self.open_sticker_pack(a.sticker_set,a.kind=="custom_emoji");
                        }
                        return true;
                    }
                    if self.animated_click(&msg) {return true;}
                    let (local, active) = self.transfer_state(&a.file);
                    if a.viewable() {
                        self.attachment_action(&msg, Goal::View);
                    } else if active {
                        self.cancel_file(a.file.id);
                    } else if !msg.protected
                        && !self.model.borrow().selected().is_none_or(|c| c.private)
                    {
                        self.attachment_action(&msg, if local { Goal::Save } else { Goal::Fetch });
                    }
                }
            }
        }
        true
    }
    pub unsafe fn selection_key(&self, key: u16, ctrl: bool) -> bool {
        if key == VK_ESCAPE && self.dismiss() {
            return true;
        }
        if self.ui.borrow().zoom.is_some() {
            return true;
        }
        let ids = self
            .ui
            .borrow()
            .selected
            .iter()
            .copied()
            .collect::<Vec<_>>();
        if ids.is_empty() || GetFocus() == self.search {
            return false;
        }
        match key {
            VK_C if ctrl => self.copy_messages(&ids),
            VK_DELETE => {
                let g = self.geo.get();
                self.confirm_delete(&ids, g.w - 190, g.h - 60);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]mod quick_reaction_tests{use super::*;#[test]fn quick_reaction_plain_eligibility_rejects_protected_ghost_and_media(){let mut m=Message{chat_id:-5,id:9,plain:true,text:"Test".into(),archive_safe:true,format:serde_json::json!({"text":"Test","entities":[]}),..Default::default()};assert!(App::quick_plain(&m));m.protected=true;assert!(!App::quick_plain(&m));m.protected=false;m.local_deleted=true;assert!(!App::quick_plain(&m));m.local_deleted=false;m.attachment=Some(Default::default());assert!(!App::quick_plain(&m));m.attachment=None;m.restricted=true;assert!(!App::quick_plain(&m));m.restricted=false;m.format["entities"]=serde_json::json!([{"type":{"@type":"textEntityTypeSpoiler"},"offset":0,"length":4}]);assert!(!App::quick_plain(&m));m.format["entities"]=serde_json::json!([]);m.archive_safe=false;assert!(!App::quick_plain(&m));}}

#[test]fn quick_mouse_reply_defers_real_rights_without_copying_protected_text(){let mut m=Message{chat_id:-5,id:9,plain:true,text:"Test".into(),protected:true,archive_safe:false,..Default::default()};assert!(App::quick_reply_mouse_plain(&m));m.restricted=true;assert!(!App::quick_reply_mouse_plain(&m));m.restricted=false;m.attachment=Some(Default::default());assert!(!App::quick_reply_mouse_plain(&m));}
