//! Edits always start with a fresh TDLib folder. Keep the server's rules,
//! pins, color, icon and all unrelated membership entries intact.
use super::*;
use serde_json::{json, Value};
#[path="folder_share_data.rs"] mod share_data;
use std::sync::atomic::{AtomicU64,Ordering};
static INVITE_TOKEN:AtomicU64=AtomicU64::new(1);
#[derive(Clone,Debug,Default)]
pub struct InviteFlow{token:u64,me:i64,folder:i32,kind:String,link:String,name:String,allowed:Vec<i64>,selected:Vec<i64>,missing_names:Vec<i64>,names:std::collections::BTreeMap<i64,String>,added:usize,existing:i32,created_link:String,migrated_basic:Vec<i64>,migrated_chats:Vec<i64>,migrated_supergroups:Vec<i64>}

const SAVE: &str = "folder_save";
const GET: &str = "folder_fetch";
const NEW: usize = 8000;

fn name(text: &str) -> Value {
    json!({"@type":"chatFolderName","text":{"@type":"formattedText",
        "text":text,"entities":[]},"animate_custom_emoji":false})
}
fn create(text: &str, chat: i64) -> Value {
    json!({"@type":"createChatFolder","folder":{
        "@type":"chatFolder","name":name(text),"color_id":-1,"icon":null,
        "is_shareable":false,"pinned_chat_ids":[],"included_chat_ids":[chat],
        "excluded_chat_ids":[],"exclude_muted":false,"exclude_read":false,
        "exclude_archived":false,"include_contacts":false,"include_non_contacts":false,
        "include_bots":false,"include_groups":false,"include_channels":false
    },"@extra":{"op":SAVE}})
}
fn edit(v: &Value) -> Result<Value, &'static str> {
    let e = &v["@extra"];
    let id = live::number(&e["id"]);
    let chat = live::number(&e["remove"]);
    let bad = "Не удалось загрузить параметры папки.";
    if id <= 0 || v["@type"] != "chatFolder" || v["name"]["text"]["text"].as_str().is_none() {
        return Err(bad);
    }
    let mut f = v.clone();
    let obj = f.as_object_mut().ok_or(bad)?;
    obj.remove("@extra");
    obj.remove("@client_id");
    if let Some(icon)=e.get("icon") {
        f["icon"]=if icon.is_null() {
            Value::Null
        } else {
            let name=icon.as_str().filter(|s|crate::folder_icons::NAMES.contains(s)).ok_or(bad)?;
            json!({"@type":"chatFolderIcon","name":name})
        };
    } else if let Some(title) = e["title"].as_str().filter(|s| !s.trim().is_empty()) {
        f["name"] = name(title);
    } else if chat != 0 {
        let mut left = false;
        for field in ["pinned_chat_ids", "included_chat_ids"] {
            let list = f[field].as_array_mut().ok_or(bad)?;
            list.retain(|entry| live::number(entry) != chat);
            left |= !list.is_empty();
        }
        let rules = [
            "include_contacts",
            "include_non_contacts",
            "include_bots",
            "include_groups",
            "include_channels",
        ]
        .iter()
        .any(|key| f[*key] == true);
        if !left && !rules {
            return Err("Это последний чат в папке. Сначала добавь другой.");
        }
        if rules {
            let exclude = f["excluded_chat_ids"].as_array_mut().ok_or(bad)?;
            if !exclude.iter().any(|entry| live::number(entry) == chat) {
                exclude.push(json!(chat));
            }
        }
    } else {
        return Err(bad);
    }
    Ok(json!({"@type":"editChatFolder","chat_folder_id":id,"folder":f,"@extra":{"op":SAVE}}))
}

impl App {
    fn folder_account(&self) -> Option<i64> {
        let m = self.model.borrow();
        (!self.locked.get()&&m.ready && !m.demo && !m.bot && m.me != 0).then_some(m.me)
    }
    unsafe fn folder_send(&self, me: i64, mut request: Value) {
        if self.folder_account() != Some(me) {
            return;
        }
        if self.model.borrow().folders.editing {
            self.alert("Дождись завершения предыдущего изменения папки.");
            return;
        }
        request["@extra"]["me"] = json!(me);
        if self.send(request) {
            self.model.borrow_mut().folders.editing = true;
        } else {
            self.alert("Не удалось передать запрос Telegram.");
        }
    }
    unsafe fn folder_title(&self, title: &str, hint: &str) -> Option<String> {
        if self.busy.replace(true) {
            return None;
        }
        let text = modal::prompt(self.hwnd, title, hint, false, 24);
        self.busy.set(false);
        let text = text?.trim().to_owned();
        if text.is_empty() || text.chars().count() > 12 || text.chars().any(char::is_control) {
            self.alert("Название папки должно содержать от 1 до 12 символов.");
            return None;
        }
        Some(text)
    }
    pub unsafe fn new_folder(&self) {
        let current = self.model.borrow().current_id();
        if let Some(chat) = current {
            self.folder_from_chat(chat);
        } else {
            self.alert("Сначала открой чат, который хочешь добавить в новую папку.");
        }
    }
    unsafe fn folder_from_chat(&self, chat: i64) {
        let Some(me) = self.folder_account() else {
            return;
        };
        let Some(title) = ({
            let m = self.model.borrow();
            m.ids
                .get(&chat)
                .map(|&i| m.chats[i].name.chars().take(42).collect::<String>())
        }) else {
            return;
        };
        if let Some(text) = self.folder_title(
            "Новая папка",
            &format!("В папку войдёт чат «{title}». Введи название папки до 12 символов."),
        ) {
            self.folder_send(me, create(&text, chat));
        }
    }
    pub(crate) unsafe fn choose_folder_icon(&self,folder:i32) {
        let Some(me)=self.folder_account() else {return};
        let profile=self.profile();
        let current={
            let m=self.model.borrow();
            if folder<=0 || m.stream || m.folders.active!=folder || m.folders.editing {return}
            m.folders.icon_name(folder).map(str::to_owned)
        };
        let g=self.geo.get();
        let was=self.busy.replace(true);
        let picked=popup::folder_icon(self,current.as_deref(),g.s(crate::sidebar_layout::RAIL),g.s(HEAD));
        self.busy.set(was||self.locked.get());
        let Some(icon)=picked else{return};
        if self.folder_account()!=Some(me)||self.profile()!=profile || self.model.borrow().stream
            || self.model.borrow().folders.active!=folder || icon==current.as_deref() {return}
        self.folder_send(me,json!({"@type":"getChatFolder","chat_folder_id":folder,
            "@extra":{"op":GET,"id":folder,"icon":icon}}));
    }

    pub unsafe fn rename_folder(&self, folder: i32) {
        let Some(me) = self.folder_account() else {
            return;
        };
        let choices = self.model.borrow().folders.choices();
        let Some((_, old)) = choices.iter().find(|(id, _)| *id == folder && folder > 0) else {
            return;
        };
        let Some(text) = self.folder_title(
            "Переименовать папку",
            &format!("Новое название для «{old}», до 12 символов."),
        ) else {
            return;
        };
        if text != *old {
            self.folder_send(
                me,
                json!({"@type":"getChatFolder","chat_folder_id":folder,
                "@extra":{"op":GET,"id":folder,"title":text}}),
            );
        }
    }
    pub unsafe fn membership_menu(&self, chat: i64, x: i32, y: i32) {
        let Some(me) = self.folder_account() else {
            return;
        };
        if self.busy.get() {
            return;
        }
        let mut items = Vec::new();
        let mut changes = Vec::new();
        {
            let m = self.model.borrow();
            let Some(&idx) = m.ids.get(&chat) else { return };
            for (id, label) in m.folders.choices().into_iter().filter(|(id, _)| *id > 0) {
                let remove = m.chats[idx].belongs(id);
                let entry = if remove { 8200 } else { 8100 } + items.len();
                let action = if remove {
                    "Убрать из"
                } else {
                    "Добавить в"
                };
                items.push((entry, format!("{action} «{label}»")));
                changes.push((entry, id, remove));
            }
        }
        if !items.is_empty() {
            items.push((0, String::new()));
        }
        items.push((NEW, "Новая папка…".into()));
        self.busy.set(true);
        let g = self.geo.get();
        let choice = popup::show(self.hwnd, &items, g.s(x), g.s(y));
        self.busy.set(false);
        if self.folder_account() != Some(me) {
            return;
        }
        if choice == NEW {
            self.folder_from_chat(chat);
            return;
        }
        let Some((_, id, remove)) = changes.into_iter().find(|c| c.0 == choice) else {
            return;
        };
        let request = if remove {
            json!({"@type":"getChatFolder","chat_folder_id":id,
                "@extra":{"op":GET,"remove":chat,"id":id}})
        } else {
            json!({"@type":"addChatToList","chat_id":chat,"chat_list":folders::list(id),
                "@extra":{"op":SAVE}})
        };
        self.folder_send(me, request);
    }
    pub unsafe fn folder_manage(&self, active:i32, action:usize) {
        let Some(me)=self.folder_account() else { return };
        let request=if action==312 {
            if active<=0 || !self.approve("Удалить папку?","Чаты останутся в Telegram. Удалится только папка.","Удалить папку"){return}
            json!({"@type":"deleteChatFolder","chat_folder_id":active,"leave_chat_ids":[]})
        } else {
            let req=self.model.borrow().folders.order_request(if action==310{-1}else{1});
            let Some(req)=req else {self.alert("Папка уже на краю списка.");return};req
        };
        let mut request=request;request["@extra"]=json!({"op":SAVE});self.folder_send(me,request);
    }
    pub unsafe fn folder_share_menu(&self,folder:i32){
        if folder<=0{return}
        let Some(me)=self.folder_account()else{return};let choices=vec![(1,"Создать ссылку…".into()),(2,"Управление моими ссылками…".into()),(3,"Новые чаты от владельца…".into())];
        let choice=self.invite_popup(&choices);if self.folder_account()!=Some(me)||!matches!(choice,1|2|3){return}
        let kind=match choice{1=>"create",2=>"manage",_=>"new"};self.invite_start(InviteFlow{folder,kind:kind.into(),..Default::default()},json!({"@type":"getChatFolder","chat_folder_id":folder}),"folder");
    }
    pub unsafe fn folder_join_prompt(&self){
        let Some(me)=self.folder_account()else{return};let Some(link)=self.invite_prompt("Приглашение в общую папку","Вставь ссылку t.me/addlist/…",4096)else{return};
        if self.folder_account()==Some(me)&&!self.open_folder_invite(&link){self.alert("Нужна пригласительная ссылка Telegram на папку.");}
    }
    pub unsafe fn open_folder_invite(&self,input:&str)->bool{
        let Some(link)=share_data::invite_url(input)else{return false};
        if self.folder_account().is_none(){return true}
        self.invite_start(InviteFlow{kind:"join".into(),link:link.clone(),..Default::default()},json!({"@type":"checkChatFolderInviteLink","invite_link":link}),"check");true
    }
    unsafe fn invite_start(&self,mut flow:InviteFlow,q:Value,stage:&str){
        let Some(me)=self.folder_account()else{return};if self.model.borrow().folders.editing||self.busy.get(){self.alert("Другое действие с папкой ещё не завершено.");return}
        flow.token=INVITE_TOKEN.fetch_add(1,Ordering::Relaxed);flow.me=me;let t=flow.token;
        {let mut m=self.model.borrow_mut();m.folders.editing=true;m.folders.invites=Some(flow);}
        self.invite_send(t,q,stage);
    }
    fn invite_current(&self,t:u64)->bool{
        let m=self.model.borrow();!self.locked.get()&&m.ready&&!m.bot&&m.folders.invites.as_ref().is_some_and(|f|f.token==t&&f.me==m.me)
    }
    unsafe fn invite_send(&self,t:u64,mut q:Value,stage:&str){
        if !self.invite_current(t){return}q["@extra"]=json!({"op":"folder_invite","token":t,"stage":stage});
        if !self.send(q){self.invite_finish(t);self.alert("Не удалось передать запрос Telegram.");}
    }
    fn invite_finish(&self,t:u64){let mut m=self.model.borrow_mut();if m.folders.invites.as_ref().is_some_and(|f|f.token==t){m.folders.invites=None;m.folders.editing=false;}}
    unsafe fn invite_popup(&self,items:&[(usize,String)])->usize{
        if self.locked.get()||self.busy.replace(true){return 0}
        let g=self.geo.get();let pick=popup::show(self.hwnd,items,g.s(30),g.s(70));self.busy.set(self.locked.get());pick
    }
    unsafe fn invite_prompt(&self,title:&str,hint:&str,max:usize)->Option<String>{
        if self.locked.get()||self.busy.replace(true){return None}let s=modal::prompt(self.hwnd,title,hint,false,max);self.busy.set(self.locked.get());if self.locked.get(){None}else{s}
    }
    unsafe fn invite_get_names(&self,t:u64){
        if !self.invite_current(t){return}
        let next={let mut m=self.model.borrow_mut();let ids=m.folders.invites.as_ref().unwrap().allowed.clone();let names=ids.iter().filter_map(|id|{
            let c=m.ids.get(id).and_then(|i|m.chats.get(*i))?;Some((*id,c.name.clone()))}).collect::<Vec<_>>();
            let f=m.folders.invites.as_mut().unwrap();f.names.extend(names);f.missing_names=f.allowed.iter().filter(|id|!f.names.contains_key(id)).copied().collect();f.missing_names.first().copied()};
        if let Some(id)=next{self.invite_send(t,json!({"@type":"getChat","chat_id":id}),"name");}else{self.invite_choose(t);}
    }
    unsafe fn invite_choose(&self,t:u64){
        if !self.invite_current(t){return}
        let flow=self.model.borrow().folders.invites.as_ref().unwrap().clone();
        let entries=flow.allowed.iter().map(|id|(*id,flow.names.get(id).cloned().unwrap_or_default())).collect::<Vec<_>>();
        if entries.iter().any(|(_,name)|name.is_empty()){self.invite_finish(t);self.alert("Не удалось проверить названия всех предложенных чатов. Ссылка не изменена.");return}
        if entries.is_empty(){self.invite_finish(t);self.alert(if matches!(flow.kind.as_str(),"join"|"new"){"Нет доступных новых чатов для этой папки."}else{"Нет чатов, которыми Telegram разрешает поделиться."});return}
        let title=if flow.kind=="new"{"Новые чаты общей папки".into()}else if flow.kind=="join"{format!("Присоединить папку · {}",flow.name)}else{"Чаты в пригласительной ссылке".into()};
        let hint=if flow.kind=="new"{"Выбери новые чаты владельца, которые хочешь добавить. Telegram присоединит тебя к выбранным чатам, если ты ещё не участник.".into()}else if flow.kind=="join"{format!("Выбери только нужные чаты. Telegram присоединит тебя к выбранным чатам, если ты ещё не участник. Уже добавлено: {}.",flow.added)}else{"Выбери, какие чаты будут доступны по ссылке. Остальные чаты и порядок папки не изменятся. Telegram может преобразовать выбранную обычную группу в супергруппу.".into()};
        let selected=if self.busy.replace(true){None}else{let v=invite_select::show(self.hwnd,&title,&hint,&entries,&flow.selected);self.busy.set(self.locked.get());v};
        let Some(ids)=selected else{self.invite_finish(t);return};if !self.invite_current(t)||!share_data::permitted(&ids,&flow.allowed){self.invite_finish(t);return}
        let name=if matches!(flow.kind.as_str(),"join"|"new"){flow.name.clone()}else{
            let rename=if flow.kind=="edit"{match self.invite_popup(&[(1,format!("Сохранить название «{}»",flow.name)),(2,"Изменить название…".into())]){1=>false,2=>true,_=>{self.invite_finish(t);return}}}else{true};
            if !rename{flow.name.clone()}else{let Some(name)=self.invite_prompt("Название ссылки","До 32 символов. Можно оставить пустым.",32)else{self.invite_finish(t);return};
                if name.chars().count()>32||name.chars().any(|c|c.is_control()){self.invite_finish(t);self.alert("Недопустимое название ссылки.");return}name}
        };
        let summary=ids.iter().filter_map(|id|flow.names.get(id).map(|n|format!("{n} · {id}"))).collect::<Vec<_>>().join("\n");
        let approval=if matches!(flow.kind.as_str(),"join"|"new"){("Присоединиться к выбранным чатам?","Присоединиться")}else if flow.kind=="edit"{("Изменить пригласительную ссылку?","Сохранить")}else{("Создать пригласительную ссылку?","Создать")};
        if !self.invite_current(t)||!self.approve(approval.0,&summary,approval.1)||!self.invite_current(t){self.invite_finish(t);return}
        {let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.selected=ids;f.name=name;}
        // Re-query exactly what the server permits after the user has decided;
        // a changed or expired invite can't silently use a stale selection.
        if flow.kind=="join"{self.invite_send(t,json!({"@type":"checkChatFolderInviteLink","invite_link":flow.link}),"verify_join");}
        else if flow.kind=="new"{let chosen=self.model.borrow().folders.invites.as_ref().map(|f|f.selected.clone()).unwrap_or_default();if share_data::permitted(&chosen,&flow.allowed){self.invite_send(t,json!({"@type":"processChatFolderNewChats","chat_folder_id":flow.folder,"added_chat_ids":chosen}),"joined");}else{self.invite_finish(t);}}
        else{self.invite_send(t,json!({"@type":"getChatsForChatFolderInviteLink","chat_folder_id":flow.folder}),"verify_share");}
    }
    unsafe fn invite_created_ready(&self,t:u64,url:&str,migrated:bool){
        self.invite_finish(t);let text=if migrated{format!("Telegram подтвердил выбранные чаты. Обычные группы преобразованы в супергруппы.\n\n{url}")}else{url.to_owned()};
        if self.approve("Ссылка готова",&text,"Копировать"){if let Err(e)=file_ui::clipboard(self.hwnd,url){self.alert(&e)}}
    }
    unsafe fn invite_migration_next(&self,t:u64){
        if !self.invite_current(t){return}
        let f=self.model.borrow().folders.invites.as_ref().unwrap().clone();
        if let Some(id)=f.migrated_chats.first().copied(){self.invite_send(t,json!({"@type":"getChat","chat_id":id}),"migration_chat");}
        else if let Some(id)=f.migrated_basic.first().copied(){self.invite_send(t,json!({"@type":"getBasicGroup","basic_group_id":id}),"migration_basic");}
        else if f.migrated_supergroups.is_empty(){self.invite_created_ready(t,&f.created_link,true);}
        else{self.invite_finish(t);self.alert("Telegram вернул чаты, которые не удалось сопоставить с выбором. Проверь ссылку в управлении папкой.");}
    }
    unsafe fn invite_event(&self,v:&Value)->bool{
        let e=&v["@extra"];if e["op"]!="folder_invite"{return false}let t=e["token"].as_u64().unwrap_or_default();if !self.invite_current(t){return true}
        let stage=e["stage"].as_str().unwrap_or_default();let flow=self.model.borrow().folders.invites.as_ref().unwrap().clone();
        if v["@type"]=="error"{self.invite_finish(t);self.alert(if stage=="check"||stage=="verify_join"{"Приглашение недоступно или отозвано. Ни один чат не добавлен."}else{"Telegram отклонил действие с общей папкой. Проверь права и ограничения."});return true}
        match stage{
            "folder"=>{
                if v["@type"]!="chatFolder"{self.invite_finish(t);return true}
                if flow.kind=="new"{
                    if v["is_shareable"]!=true{self.invite_finish(t);self.alert("Эта папка не является общей.");}else{self.invite_send(t,json!({"@type":"getOption","name":"chat_folder_new_chats_update_period"}),"new_period");}
                }else if flow.kind=="manage"{if v["is_shareable"]!=true{self.invite_finish(t);self.alert("У папки пока нет общих ссылок. Выбери «Создать ссылку».");}else{self.invite_send(t,json!({"@type":"getChatFolderInviteLinks","chat_folder_id":flow.folder}),"list");}}
                else if !share_data::shareable(v){self.invite_finish(t);self.alert("Telegram разрешает делиться только папками с явно выбранными чатами, без автоматических фильтров и исключений. Настройки папки не изменены.");}
                else{self.invite_send(t,json!({"@type":"getChatsForChatFolderInviteLink","chat_folder_id":flow.folder}),"eligible");}
            },"list"=>{
                let links=v["invite_links"].as_array().into_iter().flatten().filter(|x|x["@type"]=="chatFolderInviteLink"&&x["invite_link"].as_str().and_then(share_data::invite_url).is_some()).cloned().collect::<Vec<_>>();
                let items=links.iter().enumerate().map(|(i,l)|(1000+i,format!("{} · {} чатов",l["name"].as_str().filter(|s|!s.is_empty()).unwrap_or("Без названия"),l["chat_ids"].as_array().map_or(0,Vec::len)))).collect::<Vec<_>>();
                let Some(link)=self.invite_popup(&items).checked_sub(1000).and_then(|i|links.get(i))else{self.invite_finish(t);if links.is_empty(){self.alert("У папки нет твоих ссылок.");}return true};
                if !self.invite_current(t){return true}let url=link["invite_link"].as_str().unwrap();let selected=share_data::candidates(&link["chat_ids"]).unwrap_or_default();
                let choice=self.invite_popup(&[(1,"Копировать ссылку".into()),(2,"Изменить название и чаты…".into()),(3,"Отозвать ссылку…".into())]);
                if !self.invite_current(t){return true}match choice{
                    1=>{self.invite_finish(t);if let Err(e)=file_ui::clipboard(self.hwnd,url){self.alert(&e)}},
                    2=>{{let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.kind="edit".into();f.link=url.into();f.name=link["name"].as_str().unwrap_or_default().into();f.selected=selected;}
                        self.invite_send(t,json!({"@type":"getChatsForChatFolderInviteLink","chat_folder_id":flow.folder}),"eligible");},
                    3=>{if self.approve("Отозвать ссылку?","По этой ссылке больше нельзя будет присоединиться. Уже присоединившиеся участники сохранят свои чаты.","Отозвать")&&self.invite_current(t){self.invite_send(t,json!({"@type":"deleteChatFolderInviteLink","chat_folder_id":flow.folder,"invite_link":url}),"deleted");}else{self.invite_finish(t);}},
                    _=>self.invite_finish(t),
                }
            },"new_period"=>{
                let period=live::number(&v["value"]);if v["@type"]!="optionValueInteger"||period<=0{self.invite_finish(t);self.alert("Telegram не сообщил период обновления общих папок.");return true}
                let wait={let m=self.model.borrow();m.folders.shared_checks.get(&flow.folder).map(|at|(period as u64).saturating_sub(at.elapsed().as_secs())).unwrap_or(0)};
                if wait>0{self.invite_finish(t);self.alert(&format!("Проверку можно повторить через {wait} с."));return true}
                self.model.borrow_mut().folders.shared_checks.insert(flow.folder,std::time::Instant::now());
                self.invite_send(t,json!({"@type":"getChatFolderNewChats","chat_folder_id":flow.folder}),"eligible");
            },"eligible"=>{
                let Some(ids)=share_data::candidates(&v["chat_ids"]).filter(|_|v["@type"]=="chats")else{self.invite_finish(t);return true};
                {let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.allowed=ids;f.selected.retain(|id|f.allowed.contains(id));}self.invite_get_names(t);
            },"check"=>{
                let Some(ids)=share_data::candidates(&v["missing_chat_ids"]).filter(|_|v["@type"]=="chatFolderInviteLinkInfo")else{self.invite_finish(t);return true};
                {let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.allowed=ids;f.added=v["added_chat_ids"].as_array().map_or(0,Vec::len);f.name=v["chat_folder_info"]["name"]["text"]["text"].as_str().unwrap_or("Папка").into();f.existing=live::number(&v["chat_folder_info"]["id"])as i32;}
                self.invite_get_names(t);
            },"name"=>{
                let expected=flow.missing_names.first().copied().unwrap_or_default();let id=live::number(&v["id"]);let title=v["title"].as_str().filter(|s|!s.is_empty());
                if v["@type"]!="chat"||id!=expected||title.is_none(){self.invite_finish(t);self.alert("Не удалось проверить один из чатов. Действие отменено.");return true}
                {let mut m=self.model.borrow_mut();m.chat_update(v);m.folders.invites.as_mut().unwrap().names.insert(id,title.unwrap().to_owned());}self.invite_get_names(t);
            },"verify_join"=>{
                let allowed=share_data::candidates(&v["missing_chat_ids"]).unwrap_or_default();let existing=live::number(&v["chat_folder_info"]["id"])as i32;
                if v["@type"]!="chatFolderInviteLinkInfo"||existing!=flow.existing||!share_data::permitted(&flow.selected,&allowed){self.invite_finish(t);self.alert("Приглашение изменилось. Открой ссылку ещё раз и проверь чаты.");return true}
                if let Some(q)=share_data::join(&flow.link,&flow.selected,&allowed){self.invite_send(t,q,"joined");}else{self.invite_finish(t);}
            },"verify_share"=>{
                let allowed=share_data::candidates(&v["chat_ids"]).unwrap_or_default();let editing=(flow.kind=="edit").then_some(flow.link.as_str());
                if v["@type"]!="chats"{self.invite_finish(t);return true}
                if let Some(q)=share_data::create(flow.folder,&flow.name,&flow.selected,&allowed,editing){self.invite_send(t,q,"created");}else{self.invite_finish(t);self.alert("Права или состав папки изменились. Ссылка не создана и не изменена.");}
            },"created"=>{
                if v["@type"]!="chatFolderInviteLink"{self.invite_finish(t);self.alert("Telegram не подтвердил пригласительную ссылку.");return true}
                let Some(url)=v["invite_link"].as_str().and_then(share_data::invite_url)else{self.invite_finish(t);return true};
                let returned=share_data::candidates(&v["chat_ids"]).unwrap_or_default();
                let actual=returned.iter().collect::<std::collections::BTreeSet<_>>();let expected=flow.selected.iter().collect::<std::collections::BTreeSet<_>>();
                if actual==expected{self.invite_created_ready(t,&url,false);return true}
                // TDLib may upgrade selected basic groups when exporting a
                // folder. Verify each server-side migration by basic group ID
                // and the new supergroup ID; never guess from matching names.
                let added=returned.iter().filter(|id|!flow.selected.contains(id)).copied().collect::<Vec<_>>();
                let removed=flow.selected.iter().filter(|id|!returned.contains(id)).copied().collect::<Vec<_>>();
                let basics={let m=self.model.borrow();removed.iter().filter_map(|id|m.ids.get(id).and_then(|i|m.chats.get(*i)).and_then(|c|(c.basic_group>0).then_some(c.basic_group))).collect::<Vec<_>>()};
                if !added.is_empty()&&added.len()==removed.len()&&basics.len()==removed.len(){
                    {let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.created_link=url;f.migrated_basic=basics;f.migrated_chats=added;f.migrated_supergroups.clear();}self.invite_migration_next(t);
                }else{self.invite_finish(t);self.alert("Telegram вернул изменённый список чатов. Проверь ссылку в управлении папкой.");}
            },"migration_chat"=>{
                let id=flow.migrated_chats.first().copied().unwrap_or_default();let sg=live::number(&v["type"]["supergroup_id"]);
                if v["@type"]!="chat"||live::number(&v["id"])!=id||v["type"]["@type"]!="chatTypeSupergroup"||v["type"]["is_channel"]==true||sg<=0||flow.migrated_supergroups.contains(&sg){self.invite_finish(t);self.alert("Не удалось подтвердить преобразование группы. Проверь состав ссылки.");return true}
                {let mut m=self.model.borrow_mut();m.chat_update(v);let f=m.folders.invites.as_mut().unwrap();f.migrated_chats.remove(0);f.migrated_supergroups.push(sg);}self.invite_migration_next(t);
            },"migration_basic"=>{
                let id=flow.migrated_basic.first().copied().unwrap_or_default();let upgraded=live::number(&v["upgraded_to_supergroup_id"]);
                if v["@type"]!="basicGroup"||live::number(&v["id"])!=id||upgraded<=0||!flow.migrated_supergroups.contains(&upgraded){self.invite_finish(t);self.alert("Не удалось подтвердить преобразование группы. Проверь состав ссылки.");return true}
                {let mut m=self.model.borrow_mut();let f=m.folders.invites.as_mut().unwrap();f.migrated_basic.remove(0);f.migrated_supergroups.retain(|id|*id!=upgraded);}self.invite_migration_next(t);
            },"joined"|"deleted"=>{self.invite_finish(t);if v["@type"]=="ok"{self.alert(if stage=="joined"{"Telegram добавил общую папку и выбранные чаты."}else{"Ссылка отозвана."});}},_=>self.invite_finish(t)
        }true
    }
    pub unsafe fn folder_edit_event(&self, v: &Value) -> bool {
        if self.invite_event(v){return true}
        let e = &v["@extra"];
        let Some(op @ (GET | SAVE)) = e["op"].as_str() else {
            return false;
        };
        let me = live::number(&e["me"]);
        if self.folder_account() != Some(me) {
            return true;
        }
        self.model.borrow_mut().folders.editing = false;
        if v["@type"] == "error" {
            self.alert(if v["code"] == 429 {
                "Telegram просит подождать. Повтори попытку позже."
            } else {
                "Telegram не смог изменить папку. Проверь ограничения папки и соединение."
            });
        } else if op == GET {
            match edit(v) {
                Ok(req) => self.folder_send(me, req),
                Err(e) => self.alert(e),
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_keeps_rules_and_excludes_automatic_matches() {
        let mut f = create("Проекты", -100)["folder"].clone();
        f["@extra"] = json!({"id":8,"remove":-100});
        assert!(edit(&f).is_err());
        f["include_groups"] = json!(true);
        f["pinned_chat_ids"] = json!([-2, -100]);
        f["excluded_chat_ids"] = json!([-3]);
        let req = edit(&f).unwrap();
        assert_eq!(req["chat_folder_id"], 8);
        assert_eq!(req["folder"]["pinned_chat_ids"], json!([-2]));
        assert_eq!(req["folder"]["included_chat_ids"], json!([]));
        assert_eq!(req["folder"]["excluded_chat_ids"], json!([-3, -100]));
        assert_eq!(req["folder"]["include_groups"], true);
        assert!(req["folder"].get("@extra").is_none());
    }
    #[test]
    fn icon_edit_preserves_server_rules_and_resets_to_automatic(){
        for icon in crate::folder_icons::NAMES.into_iter().map(Some).chain([None]){
            let mut f=create("Проекты",-100)["folder"].clone();
            f["pinned_chat_ids"]=json!([-2]);
            f["color_id"]=json!(4);
            f["include_bots"]=json!(true);
            let mut expected=f.clone();
            expected["icon"]=icon.map_or(Value::Null,|name|json!({"@type":"chatFolderIcon","name":name}));
            f["@extra"]=json!({"id":8,"icon":icon});
            assert_eq!(edit(&f).unwrap()["folder"],expected);
            f["@extra"]["icon"]=json!("unsupported");
            assert!(edit(&f).is_err());
        }
    }
    #[test]
    fn rename_changes_only_name() {
        let mut f = create("Проекты", 1)["folder"].clone();
        f["color_id"] = json!(4);
        f["icon"] = json!({"@type":"chatFolderIcon","name":"Work"});
        let mut expected = f.clone();
        expected["name"] = name("Работа");
        f["@extra"] = json!({"id":8,"title":"Работа"});
        assert_eq!(edit(&f).unwrap()["folder"], expected);
    }
}

/// Native multi-selection dialog. A single stable visual list shows exact chat
/// names and IDs; selection is not inferred from folder membership or filters.
mod invite_select{
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow,IsWindowEnabled};
    const LIST:i32=101;const LABEL:i32=102;const ALL:i32=103;const CLEAR:i32=104;const COUNT:i32=105;
    struct Dialog<'a>{owner:HWND,title:&'a str,hint:&'a str,rows:&'a[(i64,String)],selected:&'a[i64],chosen:RefCell<Option<Vec<i64>>>,font:Cell<HFONT>,bg:HBRUSH,field:HBRUSH}
    unsafe fn count(hwnd:HWND){let list=GetDlgItem(hwnd,LIST);let n=SendMessageW(list,LB_GETSELCOUNT,0,0).max(0);SetWindowTextW(GetDlgItem(hwnd,COUNT),accounts::wide(&format!("Выбрано: {n}")).as_ptr());EnableWindow(GetDlgItem(hwnd,IDOK),i32::from(n>0));}
    unsafe fn init(hwnd:HWND,d:&Dialog)->bool{
        SetWindowTextW(hwnd,accounts::wide(d.title).as_ptr());
        let dpi=GetDpiForWindow(d.owner).max(96)as i32;let scale=|n:i32|crate::gdi::scale(n,dpi);
        let font=Fonts::new(dpi);let chosen=font.0[BODY];d.font.set(chosen);for (i,f) in font.0.iter().enumerate(){if i!=BODY{DeleteObject(*f);}}std::mem::forget(font);
        let mut mon:MONITORINFO=zeroed();mon.cbSize=std::mem::size_of::<MONITORINFO>()as u32;
        if GetMonitorInfoW(MonitorFromWindow(d.owner,MONITOR_DEFAULTTONEAREST),&mut mon)==0{return false}
        let work=mon.rcWork;let w=scale(620).min(work.right-work.left-scale(26));let h=scale(550).min(work.bottom-work.top-scale(56));if w<scale(300)||h<scale(300){return false}
        let style=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32;
        let mut rc=RECT{left:0,top:0,right:w,bottom:h};AdjustWindowRectExForDpi(&mut rc,style,0,WS_EX_DLGMODALFRAME,dpi as u32);
        let fw=rc.right-rc.left;let fh=rc.bottom-rc.top;
        SetWindowPos(hwnd,null_mut(),work.left+(work.right-work.left-fw)/2,work.top+(work.bottom-work.top-fh)/2,fw,fh,SWP_NOZORDER|SWP_NOACTIVATE);
        let child=|class,id:i32,style,text:&str,x,y,cw,ch|{let h=CreateWindowExW(0,class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,x,y,cw,ch,hwnd,id as HMENU,GetModuleHandleW(null()),null());if !h.is_null(){SendMessageW(h,WM_SETFONT,chosen as usize,1);}h};
        let pad=scale(18);let top=scale(95);let bar=scale(38);let footer=h-bar-pad;let list_h=(footer-top-scale(45)).max(scale(80));
        let hint=child(w!("STATIC"),LABEL,0,d.hint,pad,pad,w-2*pad,top-pad-scale(5));if hint.is_null(){return false}
        let list=child(w!("LISTBOX"),LIST,WS_VSCROLL|WS_BORDER|WS_TABSTOP|LBS_NOTIFY as u32|LBS_MULTIPLESEL as u32|LBS_NOINTEGRALHEIGHT as u32,"",pad,top,w-2*pad,list_h);if list.is_null(){return false}
        for (i,(id,label)) in d.rows.iter().enumerate(){let text=format!("{}  ·  {}",label.replace(['\r','\n','\0']," "),id);let n=SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&text).as_ptr()as isize);if n<0||n as usize!=i{return false}if d.selected.contains(id){SendMessageW(list,LB_SETSEL,1,i as isize);}}
        let row_y=top+list_h+scale(6);let button=WS_TABSTOP|BS_PUSHBUTTON as u32;
        let handles=[child(w!("BUTTON"),ALL,button,"Выбрать все",pad,row_y,scale(126),scale(30)),child(w!("BUTTON"),CLEAR,button,"Снять выбор",pad+scale(135),row_y,scale(132),scale(30)),child(w!("STATIC"),COUNT,0,"",pad+scale(278),row_y+scale(6),(w-pad*2-scale(278)).max(1),scale(28)),
            child(w!("BUTTON"),IDCANCEL,button,"Отмена",w-pad-scale(110),footer,scale(110),bar),child(w!("BUTTON"),IDOK,WS_TABSTOP|BS_DEFPUSHBUTTON as u32,"Продолжить",w-pad-scale(244),footer,scale(124),bar)];
        if handles.iter().any(|h|h.is_null()){return false}crate::visual_system::dialog_theme(hwnd);count(hwnd);SetFocus(list);true
    }
    unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
        if msg==WM_INITDIALOG{SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);let d=&*(lp as *const Dialog);if !init(hwnd,d){EndDialog(hwnd,IDCANCEL as isize);}return 0}
        let p=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Dialog;let Some(d)=p.as_ref()else{return 0};match msg{
            WM_COMMAND=>{match (wp&0xffff)as i32{
                IDOK=>{let list=GetDlgItem(hwnd,LIST);let selected=d.rows.iter().enumerate().filter_map(|(i,(id,_))|(SendMessageW(list,LB_GETSEL,i,0)>0).then_some(*id)).collect::<Vec<_>>();if !selected.is_empty(){d.chosen.replace(Some(selected));EndDialog(hwnd,IDOK as isize);}},
                IDCANCEL=>{EndDialog(hwnd,IDCANCEL as isize);},ALL|CLEAR=>{SendMessageW(GetDlgItem(hwnd,LIST),LB_SETSEL,usize::from((wp&0xffff)as i32==ALL),-1);count(hwnd);},LIST=>count(hwnd),_=>{},}1},
            WM_CLOSE=>{EndDialog(hwnd,IDCANCEL as isize);1},
            WM_CTLCOLORDLG=>d.bg as isize,WM_CTLCOLORSTATIC|WM_CTLCOLORLISTBOX=>{let dc=wp as HDC;SetTextColor(dc,rgb(0xf1f1f1));SetBkColor(dc,rgb(if msg==WM_CTLCOLORLISTBOX{0x292929}else{0x191919}));if msg==WM_CTLCOLORLISTBOX{d.field as isize}else{d.bg as isize}},
            _=>0,
        }
    }
    pub unsafe fn show(owner:HWND,title:&str,hint:&str,rows:&[(i64,String)],selected:&[i64])->Option<Vec<i64>>{
        let d=Dialog{owner,title,hint,rows,selected,chosen:RefCell::new(None),font:Cell::new(null_mut()),bg:CreateSolidBrush(rgb(0x191919)),field:CreateSolidBrush(rgb(0x292929))};
        let template=[WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32,0,0,0,0,0];let was=IsWindowEnabled(owner)!=0;
        let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,Some(proc),(&d as *const Dialog)as isize);
        if was&&IsWindow(owner)!=0&&IsWindowEnabled(owner)==0{EnableWindow(owner,1);}DeleteObject(d.font.get());DeleteObject(d.bg);DeleteObject(d.field);
        if result==IDOK as isize{d.chosen.take()}else{None}
    }
}
