//! Selected IDs survive the bounded history page. Every real batch action is
//! verified by TDLib immediately before use; offscreen cached rows are never
//! authority for copying, deleting or forwarding.
use super::*;
use serde_json::{json,Value};
use std::collections::{BTreeSet,HashMap};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::{Duration,Instant};
static NEXT:AtomicU64=AtomicU64::new(1);

#[derive(Clone,Debug)]
pub enum Purpose {
    Copy,
    Export(crate::local_export::Plan),
    CopyPreview,
    CodeBlock{index:usize,fingerprint:u64,query:Option<String>},
    Delete{x:i32,y:i32},
    DeleteCommit{revoke:bool},
    Forward,
    CommitForward{to:i64,topic:i32,forum:bool,send_copy:bool,remove_caption:bool},
}
#[derive(Clone,Default)]
pub struct Verified {
    pub delete_local:bool,
    pub delete_all:bool,
    pub forward:bool,
    pub copy:bool,
    pub copy_secret:bool,
    pub text:Option<String>,
    export:Option<crate::local_export::Row>,
    protected:bool,
    confirmed:bool,
}
pub struct Batch {
    token:u64,
    chat:i64,
    topic:i32,
    target:Value,
    ids:Vec<i64>,
    purpose:Purpose,
    started:Instant,
    rows:HashMap<i64,Verified>,
    awaiting:BTreeSet<i64>,
}
#[derive(Clone)]
pub struct ForwardSend {
    token:u64,
    source:i64,
    target:i64,
    ids:Vec<i64>,
}
use crate::history_logic::sorted_ids;

impl Batch {
    fn missing_ids(&self, v: &Value) -> Vec<i64> {
        self.ids.iter().enumerate().filter_map(|(i, &id)| {
            let raw = &v["messages"][i];
            let failed = !crate::history_logic::verified_row(raw, self.chat, 0, id)
                || !text_data::in_topic(&self.target, raw)
                || dialogs::message(raw).is_none_or(|m| m.failed || m.pending || m.local_deleted
                    || matches!(self.purpose,Purpose::Export(_)) && crate::local_export::Row::from_raw(raw,&m).is_none());
            failed.then_some(id)
        }).collect()
    }

    fn denied(&self, allow: impl Fn(&Verified)->bool) -> Vec<i64> {
        self.ids.iter().copied().filter(|id| self.rows.get(id).is_none_or(|v| !allow(v))).collect()
    }

    fn best_subset<const N: usize>(&self, rules: [(&'static str,fn(&Verified)->bool); N]) -> (&'static str, Vec<i64>) {
        rules.into_iter().map(|(reason, allow)| (reason, self.denied(allow)))
            .min_by_key(|(_,ids)| ids.len()).unwrap_or(("Действие недоступно",self.ids.clone()))
    }
}
impl App {
    pub unsafe fn request_batch(&self,ids:&[i64],purpose:Purpose){
        let Some(ids)=sorted_ids(ids)else{self.alert("Выбери от 1 до 100 отправленных сообщений."); return;};
        let chat=self.model.borrow().current_id();
        let Some(chat)=chat else{return;};
        let topic=self.current_topic();let target=self.current_topic_target();
        if self.locked.get(){return}
        if let Purpose::Export(plan)=&purpose{if !self.export_plan_current(plan,chat,&ids){return}}
        let forbidden=matches!(purpose,Purpose::Copy|Purpose::CopyPreview|Purpose::Export(_)|Purpose::CodeBlock{..}|Purpose::Forward|Purpose::CommitForward{..}) &&
            (self.model.borrow().stream || self.model.borrow().selected().is_none_or(|c|c.private));
        if forbidden{self.alert("Содержимое защищено или включён безопасный режим.");return}
        let mut ui=self.ui.borrow_mut();
        if ui.batch.as_ref().is_some_and(|b|b.started.elapsed()<Duration::from_secs(30))
            || ui.forward_send.is_some() || ui.delete_send.as_ref().is_some_and(|(_,time)|time.elapsed()<Duration::from_secs(30)){
            drop(ui);self.alert("Предыдущее действие ещё выполняется.");return;
        }
        let token=NEXT.fetch_add(1,Ordering::Relaxed);
        ui.selection_issues.clear();
        ui.batch=Some(Batch{token,chat,topic,target,ids:ids.clone(),purpose,started:Instant::now(),rows:Default::default(),awaiting:Default::default()});
        drop(ui);
        if !self.send(json!({"@type":"getMessages","chat_id":chat,"message_ids":ids,
            "@extra":{"op":"batch_verify","chat":chat,"token":token}})){
            self.ui.borrow_mut().batch=None;
            self.alert("Не удалось проверить сообщения.");
        }
    }

    fn batch_current(&self,b:&Batch)->bool{
        self.model.borrow().current_id()==Some(b.chat) && self.current_topic()==b.topic && self.current_topic_target()==b.target && !self.busy.get() && !self.locked.get() && b.started.elapsed()<Duration::from_secs(30) && match &b.purpose{Purpose::Export(plan)=>self.export_plan_current(plan,b.chat,&b.ids),_=>true}
    }

    unsafe fn batch_blocked(&self, b: &Batch, affected: Vec<i64>, reason: &str) {
        if !self.batch_current(b) { return; }
        let source = self.profile();
        let restart_forward = matches!(b.purpose, Purpose::CommitForward{..});
        let selected = {
            let ui = self.ui.borrow();
            b.ids.iter().all(|id|ui.selected.contains(id))
                || (restart_forward && ui.forward == b.ids)
        };
        if !selected || affected.is_empty() {
            self.alert(reason);
            return;
        }
        let issues: BTreeSet<_> = affected.iter().copied().collect();
        self.ui.borrow_mut().selection_issues = issues.clone();
        self.redraw();
        let mut menu = Vec::new();
        if issues.len() > 1 {
            menu.push((1,format!("Снять выделение с недоступных ({})",issues.len())));
        }
        for (index,id) in b.ids.iter().enumerate() {
            if issues.contains(id) {
                menu.push((index + 2, format!("№{} · {} · Снять",index + 1,reason)));
            }
        }
        let g = self.geo.get();
        self.busy.set(true);
        let choice = popup::show(self.hwnd,&menu,g.s(g.side + 12),g.s(g.h - 108));
        self.busy.set(self.locked.get());
        if choice == 0 || !self.batch_current(b) || self.profile() != source { return; }
        let mut ui = self.ui.borrow_mut();
        if restart_forward {
            if ui.forward != b.ids || ui.forward_send.is_some() { return; }
            ui.forward.clear();
            ui.route = None;
            ui.batch_verified.clear();
            let restore = std::mem::take(&mut ui.forward_restore);
            ui.selected.extend(restore);
            ui.selected.extend(b.ids.iter().copied());
        }
        if !b.ids.iter().all(|id|ui.selected.contains(id)) { return; }
        if choice == 1 {
            ui.selected.retain(|id|!issues.contains(id));
            ui.selection_issues.clear();
        } else if let Some(id) = b.ids.get(choice - 2).filter(|id|issues.contains(id)) {
            ui.selected.remove(id);
            ui.selection_issues.remove(id);
        }
        drop(ui);
        // No automatic continuation. The next click rechecks the reduced selection.
        self.refresh_ui();
    }

    /// Reject the whole operation if any row/rights response is missing.
    fn verify_rows(b:&mut Batch,v:&Value)->bool{
        let Some(rows)=crate::history_logic::verified_rows(v,b.chat,0,&b.ids)else{return false;};
        for (&id,raw) in b.ids.iter().zip(rows){
            let Some(msg)=dialogs::message(raw).filter(|m|m.id==id && m.chat_id==b.chat && !m.pending && !m.failed && !m.local_deleted)else{return false};
            if !crate::text_data::in_topic(&b.target,raw){return false}
            let protected=msg.protected || msg.restricted;
            let text=if !protected {match b.purpose{Purpose::Copy=>interaction::copy_text(&msg),Purpose::CodeBlock{index,fingerprint,..} if crate::rich_semantics::fingerprint(&msg.format)==fingerprint=>crate::code_extras_data::block_text(&msg.format,index).map(str::to_owned),Purpose::CopyPreview=>Some(crate::notice_data::safe_text(&crate::rich::preview_message(&msg),320)),_=>None}}else{None};
            let export=if matches!(b.purpose,Purpose::Export(_)){let Some(row)=crate::local_export::Row::from_raw(raw,&msg)else{return false};Some(row)}else{None};
            b.rows.insert(id,Verified{protected,text,export,..Default::default()});
        }
        b.awaiting=b.ids.iter().copied().collect();
        true
    }

    pub unsafe fn expire_export_batch(&self){let pending={let ui=self.ui.borrow();ui.batch.as_ref().and_then(|b|if let Purpose::Export(plan)=&b.purpose{Some((b.token,b.chat,b.topic,b.ids.clone(),plan.clone(),b.started.elapsed()>=Duration::from_secs(30)))}else{None})};if let Some((token,chat,topic,ids,plan,expired))=pending{let invalid=expired||self.current_topic()!=topic||!self.export_plan_current(&plan,chat,&ids);if invalid&&self.ui.borrow().batch.as_ref().is_some_and(|b|b.token==token){self.ui.borrow_mut().batch=None;drop(plan);if !self.locked.get()&&!self.busy.get(){self.alert("Telegram не подтвердил неизменный доступ к выборке. Файл не создан.");}}}}
    pub unsafe fn batch_update(&self,v:&Value){
        if matches!(v["@type"].as_str(),Some("updateSupergroup"|"updateBasicGroup"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime")){
            let denied={let ui=self.ui.borrow();ui.batch.as_ref().is_some_and(|b|matches!(b.purpose,Purpose::Export(_))&&self.resume.borrow().dev_archive.policy.denied(b.chat))};
            if denied{self.ui.borrow_mut().batch=None;if !self.busy.get(){self.alert("Право на экспорт отозвано. Файл не создан.");}}
        }
        let chat=live::number(&v["chat_id"]);
        if self.model.borrow().current_id()!=Some(chat){return}
        let ty=v["@type"].as_str().unwrap_or_default();
        let mut ui=self.ui.borrow_mut();
        let was_pending=ui.batch.is_some();
        if ty=="updateDeleteMessages" && v["from_cache"]!=true{
            let ids: BTreeSet<_>=v["message_ids"].as_array().into_iter().flatten().map(live::number).collect();
            ui.selected.retain(|i|!ids.contains(i));
            ui.selection_issues.retain(|i|!ids.contains(i));
            ui.forward_restore.retain(|i|!ids.contains(i));
            ui.batch_verified.retain(|i,_|!ids.contains(i));
            if ui.forward.iter().any(|id|ids.contains(id)) && ui.forward_send.is_none(){
                let restore=std::mem::take(&mut ui.forward_restore);
                ui.selected.extend(restore);
                ui.forward.clear();ui.route=None;
            }
            if ui.batch.as_ref().is_some_and(|b|b.ids.iter().any(|i|ids.contains(i))){ui.batch=None;}
        }else if matches!(ty,"updateMessageContent"|"updateMessageEdited"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"){
            let id=live::number(&v["message_id"]);
            if ty=="updateChatHasProtectedContent"{ui.batch_verified.clear();}
            else{ui.batch_verified.remove(&id);}
            if ui.batch.as_ref().is_some_and(|b|matches!(ty,"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime") || b.ids.contains(&id)){ui.batch=None;}
        }
        let cancelled=was_pending&&ui.batch.is_none();
        drop(ui);
        if cancelled && !self.busy.get(){self.alert("Выбранные сообщения изменились. Действие отменено.");}
    }

    pub unsafe fn batch_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];
        let op=ex["op"].as_str().unwrap_or_default();
        if op=="batch_forward_send"{self.batch_forward_result(v);return true;}
        if !matches!(op,"batch_verify"|"batch_props"|"batch_export_chat"|"batch_export_group"){return false}
        let token=ex["token"].as_u64().unwrap_or_default();
        let b={
            let mut ui=self.ui.borrow_mut();
            if ui.batch.as_ref().is_none_or(|b|b.token!=token){return true}
            ui.batch.take().unwrap()
        };
        let mut b=b;
        if !self.batch_current(&b){return true;}
        if matches!(op,"batch_export_chat"|"batch_export_group"){
            let Purpose::Export(mut plan)=b.purpose.clone()else{return true};
            if op=="batch_export_chat"{
                let Some(group)=crate::local_extras_data::export_chat(v,b.chat)else{self.alert("Права на экспорт изменились; ничего не сохранено.");return true};plan.title=v["title"].as_str().unwrap_or_default().to_owned();plan.group=group;b.purpose=Purpose::Export(plan.clone());
                if let Some((large,id))=group{let req=if large{json!({"@type":"getSupergroup","supergroup_id":id})}else{json!({"@type":"getBasicGroup","basic_group_id":id})};let mut req=req;req["@extra"]=json!({"op":"batch_export_group","token":b.token,"chat":b.chat});self.ui.borrow_mut().batch=Some(b);if !self.send(req){self.ui.borrow_mut().batch=None;self.alert("Права группы не подтверждены.");}return true;}
            }else if !plan.group.is_some_and(|g|crate::local_extras_data::export_group(v,g)){self.alert("Доступ к группе больше не подтверждён.");return true}
            let Some(rows)=b.ids.iter().map(|id|b.rows.get(id)?.export.clone()).collect::<Option<Vec<_>>>()else{return true};self.finish_export(&plan,b.chat,&b.ids,b.topic,rows);return true;
        }
        if op=="batch_verify"{
            if !Self::verify_rows(&mut b,v){
                if v["@type"] == "messages" {
                    self.batch_blocked(&b,b.missing_ids(v),"Сообщение недоступно");
                } else { self.alert("Telegram не подтвердил список. Выделение сохранено."); }
                return true;
            }
            let ids=b.ids.clone();let chat=b.chat;
            self.ui.borrow_mut().batch=Some(b);
            for id in ids{
                if !self.send(json!({"@type":"getMessageProperties","chat_id":chat,"message_id":id,
                    "@extra":{"op":"batch_props","chat":chat,"id":id,"token":token}})){
                    self.ui.borrow_mut().batch=None;self.alert("Проверка прав не завершилась. Действие отменено.");break;
                }
            }
            return true;
        }
        let id=live::number(&ex["id"]);
        if !b.awaiting.remove(&id){self.ui.borrow_mut().batch=Some(b);return true}
        let Some(row)=b.rows.get_mut(&id)else{return true};
        row.confirmed = v["@type"] == "messageProperties";
        row.delete_local=v["can_be_deleted_only_for_self"]==true;
        row.delete_all=v["can_be_deleted_for_all_users"]==true;
        row.protected|=v["has_protected_content_by_current_user"]==true || v["has_protected_content_by_other_user"]==true;
        row.forward=!row.protected && v["can_be_forwarded"]==true;
        row.copy=!row.protected && v["can_be_copied"]==true;
        row.copy_secret=!row.protected && v["can_be_copied_to_secret_chat"]==true;
        if row.protected || v["can_be_saved"]!=true{row.text=None;row.export=None;}
        if b.awaiting.is_empty() {
            let unknown = b.denied(|r| r.confirmed);
            if unknown.is_empty() { self.finish_batch(b); }
            else { self.batch_blocked(&b,unknown,"Права не подтверждены"); }
        } else { self.ui.borrow_mut().batch=Some(b); }
        true
    }

    unsafe fn finish_batch(&self,b:Batch){
        if !self.batch_current(&b){return}
        let private=self.model.borrow().stream || self.model.borrow().selected().is_none_or(|c|c.private);
        match b.purpose.clone(){
            Purpose::Export(_)=>{if private{self.alert("Экспорт запрещён.");return}let denied=b.denied(|r|r.export.is_some());if !denied.is_empty(){self.batch_blocked(&b,denied,"Экспорт запрещён");return}let req=json!({"@type":"getChat","chat_id":b.chat,"@extra":{"op":"batch_export_chat","token":b.token,"chat":b.chat}});self.ui.borrow_mut().batch=Some(b);if !self.send(req){self.ui.borrow_mut().batch=None;self.alert("Права чата не подтверждены.");}},
            Purpose::CodeBlock{fingerprint,query,..}=>{
                if private||b.ids.len()!=1{return}
                let id=b.ids[0];
                let Some(text)=b.rows.get(&id).filter(|v|v.copy&&!v.protected).and_then(|v|v.text.as_deref())else{self.alert("Нет подтверждённого доступа к блоку.");return};
                self.code_block_result(text,query.as_deref(),b.chat,id,fingerprint);
            }
            Purpose::Copy|Purpose::CopyPreview=>{
                if private {self.alert("Копирование запрещено.");return}
                let texts=b.ids.iter().map(|id|b.rows.get(id)?.text.clone()).collect::<Option<Vec<_>>>();
                let Some(text)=texts.map(|a|a.join("\r\n\r\n")).filter(|s|!s.is_empty())else{
                    self.batch_blocked(&b,b.denied(|r|r.text.as_deref().is_some_and(|s|!s.is_empty())),"Нет доступного текста");return
                };
                if let Err(e)=file_ui::clipboard(self.hwnd,&text){self.alert(&e);return}
                self.ui.borrow_mut().selected.retain(|id|!b.ids.contains(id));
                self.refresh_ui();
            }
            Purpose::Delete{x,y}=>{
                let m=self.model.borrow();
                let local=!m.bot && m.selected().is_some_and(|c|c.supergroup==0)
                    && b.rows.values().all(|v|v.delete_local);
                let everyone=b.rows.values().all(|v|v.delete_all);
                drop(m);
                if !local && !everyone {
                    let may_local = {let m=self.model.borrow(); !m.bot && m.selected().is_some_and(|c|c.supergroup==0)};
                    let (reason, denied) = if may_local {
                        b.best_subset([("Нельзя удалить у всех", |r|r.delete_all),
                            ("Нельзя удалить у себя", |r|r.delete_local)])
                    } else { ("Нельзя удалить у всех", b.denied(|r|r.delete_all)) };
                    self.batch_blocked(&b,denied,reason);
                    return;
                }
                let revoke=if local && everyone{
                    let g=self.geo.get();self.busy.set(true);
                    let choice=popup::show(self.hwnd,&[(5,"Удалить у меня".into()),(15,"Удалить у всех".into())],g.s(x),g.s(y));
                    self.busy.set(self.locked.get());
                    if self.locked.get(){return}
                    if choice!=5 && choice!=15{return}choice==15
                }else{everyone};
                let label=if revoke{"у всех"}else{"только у меня"};
                if !self.approve_danger("Удалить сообщения",&format!("Удалить {label} выбранные сообщения ({})?\n\nОтменить удаление будет нельзя.",b.ids.len()),"Удалить") || !self.batch_current(&b){return}
                // The user may spend time in confirmation. Refresh exact IDs
                // again, then act without relying on pre-dialog rights.
                self.request_batch(&b.ids,Purpose::DeleteCommit{revoke});
            }
            Purpose::DeleteCommit{revoke}=>{
                let m=self.model.borrow();
                let allowed=if revoke {b.rows.values().all(|v|v.delete_all)}
                    else {!m.bot && m.selected().is_some_and(|c|c.supergroup==0) && b.rows.values().all(|v|v.delete_local)};
                drop(m);
                if !allowed {
                    self.batch_blocked(&b,b.denied(|r| if revoke {r.delete_all} else {r.delete_local}),"Права на удаление изменились");
                    return;
                }
                if self.send(actions::delete(b.chat,&b.ids,revoke)){
                    self.ui.borrow_mut().delete_send=Some((b.chat,Instant::now()));
                }else{self.alert("Не удалось поставить удаление в очередь.");}
            }
            Purpose::Forward=>{
                if private { self.alert("Пересылка недоступна."); return; }
                let (reason, denied) = b.best_subset([("Пересылка запрещена",|r|r.forward),
                    ("Копия запрещена",|r|r.copy), ("Недоступно для секретного чата",|r|r.copy_secret)]);
                if !denied.is_empty() { self.batch_blocked(&b,denied,reason);return; }
                self.show_topics(false);
                let mut ui=self.ui.borrow_mut();
                ui.route=None;
                ui.forward_restore=std::mem::take(&mut ui.selected);
                ui.forward=b.ids;ui.batch_verified=b.rows;ui.zoom=None;
                drop(ui);self.refresh_ui();
            }
            Purpose::CommitForward{to,topic,forum,send_copy,remove_caption}=>{
                let secret={let m=self.model.borrow();m.ids.get(&to).and_then(|&i|m.chats[i].real.as_ref()).is_some_and(|d|d.kind=="secret")};
                if private || remove_caption && !send_copy || secret&&!send_copy { self.alert("Условия пересылки изменились."); return; }
                let denied = b.denied(|r|if send_copy&&secret{r.copy_secret}else if send_copy{r.copy}else{r.forward});
                if !denied.is_empty() { self.batch_blocked(&b,denied,"Пересылка запрещена");return; }
                let allowed={
                    let m=self.model.borrow();let ui=self.ui.borrow();
                    ui.forward==b.ids && m.ids.get(&to).is_some_and(|&i|m.chat_rights(i).text && m.is_forum(i)==forum)
                    && forum==(topic>0)
                };
                if !allowed{self.alert("Получатель или исходная переписка изменились.");return}
                let mut req=social::forward(b.chat,&b.ids,to);
                req["topic_id"]=topics::target(topic);
                req["send_copy"]=json!(send_copy);
                req["remove_caption"]=json!(remove_caption);
                req["@extra"]=json!({"op":"batch_forward_send","token":b.token,"chat":b.chat});
                if self.send(req){
                    self.ui.borrow_mut().forward_send=Some(ForwardSend{token:b.token,source:b.chat,target:to,ids:b.ids});
                }else{self.alert("Не удалось поставить пересылку в очередь.");}
            }
        }
    }
    unsafe fn batch_forward_result(&self,v:&Value){
        let token=v["@extra"]["token"].as_u64().unwrap_or_default();
        let pending={
            let mut ui=self.ui.borrow_mut();
            if ui.forward_send.as_ref().is_none_or(|p|p.token!=token){return}
            ui.forward_send.take().unwrap()
        };
        if self.model.borrow().current_id()!=Some(pending.source){return}
        if v["@type"]=="error"{self.alert("Telegram не разрешил переслать сообщения.");return}
        let Some(failed)=crate::history_logic::failed_forwards(v,pending.target,&pending.ids)else{
            self.ui.borrow_mut().forward.clear();
            self.ui.borrow_mut().forward_restore.clear();
            self.refresh_ui();self.alert("Результат пересылки неизвестен. Проверь чат получателя перед повтором.");return
        };
        self.model.borrow_mut().handle(v);
        let mut ui=self.ui.borrow_mut();
        ui.forward=failed.clone();ui.forward_restore.retain(|id|failed.contains(id));ui.batch_verified.retain(|id,_|failed.contains(id));
        if failed.is_empty(){ui.selected.clear();}
        drop(ui);self.refresh_ui();
        if !failed.is_empty(){self.alert(&format!("Не удалось переслать {} из {}. Остались только неотправленные.",failed.len(),pending.ids.len()));}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn ids_are_bounded_and_stable(){assert_eq!(sorted_ids(&[20,1,1]),Some(vec![1,20]));assert!(sorted_ids(&[-1]).is_none());assert!(sorted_ids(&[1;101]).is_none());}
    #[test]fn explicit_clipboard_preview_is_not_full_copy(){
        let raw=json!({"@type":"message","id":10,"chat_id":-7,"sender_id":{"@type":"messageSenderUser","user_id":12},"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"Your login code: 000000"}}});
        let payload=json!({"@type":"messages","messages":[raw]});
        let check=|purpose|{let mut b=Batch{token:1,chat:-7,topic:0,target:Value::Null,ids:vec![10],purpose,started:Instant::now(),rows:Default::default(),awaiting:Default::default()};assert!(App::verify_rows(&mut b,&payload));b.rows.remove(&10).unwrap().text.unwrap()};
        assert_eq!(check(Purpose::Copy),"Your login code: 000000");assert_eq!(check(Purpose::CopyPreview),crate::preview_privacy::HIDDEN);
    }
    #[test]
    fn one_blocked_item_leaves_nineteen_selected() {
        let ids = (1..=20).collect::<Vec<i64>>();
        let mut rows = HashMap::new();
        for &id in &ids { rows.insert(id,Verified{forward:id!=7,..Default::default()}); }
        let b=Batch {token:1,chat:10,topic:0,target:Value::Null,ids:ids.clone(),purpose:Purpose::Forward,
            started:Instant::now(),rows,awaiting:Default::default()};
        let (_,denied)=b.best_subset([("Пересылка",|r|r.forward),("Копия",|r|r.copy)]);
        assert_eq!(denied,vec![7]);
        let mut selected=ids.into_iter().collect::<BTreeSet<_>>();
        selected.retain(|id|!denied.contains(id));
        assert_eq!(selected.len(),19);
        assert!(selected.contains(&6)&&selected.contains(&8));
    }
    #[test]fn responses_must_match_every_source_id(){
        let mut b=Batch{token:1,chat:-7,topic:0,target:Value::Null,ids:vec![10,20],purpose:Purpose::Copy,started:Instant::now(),rows:Default::default(),awaiting:Default::default()};
        let msg=|id,chat|json!({"@type":"message","id":id,"chat_id":chat,"can_be_saved":true,"content":{"@type":"messageText","text":{"text":"ok"}}});
        assert_eq!(b.missing_ids(&json!({"@type":"messages","messages":[msg(10,-7),null]})),vec![20]);
        assert!(!App::verify_rows(&mut b,&json!({"@type":"messages","messages":[msg(10,-7),null]})));
        assert!(!App::verify_rows(&mut b,&json!({"@type":"messages","messages":[msg(10,-7),msg(20,-8)]})));
        assert!(App::verify_rows(&mut b,&json!({"@type":"messages","messages":[msg(10,-7),msg(20,-7)]})));
        assert_eq!(b.awaiting.len(),2);
    }
}
