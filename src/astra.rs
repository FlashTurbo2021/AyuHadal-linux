//! MCP has one explicit application/route grant per launch credential. All
//! sends are durably reserved before TDLib acceptance; no current/default path.
use super::*;
use crate::{mcp_scope as scope,mcp_state};
use serde_json::{json,Value};
use std::collections::BTreeSet;
fn fail(s:&str)->Value{json!({"ok":false,"error":s})}
fn now()->i64{crate::date_ui::now()}
fn n(v:&Value)->i64{live::number(v)}
#[derive(Clone,Debug,PartialEq,Eq)]struct Selection{chat:i64,kind:scope::Kind,topic:i32,topic_name:String,chat_name:String,reply_possible:bool}
impl App{
    pub(crate) unsafe fn retry_mcp_state(&self) {
        let Some(profile) = self.profile() else { return };
        let me = {
            let m = self.model.borrow();
            if self.locked.get() || !m.ready || m.demo || m.me <= 0 || !self.resume.borrow().loaded { return }
            m.me
        };
        {
            let current = self.mcp_scope.borrow();
            if current.saving() || current.store.is_some() || current.pending_send.is_some()
                || current.pending.is_some() || current.profile != profile.id || current.me != me { return }
        }
        // Never reconstruct a missing journal from the set of displayed targets.
        // Re-open the exact profile store and verify its owner before use.
        let mut next = mcp_state::Session::load_readonly(&profile, me);
        if !next.ready(&profile, me) {
            self.alert("Журнал MCP по-прежнему недоступен. Проверь доступ к данным этого профиля и свободное место. Если журнал повреждён, восстанови его из резервной копии. Отправки остаются заблокированы.");
            return;
        }
        next.prune_after_load(&profile, now(), self.hwnd as isize);
        let ok = next.ready(&profile, me);
        self.targets.replace(next.targets());
        self.mcp_scope.replace(next);
        if !ok { self.alert("Проверка записи журнала MCP не удалась. Отправки остаются заблокированы."); }
        self.redraw();
    }

    fn selection_for_grant(&self,saved:bool)->Option<Selection>{let m=self.model.borrow();if !m.ready||m.me<=0||m.demo{return None}if saved&&m.bot{return None}if saved{return Some(Selection{chat:m.me,kind:scope::Kind::Private(m.me),topic:0,topic_name:String::new(),chat_name:"Избранное".into(),reply_possible:false})}
        let c=m.selected()?;let d=c.real.as_ref()?;if !m.may_send(m.active)||c.forum.scope.is_some()||c.blocked||!c.send_as.is_null()&&crate::group_data::sender(&c.send_as)!=Some((false,m.me)){return None}
        let kind=match d.kind.as_str(){"private"|"saved"=>scope::Kind::Private(if d.kind=="saved"{m.me}else{c.peer_user}),"group" if c.supergroup>0=>scope::Kind::Super(c.supergroup),"group" if c.basic_group>0=>scope::Kind::Basic(c.basic_group),_=>return None};
        let topic=if m.is_forum(m.active){c.forum.active}else{0};if m.is_forum(m.active)&&topic<=0{return None}let topic_name=if topic>0{let t=c.forum.topics.iter().find(|t|t.id==topic&&!t.closed)?;scope::safe_label(&t.name,150)?}else{String::new()};let chat_name=scope::safe_label(&d.title,150)?;
        Some(Selection{chat:d.id,kind,topic,topic_name,chat_name,reply_possible:!m.bot&&!c.bot_dialog&&topic==0&&matches!(kind,scope::Kind::Private(peer) if peer>0&&peer!=m.me&&peer==d.id)})
    }
    pub(crate) fn mcp_ready(&self)->Option<(profiles::Profile,i64)>{if self.locked.get(){return None}let p=self.profile()?;let m=self.model.borrow();if !m.ready||m.me<=0||m.demo||{let s=self.mcp_scope.borrow();!s.ready(&p,m.me)||s.saving()}{return None}Some((p,m.me))}
    pub(crate) fn mcp_save(&self,p:&profiles::Profile,next:scope::Store)->Result<(),String>{let result=self.mcp_scope.borrow_mut().commit(p,next);self.targets.replace(self.mcp_scope.borrow().targets());result}
    unsafe fn mcp_copy_token(&self,mut token:String){let button=modal::confirm(self.hwnd,"Новый ключ интеграции","Ключ одноразово доступен здесь. Скопировать его в буфер обмена для настройки переменной окружения HADAL_MCP_TOKEN указанного приложения? Не вставляй его в обычный чат, историю агенту или инструмент MCP. При утрате нажми «Продлить и сменить ключ».","Скопировать");if button&&!self.locked.get(){if mcp_state::copy_capability(self.hwnd,&token).is_err(){if !self.locked.get()&&modal::confirm(self.hwnd,"Нет безопасного копирования","Windows не смогла отключить историю или облачную синхронизацию буфера. Показать ключ только в этом локальном окне вместо копирования?", "Показать локально")&&!self.locked.get(){let mut detail=format!("HADAL_MCP_TOKEN:\n{token}\n\nКлюч не был скопирован. Введи его вручную в локальную конфигурацию интеграции.");modal::confirm(self.hwnd,"Локальный ключ интеграции",&detail,"Закрыть");config::wipe(&mut detail);}}}config::wipe(&mut token);}
    pub unsafe fn astra_action(&self,action:usize){if self.busy.get()||self.locked.get(){return}
        if action==4{
            self.alert(&format!(
                "Hadal {} · Астра и MCP\n\n1. Открой нужный чат или открытую тему. Добавь маршрут и подтверди интеграцию.\n2. Скопируй ключ в переменную HADAL_MCP_TOKEN процесса, запускающего Hadal.exe --mcp. Ключ в запросы не вставляй.\n3. Вызови hadal_status и hadal_list_targets без параметров. Возьми route из targets[0].\n4. Для hadal_notify нужны route, уникальный key и text. Для hadal_notification_status передай те же route и key. При unknown проверь чат вручную.\n\nЛимиты — {}. Разрешение действует 30 дней. Ответы через Reply, рабочие события и помощь с выделенным текстом включаются отдельно.",
                env!("HADAL_BUILD"),scope::limits()));
            return
        }
        let Some((p,me))=self.mcp_ready()else{self.alert("Журнал MCP недоступен или профиль не подключён. Старые разрешения не используются. При повреждённом журнале не сбрасывай его: неизвестные отправки защищены от повторов.");return};
        self.busy.set(true);
        if matches!(action,1|2){let saved=action==2;let selected=self.selection_for_grant(saved);if let Some(sel)=selected{
                let application=modal::prompt(self.hwnd,"Приложение интеграции","Местное название, например Codex. Разрешение привязано к ключу этой интеграции и только выбранному маршруту.",false,48).and_then(|x|scope::safe_label(&x,48));
                let alias=application.as_ref().and_then(|_|modal::prompt(self.hwnd,"Название маршрута","Местное имя для интеграции, например «Телефон». Не идентификатор Telegram.",false,48)).and_then(|x|scope::safe_label(&x,48));
                if let (Some(application),Some(alias))=(application,alias){let replies=sel.reply_possible&&modal::confirm(self.hwnd,"Разрешить ответы с телефона?",&format!("Только первый текстовый ответ через Reply от этого конкретного пользователя (ID {}). Только на вопрос текущей интеграции и не более 24 часов. Запросы на произвольное чтение чата и выполнение команд запрещены.",sel.chat),"Разрешить ответы");
                    let detail=format!("Профиль: {} · аккаунт {me}\nИнтеграция: {application}\nМаршрут: {alias}\nЧат: {} · ID {}\nТема: {} · ID {}\n\nРазрешить этому локальному ключу отправлять только сюда уведомления 30 дней? Лимиты — {}. В группе или теме сообщения доступны участникам. Ответы через Reply: {}. Отзыв в настройках; уже принятая Telegram отправка не может быть гарантированно отменена.",p.name,sel.chat_name,sel.chat,if sel.topic==0{"Нет"}else{&sel.topic_name},sel.topic,scope::limits(),if replies{"Да"}else{"Нет"});
                    if modal::confirm(self.hwnd,"Разрешение интеграции MCP",&detail,"Разрешить")&&!self.locked.get()&&self.mcp_ready().is_some_and(|(q,id)|q==p&&id==me)&&self.selection_for_grant(saved).as_ref()==Some(&sel){
                        let result=(||->Result<String,String>{let mut store=self.mcp_scope.borrow().store.clone().ok_or("Журнал недоступен.")?;if store.grants.len()>=scope::MAX_GRANTS{return Err("Достигнут лимит 32 разрешений.".into())}let at=now();if at<=0||at<store.clock{return Err("Проверь системное время Windows.".into())}let mut token=profiles::mcp_token()?;let hash=match profiles::mcp_hash(&token){Ok(v)=>v,Err(e)=>{config::wipe(&mut token);return Err(e)}};let handle=match profiles::mcp_nonce(){Ok(v)=>format!("route_{v}"),Err(e)=>{config::wipe(&mut token);return Err(e)}};if store.grants.iter().any(|g|g.handle==handle||g.hash==hash){config::wipe(&mut token);return Err("Не удалось создать уникальный ключ.".into())}store.prune(at);store.grants.push(scope::Route{handle,alias,integration:application,chat:sel.chat,kind:sel.kind,topic:sel.topic,topic_name:sel.topic_name,chat_name:sel.chat_name,reply:replies,until:at+scope::SCOPE_TTL,hash});if let Err(e)=self.mcp_save(&p,store){config::wipe(&mut token);return Err(e)}Ok(token)})();match result{Ok(token)=>self.mcp_copy_token(token),Err(e)=>self.alert(&e)}
                    }
                }
            }else{self.alert("Выбери доступный обычный чат или конкретную открытую тему форума. Секретные чаты, каналы, комментарии и неопределённая общая лента форума не подходят.");}}
        else if action==3{if modal::confirm(self.hwnd,"Отозвать MCP-доступ","Удалить все разрешения интеграций этого профиля? Все ключи отправок остаются в журнале минимум 30 дней. Уже принятые TDLib отправки не повторяются.","Отозвать")&&self.mcp_ready().is_some_and(|(q,id)|q==p&&id==me){let store=self.mcp_scope.borrow().store.clone();if let Some(mut store)=store{store.revoke_all();if let Err(e)=self.mcp_save(&p,store){self.alert(&format!("{e}\nИзменение не сохранено. После перезапуска прежний ключ может остаться действующим, поэтому отзови его снова после устранения ошибки."));}}}}
        else if let Some(index)=action.checked_sub(100){let grant=self.mcp_scope.borrow().store.as_ref().and_then(|s|s.grants.get(index)).cloned();if let Some(g)=grant{let ggeo=self.geo.get();let items=vec![(201,"Продлить и сменить ключ…".into()),(202,"Отозвать разрешение…".into()),(203,"Показать область доступа".into())];match popup::show(self.hwnd,&items,ggeo.s(ggeo.w-360),ggeo.s(125)){
                201=>{let detail=format!("Продлить разрешение для {} к {} (ID {}, тема {}) ещё на 30 дней и сменить ключ? Старый ключ перестанет работать. История ключей отправки и route сохраняются.",g.integration,g.chat_name,g.chat,g.topic);if modal::confirm(self.hwnd,"Сменить ключ MCP",&detail,"Сменить")&&self.mcp_ready().is_some_and(|(q,id)|q==p&&id==me){let result=(||->Result<String,String>{let mut store=self.mcp_scope.borrow().store.clone().ok_or("Журнал недоступен.")?;let at=now();if at<store.clock||at<=0{return Err("Проверь системное время.".into())}let mut token=profiles::mcp_token()?;let hash=match profiles::mcp_hash(&token){Ok(v)=>v,Err(e)=>{config::wipe(&mut token);return Err(e)}};if store.grants.iter().any(|r|r.hash==hash){config::wipe(&mut token);return Err("Невозможно создать уникальный ключ.".into())}let Some(grant)=store.grants.iter_mut().find(|r|**r==g)else{config::wipe(&mut token);return Err("Разрешение изменилось.".into())};grant.hash=hash;grant.until=at+scope::SCOPE_TTL;store.prune(at);if let Err(e)=self.mcp_save(&p,store){config::wipe(&mut token);return Err(e)}Ok(token)})();match result{Ok(token)=>self.mcp_copy_token(token),Err(e)=>self.alert(&e)}}},
                202=>{if modal::confirm(self.hwnd,"Отозвать MCP-доступ",&format!("Отозвать разрешение {} / {}? Новые запросы и повторные отправки не допускаются.",g.integration,g.alias),"Отозвать")&&self.mcp_ready().is_some_and(|(q,id)|q==p&&id==me){let store=self.mcp_scope.borrow().store.clone();if let Some(mut store)=store{store.revoke(&g.handle);if let Err(e)=self.mcp_save(&p,store){self.alert(&format!("{e}\nИзменение не сохранено. После перезапуска прежний ключ может остаться действующим, поэтому отзови его снова после устранения ошибки."));}}}},
                203=>self.alert(&format!("Профиль {} · аккаунт {me}\nИнтеграция {}\nМаршрут {}\nЧат {} · ID {}\nТема {} · ID {}\nОтветы: {}\nОставшийся срок: {} ч",p.name,g.integration,g.handle,g.chat_name,g.chat,g.topic_name,g.topic,if g.reply{"да"}else{"нет"},(g.until-now()).max(0)/3600)),_=>{}
            }}}
        self.busy.set(self.locked.get());InvalidateRect(self.hwnd,null(),0);
    }
    pub unsafe fn ipc(&self){let Some(msg)=self.endpoint.borrow().as_ref().and_then(|r|r.try_recv().ok())else{return};if msg.expired(){return}
        if msg.value["op"]=="reply_notice_token"&&msg.value["version"]==1&&msg.value.as_object().is_some_and(|o|o.len()==3){
            let done=msg.value["token"].as_str().is_some_and(|token|self.reply_system_notice(token));
            msg.respond(json!({"activated":done}));return
        }
        if msg.value["op"]=="open_notice_token"&&msg.value["version"]==1&&msg.value.as_object().is_some_and(|o|o.len()==3){
            let done=msg.value["token"].as_str().is_some_and(|token|self.open_system_notice(token));
            msg.respond(json!({"activated":done}));return
        }
        if msg.value==json!({"op":"existing_window","version":1}){msg.respond(json!({"running":true}));return}
        if msg.value==json!({"op":"activate_existing_window","version":1}){self.tray_restore();msg.respond(json!({"activated":true}));return}
        self.mcp_receive(msg);
    }
    unsafe fn mcp_receive(&self,msg:bridge::Pending){
        let Some((p,_me))=self.mcp_ready()else{msg.respond(fail(if self.mcp_scope.borrow().saving(){"Журнал сохраняется. Отправка не выполнена; проверь статус ключа позже."}else{"Hadal заблокирован, профиль не готов или журнал MCP недоступен."}));return};let v=&msg.value;
        if v.as_object().is_none_or(|o|o.len()!=3||!o.keys().all(|k|matches!(k.as_str(),"name"|"arguments"|"capability"))){msg.respond(fail("Некорректный запрос интеграции."));return}
        let name=v["name"].as_str().unwrap_or("");let args=&v["arguments"];if !mcp::validate(name,args){msg.respond(fail("Обязательны разрешённые route и key; устаревшие псевдонимы не принимаются."));return}
        let Some(cap)=v["capability"].as_str().filter(|s|scope::token(s))else{msg.respond(fail("Нет действующего разрешения приложения."));return};let Ok(hash)=profiles::mcp_hash(cap)else{msg.respond(fail("Нет действующего разрешения приложения."));return};let at=now();let route=args["route"].as_str();let grant=self.mcp_scope.borrow().store.as_ref().and_then(|s|s.auth(&hash,route,at)).cloned();let Some(grant)=grant else{msg.respond(fail("Маршрут не принадлежит действующему разрешению этого профиля/приложения."));return};
        if name=="hadal_status"{msg.respond(json!({"ok":true,"connected":self.model.borrow().connected,"authorized":true,"version":env!("HADAL_BUILD"),"scope":grant.public()}));return}
        if name=="hadal_list_targets"{msg.respond(json!({"ok":true,"targets":[grant.public()]}));return}
        if matches!(name,"hadal_text_pending"|"hadal_text_result"){let result=self.work_help_ipc(&grant,name,args);msg.respond(result);return}
        let key=args["key"].as_str().unwrap_or("");if matches!(name,"hadal_notification_status"|"hadal_question_status"){let result=self.mcp_scope.borrow().status(&grant.handle,key,at,name=="hadal_question_status");msg.respond(result);return}
        let ask=name=="hadal_ask";if ask&&(!grant.reply||p.bot){msg.respond(fail("Ответы не разрешены для этого личного маршрута."));return}
        let prefs=self.mcp_scope.borrow().store.as_ref().and_then(|s|s.work.prefs.get(&grant.handle)).cloned().unwrap_or_default();
        let event_body=if name=="hadal_task_events"{let Some(events)=crate::work_events::events(&args["events"])else{msg.respond(fail("Некорректный пакет рабочих событий."));return};match prefs.route_body(&events){Ok(Some((body,_)))=>Some(body),Ok(None)=>{msg.respond(json!({"ok":true,"state":"filtered","route":grant.handle}));return},Err(e)=>{msg.respond(fail(e));return}}}else{None};
        let body=event_body.as_deref().unwrap_or_else(||args["text"].as_str().unwrap_or(""));
        let Ok(fingerprint)=profiles::mcp_payload_hash(&grant.handle,key,ask,body)else{msg.respond(fail("Не удалось проверить идентичность текста запроса."));return};
        let duplicate={let state=self.mcp_scope.borrow();state.store.as_ref().and_then(|s|s.find(&grant.handle,key)).filter(|r|at<r.created.saturating_add(scope::RETENTION)).map(|r|if r.same_payload(ask,&fingerprint){state.status(&grant.handle,key,at,ask)}else{fail("Конфликт: тот же route/key использован с другим текстом или типом операции. Сообщение не отправлено.")})};if let Some(mut result)=duplicate{result["duplicate"]=json!(true);msg.respond(result);return}
        if self.busy.get()||IsWindowEnabled(self.hwnd)==0||!self.model.borrow().connected{msg.respond(fail("Hadal занят или Telegram не подключён; отправка не выполнена."));return}
        let suspicious=crate::work_events::possible_secret(body);if prefs.preview||suspicious{let info=format!("Интеграция: {}\nАдресат: {} · тема {}\n{}\n\n{}",grant.integration,grant.chat_name,grant.topic,if suspicious{"Возможный секрет в тексте. Проверь перед отправкой."}else{"Ручное подтверждение настроено для этого маршрута."},body);if !modal::guarded_confirm(self.hwnd,"Проверить отправляемое уведомление",&info,"Отправить",&||!msg.expired()&&self.mcp_ready().is_some_and(|(q,_)|q==p)&&self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.auth(&hash,Some(&grant.handle),now())==Some(&grant))){msg.respond(fail("Отправка не подтверждена."));return}}
        let Ok(seq)=profiles::mcp_nonce()else{msg.respond(fail("Не удалось создать идентификатор проверки."));return};let pending=mcp_state::PendingRoute{msg,route:grant,seq,phase:1,regular:false,body_hash:fingerprint,reviewed:prefs.preview||suspicious};self.mcp_query(pending,json!({"@type":"getChat"}));
    }
    fn mcp_query(&self,pending:mcp_state::PendingRoute,mut request:Value){
        if request["@type"]=="getChat"{request["chat_id"]=json!(pending.route.chat);}request["@extra"]=json!({"op":"mcp_check","seq":pending.seq,"phase":pending.phase});let mut state=self.mcp_scope.borrow_mut();state.sweep();if state.pending.is_some(){drop(state);pending.msg.respond(fail("Предыдущая проверка ещё не завершилась."));return}state.pending=Some(pending);drop(state);if !self.send(request){if let Some(p)=self.mcp_scope.borrow_mut().pending.take(){p.msg.respond(fail("Не удалось проверить разрешённый маршрут. Отправка не выполнена."));}}
    }
    unsafe fn mcp_check_event(&self,v:&Value){let ex=&v["@extra"];let pending={let mut s=self.mcp_scope.borrow_mut();if s.pending.as_ref().is_none_or(|p|ex["seq"].as_str()!=Some(&p.seq)||ex["phase"]!=p.phase){return}s.pending.take()};let Some(mut pending)=pending else{return};if pending.msg.expired(){return}let Some((p,me))=self.mcp_ready()else{pending.msg.respond(fail("Профиль изменился."));return};if v["@type"]=="error"{pending.msg.respond(fail("Telegram не подтвердил права или существование маршрута."));return}
        if pending.phase==1{if !pending.route.valid_chat(v,me){pending.msg.respond(fail("Чат, отправитель или разрешённые свойства маршрута изменились."));return}pending.regular=v["permissions"]["can_send_basic_messages"]==true;
            let request=match pending.route.kind{scope::Kind::Private(user)=>{pending.phase=4;json!({"@type":"getUser","user_id":user})},scope::Kind::Basic(id)=>{pending.phase=2;json!({"@type":"getBasicGroup","basic_group_id":id})},scope::Kind::Super(id)=>{pending.phase=2;json!({"@type":"getSupergroup","supergroup_id":id})}};self.mcp_query(pending,request);return
        }
        if pending.phase==2{if !pending.route.member_allowed(v,pending.regular){pending.msg.respond(fail("Права группы или тип форума изменились. Отправка не выполнена."));return}if pending.route.topic>0{pending.phase=3;let request=json!({"@type":"getForumTopic","chat_id":pending.route.chat,"forum_topic_id":pending.route.topic});self.mcp_query(pending,request);return}}
        else if pending.phase==3{if !pending.route.valid_topic(v){pending.msg.respond(fail("Разрешённая тема закрыта, скрыта или недоступна."));return}}
        else if pending.phase==4{let ask=pending.msg.value["name"]=="hadal_ask";if !pending.route.valid_peer(v,ask,me){pending.msg.respond(fail("Получатель личного диалога недоступен или не соответствует разрешению ответов."));return}}
        else{pending.msg.respond(fail("Некорректная проверка маршрута."));return}
        self.mcp_commit_send(pending,p,me);
    }
    unsafe fn mcp_commit_send(&self,pending:mcp_state::PendingRoute,p:profiles::Profile,me:i64){if pending.msg.expired(){return}let at=now();if self.busy.get()||self.locked.get()||!self.model.borrow().connected||self.profile().as_ref()!=Some(&p)||self.model.borrow().me!=me||IsWindowEnabled(self.hwnd)==0{pending.msg.respond(fail("Сеанс изменился; отправка не выполнена."));return}
        {let m=self.model.borrow();if let Some(&i)=m.ids.get(&pending.route.chat){if let Some(c)=m.chats.get(i){let sender_changed=!c.send_as.is_null()&&crate::group_data::sender(&c.send_as)!=Some((false,me));let topic_closed=pending.route.topic>0&&c.forum.topics.iter().any(|t|t.id==pending.route.topic&&(t.closed||scope::safe_label(&t.name,150).as_deref()!=Some(&pending.route.topic_name)));if c.blocked||sender_changed||topic_closed{drop(m);pending.msg.respond(fail("Условия отправки изменились после проверки. Сообщение не отправлено."));return}}}}
        let cap=pending.msg.value["capability"].as_str().unwrap_or("");let Ok(hash)=profiles::mcp_hash(cap)else{pending.msg.respond(fail("Разрешение недоступно."));return};let Some(mut next)=self.mcp_scope.borrow().store.clone()else{pending.msg.respond(fail("Журнал MCP недоступен."));return};if next.auth(&hash,Some(&pending.route.handle),at)!=Some(&pending.route){pending.msg.respond(fail("Разрешение отозвано или изменилось."));return}
        let args=&pending.msg.value["arguments"];let key=args["key"].as_str().unwrap_or("");let ask=pending.msg.value["name"]=="hadal_ask";
        let work=if pending.msg.value["name"]=="hadal_task_events"{let prefs=next.work.prefs.get(&pending.route.handle).cloned().unwrap_or_default();let Some(events)=crate::work_events::events(&args["events"])else{pending.msg.respond(fail("Некорректные данные события."));return};match prefs.route_body(&events){Ok(Some(value))=>Some(value),_=>{pending.msg.respond(fail("Настройки рабочего маршрута изменились; ничего не отправлено."));return}}}else{None};
        let body=work.as_ref().map(|(s,_)|s.as_str()).unwrap_or_else(||args["text"].as_str().unwrap_or(""));if !pending.reviewed&&(next.work.prefs.get(&pending.route.handle).is_some_and(|p|p.preview)||crate::work_events::possible_secret(body)){pending.msg.respond(fail("Требуется новый локальный предпросмотр; отправка отменена."));return}let mut text=if ask{format!("Астра · вопрос\n\n{body}\n\nОтветь именно через «Ответить» на это сообщение в течение 24 часов.")}else{format!("Астра\n\n{body}")};if text.encode_utf16().count()>self.text_limits().text{config::wipe(&mut text);pending.msg.respond(fail("Превышен лимит текста Telegram."));return}
        let Ok(fingerprint)=profiles::mcp_payload_hash(&pending.route.handle,key,ask,body)else{config::wipe(&mut text);pending.msg.respond(fail("Не удалось вычислить отпечаток операции."));return};if fingerprint!=pending.body_hash{config::wipe(&mut text);pending.msg.respond(fail("Содержание изменилось после проверки; отправка отменена."));return}if let Err(e)=next.reserve(&pending.route,key,&pending.seq,&fingerprint,ask,at){config::wipe(&mut text);pending.msg.respond(fail(&e));return}if let Some((_,entries))=work{next.work.records.push(crate::work_events::EventRecord{route:pending.route.handle.clone(),key:key.to_owned(),entries});}
        // Durably reserve unknown in the ordered journal worker before the
        // first irreversible queue call. While saving, external MCP requests
        // cannot observe tentative rows, and UI stays responsive.
        let mut req=network::text_request(pending.route.chat,&text,0);config::wipe(&mut text);req["topic_id"]=pending.route.topic_value();req["@extra"]=json!({"op":"mcp_send","txn":pending.seq,"chat":pending.route.chat,"topic":pending.route.topic});
        {let mut s=self.mcp_scope.borrow_mut();if s.pending_send.is_some(){config::clear_value(&mut req);pending.msg.respond(fail("Предыдущая отправка ещё сохраняется."));return}
            match s.begin_async(&p,next,self.hwnd as isize){
                Ok(revision)=>s.pending_send=Some(mcp_state::PendingSend{msg:Some(pending.msg),request:req,route:pending.route,txn:pending.seq,profile:p.id,me,revision,cancelled:false}),
                Err(e)=>{config::clear_value(&mut req);pending.msg.respond(fail(&e));return}
            }
        }
        self.mcp_writer_event();
    }
    pub(crate) unsafe fn mcp_writer_event(&self){
        let Some(p)=self.profile()else{return};
        let (send,confirmed,error)={let mut s=self.mcp_scope.borrow_mut();let result=s.poll(&p,self.hwnd as isize);
            if s.saving(){return}
            let error=result.err().or_else(||s.error.clone());let confirmed=if error.is_none(){std::mem::take(&mut s.confirmed)}else{vec![]};
            let send=if error.is_some()||s.pending_send.as_ref().is_some_and(|x|x.revision<=s.durable_revision()){s.pending_send.take()}else{None};
            (send,confirmed,error)
        };
        for chat in confirmed{self.count_send(chat,false);}
        let Some(mut send)=send else{return};let Some(msg)=send.msg.take()else{return};
        let cap=msg.value["capability"].as_str().unwrap_or("");let hash=profiles::mcp_hash(cap).ok();let at=now();
        let model_ok={let m=self.model.borrow();m.connected&&m.ready&&m.me==send.me&&m.ids.get(&send.route.chat).and_then(|i|m.chats.get(*i)).is_none_or(|c|{
            !c.blocked&&(c.send_as.is_null()||crate::group_data::sender(&c.send_as)==Some((false,send.me)))&&!(send.route.topic>0&&c.forum.topics.iter().any(|t|t.id==send.route.topic&&(t.closed||scope::safe_label(&t.name,150).as_deref()!=Some(&send.route.topic_name))))
        })};
        let allowed=error.is_none()&&!send.cancelled&&!msg.expired()&&!self.locked.get()&&!self.busy.get()&&IsWindowEnabled(self.hwnd)!=0&&send.profile==p.id&&model_ok&&hash.as_ref().is_some_and(|hash|self.mcp_scope.borrow().store.as_ref().is_some_and(|s|s.auth(hash,Some(&send.route.handle),at)==Some(&send.route)));
        if !allowed||!self.send(std::mem::take(&mut send.request)){
            let _=self.mcp_scope.borrow_mut().fail_before_enqueue(&p,&send.txn,self.hwnd as isize);
            msg.respond(fail(error.as_deref().unwrap_or("Запрос не поставлен в очередь. Ключ сохранён; не повторяй его автоматически.")));return
        }
        self.mcp_scope.borrow_mut().live.insert(send.txn.clone());msg.respond(json!({"ok":true,"state":"queued","route":send.route.handle,"duplicate":false}));
    }

    pub unsafe fn mcp_event(&self,v:&Value)->bool{
        if self.work_link_event(v){return true}
        let op=v["@extra"]["op"].as_str().unwrap_or("");if op=="mcp_check"{self.mcp_check_event(v);return true}
        let ty=v["@type"].as_str().unwrap_or("");let me=self.model.borrow().me;let pending_revoked={let mut s=self.mcp_scope.borrow_mut();if let Some(send)=s.pending_send.as_mut(){if send.route.pending_invalidated(v,send.msg.as_ref().is_some_and(|m|m.value["name"]=="hadal_ask"),me){send.cancelled=true;}}let revoke=s.pending.as_ref().is_some_and(|p|p.route.pending_invalidated(v,p.msg.value["name"]=="hadal_ask",me));if revoke{s.pending.take()}else{None}};if let Some(p)=pending_revoked{p.msg.respond(fail("Условия маршрута изменились во время проверки."));}if op!="mcp_send"&&!matches!(ty,"updateMessageSendSucceeded"|"updateMessageSendFailed"|"updateDeleteMessages"|"updateNewMessage"|"updateMessageContent"|"updateMessageEdited"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateChatBlockList"){return false}
        let Some(p)=self.profile()else{return false};let mut s=self.mcp_scope.borrow_mut();if !s.ready(&p,me){return false}
        let at=now();let delivery=scope::Delivery::parse(v);
        let Some(store)=s.store.as_ref()else{return false};
        if !store.journal_update_relevant(v,at,me,delivery.as_ref()){
            // A delivery can race ahead of the send response: keep only
            // transactions that were already enqueued, without copying store.
            if let Some(d)=delivery{
                let txns=store.rows.iter().filter(|r|r.result==scope::Outcome::Unknown&&r.chat==d.chat&&r.temp==0&&s.live.contains(&r.txn)).map(|r|r.txn.clone()).collect::<BTreeSet<_>>();
                s.early.record(d,txns);
            }
            return false
        }
        let mut next=store.clone();let mut changed=false;let mut confirmed=None;
        if op=="mcp_send"{let txn=v["@extra"]["txn"].as_str().unwrap_or("");if let Some(row)=next.by_txn_mut(txn).filter(|r|r.result==scope::Outcome::Unknown){let ty=v["@type"].as_str().unwrap_or("");if ty=="error"&&n(&v["@extra"]["chat"])==row.chat{row.result=scope::Outcome::Failed;changed=true}else if ty=="message"&&v["is_outgoing"]==true&&n(&v["chat_id"])==row.chat&&if row.topic>0{v["topic_id"]["@type"]=="messageTopicForum"&&n(&v["topic_id"]["forum_topic_id"])==i64::from(row.topic)}else{v["topic_id"].is_null()}{let id=n(&v["id"]);match v["sending_state"]["@type"].as_str(){Some("messageSendingStatePending") if id!=0=>{row.temp=id;s.early.consume(row);changed=true},Some("messageSendingStateFailed")=>{row.result=scope::Outcome::Failed;changed=true},None if v["sending_state"].is_null()&&id>0=>{row.result=scope::Outcome::Sent;row.final_id=id;changed=true},_=>{}}}if row.result==scope::Outcome::Sent{confirmed=Some(row.chat);}if row.result!=scope::Outcome::Unknown||row.temp==0&&!changed{s.live.remove(txn);s.early.clear(txn);}}}
        else if let Some(d)=delivery{if let Some(index)=next.delivery_index(&d){next.invalidate_index();let row=&mut next.rows[index];d.finish(row);if row.result==scope::Outcome::Sent{confirmed=Some(row.chat);}s.live.remove(&row.txn);s.early.clear(&row.txn);changed=true}else{let txns=next.rows.iter().filter(|r|r.result==scope::Outcome::Unknown&&r.chat==d.chat&&r.temp==0&&s.live.contains(&r.txn)).map(|r|r.txn.clone()).collect::<BTreeSet<_>>();s.early.record(d,txns);}}
        else if v["@type"]=="updateDeleteMessages"&&v["from_cache"]==false{let chat=n(&v["chat_id"]);if let Some(ids)=v["message_ids"].as_array(){let indices=ids.iter().flat_map(|id|next.message_indices(chat,n(id))).collect::<BTreeSet<_>>();next.invalidate_index();for i in indices{let row=&mut next.rows[i];if row.result==scope::Outcome::Unknown&&row.chat==chat&&row.temp!=0&&ids.iter().any(|id|n(id)==row.temp){row.result=scope::Outcome::Failed;s.live.remove(&row.txn);s.early.clear(&row.txn);changed=true;}if row.question&&row.chat==chat&&(!row.question_closed||row.answer.is_some())&&ids.iter().any(|id|row.final_id>0&&n(id)==row.final_id||row.answer_id>0&&n(id)==row.answer_id){row.wipe_answer();row.question_closed=true;changed=true;}}}}
        else if matches!(ty,"updateMessageContent"|"updateMessageEdited"){let chat=n(&v["chat_id"]);let id=n(&v["message_id"]);if id>0{let indices=next.message_indices(chat,id);next.invalidate_index();for i in indices{let row=&mut next.rows[i];if row.question&&row.chat==chat&&(row.final_id==id||row.answer_id==id)&&(!row.question_closed||row.answer.is_some()){row.wipe_answer();row.question_closed=true;changed=true;}}}}
        else if (ty=="updateChatHasProtectedContent"&&v["has_protected_content"]==true)||(ty=="updateChatMessageAutoDeleteTime"&&n(&v["message_auto_delete_time"])>0)||(ty=="updateChatBlockList"&&!v["block_list"].is_null()){let chat=n(&v["chat_id"]);let indices=next.chat_indices(chat);next.invalidate_index();for i in indices{let row=&mut next.rows[i];if row.question&&row.chat==chat&&(!row.question_closed||row.answer.is_some()){row.wipe_answer();row.question_closed=true;changed=true;}}}
        else if next.accept_reply(v,at,me){changed=true}
        if changed{next.clock=next.clock.max(at);if let Some(prev)=s.store.as_ref(){for row in &mut next.rows{if let Some(old)=prev.find(&row.route,&row.key){if row.result!=old.result||row.temp!=old.temp||row.final_id!=old.final_id||row.question_closed!=old.question_closed||row.answer_id!=old.answer_id{row.checked=next.clock.max(row.created);}}}}let queued=s.begin_async(&p,next,self.hwnd as isize).is_ok();if queued{if let Some(chat)=confirmed{s.confirmed.push(chat);}}drop(s);self.mcp_writer_event();}false
    }
    pub fn mcp_tick(&self){let mut s=self.mcp_scope.borrow_mut();s.sweep();let Some(p)=self.profile()else{return};let at=now();if let Some(store)=s.store.as_ref().filter(|store|store.journal_prune_due(at)){let mut next=store.clone();next.prune(at);let _=s.begin_async(&p,next,self.hwnd as isize);}}
    pub fn queue_message(
        &self,
        chat: i64,
        body: &str,
        key: Option<&str>,
        manual: bool,
    ) -> Result<(), String> {
        let article=manual && self.article_mode();
        if chat == 0
            || body.trim().is_empty()
            || (!article && body.encode_utf16().count() > self.text_limits().text)
            || !self.model.borrow().ready
        {
            return Err("Отправка недоступна или превышен лимит текста.".into());
        }
        // Legacy MCP alias/key path is intentionally unavailable. The normal
        // composer has its own Book; scoped automation uses the durable ledger.
        if !manual||key.is_some(){return Err("MCP требует отдельный защищённый маршрут и журнал.".into())}
        let target=self.composition_target(chat,self.ui.borrow().reply)?;
        let fmt=crate::rich::adjust(&self.ui.borrow().format,body);
        let rich_input=if article {
            Some((self.article_input(body,&fmt)?,self.article_locks(&fmt)?))
        }else{None};
        let seq = self
            .book
            .borrow_mut()
            .allocate(chat, key, if manual { body } else { "" })?;
        let mut request = network::text_request(chat, body, seq);
        if manual {
            if !self.send_mode_valid(){self.book.borrow_mut().cancel(seq);return Err("Время отправки прошло.".into())}
            self.apply_send_mode(&mut request);
            if let Some((content,locks))=rich_input{
                self.book.borrow_mut().hold_article(seq,locks);
                request["input_message_content"]=content;
            }else{
                request["input_message_content"]["text"]["entities"] = fmt["entities"].clone();
                request["input_message_content"]["link_preview_options"] = crate::articles::preview_options(&fmt, false);
            }
            self.book.borrow_mut().format(seq, fmt);
            self.bind_topic(&mut request);
            self.book.borrow_mut().set_topic(seq, self.current_topic());
            if let Some(id) = self.ui.borrow().reply {
                self.book.borrow_mut().reply(seq, id);
                self.bind_reply(&mut request, id);
            }
            request["topic_id"]=target.clone();self.book.borrow_mut().destination(seq,chat,self.current_topic(),&target);
        }
        if !self.send(request) {
            self.book.borrow_mut().cancel(seq);
            return Err("Очередь Telegram недоступна.".into());
        }
        Ok(())
    }
}
