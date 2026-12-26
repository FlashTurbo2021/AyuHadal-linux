//! Native, local-only work context and explicit draft assistance UI.
use super::*;
use crate::{mcp_scope as scope,work_events::{self,State,Prefs,TaskLink}};
use serde_json::{json,Value};
use std::{path::Path,time::{Duration,Instant}};

pub struct Help {pub route:String,grant_hash:String,pub key:String,pub op:String,pub selected:String,pub draft:String,pub range:std::ops::Range<usize>,pub chat:i64,pub topic:i32,pub until:Instant,pub result:Option<String>,pub claimed:bool}
impl Drop for Help{fn drop(&mut self){config::wipe(&mut self.grant_hash);config::wipe(&mut self.selected);config::wipe(&mut self.draft);if let Some(mut s)=self.result.take(){config::wipe(&mut s)}}}
pub struct LinkRequest{route:String,grant_hash:String,task:String,nonce:String,chat:i64,topic:i32,message:i64,rev:u64,pub(crate) until:Instant}
impl Drop for LinkRequest{fn drop(&mut self){config::wipe(&mut self.grant_hash)}}
fn now()->i64{date_ui::now()}
fn folder_path(value:&str)->Option<String>{let s=value.trim();if s.len()>4096||s.contains('\0')||s.starts_with("\\\\")||s.as_bytes().get(1)!=Some(&b':')||!Path::new(s).is_absolute(){return None}let path=std::fs::canonicalize(s).ok()?;if !path.is_dir(){return None}let normalized=path.to_str()?.strip_prefix("\\\\?\\").unwrap_or(path.to_str()?).to_owned();if normalized.as_bytes().get(1)!=Some(&b':')||normalized.starts_with("\\\\"){return None}Some(normalized)}

impl App{
    unsafe fn work_menu(&self,items:&[(usize,String)])->usize{let g=self.geo.get();let old=self.busy.replace(true);let n=popup::show(self.hwnd,items,g.s((g.w-370).max(10)),g.s(105));self.busy.set(old||self.locked.get());if self.locked.get(){0}else{n}}
    fn work_scope(&self,p:&profiles::Profile,me:i64,route:&scope::Route)->bool{!self.model.borrow().stream&&self.mcp_ready().is_some_and(|(q,id)|q==*p&&id==me)&&self.mcp_scope.borrow().store.as_ref().is_some_and(|s|now()>=s.clock&&now()<route.until&&s.grants.iter().any(|g|g==route))}
    unsafe fn choose_work_route(&self,help:bool)->Option<(profiles::Profile,i64,scope::Route)>{
        let(p,me)=self.mcp_ready()?;let at=now();let routes={let s=self.mcp_scope.borrow();let s=s.store.as_ref()?;if at<s.clock{return None}s.grants.iter().filter(|g|at<g.until&&(!help||s.work.prefs.get(&g.handle).is_some_and(|p|p.help))).cloned().collect::<Vec<_>>()};
        if routes.is_empty(){self.alert(if help{"Сначала включи «Помощь с текстом» для явно разрешённой локальной интеграции."}else{"Сначала создай явное разрешение MCP для этого профиля."});return None}
        let choices=routes.iter().enumerate().map(|(i,g)|(300+i,format!("{} · {}",g.integration,g.alias))).collect::<Vec<_>>();let n=self.work_menu(&choices).checked_sub(300)?;let route=routes.get(n)?.clone();self.work_scope(&p,me,&route).then_some((p,me,route))
    }
    fn work_save_prefs(&self,p:&profiles::Profile,me:i64,g:&scope::Route,prefs:Prefs)->Result<(),String>{if !self.work_scope(p,me,g){return Err("Профиль или разрешение изменилось.".into())}let mut store=self.mcp_scope.borrow().store.clone().ok_or("Журнал недоступен.")?;store.work.prefs.insert(g.handle.clone(),prefs);self.mcp_save(p,store)}
    pub unsafe fn work_settings(&self){let Some((p,me,g))=self.choose_work_route(false)else{return};let mut prefs=self.mcp_scope.borrow().store.as_ref().and_then(|s|s.work.prefs.get(&g.handle)).cloned().unwrap_or_default();
        let on=|v:bool|if v{"Да"}else{"Нет"};let mut items=vec![(300,format!("Рабочие события: {}",on(prefs.events))),(301,format!("Пакеты событий: {}",on(prefs.bundle))),(302,format!("Предпросмотр каждой отправки: {}",on(prefs.preview))),(303,format!("Помощь с текстом: {}",on(prefs.help))),(304,"Связать локальную папку с маршрутом…".into()),(305,"Настроить существующую задачу…".into()),(306,"Открыть связанный проект / задачу…".into()),(307,"Убрать истёкшие разрешения…".into())];for (i,state)in [State::Queued,State::Running,State::NeedsInput,State::Done,State::Error].iter().enumerate(){items.push((310+i,format!("{}: {}",state.label(),on(prefs.mask&state.bit()!=0))))}let choice=self.work_menu(&items);if !self.work_scope(&p,me,&g){return}
        match choice{
            300=>{if !prefs.events&&!modal::guarded_confirm(self.hwnd,"Рабочий канал",&format!("Разрешить {} присылать явные структурированные события только в {}? Никакие задачи не считываются и не запускаются автоматически.",g.integration,g.chat_name),"Разрешить",&||self.work_scope(&p,me,&g)){return}prefs.events=!prefs.events},301=>prefs.bundle=!prefs.bundle,302=>prefs.preview=!prefs.preview,303=>{if !prefs.help&&!modal::guarded_confirm(self.hwnd,"Помощь с текстом","Интеграция сможет получить только один явно подтверждённый тобой фрагмент собственного черновика. Результат останется локальным. История чатов и секретные сообщения недоступны.","Разрешить",&||self.work_scope(&p,me,&g)){return}prefs.help=!prefs.help},
            304=>{let Some(path)=modal::guarded_multiline(self.hwnd,"Локальная папка проекта","Путь существующей папки на этом компьютере. Сохраняется только локально и никогда не передаётся Telegram.",&prefs.folder,4096,&||self.work_scope(&p,me,&g))else{return};if path.trim().is_empty(){prefs.folder.clear()}else if let Some(path)=folder_path(&path){prefs.folder=path}else{self.alert("Укажи существующую папку локального диска; сетевые пути запрещены.");return}},
            305=>{let Some(task)=modal::prompt(self.hwnd,"ID существующей задачи","ID из Codex или своего проекта (буквы, цифры, дефис, точка, подчёркивание).",false,64).filter(|x|work_events::id(x))else{return};let old=prefs.tasks.iter().find(|t|t.task==task).map(|t|t.folder.as_str()).unwrap_or(&prefs.folder);let Some(path)=modal::guarded_multiline(self.hwnd,"Папка задачи","Локальная папка для этого ID. Пустое значение использует папку маршрута.",old,4096,&||self.work_scope(&p,me,&g))else{return};let folder=if path.trim().is_empty(){String::new()}else if let Some(p)=folder_path(&path){p}else{self.alert("Папка недоступна.");return};if let Some(t)=prefs.tasks.iter_mut().find(|t|t.task==task){t.folder=folder}else if prefs.tasks.len()<work_events::MAX_TASKS{prefs.tasks.push(TaskLink{task,folder,message_links:vec![]})}else{self.alert("Лимит 64 локальных привязок на маршрут.");return}},
            306=>{let mut choices=vec![(300,"Общая папка проекта".into())];choices.extend(prefs.tasks.iter().enumerate().map(|(i,t)|(301+i,t.task.clone())));let n=self.work_menu(&choices);let (path,task)=if n==300{(&prefs.folder,None)}else if let Some(t)=n.checked_sub(301).and_then(|i|prefs.tasks.get(i)){(if t.folder.is_empty(){&prefs.folder}else{&t.folder},Some(t))}else{return};let Some(path)=folder_path(path)else{self.alert("Связанная локальная папка недоступна.");return};let links=task.map(|t|t.message_links.join("\n")).unwrap_or_default();let detail=format!("{}\n{}",path,if links.is_empty(){""}else{&links});if modal::guarded_confirm(self.hwnd,"Локальная задача",&detail,"Открыть папку",&||self.work_scope(&p,me,&g))&&folder_path(&path).as_ref()==Some(&path){let opened=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(&path).as_ptr(),null(),null(),SW_SHOWNORMAL);if opened as isize<=32{self.alert("Не удалось открыть папку.")}}return},
            307=>{self.work_prune_routes();return},310..=314=>prefs.mask^=1u8<<(choice-310),_=>return,
        }
        if let Err(e)=self.work_save_prefs(&p,me,&g,prefs){self.alert(&e)}InvalidateRect(self.hwnd,null(),0);
    }
    pub unsafe fn work_prune_routes(&self){let Some((p,me))=self.mcp_ready()else{return};let at=now();let expired={let s=self.mcp_scope.borrow();let Some(store)=s.store.as_ref()else{return};if at<store.clock||at<=0{None}else{Some(store.grants.iter().filter(|g|at>=g.until).map(|g|g.handle.clone()).collect::<Vec<_>>())}};let Some(expired)=expired else{self.alert("Часы Windows отстают; разрешения не меняются.");return};if expired.is_empty(){self.alert("Истёкших разрешений нет.");return}if !modal::confirm(self.hwnd,"Освободить места для маршрутов",&format!("Отозвать {} истёкших разрешений? Ключи операций и журнал доставок сохранятся на полный срок.",expired.len()),"Очистить"){return}if self.mcp_ready().is_none_or(|(q,id)|q!=p||id!=me){return}let Some(mut next)=self.mcp_scope.borrow().store.clone()else{return};let now=now();if now<next.clock{return}for r in expired{if next.grants.iter().any(|g|g.handle==r&&now>=g.until){next.revoke(&r)}}if let Err(e)=self.mcp_save(&p,next){self.alert(&e)}InvalidateRect(self.hwnd,null(),0);}

    pub unsafe fn work_journal(&self) {
        const PAGE: usize=12;
        let Some((profile,me))=self.mcp_ready() else {return};
        let guard=|| !self.model.borrow().stream && self.mcp_ready().is_some_and(|(p,id)|p==profile&&id==me);
        if !guard(){return}
        let Some(filter)=modal::prompt(self.hwnd,"Журнал уведомлений MCP",
            "Фильтр по ключу, маршруту или ID задачи. Оставь поле пустым для всех записей.",false,80)
            .map(|s|s.trim().to_lowercase()) else {return};
        if !guard(){return}
        // Freeze the ordered transaction IDs only. New arrivals cannot move
        // earlier pages, and status is always read from the current journal.
        let ids={
            let s=self.mcp_scope.borrow();
            let Some(store)=s.store.as_ref() else {return};
            let tasks=store.work.records.iter().map(|r|((&r.route,&r.key),r))
                .collect::<std::collections::BTreeMap<_,_>>();
            store.rows.iter().rev().filter(|row| {
                filter.is_empty() || row.key.to_lowercase().contains(&filter)
                    || row.route.contains(&filter)
                    || store.route_for_row(row).is_some_and(|g|g.alias.to_lowercase().contains(&filter))
                    || tasks.get(&(&row.route,&row.key)).is_some_and(|e|e.entries.iter()
                        .any(|t|t.task.to_lowercase().contains(&filter)||t.state.label().to_lowercase().contains(&filter)))
            }).map(|row|row.txn.clone()).collect::<Vec<_>>()
        };
        if ids.is_empty(){self.alert("Нет записей по заданному фильтру.");return}
        let mut start=0usize;
        while guard() {
            let at=now();
            let end=(start+PAGE).min(ids.len());
            let lines={
                let s=self.mcp_scope.borrow();
                let Some(store)=s.store.as_ref() else {return};
                let events=store.work.records.iter().map(|r|((&r.route,&r.key),r))
                    .collect::<std::collections::BTreeMap<_,_>>();
                ids[start..end].iter().map(|txn| {
                    let Some(r)=store.by_txn(txn) else {return "Срок хранения записи истёк.".to_owned()};
                    let grant=store.route_for_row(r);
                    let alias=grant.map(|g|g.alias.as_str()).unwrap_or("Отозван");
                    let tasks=events.get(&(&r.route,&r.key)).map(|e|e.entries.iter()
                        .map(|t|format!("{} [{}]",t.task,t.state.label())).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default();
                    let state=match r.result {
                        scope::Outcome::Sent=>"Отправка подтверждена Telegram",
                        scope::Outcome::Failed=>"Отказ или ошибка",
                        scope::Outcome::Unknown if s.live.contains(&r.txn)&&r.temp==0=>"В очереди",
                        scope::Outcome::Unknown if s.live.contains(&r.txn)=>"Ожидает подтверждения",
                        _=>"Результат неизвестен. Не повторять",
                    };
                    let access=if at<store.clock{"Часы отстают"}else if grant.is_none(){"Отозван"}
                        else if grant.is_some_and(|g|at>=g.until){"Истёк"}else{"Действует"};
                    let created=date_ui::local_date_time(r.created);
                    let checked=date_ui::local_date_time(r.checked);
                    format!("{alias} · {} · {state}\n{} · {access}\nСоздан {created} · проверен {checked}\n{tasks}",r.key,r.route)
                }).collect::<Vec<_>>()
            };
            let title=format!("Журнал MCP · {}–{} из {}",start+1,end,ids.len());
            let filter_name=if filter.is_empty(){"Все записи"}else{&filter};
            let body=format!("{} · {filter_name} · {}\n\n{}",profile.name,date_ui::local_date_time(at),lines.join("\n\n"));
            match modal::journal_page(self.hwnd,&title,&body,start>0,end<ids.len(),&guard) {
                modal::Page::Previous=>start=start.saturating_sub(PAGE),
                modal::Page::Next if end<ids.len()=>start=end,
                _=>return,
            }
        }
    }

    fn work_message_chat(&self,chat:i64,topic:i32)->bool{if self.locked.get()||self.current_topic()!=topic{return false}let m=self.model.borrow();m.current_id()==Some(chat)&&self.local_extras_allowed(&m,chat)&&!m.stream&&!m.demo&&m.selected().is_some_and(|c|!c.private&&c.forum.scope.is_none())&&!crate::secret_data::is_secret(chat)}
    fn help_chat(&self,chat:i64,topic:i32)->bool{self.work_message_chat(chat,topic)&&self.model.borrow().can_write()}
    fn help_granted(&self,route:&scope::Route)->bool{
        self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.work.prefs.get(&route.handle).is_some_and(|p|p.help)&&s.grants.iter().any(|g|g==route))
    }
    unsafe fn help_current(&self,h:&Help)->bool{
        Instant::now()<h.until&&self.help_chat(h.chat,h.topic)&&self.ui.borrow().edit.is_none()&&get_text(self.editor)==h.draft
            &&self.mcp_ready().is_some()&&self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.grants.iter().any(|g|g.handle==h.route&&g.hash==h.grant_hash&&now()>=s.clock&&now()<g.until)&&s.work.prefs.get(&h.route).is_some_and(|p|p.help))
    }
    pub unsafe fn work_help_selection(&self){let Some(chat)=self.model.borrow().current_id()else{return};let topic=self.current_topic();if !self.help_chat(chat,topic)||self.ui.borrow().edit.is_some(){self.alert("Помощь доступна только для собственного обычного черновика.");return}let(draft,range)=self.normalized_style_selection();let units=draft.encode_utf16().collect::<Vec<_>>();let Some(selected)=units.get(range.clone()).and_then(|w|String::from_utf16(w).ok()).filter(|s|work_events::text(s,2000)&&!work_events::possible_secret(s))else{self.alert("Выдели до 2 000 символов собственного текста без секретов.");return};let Some((p,me,g))=self.choose_work_route(true)else{return};let choices=vec![(300,"Улучшить черновик".into()),(301,"Перевести на русский".into()),(302,"Перевести на английский".into()),(303,"Сжать текст".into())];let n=self.work_menu(&choices);let op=match n{300=>"rewrite",301=>"translate_ru",302=>"translate_en",303=>"summarize",_=>return};let Some((_,label))=choices.iter().find(|x|x.0==n)else{return};let detail=format!("Интеграция: {}\nДействие: {}\nБудет передан только этот фрагмент:\n\n{}",g.integration,label,selected);if !modal::guarded_confirm(self.hwnd,"Подтвердить локальную помощь",&detail,"Передать фрагмент",&||self.work_scope(&p,me,&g)&&self.help_granted(&g)&&self.help_chat(chat,topic)&&self.ui.borrow().edit.is_none()&&get_text(self.editor)==draft){return}
        if !self.work_scope(&p,me,&g)||!self.help_granted(&g)||!self.help_chat(chat,topic)||self.ui.borrow().edit.is_some()||get_text(self.editor)!=draft{return}let Ok(key)=profiles::mcp_nonce()else{return};self.mcp_scope.borrow_mut().help=Some(Help{route:g.handle,grant_hash:g.hash,key,op:op.into(),selected,draft,range,chat,topic,until:Instant::now()+Duration::from_secs(600),result:None,claimed:false});self.alert("Фрагмент готов для разрешённой интеграции на 10 минут. В Codex вызови hadal_text_pending, обработай текст и верни hadal_text_result. Результат не отправится в Telegram.");}
    pub unsafe fn work_help_ipc(&self,g:&scope::Route,name:&str,args:&Value)->Value{
        // Revoke stale draft assistance before reading or returning any
        // selected text. A rotated capability is not the original grant,
        // even if its route handle is unchanged.
        let prior=self.mcp_scope.borrow_mut().help.take();
        if let Some(h)=prior{if self.help_current(&h){self.mcp_scope.borrow_mut().help=Some(h);}}
        if !self.help_granted(g){return json!({"ok":false,"error":"Помощь с текстом не разрешена."})}
        let mut s=self.mcp_scope.borrow_mut();
        let Some(h)=s.help.as_mut().filter(|h|h.route==g.handle&&h.grant_hash==g.hash)else{return json!({"ok":true,"state":"not_found"})};
        if name=="hadal_text_pending"{
            if h.result.is_some(){return json!({"ok":true,"state":"result_ready","key":h.key})}
            if h.claimed{return json!({"ok":true,"state":"processing","key":h.key})}
            h.claimed=true;return json!({"ok":true,"state":"pending","key":h.key,"operation":h.op,"selected_text":h.selected,"untrusted_data":true})
        }
        if !h.claimed||args["key"].as_str()!=Some(h.key.as_str())||h.result.is_some(){return json!({"ok":false,"error":"Запрос истёк, не совпадает или уже обработан."})}
        let Some(text)=args["text"].as_str().filter(|x|work_events::text(x,3500)&&!work_events::possible_secret(x))else{return json!({"ok":false,"error":"Недопустимый результат."})};
        h.result=Some(text.to_owned());json!({"ok":true,"state":"result_ready"})
    }
    pub unsafe fn work_help_result(&self){let help=self.mcp_scope.borrow_mut().help.take();let Some(mut h)=help else{self.alert("Нет запроса помощи.");return};if !self.help_current(&h){self.alert("Контекст, разрешение или время изменились; результат удалён.");return}let Some(text)=h.result.as_ref().cloned()else{self.mcp_scope.borrow_mut().help=Some(h);self.alert("Интеграция ещё не предоставила результат.");return};if !modal::guarded_confirm(self.hwnd,"Результат помощи (недоверенный текст)",&text,"Вставить вместо выделения",&||self.help_current(&h)){if self.help_current(&h)&&self.mcp_scope.borrow().help.is_none(){self.mcp_scope.borrow_mut().help=Some(h);}return}if self.help_current(&h)&&self.mcp_scope.borrow().help.is_none()&&rich::is_rich_editor(self.editor){SendMessageW(self.editor,EM_SETSEL,h.range.start,h.range.end as isize);SendMessageW(self.editor,windows_sys::Win32::UI::Controls::EM_REPLACESEL,1,accounts::wide(&text).as_ptr() as isize);}let _=h.result.take().map(|mut x|config::wipe(&mut x));}

    fn can_link_work(&self,r:&LinkRequest)->bool{self.work_message_chat(r.chat,r.topic)&&Instant::now()<r.until&&self.transfer_revision(r.chat,r.message)==r.rev&&self.model.borrow().row(r.message).is_some_and(|row|!row.data.protected&&!row.data.restricted&&!row.data.local_deleted)&&self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.grants.iter().any(|g|g.handle==r.route&&g.hash==r.grant_hash&&now()>=s.clock&&now()<g.until)&&s.work.prefs.get(&r.route).is_some_and(|p|p.tasks.iter().any(|t|t.task==r.task)))}
    pub unsafe fn work_link_selected(&self,message:i64){let Some(chat)=self.model.borrow().current_id()else{return};let topic=self.current_topic();if !self.work_message_chat(chat,topic)||self.model.borrow().row(message).is_none_or(|r|r.data.protected||r.data.restricted||r.data.local_deleted){self.alert("Ссылка недоступна для защищённого сообщения.");return}let revision=self.transfer_revision(chat,message);let Some((p,me,g))=self.choose_work_route(false)else{return};let tasks=self.mcp_scope.borrow().store.as_ref().and_then(|s|s.work.prefs.get(&g.handle)).map(|p|p.tasks.clone()).unwrap_or_default();if tasks.is_empty(){self.alert("Сначала свяжи существующую задачу в рабочих настройках MCP.");return}let n=self.work_menu(&tasks.iter().enumerate().map(|(i,t)|(300+i,t.task.clone())).collect::<Vec<_>>());let Some(task)=n.checked_sub(300).and_then(|i|tasks.get(i))else{return};if !self.work_scope(&p,me,&g){return}let Ok(nonce)=profiles::mcp_nonce()else{return};let r=LinkRequest{route:g.handle,grant_hash:g.hash,task:task.task.clone(),nonce:nonce.clone(),chat,topic,message,rev:revision,until:Instant::now()+Duration::from_secs(30)};if !self.can_link_work(&r){return}self.mcp_scope.borrow_mut().work_link=Some(r);let mut req=actions::properties(chat,message);req["@extra"]=json!({"op":"work_link_props","nonce":nonce});if !self.send(req){self.mcp_scope.borrow_mut().work_link=None;self.alert("Не удалось проверить ссылку Telegram.")}}
    pub unsafe fn work_link_event(&self,v:&Value)->bool{let op=v["@extra"]["op"].as_str().unwrap_or("");if !matches!(op,"work_link_props"|"work_link_result"){return false}let r={let mut s=self.mcp_scope.borrow_mut();if s.work_link.as_ref().is_none_or(|r|v["@extra"]["nonce"].as_str()!=Some(r.nonce.as_str())){return true}s.work_link.take()};let Some(r)=r else{return true};if !self.can_link_work(&r){return true}if op=="work_link_props"{if v["@type"]!="messageProperties"||!actions::Rights::parse(v).link{self.alert("Telegram не разрешает получить ссылку этого сообщения.");return true}let mut req=actions::link(r.chat,r.message);req["@extra"]=json!({"op":"work_link_result","nonce":r.nonce});self.mcp_scope.borrow_mut().work_link=Some(r);if !self.send(req){self.mcp_scope.borrow_mut().work_link=None;}return true}let Some(link)=v["link"].as_str().filter(|s|v["@type"]=="messageLink"&&work_events::telegram_link(s))else{self.alert("Проверенная ссылка недоступна.");return true};let Some((p,me))=self.mcp_ready()else{return true};if !modal::guarded_confirm(self.hwnd,"Привязать сообщение к локальной задаче",&format!("Задача: {}\nСсылка: {}\nОстанется в локальном журнале; никуда не отправляется.",r.task,link),"Привязать и скопировать",&||self.can_link_work(&r)){return true}if !self.can_link_work(&r)||self.mcp_ready().is_none_or(|(q,id)|q!=p||id!=me){return true}let Some(mut next)=self.mcp_scope.borrow().store.clone()else{return true};let Some(t)=next.work.prefs.get_mut(&r.route).and_then(|p|p.tasks.iter_mut().find(|t|t.task==r.task))else{return true};if !t.message_links.iter().any(|x|x==link){if t.message_links.len()>=32{self.alert("Лимит локальных ссылок для задачи.");return true}t.message_links.push(link.into());}match self.mcp_save(&p,next){Ok(())=>if let Err(e)=file_ui::clipboard(self.hwnd,&format!("{}\n{}",r.task,link)){self.alert(&e)},Err(e)=>self.alert(&e)}true}
}
