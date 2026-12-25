use super::*;
use crate::{chat_tabs_data::{Key,Tabs},nav_data::{self,View},unique_data::{self as ud,Local,Queued,Set}};
use serde_json::{json,Value};
#[path="portable_backup.rs"]mod backup;
type Scope=(profiles::Profile,i64);
impl App{
 fn unique_scope(&self)->Option<Scope>{let m=self.model.try_borrow().ok()?;if self.locked.get()||self.banner.session_locked.get()||!m.ready||m.demo||m.bot||m.stream||m.me<=0||!self.resume.try_borrow().is_ok_and(|r|r.loaded&&!r.load_failed){return None}Some((self.profile()?,m.me))}
 fn unique_same(&self,s:&Scope)->bool{self.unique_scope().as_ref()==Some(s)}
 fn unique_get(&self,s:&Scope)->Result<Local,String>{
  if !self.unique_same(s){return Err("Профиль изменился.".into())}
  let result=(||{let mut v=profiles::unique_store(&s.0,s.1,None)?;let parsed=Local::load(&v);config::clear_value(&mut v);parsed.ok_or::<String>("Локальная очередь или наборы повреждены. Старый файл оставлен без изменений.".into())})();
  let mut r=self.resume.borrow_mut();r.unique_scope_refs_ready=result.is_ok();if let Ok(state)=&result{r.unique_scope_refs=state.scope_keys();}result
 }
 fn unique_put(&self,s:&Scope,state:&Local)->Result<(),String>{if !self.unique_same(s){return Err("Профиль изменился.".into())}let mut v=state.packet();let result=profiles::unique_store(&s.0,s.1,Some(&v));config::clear_value(&mut v);if result.is_ok(){let mut r=self.resume.borrow_mut();r.unique_scope_refs=state.scope_keys();r.unique_scope_refs_ready=true;}result.map(|_|())}
 unsafe fn unique_choice(&self,rows:&[(usize,String)])->usize{let g=self.geo.get();let old=self.busy.replace(true);let n=popup::show(self.hwnd,rows,g.s((g.side+16).min(g.w-100)),g.s(100));self.busy.set(old||self.locked.get());if self.locked.get()||self.banner.session_locked.get(){0}else{n}}
 unsafe fn unique_name(&self,s:&Scope,title:&str)->Option<String>{let old=self.busy.replace(true);let n=modal::prompt(self.hwnd,title,"До 64 знаков. Название хранится только локально.",false,64);self.busy.set(old||self.locked.get());n.map(|s|s.trim().to_owned()).filter(|n|ud::name(n)&&self.unique_same(s))}
 fn unique_key_valid(&self,k:Key)->bool{let m=self.model.borrow();let Some(c)=m.ids.get(&k.chat).and_then(|i|m.chats.get(*i))else{return false};if c.private||!self.resume.borrow().dev_archive.policy.allowed(k.chat){return false}if k.topic>0{c.forum.topics.iter().any(|t|t.id==k.topic)}else if k.topic<0{m.group_state.scopes.get(&k.topic).is_some_and(|s|s.chat==k.chat)}else{true}}
 fn unique_target(&self,k:Key)->Option<Value>{if !self.unique_key_valid(k){return None}if k.topic>=0{return Some(crate::topics::target(k.topic))}let m=self.model.borrow();Some(m.group_state.scopes.get(&k.topic)?.target())}
 fn unique_navigation_allowed(&self)->bool{let ui=self.ui.borrow();ui.forward.is_empty()&&ui.zoom.is_none()&&ui.edit.as_ref().is_none_or(|e|!e.sending)&&ui.recording.is_none()}
 fn unique_key_now(&self)->Option<Key>{let m=self.model.borrow();Some(Key{chat:m.current_id()?,topic:m.selected()?.forum.active})}
 fn unique_snapshot(&self,name:String)->Result<Set,String>{
  let mut tabs=self.resume.borrow().tabs.clone();let now=self.unique_key_now();if tabs.rows.is_empty(){if let Some(k)=now{tabs.add(k);}}
  if tabs.rows.is_empty()||tabs.rows.iter().any(|k|!self.unique_key_valid(*k)){return Err("Сначала открой обычные доступные вкладки. Неизвестные/закрытые темы не сохраняются.".into())}
  let view=self.nav_current_view().filter(|v|tabs.rows.contains(&Key{chat:v.key.chat,topic:v.key.topic}));Ok(Set{name,tabs,view})
 }
 unsafe fn unique_activate(&self,s:&Scope,data:&mut Local,i:usize)->Result<(),String>{
  if !self.unique_same(s){return Err("Профиль изменился.".into())}let set=data.sets.get(i).ok_or("Набор не найден.")?.clone();
  let tabs=Tabs{rows:set.tabs.rows.iter().copied().filter(|k|self.unique_key_valid(*k)).collect()};
  if tabs.rows.is_empty(){return Err("Пока нет подтверждённых доступных вкладок из набора. Открой список чатов и обнови доступ.".into())}
  let skipped=set.tabs.rows.len()-tabs.rows.len();let v=set.view.filter(|v|tabs.rows.contains(&Key{chat:v.key.chat,topic:v.key.topic})).unwrap_or_else(||View::latest(nav_data::Key{chat:tabs.rows[0].chat,topic:tabs.rows[0].topic}));
  if !self.approve("Открыть рабочий набор",&format!("«{}»: {} вкладок. Недоступных пропущено: {}. Открывается только выбранный контекст, остальные останутся ссылками. Текущие вкладки заменяются; изменения предыдущего набора сохраняются через «Обновить».",set.name,tabs.rows.len(),skipped),"Открыть"){return Ok(())}
  if !self.unique_same(s)||!tabs.rows.iter().all(|k|self.unique_key_valid(*k)){return Err("Контекст изменился.".into())}
  if !self.unique_navigation_allowed(){return Err("Заверши пересылку, запись или редактирование перед сменой набора.".into())}if !self.attachment_wait(){return Ok(())}
  if !self.unique_same(s){return Err("Профиль изменился.".into())}
  let old=self.resume.borrow().tabs.clone();let old_active=data.active.clone();data.active=Some(set.name);
  self.unique_put(s,data)?;
  {let mut r=self.resume.borrow_mut();r.tabs=tabs;r.tab_pending=None;r.tab_metadata.clear();r.tab_probe=None;}
  if let Err(e)=self.checkpoint(){self.resume.borrow_mut().tabs=old;data.active=old_active;let _=self.unique_put(s,data);return Err(e)}
  if self.panel.open(){self.close_settings();}self.nav_leave_current(true);let ok=self.nav_restore_view(v);self.redraw();if !ok{return Err("Вкладки применены, но позиция стала недоступна.".into())}Ok(())
 }
 pub unsafe fn workspace_sets_menu(&self){
  let Some(s)=self.unique_scope()else{self.alert("Рабочие наборы доступны после входа в личный аккаунт.");return};
  let mut d=match self.unique_get(&s){Ok(v)=>v,Err(e)=>{self.alert(&e);return}};
  loop{
   let mut rows=vec![(1,"＋ Сохранить текущие вкладки как набор".into())];
   for (i,set) in d.sets.iter().enumerate(){let active=d.active.as_deref()==Some(&set.name);let unchanged=self.resume.borrow().tabs==set.tabs;rows.push((100+i,format!("{}{} · {} вкладок{}",if active{"✓ "}else{""},set.name,set.tabs.rows.len(),if active&&!unchanged{" (изменён)"}else{""})))}
   let pick=self.unique_choice(&rows);if !self.unique_same(&s)||pick==0{return}
   if pick==1{
    if d.sets.len()>=ud::MAX_SETS{self.alert("Достигнут лимит наборов.");continue}
    let Some(name)=self.unique_name(&s,"Новый рабочий набор")else{continue};if d.sets.iter().any(|x|x.name.to_lowercase()==name.to_lowercase()){self.alert("Такой набор уже существует.");continue}
    let set=match self.unique_snapshot(name.clone()){Ok(v)=>v,Err(e)=>{self.alert(&e);continue}};
    let mut next=d.clone();next.active=Some(name);next.sets.push(set);match self.unique_put(&s,&next){Ok(())=>d=next,Err(e)=>self.alert(&e)}continue
   }
   let Some(i)=pick.checked_sub(100).filter(|i|*i<d.sets.len())else{return};let name=d.sets[i].name.clone();let pick=self.unique_choice(&[(1,format!("Открыть «{name}»")),(2,"Обновить из текущих вкладок и позиции".into()),(3,"Удалить сохранённый набор".into())]);
   if !self.unique_same(&s){return}match pick{1=>{if let Err(e)=self.unique_activate(&s,&mut d,i){self.alert(&e)}return},2=>{
    if !self.approve("Обновить рабочий набор",&format!("Заменить сохранённые вкладки и позицию в «{name}» текущими?"),"Обновить"){continue}
    let set=match self.unique_snapshot(name.clone()){Ok(v)=>v,Err(e)=>{self.alert(&e);continue}};let mut next=d.clone();next.sets[i]=set;next.active=Some(name);match self.unique_put(&s,&next){Ok(())=>d=next,Err(e)=>self.alert(&e)}
   },3=>{if !self.approve("Удалить набор?","Текущие вкладки и чаты останутся.","Удалить"){continue}let mut next=d.clone();next.sets.remove(i);if next.active.as_deref()==Some(&name){next.active=None}match self.unique_put(&s,&next){Ok(())=>d=next,Err(e)=>self.alert(&e)}},_=>{}}
  }
 }
 fn unique_queue_status(&self,q:&Queued)->&'static str{if !q.attempted{return "точно не отправлено"}match self.book.borrow().status(&format!("offline:{}",q.id)){Some("sent")=>"Telegram подтвердил отправку",Some("failed")=>"ошибка — не повторять",Some("pending"|"queued")=>"ожидает подтверждения",_=>"неизвестно — не повторять"}}
 unsafe fn unique_queue_text(&self,s:&Scope,k:Key,initial:&str)->Option<String>{
  let old=self.busy.replace(true);let value=modal::guarded_multiline(self.hwnd,"Локальный черновик очереди","Обычный текст (без вложений, цитат и кодов входа). Не отправляется в Telegram.",initial,ud::MAX_TEXT,&||self.unique_same(s)&&self.unique_key_valid(k));self.busy.set(old||self.locked.get());
  match value{Some(v) if self.unique_same(s)&&self.unique_key_valid(k)&&ud::text(k.chat,&v)=>Some(v),Some(mut v)=>{config::wipe(&mut v);if self.unique_same(s){self.alert("Нужен непустой текст до 4096 единиц UTF-16 без кодов входа.");}None},None=>None}
 }
 unsafe fn unique_queue_send(&self,s:&Scope,d:&mut Local,i:usize)->Result<(),String>{
  let q=d.queue.get(i).ok_or("Черновик отсутствует.")?.clone();if q.attempted{return Err("Этот черновик уже был передан или имеет неизвестный статус. Повтор запрещён.".into())}
  let allowed=||{let m=self.model.borrow();m.connected&&m.may_send(m.active)&&m.group_state.sender_pending!=Some(q.key.chat)};
  if !self.unique_same(s)||!self.unique_navigation_allowed()||!allowed()||self.unique_key_now()!=Some(q.key)||self.unique_target(q.key).as_ref()!=Some(&q.target)||self.current_topic_target()!=q.target{return Err("Открой точный чат и тему очереди, дождись сети и разрешения отправлять текст.".into())}
  if q.body.encode_utf16().count()>self.text_limits().text{return Err("Текст превышает лимит Telegram.".into())}
  let (title,sender,sender_label)={let m=self.model.borrow();let c=m.selected().ok_or("Чат недоступен.")?;(c.name.clone(),c.send_as.clone(),self.sender_label(&m).unwrap_or_else(||"Отправитель: текущий профиль/канал".into()))};
  let same_sender=||self.model.borrow().selected().is_some_and(|c|c.send_as==sender);
  let old_busy=self.busy.replace(true);let confirmed=modal::guarded_confirm(self.hwnd,"Отправить из локальной очереди",&format!("Чат «{}», тема {}. Одно сообщение.\n{}\n\n{}",notice_data::safe_text(&title,100),q.key.topic,sender_label,q.body),"Отправить",&||self.unique_same(s)&&self.unique_key_now()==Some(q.key)&&self.current_topic_target()==q.target&&same_sender());self.busy.set(old_busy||self.locked.get());if !confirmed{return Ok(())}
  if !self.unique_same(s)||!self.unique_navigation_allowed()||!allowed()||!same_sender()||self.unique_key_now()!=Some(q.key)||self.unique_target(q.key).as_ref()!=Some(&q.target)||self.current_topic_target()!=q.target{return Err("Контекст отправки изменился.".into())}
  // Persist the irreversible reservation first. A crash on either side of
  // the worker enqueue is UNKNOWN, never a second automatic attempt.
  let reserved=d.reserve(i).ok_or("Статус черновика изменился.")?;self.unique_put(s,&reserved)?;*d=reserved;
  let key=format!("offline:{}",q.id);
  let allocated=self.book.borrow_mut().allocate(q.key.chat,Some(&key),"");
  let seq=match allocated{Ok(n)=>n,Err(e)=>{let mut ready=d.clone();ready.queue[i].attempted=false;if self.book.borrow().status(&key).is_none()&&self.unique_put(s,&ready).is_ok(){*d=ready;}return Err(e)}};
  self.book.borrow_mut().destination(seq,q.key.chat,q.key.topic,&q.target);
  let mut req=network::text_request(q.key.chat,&q.body,seq);req["topic_id"]=q.target.clone();
  if !self.send(req){self.book.borrow_mut().cancel(seq);let mut ready=d.clone();ready.queue[i].attempted=false;if self.unique_put(s,&ready).is_ok(){*d=ready;return Err("Worker не принял запрос. Черновик точно не отправлен.".into())}return Err("Worker не принял запрос, но сохранение статуса недоступно. Запись заблокирована.".into())}
  self.redraw();Ok(())
 }
 pub unsafe fn offline_queue_menu(&self){
  let Some(s)=self.unique_scope()else{self.alert("Очередь доступна после входа в личный аккаунт.");return};
  let mut d=match self.unique_get(&s){Ok(d)=>d,Err(e)=>{self.alert(&e);return}};
  loop{let mut rows=vec![(1,"＋ Создать локальный черновик для текущего чата / темы".into())];
   for (i,q) in d.queue.iter().enumerate(){let label=if self.unique_key_valid(q.key){notice_data::safe_text(&q.body,42)}else{"Недоступный чат".into()};rows.push((100+i,format!("{}. {} · {}",i+1,label,self.unique_queue_status(q))))}
   let pick=self.unique_choice(&rows);if !self.unique_same(&s)||pick==0{return}
   if pick==1{
    if d.queue.len()>=ud::MAX_QUEUE{self.alert("Достигнут лимит: 64 записи.");continue}let Some(k)=self.unique_key_now()else{self.alert("Выбери чат.");continue};let Some(target)=self.unique_target(k)else{self.alert("Чат или тема недоступны.");continue};
    let Some(body)=self.unique_queue_text(&s,k,"")else{continue};let Ok(id)=profiles::mcp_nonce()else{self.alert("Не удалось создать идентификатор очереди.");continue};let mut next=d.clone();next.queue.push(Queued{id,key:k,target,body,attempted:false});match self.unique_put(&s,&next){Ok(())=>d=next,Err(e)=>self.alert(&e)}continue
   }
   let Some(i)=pick.checked_sub(100).filter(|i|*i<d.queue.len())else{return};let q=d.queue[i].clone();let mut actions=vec![(1,"Перейти в исходный чат / тему".into())];if !q.attempted{actions.extend([(2,"Редактировать текст".into()),(3,"Отправить одно сообщение после подтверждения".into())]);}if i>0{actions.push((4,"↑ Выше в очереди".into()))}if i+1<d.queue.len(){actions.push((5,"↓ Ниже в очереди".into()))}actions.push((6,"Удалить локальную запись".into()));
   let pick=self.unique_choice(&actions);if !self.unique_same(&s){return}let mut next=d.clone();
   match pick{1=>{if !self.unique_navigation_allowed(){self.alert("Заверши пересылку, запись или редактирование.");continue}if !self.unique_key_valid(q.key)||self.unique_target(q.key).as_ref()!=Some(&q.target){self.alert("Исходный маршрут недоступен.");continue}if self.panel.open(){self.close_settings();}self.nav_leave_current(true);self.nav_restore_view(View::latest(nav_data::Key{chat:q.key.chat,topic:q.key.topic}));return},2 if !q.attempted=>{let Some(body)=self.unique_queue_text(&s,q.key,&q.body)else{continue};config::wipe(&mut next.queue[i].body);next.queue[i].body=body},3 if !q.attempted=>{if let Err(e)=self.unique_queue_send(&s,&mut d,i){self.alert(&e);}continue},4 if i>0=>next.queue.swap(i,i-1),5 if i+1<next.queue.len()=>next.queue.swap(i,i+1),6=>{if !self.approve("Удалить запись?","Удаляется только локальная запись. Уже отправленные сообщения и Telegram не затрагиваются.","Удалить"){continue}next.queue.remove(i);},_=>continue}
   match self.unique_put(&s,&next){Ok(())=>d=next,Err(e)=>self.alert(&e)}
  }
 }
 pub(crate) unsafe fn apply_scenario_retry(&self,mode:u8){if pictures::set_preview_retry_seconds(ud::preview_retry_seconds(mode)){let mut files=self.files.borrow_mut();files.pictures.reset_retry_notifications();if files.pictures.retry_pending(){SetTimer(self.hwnd,transfers::RETRY_TIMER,2000,None);}}}
 pub unsafe fn scenario_presets_menu(&self){
  if self.locked.get()||self.banner.session_locked.get(){return}
  let pick=self.unique_choice(&[(1,"Обычный · полный интерфейс".into()),(2,"Работа · без движения, с миниатюрами".into()),(3,"Игра / OBS · без анимации, миниатюр и аватаров".into())]);
  let old=self.preferences.get();let Some(next)=ud::preset(old,pick)else{return};let display=|b|if b{"вкл."}else{"выкл."};
  let cost=format!("Анимация: {} → {}\nАватары: {} → {}\nМиниатюры: {} → {}\nЗвук эмодзи: {} → {}\nПовтор при ошибке локального превью: {} → {} сек (ручной повтор без задержки).\n\nУведомления, ручные передачи, лимиты сети, Quiet build и настройки Windows не меняются.",display(old.effective_motion()),display(next.effective_motion()),display(old.effective_avatars()),display(next.effective_avatars()),display(old.effective_thumbnails()),display(next.effective_thumbnails()),display(old.emoji_sound),display(next.emoji_sound),ud::preview_retry_seconds(old.resource_profile),ud::preview_retry_seconds(next.resource_profile));
  if !self.approve("Применить сценарий ресурсов?",&cost,"Применить")||self.preferences.get()!=old||self.banner.session_locked.get(){return}
  match profiles::save_settings(next){Ok(())=>self.apply_settings(next),Err(e)=>self.alert(&e)}
 }
}
