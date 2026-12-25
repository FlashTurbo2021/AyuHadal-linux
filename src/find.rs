use super::*;
use crate::live::number;
use serde_json::{json, Value};
use crate::notice_data::Topic;
const SEARCH_CAP:usize=10_000;
#[path="find_form.rs"] mod form;
#[path="tab_search_data.rs"] mod tab_data;
#[derive(Default)]
pub struct Search {
    pub active: bool,
    generation: u64,
    serial:u64,
    pending:std::collections::BTreeMap<u64,(Value,String,std::time::Instant)>,
    failures:Vec<(Value,String)>,
    pub selected:usize,
    pub tab_mode:bool,
    pub tab_searched:bool,
    pub tab_query:String,
    tab_cache:tab_data::Cache,
    tab_prepared:crate::nav_data::PreparedQuery,
    pub rows: Vec<ResultRow>,
    index:std::collections::BTreeMap<(i64,i64,i32),usize>,
    message_topics:std::collections::BTreeMap<(i64,i64),Topic>,
    capped:bool,
    pub first: usize,
    pub label: String,
    request: Value,
    date: Option<(u16, u16, u16)>,
    pub more: bool,
    saved_scope:Option<(i64,i32,i64)>,
    local_scope:Option<(i64,i32,Value)>,
}
#[derive(Clone)]
pub struct ResultRow {
    pub chat: i64,
    pub id: i64,
    pub title: String,
    pub detail: String,
    pub contact: bool,
    pub topic:i32,
}
impl ResultRow{
    pub fn display_title<'a>(&'a self,m:&'a Model)->&'a str{
        if self.id==0&&self.topic==0 {
            if let Some(c)=m.ids.get(&self.chat).and_then(|i|m.chats.get(*i)){if !c.name.trim().is_empty(){return &c.name}}
            if self.contact{if let Some(name)=m.users.get(&self.chat){if !name.trim().is_empty(){return name}}}
        }
        &self.title
    }
}
impl Search {
    pub fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Default::default()
        };
    }
    fn start(&mut self, label: &str) {
        self.reset();
        self.active = true;
        self.label = label.into();
    }
    pub fn pending(&self)->bool{!self.pending.is_empty()}
    pub(crate) fn tab_remote_available(&self)->bool{self.tab_mode&&!self.tab_searched&&!self.tab_query.trim().is_empty()}
    pub fn failed(&self)->bool{!self.failures.is_empty()}
    pub fn status(&self)->&'static str{if self.capped{return "Достигнут лимит · уточни запрос"}match (self.pending(),self.failed(),self.rows.is_empty()){(true,_,true)=>"Ищу…",(true,_,false)=>"Ищу ещё…",(false,true,true)=>"Ошибка поиска",(false,true,false)=>"Частичные результаты",(false,false,true)=>"Нет результатов",_=>""}}
    fn push(&mut self, r: ResultRow) {
        if r.chat==0{return}
        let key=(r.chat,r.id,r.topic);
        if let Some(old)=self.index.get(&key).and_then(|i|self.rows.get_mut(*i)){
            old.contact|=r.contact;
            if old.title.starts_with("Telegram · ")&&!r.title.starts_with("Telegram · "){old.title=r.title;}
            if old.detail.is_empty(){old.detail=r.detail;}
        }else if self.rows.len()<SEARCH_CAP{self.index.insert(key,self.rows.len());self.rows.push(r)}else{self.capped=true;self.more=false;}
    }
}
fn date(s: &str) -> Option<((u16, u16, u16), i64, i64)> {
    let mut nums = s.split('-').map(|n| n.parse::<u16>().ok());
    let (y, m, d) = (nums.next()??, nums.next()??, nums.next()??);
    if nums.next().is_some() || !(1970..=2037).contains(&y) {
        return None;
    }
    let mut local: SYSTEMTIME = unsafe { zeroed() };
    local.wYear = y;
    local.wMonth = m;
    local.wDay = d;
    let timestamp = |time: &SYSTEMTIME| unsafe {
        use windows_sys::Win32::System::Time::*;
        let mut utc = zeroed();
        let mut ft: FILETIME = zeroed();
        if TzSpecificLocalTimeToSystemTime(null(), time, &mut utc) == 0
            || SystemTimeToFileTime(&utc, &mut ft) == 0
        {
            return None;
        }
        Some(
            ((i64::from(ft.dwHighDateTime) << 32) + i64::from(ft.dwLowDateTime)) / 10000000
                - 11644473600,
        )
    };
    let from = timestamp(&local)?;
    local.wHour = 23;
    local.wMinute = 59;
    local.wSecond = 59;
    Some(((y, m, d), from, timestamp(&local)?))
}
struct SearchPlan{request:Value,day:Option<(u16,u16,u16)>,author:Option<String>}
fn message_search_plan(q:&str,global:bool,chat:i64,me:i64,target:&Value)->Result<SearchPlan,&'static str>{
    let mut words=vec![];let mut filter=Value::Null;let mut sender=Value::Null;let mut author=None;let mut day=None;let mut author_seen=false;
    for part in q.split_whitespace(){
        if let Some(kind)=part.strip_prefix("тип:"){
            if !filter.is_null(){return Err("Укажи только один тип сообщения.")}
            let name=match kind{"фото"=>"Photo","видео"=>"Video","файл"=>"Document","ссылка"=>"Url","аудио"=>"Audio","голос"=>"VoiceNote","опрос"=>"Poll","закреп"=>"Pinned",_=>return Err("Неизвестный тип сообщения.")};
            filter=json!({"@type":format!("searchMessagesFilter{name}")});
        }else if let Some(value)=part.strip_prefix("дата:"){
            if day.is_some(){return Err("Укажи только одну дату.")}
            day=Some(date(value).ok_or("Укажи корректную дату в формате ГГГГ-ММ-ДД.")?);
        }else if let Some(value)=part.strip_prefix("от:"){
            if global{return Err("Фильтр автора доступен внутри чата.")}
            if author_seen{return Err("Укажи только одного автора.")}author_seen=true;
            if let Some(u)=value.strip_prefix('@'){if u.is_empty(){return Err("Укажи имя автора после @.")}author=Some(u.to_owned());}
            else{let id=if value=="я"{me}else{value.parse().unwrap_or(0)};if id==0{return Err("Укажи от:я, от:@имя или от:ID.")}
                sender=if id>0{json!({"@type":"messageSenderUser","user_id":id})}else{json!({"@type":"messageSenderChat","chat_id":id})};
            }
        }else{words.push(part);}
    }
    let query=words.join(" ");
    let request=if global{json!({"@type":"searchMessages","query":query,"offset":"","limit":50,"filter":filter,"min_date":day.map_or(0,|x|x.1),"max_date":day.map_or(0,|x|x.2)})}
    else{json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":target,"sender_id":sender,"query":query,"from_message_id":0,"offset":0,"limit":50,"filter":filter})};
    Ok(SearchPlan{request,day:day.map(|x|x.0),author})
}
impl App {
    fn ask_find(&self, mut req: Value, kind: &str) -> bool {
        let (g,id)={let mut m=self.model.borrow_mut();let f=&mut m.find;f.serial=f.serial.wrapping_add(1);(f.generation,f.serial)};
        let original=req.clone();req["@extra"]=json!({"op":"find","gen":g,"kind":kind,"request":id});
        let ok=self.send(req);let mut m=self.model.borrow_mut();let f=&mut m.find;
        if f.generation==g{if ok{f.pending.insert(id,(original,kind.into(),std::time::Instant::now()));}else if !kind.starts_with("metadata-"){f.failures.push((original,kind.into()));}}
        ok
    }
    pub unsafe fn start_tab_search(&self){
        self.show_topics(false);SetWindowTextW(self.search,w!(""));self.tab_search_changed("");SetFocus(self.search);self.left_redraw();
    }
    pub unsafe fn tab_search_changed(&self,q:&str){
        {let mut m=self.model.borrow_mut();let cache=std::mem::take(&mut m.find.tab_cache);let f=&mut m.find;f.start("Открыть во вкладке");f.tab_mode=true;f.tab_query=q.trim().into();f.tab_prepared=crate::nav_data::PreparedQuery::new(q);f.tab_cache=cache;}
        self.tab_search_page();
    }
    fn tab_search_page(&self){
        let mut m=self.model.borrow_mut();if !m.find.tab_mode||!m.find.active{return}
        let current=m.current_id();let topic=m.selected().map_or(0,|c|c.forum.active);let resume=self.resume.borrow();let opened=resume.tabs.rows.iter().map(|k|(k.chat,k.topic)).collect::<std::collections::HashSet<_>>();
        let excluded=m.find.rows.iter().map(|r|(r.chat,r.topic)).collect::<std::collections::HashSet<_>>();
        let cap=tab_data::PAGE.min(SEARCH_CAP.saturating_sub(m.find.rows.len()));let mut cache=std::mem::take(&mut m.find.tab_cache);let query=&m.find.tab_prepared;
        let candidates=m.chats.iter().enumerate().filter_map(|(chat_idx,c)|{
            let d=c.real.as_ref()?;if c.private||crate::secret_data::is_secret(d.id)||resume.dev_archive.policy.access_revoked(d.id){return None}
            let main=tab_data::Candidate{key:(d.id,0),chat:&c.name,topic:None,date:d.date,opened:opened.contains(&(d.id,0)),current:current==Some(d.id)&&topic==0,chat_idx,topic_idx:None};
            let opened=&opened;let topics=c.forum.topics.iter().enumerate().map(move |(topic_idx,t)|tab_data::Candidate{key:(d.id,t.id),chat:&c.name,topic:Some(&t.name),date:d.date,opened:opened.contains(&(d.id,t.id)),current:current==Some(d.id)&&topic==t.id,chat_idx,topic_idx:Some(topic_idx)});
            Some(std::iter::once(main).chain(topics))
        }).flatten();
        let(hits,more)=tab_data::page(&mut cache,query,candidates,&excluded,cap);
        let mut rows=Vec::with_capacity(hits.len());for h in hits{
            let Some(c)=m.chats.get(h.chat_idx)else{continue};let name=if let Some(i)=h.topic_idx{let Some(t)=c.forum.topics.get(i).filter(|t|t.id==h.key.1)else{continue};format!("{} · {}",c.name,t.name)}else{c.name.clone()};
            rows.push(ResultRow{chat:h.key.0,id:0,topic:h.key.1,title:name,detail:tab_data::detail(h.topic_idx.is_some(),opened.contains(&h.key)).into(),contact:false});
        }
        drop(resume);let f=&mut m.find;f.tab_cache=cache;for row in rows{f.push(row);}f.more=more&&f.rows.len()<SEARCH_CAP;if more&&!f.more{f.capped=true;}
    }
    pub unsafe fn find_move(&self,delta:i32){
        let page={let m=self.model.borrow();let f=&m.find;delta>0&&f.tab_mode&&f.more&&!f.pending()&&f.selected.saturating_add(delta as usize)>=f.rows.len()};
        if page{self.tab_search_page();}
        let mut m=self.model.borrow_mut();let f=&mut m.find;if f.rows.is_empty(){return}f.selected=f.selected.saturating_add_signed(delta as isize).min(f.rows.len()-1);let cap=((self.geo.get().h-TOP)/crate::model::chat_row_height()).max(1)as usize;if f.selected<f.first{f.first=f.selected}else if f.selected>=f.first+cap{f.first=f.selected+1-cap}drop(m);self.left_redraw();
    }
    pub unsafe fn find_enter(&self){
        let (tab,pending,empty,selected,first,failed)={let m=self.model.borrow();let f=&m.find;(f.tab_mode,f.pending(),f.rows.is_empty(),f.selected,f.first,f.failed())};
        if tab&&!pending&&empty&&!failed&&!self.model.borrow().find.tab_searched&&!get_text(self.search).trim().is_empty(){self.search_chats();return}if empty{if failed{self.find_more();}return}self.result_click(selected.saturating_sub(first));
    }
    pub unsafe fn find_tick(&self){
        self.chat_tabs_metadata_tick();self.folder_load_tick();self.picker_cache_tick();
        let changed={let mut m=self.model.borrow_mut();let f=&mut m.find;let stale=f.pending.iter().filter_map(|(&id,(_,_,at))|(at.elapsed().as_secs()>=30).then_some(id)).collect::<Vec<_>>();for id in &stale{if let Some((q,k,_))=f.pending.remove(id){if !k.starts_with("metadata-"){f.failures.push((q,k));}}}!stale.is_empty()};if changed{self.left_redraw();}
    }
    pub unsafe fn search_chats(&self) {
        let text = get_text(self.search);
        let q = text.trim();
        if q.is_empty() || !self.model.borrow().ready || self.model.borrow().bot {
            let i = {
                let m = self.model.borrow();
                let i = m.filtered().nth(m.first);
                i
            };
            if let Some(i) = i {
                self.select(i)
            }
            return;
        }
        let tab=self.model.borrow().find.tab_mode;
        if tab{self.tab_search_changed(q);{let mut m=self.model.borrow_mut();m.find.label="Вкладка · Telegram".into();m.find.tab_searched=true;}}
        else{self.model.borrow_mut().find.start("Чаты и контакты · Telegram");}
        if !tab&&crate::group_data::telegram_link(q).is_some(){
            self.model.borrow_mut().find.reset();
            self.group_link(q);
                } else if let Some(name) = q.strip_prefix('@') {
            self.ask_find(json!({"@type":"searchPublicChat","username":name}), "open");
        } else {
            for method in [
                "searchChats",
                "searchChatsOnServer",
                "searchPublicChats",
                "searchContacts",
            ] {
                self.ask_find(
                    json!({"@type":method,"query":q,"limit":50,"type_filter":null}),
                    "list",
                );
            }
        }
        self.left_redraw();
    }
    pub unsafe fn start_saved_tag_search(&self,me:i64,topic:i32,src:i64,tag:Value,q:&str,label:&str){
        if self.model.borrow().current_id()!=Some(me)||self.current_topic()!=topic||self.locked.get(){return}
        self.show_topics(false);SetWindowTextW(self.search,accounts::wide(q).as_ptr());
        let req=json!({"@type":"searchSavedMessages","saved_messages_topic_id":src,"tag":tag,"query":q,"from_message_id":0,"offset":0,"limit":50});
        {let mut m=self.model.borrow_mut();m.find.start(label);m.find.saved_scope=Some((me,topic,src));m.find.request=req.clone();}
        self.ask_find(req,"messages");self.left_redraw();
    }
    pub unsafe fn search_hashtag(&self,tag:&str){
        let Some(chat)=self.model.borrow().current_id()else{return};
        if self.model.borrow().bot||!self.model.borrow().ready||!tag.starts_with('#'){return}
        self.show_topics(false);
        SetWindowTextW(self.search,accounts::wide(tag).as_ptr());
        let topic=self.current_topic();let target=self.current_topic_target();
        let req=json!({"@type":"searchChatMessages","chat_id":chat,"topic_id":target,"query":tag,"sender_id":null,"from_message_id":0,"offset":0,"limit":50,"filter":null});
        {
            let mut m=self.model.borrow_mut();
            m.find.start(&format!("Хэштег · {tag}"));
            m.find.local_scope=Some((chat,topic,target));
            m.find.request=req.clone();
        }
        self.ask_find(req,"messages");self.left_redraw();
    }
    pub unsafe fn search_messages(&self, global: bool) {
        let (chat, me) = {
            let m = self.model.borrow();
            if m.bot || !m.ready {
                return;
            }
            (m.current_id().unwrap_or(0), m.me)
        };
        if chat == 0 && !global {
            return;
        }
        self.show_topics(false);
        let topic=self.current_topic();let target=self.current_topic_target();
        self.busy.set(true);
        let answer=form::choose(self,global);
        self.busy.set(self.locked.get());
        let Some(answer)=answer else{return};
        if self.locked.get()||!global&&(self.model.borrow().current_id()!=Some(chat)||self.current_topic_target()!=target){return}
        let mut q=answer.text;
        if !answer.media.is_empty(){if q.split_whitespace().any(|x|x.starts_with("тип:")){self.alert("Выбери тип сообщения в списке или оператором тип:, но не обоими способами.");return}q.push_str(&format!(" тип:{}",answer.media));}
        if let Some((y,m,d))=answer.day{if q.split_whitespace().any(|x|x.starts_with("дата:")){self.alert("Выбери дату в календаре или оператором дата:, но не обоими способами.");return}q.push_str(&format!(" дата:{y:04}-{m:02}-{d:02}"));}
        let mut member_query=None;
        match answer.author{
            form::Author::Any=>{},
            form::Author::Identity(id)=>{if q.split_whitespace().any(|x|x.starts_with("от:")){self.alert("Выбери автора в списке или оператором от:, но не обоими способами.");return}q.push_str(&format!(" от:{id}"));},
            form::Author::Remote(name)=>{if q.split_whitespace().any(|x|x.starts_with("от:")){self.alert("Выбери автора в списке или оператором от:, но не обоими способами.");return}if name=="я"||name.starts_with('@')||name.parse::<i64>().is_ok(){q.push_str(&format!(" от:{name}"));}else{member_query=Some(name);}},
        }
        let SearchPlan{request:req,day,author}=match message_search_plan(&q,global,chat,me,&target){Ok(v)=>v,Err(e)=>{self.alert(e);return}};
        SetWindowTextW(self.search, accounts::wide(&q).as_ptr());
        {
            let mut m = self.model.borrow_mut();
            let f = &mut m.find;
            f.start(if global {
                "Сообщения · все чаты"
            } else {
                "Сообщения · текущий чат"
            });
            f.local_scope=(!global).then_some((chat,topic,target));
            f.request = req;
            f.date = day;
        }
        if let Some(query)=member_query{
            self.ask_find(json!({"@type":"searchChatMembers","chat_id":chat,"query":query,"limit":100,"filter":{"@type":"chatMembersFilterMembers"}}),"author-members");
        } else if let Some(u) = author {
            self.ask_find(json!({"@type":"searchPublicChat","username":u}), "author");
        } else {
            self.find_date();
        }
        self.left_redraw();
    }
    fn find_date(&self) {
        let (req,d)={let m=self.model.borrow();(m.find.request.clone(),m.find.date)};
        if let Some((y,mo,d))=d{if req["@type"]=="searchChatMessages"{let end=date(&format!("{y}-{mo}-{d}")).map_or(0,|x|x.2);self.ask_find(json!({"@type":"getChatMessageByDate","chat_id":req["chat_id"],"date":end}),"date");return}}
        self.ask_find(req,"messages");
    }
    pub fn find_more(&self) {
        let retry={let mut m=self.model.borrow_mut();let f=&mut m.find;if f.pending(){return}std::mem::take(&mut f.failures)};
        if !retry.is_empty(){for (q,k) in retry{self.ask_find(q,&k);}unsafe{self.left_redraw();}return}
        if {let m=self.model.borrow();m.find.tab_mode&&m.find.more}{self.tab_search_page();unsafe{self.left_redraw();}return}
        if {let m=self.model.borrow();m.find.tab_mode&&!m.find.tab_searched&&!m.find.tab_query.trim().is_empty()}{unsafe{self.search_chats();}return}
        let req={let mut m=self.model.borrow_mut();let f=&mut m.find;if !f.more{return}f.more=false;f.request.clone()};self.ask_find(req,"messages");unsafe{self.left_redraw();}
    }
    pub unsafe fn find_event(&self, v: &Value) {
        let ex = &v["@extra"];
        let kind = ex["kind"].as_str().unwrap_or_default();
        let mut m = self.model.borrow_mut();
        if ex["gen"].as_u64() != Some(m.find.generation) || !m.find.active {
            return;
        }
        let Some((req,expected,_))=ex["request"].as_u64().and_then(|id|m.find.pending.remove(&id))else{return};
        if expected!=kind{return}
        let response=v["@type"].as_str().unwrap_or_default();
        let valid=match kind{"scope_message"=>response=="message","scope_thread"=>response=="messageThreadInfo","list"=>matches!(response,"chats"|"users"),"messages"=>matches!(response,"messages"|"foundChatMessages"|"foundMessages"),"date"=>response=="message","open"|"author"=>response=="chat","author-members"=>response=="chatMembers","link"=>response=="messageLinkInfo","metadata-chat"=>response=="chat","metadata-user"=>response=="user",k if k.starts_with("resolve:")=>response=="chat",_=>false};
        if !valid {if !kind.starts_with("metadata-"){m.find.failures.push((req,expected));}return}
        if kind=="scope_message"{
            let chat=number(&req["chat_id"]);let id=number(&req["message_id"]);
            let expected=m.find.message_topics.get(&(chat,id)).copied();let actual=Topic::parse(&v["topic_id"]);
            if number(&v["chat_id"])!=chat||number(&v["id"])!=id||expected!=actual{m.find.label="Контекст сообщения изменился".into();return}
            match actual{
                Some(Topic::Thread(_))=>{drop(m);self.ask_find(json!({"@type":"getMessageThread","chat_id":chat,"message_id":id}),"scope_thread");}
                Some(Topic::Saved(scope)) if chat==m.me=>{m.find.reset();drop(m);self.open_scope_at(crate::group_data::Scope{chat,id:scope,saved:true,title:"Источник Избранного".into(),origin_chat:0,origin_message:0},id);}
                _=>{m.find.label="Область недоступна".into();}
            }return
        }
        if kind=="scope_thread"{
            let chat=number(&req["chat_id"]);let id=number(&req["message_id"]);
            let Some(Topic::Thread(scope))=m.find.message_topics.get(&(chat,id)).copied()else{return};
            if number(&v["chat_id"])!=chat||number(&v["message_thread_id"])!=scope{m.find.label="Обсуждение изменилось".into();return}
            m.find.reset();drop(m);self.open_scope_at(crate::group_data::Scope{chat,id:scope,saved:false,title:"Обсуждение".into(),origin_chat:0,origin_message:0},id);return
        }
        if kind=="metadata-chat"||kind=="metadata-user"{
            let id=number(&v["id"]);
            if id==number(&req[if kind=="metadata-chat"{"chat_id"}else{"user_id"}])&&m.find.rows.iter().any(|r|r.id==0&&r.chat==id){
                if kind=="metadata-chat"{m.chat_update(v);m.topic_update(v);}else{m.users.insert(id,dialogs::person(v));}
            }
            drop(m);self.left_redraw();return;
        }
        if let Some(value) = kind.strip_prefix("resolve:") {
            let (id,topic)=value.split_once(':').map_or((value,"0"),|p|p);
            let id=id.parse().unwrap_or_default();let topic=topic.parse().unwrap_or_default();
            let chat = number(&v["id"]);
            if chat!=number(&req["chat_id"]){return}
            m.chat_update(v);m.topic_update(v);
            if m.ids.contains_key(&chat) {
                drop(m);
                if topic>0{self.jump_forum_result(chat,id,topic);}else{self.jump(chat,id,true)}
            } else {
                m.find.label = "Чат недоступен".into();
            }
            return;
        }
        match kind {
            "link" => {
                let chat = number(&v["chat_id"]);
                let id = number(&v["message"]["id"]);
                drop(m);
                self.jump(chat, id, true);
            }
            "open" => {
                let chat = number(&v["id"]);
                let tab=m.find.tab_mode;m.chat_update(v);drop(m);
                if tab&&!crate::secret_data::is_secret(chat){self.model.borrow_mut().find.reset();self.chat_tab_open(chat,0);}else{self.jump(chat,0,true);}
            }
            "author-members"=>{
                let chat=number(&req["chat_id"]);let Some((scope,topic,target))=m.find.local_scope.clone()else{return};
                if scope!=chat||m.current_id()!=Some(chat)||m.stream||self.locked.get(){return}
                let serial=m.find.generation;
                let mut options=vec![];let mut identities=vec![];
                for item in v["members"].as_array().into_iter().flatten().take(100){let Some((is_chat,id))=crate::group_data::sender(&item["member_id"])else{continue};let name=if is_chat{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone())}else{m.users.get(&id).cloned()};
                    if identities.iter().any(|(c,i)|*c==is_chat&&*i==id){continue}
                    identities.push((is_chat,id));options.push((identities.len(),format!("{} · {}",name.unwrap_or_else(||"Участник Telegram".into()),id)));
                }
                drop(m);if options.is_empty(){self.model.borrow_mut().find.label="Участники не найдены · уточни имя".into();self.left_redraw();return}
                if self.current_topic()!=topic||self.current_topic_target()!=target{return}if self.busy.get(){self.model.borrow_mut().find.failures.push((req.clone(),"author-members".into()));return}
                let profile=self.profile().map(|p|p.id);self.busy.set(true);
                let pick=popup::show(self.hwnd,&options,self.geo.get().side/2,80);
                self.busy.set(self.locked.get());
                if self.locked.get()||self.profile().map(|p|p.id)!=profile||self.model.borrow().current_id()!=Some(chat)||self.current_topic_target()!=target||self.model.borrow().find.generation!=serial||self.model.borrow().stream{return}
                let Some((is_chat,id))=pick.checked_sub(1).and_then(|i|identities.get(i)).copied()else{self.model.borrow_mut().find.label="Выбор автора отменён".into();self.left_redraw();return};
                self.model.borrow_mut().find.request["sender_id"]=if is_chat{json!({"@type":"messageSenderChat","chat_id":id})}else{json!({"@type":"messageSenderUser","user_id":id})};
                self.find_date();
            }
            "author" => {
                let chat = number(&v["id"]);
                m.find.request["sender_id"] = if chat > 0 {
                    json!({"@type":"messageSenderUser","user_id":chat})
                } else {
                    json!({"@type":"messageSenderChat","chat_id":chat})
                };
                drop(m);
                self.find_date();
            }
            "date" => {
                m.find.request["from_message_id"] = v["id"].clone();
                let req = m.find.request.clone();
                drop(m);
                self.ask_find(req, "messages");
            }
            "list" => {
                let contact = v["user_ids"].is_array();let mut resolve=vec![];
                for id in v[if contact { "user_ids" } else { "chat_ids" }]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(number)
                {
                    let c = m.ids.get(&id).map(|&i| &m.chats[i]);
                    let title = c
                        .map(|c| c.name.clone())
                        .or_else(|| m.users.get(&id).cloned())
                        .unwrap_or_else(|| format!("Telegram · {id}"));
                    if title.starts_with("Telegram · ")&&resolve.len()<50{resolve.push(id);}
                    let detail = if contact {
                        "Контакт".into()
                    } else {
                        c.and_then(|c| c.real.as_ref())
                            .map(|d| d.preview.clone())
                            .unwrap_or_default()
                    };
                    m.find.push(ResultRow {
                        chat: id,
                        id: 0,
                        title,
                        detail,
                        contact,topic:0,
                    });
                }
                drop(m);for id in resolve{let (q,k)=if contact{(json!({"@type":"getUser","user_id":id}),"metadata-user")}else{(json!({"@type":"getChat","chat_id":id}),"metadata-chat")};self.ask_find(q,k);}
                self.left_redraw();return;
            }
            "messages" => {
                let mut past = false;
                for raw in v["messages"].as_array().into_iter().flatten() {
                    let Some(msg) = dialogs::message(raw) else {
                        continue;
                    };
                    if let Some((chat,_,target))=&m.find.local_scope{if msg.chat_id!=*chat||!crate::text_data::in_topic(target,raw){continue}}
                    if let Some((me,_,src))=m.find.saved_scope{if msg.chat_id!=me||(src!=0&&(msg.topic["@type"]!="messageTopicSavedMessages"||number(&msg.topic["saved_messages_topic_id"])!=src)){continue}}
                    let day = live::day(msg.date);
                    if let Some(d) = m.find.date {
                        if day != Some(d) {
                            past |= day < Some(d);
                            continue;
                        }
                    }
                    let chat = msg.chat_id;
                    let Some(topic)=Topic::parse(&msg.topic)else{continue};
                    if m.find.rows.len()>=SEARCH_CAP&&!m.find.index.contains_key(&(chat,msg.id,if msg.topic["@type"]=="messageTopicForum"{i32::try_from(number(&msg.topic["forum_topic_id"])).unwrap_or(0)}else{0})){m.find.capped=true;break}
                    m.find.message_topics.insert((chat,msg.id),topic);
                    let name = m
                        .ids
                        .get(&chat)
                        .map(|&i| m.chats[i].name.clone())
                        .unwrap_or_else(|| m.author(&msg));
                    let title = if let Some((_, mo, d)) = day {
                        format!("{d:02}.{mo:02} · {name}")
                    } else {
                        name
                    };
                    m.find.push(ResultRow {
                        chat,
                        id: msg.id,
                        title,
                        detail: crate::notice::preview(chat, &crate::rich::preview_message(&msg)),
                        contact: false,topic:if msg.topic["@type"]=="messageTopicForum"{i32::try_from(number(&msg.topic["forum_topic_id"])).unwrap_or(0)}else{0},
                    });
                }
                let f = &mut m.find;
                if f.request["@type"] == "searchMessages" {
                    let next = &v["next_offset"];
                    f.more = !f.capped&&!past
                        && next.as_str().is_some_and(|s| !s.is_empty())
                        && next != &f.request["offset"];
                    f.request["offset"] = next.clone();
                } else {
                    let next = &v["next_from_message_id"];
                    f.more = !f.capped&&!past && number(next) != 0 && next != &f.request["from_message_id"];
                    f.request["from_message_id"] = next.clone();
                }
            }
            _ => {}
        }
    }
    pub unsafe fn result_click(&self, n: usize) {
        let row = {
            let m = self.model.borrow();
            m.find.rows.get(m.find.first + n).cloned()
        };
        let tab=self.model.borrow().find.tab_mode;let saved_scope=self.model.borrow().find.saved_scope;let local_scope=self.model.borrow().find.local_scope.clone();
        if let Some(r) = row {
            if r.contact && !self.model.borrow().ids.contains_key(&r.chat) {
                self.ask_find(
                    json!({"@type":"createPrivateChat","user_id":r.chat,"force":false}),
                    "open",
                );
            } else if tab{if !crate::secret_data::is_secret(r.chat){self.model.borrow_mut().find.reset();self.chat_tab_open(r.chat,r.topic);}} else if let Some((chat,topic,target))=local_scope{
                if self.model.borrow().current_id()==Some(chat)&&self.current_topic()==topic&&self.current_topic_target()==target&&r.chat==chat{self.jump_same_topic(chat,r.id,topic)}else{self.alert("Вернись в исходную область поиска.");}
            } else if let Some((me,topic,_))=saved_scope{
                if self.model.borrow().current_id()==Some(me)&&self.current_topic()==topic&&r.chat==me{self.jump_same_topic(me,r.id,topic)}else{self.alert("Открой исходный источник Избранного для результата поиска.");}
            } else if r.id>0&&self.model.borrow().find.message_topics.get(&(r.chat,r.id)).is_some_and(|t|matches!(t,Topic::Saved(_)|Topic::Thread(_))){
                {let mut m=self.model.borrow_mut();m.find.generation=m.find.generation.wrapping_add(1);m.find.pending.clear();m.find.failures.clear();}
                self.ask_find(json!({"@type":"getMessage","chat_id":r.chat,"message_id":r.id}),"scope_message");
            } else if r.id>0&&r.topic>0{
                self.jump_forum_result(r.chat,r.id,r.topic);
            } else {
                self.jump(r.chat, r.id, true)
            }
        } else {
            self.find_more()
        }
    }
    unsafe fn jump_forum_result(&self,chat:i64,id:i64,topic:i32){
        if !self.model.borrow().ids.contains_key(&chat){
            self.model.borrow_mut().find.start("Открываю тему…");
            self.ask_find(json!({"@type":"getChat","chat_id":chat}),&format!("resolve:{id}:{topic}"));return
        }
        self.nav_leave_current(true);self.nav_cancel_seek();self.model.borrow_mut().find.reset();
        if !self.nav_restore_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic},row:id,y:HEAD+64,offset:0,latest:false}){self.alert("Тема недоступна.");}
    }
    pub unsafe fn jump(&self, chat:i64,id:i64,remember:bool){
        let mut m=self.model.borrow_mut();let Some(&i)=m.ids.get(&chat)else{if chat!=0{m.find.start("Открываю чат…");drop(m);self.ask_find(json!({"@type":"getChat","chat_id":chat}),&format!("resolve:{id}"));return}drop(m);self.alert("Чат недоступен.");return};let changed=m.current_id()!=Some(chat)||id!=0;m.find.reset();drop(m);
        if remember&&changed{self.nav_leave_current(true);}let _guard=self.nav_replay();self.nav_cancel_seek();self.show_topics(false);SetWindowTextW(self.search,w!(""));
        if self.model.borrow().current_id()!=Some(chat){self.select(i);}if self.model.borrow().current_id()!=Some(chat){return}self.show_topics(false);
        if id!=0{
            let change={let m=self.model.borrow();let c=&m.chats[i];c.forum.active!=0&&!c.recent.iter().any(|r|r.data.id==id)};
            if change{self.switch_topic(0);if self.current_topic()!=0{return}}
            self.nav_apply_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic:self.current_topic()},row:id,y:HEAD+64,offset:0,latest:false});
        }
        self.redraw();
    }
    pub unsafe fn jump_same_topic(&self,chat:i64,id:i64,topic:i32){if self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return}self.nav_leave_current(true);self.nav_cancel_seek();self.model.borrow_mut().find.reset();self.show_topics(false);self.nav_apply_view(crate::nav_data::View{key:crate::nav_data::Key{chat,topic},row:id,y:HEAD+64,offset:0,latest:false});}
    pub unsafe fn jump_back(&self){self.nav_step(false);}
    pub unsafe fn jump_forward(&self){self.nav_step(true);}
}


#[test]fn result_names_refresh_without_creating_private_chat(){
 let mut m=Model::new();let mut f=Search::default();
 let row=ResultRow{chat:123,id:0,topic:0,title:"Telegram · 123".into(),detail:"Контакт".into(),contact:true};
 f.push(row.clone());assert_eq!(f.rows[0].display_title(&m),"Telegram · 123");
 m.users.insert(123,"Новое имя".into());
 assert_eq!(f.rows[0].display_title(&m),"Новое имя");assert!(!m.ids.contains_key(&123));
 f.push(ResultRow{title:"Уточнённое имя".into(),contact:false,..row});
 assert_eq!(f.rows.len(),1);assert!(f.rows[0].contact);assert_eq!(f.rows[0].title,"Уточнённое имя");
}

#[test]fn result_index_bounds_and_updates_duplicate(){let mut f=Search::default();for id in 1..=10_010{f.push(ResultRow{chat:1,id,title:"a".into(),detail:String::new(),contact:false,topic:0});}assert_eq!(f.rows.len(),SEARCH_CAP);assert!(f.capped);f.push(ResultRow{chat:1,id:1,title:"a".into(),detail:"updated".into(),contact:false,topic:0});assert_eq!(f.rows[0].detail,"updated");assert_eq!(f.index.len(),SEARCH_CAP);}

#[test]fn structured_message_filters_keep_sender_topic_and_date(){let topic=json!({"@type":"messageTopicForum","forum_topic_id":17});let plan=message_search_plan("важный документ тип:файл от:я дата:2026-12-24",false,-100,55,&topic).unwrap();assert_eq!(plan.request["@type"],"searchChatMessages");assert_eq!(plan.request["topic_id"],topic);assert_eq!(plan.request["query"],"важный документ");assert_eq!(plan.request["sender_id"]["user_id"],55);assert_eq!(plan.request["filter"]["@type"],"searchMessagesFilterDocument");assert_eq!(plan.day,Some((2026,12,24)));let g=message_search_plan("тип:фото дата:2026-12-24",true,0,55,&Value::Null).unwrap();assert_eq!(g.request["query"],"");assert!(number(&g.request["max_date"])>number(&g.request["min_date"]));assert!(message_search_plan("от:я",true,0,55,&Value::Null).is_err());assert!(message_search_plan("тип:фото тип:файл",false,-100,55,&topic).is_err());assert!(message_search_plan("от:1 от:2",false,-100,55,&topic).is_err());assert!(message_search_plan("дата:2026-02-31",false,-100,55,&topic).is_err());}
