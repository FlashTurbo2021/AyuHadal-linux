//! Opt-in server draft sync. Server state is a comparison base, not an
//! authority that may overwrite new local text. Conflicts keep both versions.
use super::*;
use serde_json::{json,Value};
use std::collections::BTreeMap;
use std::time::{Duration,Instant};
use crate::draft_data::{self,Plan};
type Key=(i64,i32);
const CAP:usize=1024;
pub const TIMER:usize=crate::timer_ids::DRAFT;

#[derive(Default)]
pub struct State{
    pub enabled:bool,
    base:BTreeMap<Key,Value>,
    dirty:BTreeMap<Key,Value>,
    remote:BTreeMap<Key,Option<Value>>,
    pending:BTreeMap<Key,(Value,Instant,u64)>,
    lookup:BTreeMap<Key,(Instant,u64)>,
    failed:BTreeMap<Key,Value>,
    conflict:BTreeMap<Key,(Value,Value)>,
    alternate:BTreeMap<Key,Value>,
    seq:u64,
}
fn key(v:&Value)->Key{
    (live::number(&v["chat"]),live::number(&v["topic"])as i32)
}
fn packet<T>(map:&BTreeMap<Key,T>,value:impl Fn(&T)->Value)->Value{
    Value::Array(map.iter().map(|(&(chat,topic),v)|json!({"chat":chat,"topic":topic,"value":value(v)})).collect())
}
fn valid_snapshot(v:&Value)->bool{
    v["text"].as_str().is_some_and(|s|s.encode_utf16().count()<=8192)&&v["entities"].as_array().is_some_and(|a|a.len()<=1024)
}
impl State {
    pub fn packet(&self)->Value{
        json!({"enabled":self.enabled,"base":packet(&self.base,Clone::clone),"dirty":packet(&self.dirty,Clone::clone),
            "conflict":packet(&self.conflict,|(l,r)|json!([l,r])),"alternate":packet(&self.alternate,Clone::clone)})
    }
    pub fn restore(v:&Value)->Self{
        let mut s=Self{enabled:v["enabled"]==true,..Default::default()};
        for row in v["dirty"].as_array().into_iter().flatten().take(CAP){if key(row).0!=0&&valid_snapshot(&row["value"]){s.dirty.insert(key(row),row["value"].clone());}}
        for row in v["base"].as_array().into_iter().flatten().take(CAP){
            if key(row).0!=0&&valid_snapshot(&row["value"]){s.base.insert(key(row),row["value"].clone());}
        }
        for row in v["conflict"].as_array().into_iter().flatten().take(CAP){
            let a=&row["value"];
            if key(row).0!=0&&valid_snapshot(&a[0])&&valid_snapshot(&a[1]){
                s.conflict.insert(key(row),(a[0].clone(),a[1].clone()));
            }
        }
        for row in v["alternate"].as_array().into_iter().flatten().take(CAP){
            if key(row).0!=0&&valid_snapshot(&row["value"]){s.alternate.insert(key(row),row["value"].clone());}
        }
        s
    }
    pub fn conflicts(&self)->usize{self.conflict.len()}
    pub fn has_conflict(&self,chat:i64)->bool{self.enabled&&self.conflict.range((chat,i32::MIN)..=(chat,i32::MAX)).next().is_some()}
    fn queue(&mut self,k:Key,v:Value)->bool{
        if !valid_snapshot(&v){return false}
        if self.dirty.len()>=CAP&&!self.dirty.contains_key(&k){return false}
        if self.dirty.get(&k)!=Some(&v){if self.dirty.get(&k).is_none()&&self.base.get(&k)==Some(&v)&&self.remote.get(&k).and_then(|r|r.as_ref())==Some(&v){return true}self.failed.remove(&k);return draft_data::put_dirty(&mut self.dirty,k,v,CAP);}
        true
    }
    fn next_seq(&mut self)->u64{self.seq=self.seq.wrapping_add(1).max(1);self.seq}
    fn remember_base(&mut self,k:Key,v:Value){
        if self.base.len()<CAP||self.base.contains_key(&k){self.base.insert(k,v);}
    }
    fn observe(&mut self,k:Key,remote:Option<Value>){
        if k.0==0{return}
        if self.remote.len()>=CAP&&!self.remote.contains_key(&k){
            if let Some(old)=self.remote.keys().find(|k|!self.base.contains_key(k)&&!self.pending.contains_key(k)&&!self.conflict.contains_key(k)&&!self.dirty.contains_key(k)).copied(){self.remote.remove(&old);}else{return}
        }
        self.lookup.remove(&k);
        if let (Some((desired,_,_)),Some(value))=(self.pending.get(&k),remote.as_ref()){
            if desired==value||(draft_data::is_empty(desired)&&draft_data::is_empty(value)){
                self.pending.remove(&k);self.remember_base(k,value.clone());
            }else if self.remote.get(&k).and_then(|v|v.as_ref())!=Some(value) {
                // A differing remote update while sending is a conflict, not
                // proof that the pending local write failed. Keep both drafts.
                if self.conflict.len()<CAP||self.conflict.contains_key(&k){
                    self.conflict.insert(k,(desired.clone(),value.clone()));
                }
                self.pending.remove(&k);
            }
        }
        self.remote.insert(k,remote);
    }
}
impl App {
    fn draft_key(&self)->Option<Key>{
        let m=self.model.borrow();
        // The negative local keys of discussion/Saved source scopes are not
        // Telegram forum IDs. Keep those drafts local until scoped draft APIs
        // have been verified; never overwrite the unscoped chat's draft.
        let topic=self.current_topic();
        if m.ready&&!m.bot&&!m.demo&&m.can_write()&&topic>=0{Some((m.current_id()?,topic))}else{None}
    }
    unsafe fn local_sync_draft(&self)->Option<Value>{
        let ui=self.ui.borrow();
        if self.resume.borrow().missing_count()>0||!ui.uploads.is_empty()||ui.edit.is_some()||!ui.forward.is_empty()||ui.markdown()||ui.format["reply_quote"].is_object(){return None}
        let text=get_text(self.editor);let fmt=crate::rich::adjust(&ui.format,&text);
        Some(draft_data::normalize(&text,&fmt,ui.reply))
    }
    unsafe fn apply_sync_draft(&self,v:&Value){
        if !valid_snapshot(v){return}
        {
            let mut ui=self.ui.borrow_mut();
            if ui.markdown()||!ui.uploads.is_empty()||ui.edit.is_some(){return}
            ui.format=json!({"text":v["text"].clone(),"entities":v["entities"].clone(),"preview":v["preview"].clone()});
            ui.reply=v["reply"].as_i64();
        }
        self.update_input(&accounts::wide(v["text"].as_str().unwrap_or_default()));
        self.redraw();
    }
    pub unsafe fn draft_event(&self,v:&Value){
        let mut resume=self.resume.borrow_mut();let s=&mut resume.draft_sync;
        if !s.enabled{return}
        let typ=v["@type"].as_str().unwrap_or("");
        let k=match typ {
            "chat" => Some((live::number(&v["id"]),0)),
            "updateNewChat"=>Some((live::number(&v["chat"]["id"]),0)),
            "updateChatDraftMessage"=>Some((live::number(&v["chat_id"]),0)),
            "forumTopic"=>Some((live::number(&v["@extra"]["chat"]),live::number(&v["info"]["forum_topic_id"])as i32)),
            "updateForumTopic"=>Some((live::number(&v["chat_id"]),live::number(&v["forum_topic_id"])as i32)),
            _=>None,
        };
        let current=self.model.try_borrow().ok().and_then(|m|m.current_id().map(|id|(id,m.selected().map_or(0,|c|c.forum.active))));
        let mut schedule=v["@extra"]["op"]=="draft_sync_write"||v["@extra"]["op"]=="draft_sync_lookup";
        if typ=="updateConnectionState"&&v["state"]["@type"]=="connectionStateReady"{s.failed.clear();s.lookup.clear();s.pending.clear();for k in s.dirty.keys(){s.remote.remove(k);}schedule=true;}
        if let Some(k)=k{
            let lookup_reply=v["@extra"]["op"]=="draft_sync_lookup";
            let fresh=!lookup_reply||s.lookup.get(&k).is_some_and(|(_,seq)|draft_data::response_matches(*seq,&v["@extra"]["seq"]));
            let relevant=current==Some(k)||s.lookup.contains_key(&k)||s.base.contains_key(&k)||s.dirty.contains_key(&k)||s.pending.contains_key(&k)||s.conflict.contains_key(&k);
            if relevant&&fresh{
                let d=if typ=="updateNewChat"{&v["chat"]["draft_message"]}else{&v["draft_message"]};
                // Missing draft_message on unrelated update is not a deletion.
                if typ=="updateNewChat"||v.get("draft_message").is_some(){s.observe(k,draft_data::parse_remote(d));schedule=true;}
            }
        }
        let extra=&v["@extra"];
        if extra["op"]=="draft_sync_write" {
            let k=key(extra);
            if s.pending.get(&k).is_some_and(|(_,_,seq)|draft_data::response_matches(*seq,&extra["seq"])){if let Some((desired,_,_))=s.pending.remove(&k){
                if typ=="ok"&&!s.conflict.contains_key(&k){
                    s.remember_base(k,desired.clone());s.remote.insert(k,Some(desired));s.failed.remove(&k);
                }else if typ=="error"{
                    s.failed.insert(k,desired);
                }
                // Failed sends never mean the local draft should disappear.
            }}
        }
        if extra["op"]=="draft_sync_lookup"&&typ=="error"{let k=key(extra);if s.lookup.get(&k).is_some_and(|(_,seq)|draft_data::response_matches(*seq,&extra["seq"])){s.lookup.insert(k,(Instant::now(),extra["seq"].as_u64().unwrap_or_default()));}}
        drop(resume);
        if schedule{self.sync_draft_later();}
    }
    pub unsafe fn sync_draft_later(&self){
        if self.resume.borrow().draft_sync.enabled&&!self.locked.get(){
            KillTimer(self.hwnd,TIMER);SetTimer(self.hwnd,TIMER,1600,None);
        }
    }
    /// Snapshot the old composer before navigation swaps its HWND text.
    /// A temporary edit or attachment draft must never be written to TDLib.
    pub unsafe fn queue_current_draft(&self){
        if self.locked.get()||self.updating.get()||!self.resume.borrow().draft_sync.enabled{return}
        let Some(k)=self.draft_key()else{return};let Some(local)=self.local_sync_draft()else{self.resume.borrow_mut().draft_sync.dirty.remove(&k);return};
        let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
        if !s.queue(k,local){drop(r);self.alert("Очередь синхронизации черновиков заполнена. Черновик сохранён локально.");}
    }
    pub unsafe fn draft_sync_tick(&self){
        KillTimer(self.hwnd,TIMER);
        if self.locked.get()||!self.resume.borrow().draft_sync.enabled{return}
        if self.busy.get()||self.updating.get(){self.sync_draft_later();return}
        let current=self.draft_key();
        self.queue_current_draft();
        if !self.model.borrow().connected{return}
        let keys:Vec<Key>=self.resume.borrow().draft_sync.dirty.keys().copied().collect();
        let mut processed=0;
        for k in keys{
            if processed>=24{break}
            let local={let r=self.resume.borrow();let s=&r.draft_sync;
                if s.conflict.contains_key(&k)||s.pending.get(&k).is_some_and(|(_,at,_)|at.elapsed()<Duration::from_secs(30))||s.failed.get(&k)==s.dirty.get(&k){continue}
                let Some(v)=s.dirty.get(&k).cloned()else{continue};v};
            // Never flush an obsolete snapshot for an active composer with an
            // edit, reply/attachment or forward operation in progress.
            if (current==Some(k)&&self.local_sync_draft().is_none())||(current!=Some(k)&&!self.resume.borrow().sync_draft_supported(k)){continue}
            let planned={let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
                if s.base.len()>=CAP&&!s.base.contains_key(&k){
                    if let Some(old)=s.base.iter().find(|(old,_v)|!s.conflict.contains_key(old)&&!s.pending.contains_key(old)&&!s.dirty.contains_key(old)).map(|(old,_)|*old){s.base.remove(&old);s.remote.remove(&old);s.lookup.remove(&old);s.failed.remove(&old);}else{continue}
                }
                if s.pending.remove(&k).is_some(){s.remote.remove(&k);s.lookup.remove(&k);}
                match s.remote.get(&k).cloned(){
                    Some(Some(remote))=>Some((draft_data::decide(&local,&remote,s.base.get(&k)),remote)),
                    Some(None)=>{s.failed.insert(k,local.clone());None},
                    None=>{if s.lookup.get(&k).is_none_or(|(t,_)|t.elapsed()>Duration::from_secs(20)){
                        let mut req=if k.1>0{json!({"@type":"getForumTopic","chat_id":k.0,"forum_topic_id":k.1})}else{json!({"@type":"getChat","chat_id":k.0})};let seq=s.next_seq();req["@extra"]=json!({"op":"draft_sync_lookup","chat":k.0,"topic":k.1,"seq":seq});
                        if self.send(req){s.lookup.insert(k,(Instant::now(),seq));processed+=1;}}
                        None}
                }
            };
            let Some((plan,remote))=planned else{continue};processed+=1;
            match plan{
                Plan::Same=>{let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;s.remember_base(k,remote);s.dirty.remove(&k);},
                Plan::Upload=>{self.write_server_draft(k,local);},
                Plan::Apply=>{
                    let applied=if current==Some(k){self.apply_sync_draft(&remote);true}else{
                        self.store_inactive_synced_draft(k,&local,&remote)
                    };
                    if applied{let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;s.remember_base(k,remote);s.dirty.remove(&k);}
                },
                Plan::Conflict=>{let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;if s.conflict.len()<CAP||s.conflict.contains_key(&k){s.conflict.insert(k,(local,remote));drop(r);self.alert("Есть два разных черновика. Оба сохранены: выбери вариант в Настройки → Данные и чтение.");let _=self.checkpoint();}}
            }
        }
        if processed>0{let _=self.checkpoint_later();}
        // Retry timed-out lookups/writes and queued chats without requiring them
        // to be selected again. Failures blocked on a new edit don't busy-loop.
        let retry={let r=self.resume.borrow();let s=&r.draft_sync;s.dirty.iter().any(|(k,v)|!s.conflict.contains_key(k)&&s.failed.get(k)!=Some(v))};
        if retry{self.sync_draft_later();}
    }
    fn write_server_draft(&self,k:Key,v:Value)->bool{
        let seq=self.resume.borrow_mut().draft_sync.next_seq();
        let req=json!({"@type":"setChatDraftMessage","chat_id":k.0,"topic_id":topics::target(k.1),
            "draft_message":draft_data::request(&v),"@extra":{"op":"draft_sync_write","chat":k.0,"topic":k.1,"seq":seq}});
        if self.send(req){
            self.resume.borrow_mut().draft_sync.pending.insert(k,(v,Instant::now(),seq));true
        }else{false}
    }
    pub unsafe fn toggle_draft_sync(&self){
        if self.profile().is_none()||self.model.borrow().bot{return}
        let enabled=self.resume.borrow().draft_sync.enabled;
        if !enabled && !self.approve("Синхронизация черновиков",
            "Текст и форматирование обычных черновиков будут синхронизироваться с Telegram. Файлы и незавершённые правки останутся локально. При расхождении обе версии сохранятся, пока ты не выберешь вариант.","Включить"){return}
        {let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;s.enabled=!enabled;s.pending.clear();s.lookup.clear();s.remote.clear();s.failed.clear();}
        if let Err(e)=self.checkpoint(){self.resume.borrow_mut().draft_sync.enabled=enabled;self.alert(&e);return}
        if !enabled{self.sync_draft_later();}
        self.redraw();
    }
    pub unsafe fn resolve_draft_sync(&self,remote_choice:bool){
        let Some(k)=self.draft_key()else{self.alert("Сначала открой диалог с конфликтом черновиков.");return};
        let Some((_,remote))=self.resume.borrow().draft_sync.conflict.get(&k).cloned()else{
            self.alert("В открытом диалоге нет конфликта.");return
        };
        let Some(local)=self.local_sync_draft()else{self.alert("Сначала сохрани изменение или вложения.");return};
        let latest=self.resume.borrow().draft_sync.remote.get(&k).cloned().flatten();
        if latest.as_ref()!=Some(&remote){
            if let Some(latest)=latest{
                let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
                if s.alternate.get(&k).is_none_or(|old|old==&remote) && (s.alternate.len()<CAP||s.alternate.contains_key(&k)){
                    s.alternate.insert(k,remote);
                    s.conflict.insert(k,(local,latest));
                    drop(r);let _=self.checkpoint();
                    self.alert("Серверный черновик изменился. Предыдущая версия сохранена, повтори выбор.");
                }else{drop(r);self.alert("Серверный черновик изменился. Сначала сохрани существующую альтернативную копию.");}
            }else{
                let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
                if s.lookup.get(&k).is_none_or(|(at,_)|at.elapsed()>Duration::from_secs(20)){let seq=s.next_seq();let mut req=if k.1>0{json!({"@type":"getForumTopic","chat_id":k.0,"forum_topic_id":k.1})}else{json!({"@type":"getChat","chat_id":k.0})};req["@extra"]=json!({"op":"draft_sync_lookup","chat":k.0,"topic":k.1,"seq":seq});if self.send(req){s.lookup.insert(k,(Instant::now(),seq));}}
                drop(r);self.alert("Запрошена свежая серверная версия. Если её формат не поддерживается, черновик останется локальным. Повтори выбор после ответа.");
            }
            return
        }
        let scope=(self.profile().map(|p|p.id),self.model.borrow().me,k,self.current_topic_target());
        let original={let r=self.resume.borrow();(r.draft_sync.conflict.get(&k).cloned(),r.draft_sync.alternate.get(&k).cloned())};
        let valid=|expected_alt:Option<Value>|{if self.locked.get()||self.draft_key()!=Some(k)||scope!=(self.profile().map(|p|p.id),self.model.borrow().me,k,self.current_topic_target())||self.local_sync_draft()!=Some(local.clone()){return false}let r=self.resume.borrow();r.draft_sync.remote.get(&k).and_then(|x|x.as_ref())==Some(&remote)&&r.draft_sync.conflict.get(&k).cloned()==original.0&&r.draft_sync.alternate.get(&k).cloned()==expected_alt};
        if !self.approve("Выбор черновика",if remote_choice{"Использовать серверный черновик? Локальная версия останется в сохранённой копии."}else{"Отправить локальный черновик в Telegram? Предыдущая серверная версия останется в сохранённой копии."},"Подтвердить"){return}
        if !valid(original.1.clone()){self.alert("Черновик изменился. Повтори выбор.");return}
        {
            let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
            let backup=if remote_choice{local.clone()}else{remote.clone()};
            if s.alternate.len()>=CAP&&!s.alternate.contains_key(&k)||s.alternate.get(&k).is_some_and(|x|x!=&backup){
                drop(r);self.alert("Существует другая сохранённая копия. Сначала восстанови её и скопируй текст отдельно.");return
            }
            s.alternate.insert(k,backup);
            // Do not remove the conflict until the backup is written successfully.
        }
        if let Err(e)=self.checkpoint(){self.alert(&e);return;}
        if !valid(Some(if remote_choice{local.clone()}else{remote.clone()})){self.alert("Черновик изменился. Выбор отменён.");return}
        {
            let mut r=self.resume.borrow_mut();let s=&mut r.draft_sync;
            s.conflict.remove(&k);s.remember_base(k,remote.clone());
        }
        if remote_choice{self.apply_sync_draft(&remote);}else if !self.write_server_draft(k,local.clone()){
            self.resume.borrow_mut().draft_sync.conflict.insert(k,(local,remote));
            self.alert("Не удалось отправить черновик. Обе версии сохранены.");
        }
        let _=self.checkpoint();self.redraw();
    }
    pub unsafe fn restore_alternate_draft(&self){
        let Some(k)=self.draft_key()else{return};
        let Some(other)=self.resume.borrow().draft_sync.alternate.get(&k).cloned()else{self.alert("У этого диалога нет сохранённой другой версии.");return};
        let Some(local)=self.local_sync_draft()else{return};
        if self.approve("Восстановить другую версию","Текущий локальный черновик останется в сохранённой копии. Синхронизация будет отключена для защиты обеих версий.","Восстановить"){
            let mut r=self.resume.borrow_mut();r.draft_sync.alternate.insert(k,local);r.draft_sync.enabled=false;drop(r);
            self.apply_sync_draft(&other);let _=self.checkpoint();
        }
    }
}
