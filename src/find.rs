use super::*;
use crate::live::number;
use serde_json::{json, Value};
use crate::notice_data::Topic;
const SEARCH_CAP:usize=10_000;
pub(crate) const SEARCH_EDIT_LIMIT:usize=4096;
#[path="find_form.rs"] mod form;
#[path="tab_search_data.rs"] mod tab_data;
#[derive(Default)]
pub struct Search {
    pub active: bool,
    pub(crate) bot_local: bool,
    bot_snapshot: (u64, u64),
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
    context:std::collections::BTreeMap<(i64,i64),MessageContext>,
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
pub(crate) struct MessageContext {
    pub stamp: String,
    pub author: String,
    pub topic: String,
    pub highlight: Option<std::ops::Range<usize>>,
}

/// Offsets belong to the already sanitised excerpt. Never search the original
/// text for paint highlights or split a combining sequence or ZWJ emoji.
fn safe_match(text:&str, query:&str)->Option<std::ops::Range<usize>> {
    use unicode_segmentation::UnicodeSegmentation;
    let query=query.trim();
    if query.is_empty() || text.is_empty() || text==crate::preview_privacy::HIDDEN {return None}
    let lowered=text.to_lowercase();
    let needle=query.to_lowercase();
    let (a,b)=lowered.find(&needle).map(|pos|(pos,pos+needle.len())).or_else(|| {
        needle.split_whitespace().take(16).find_map(|part|lowered.find(part).map(|pos|(pos,pos+part.len())))
    })?;
    let mut from=None;
    let mut pos=0;
    for (offset,g) in text.grapheme_indices(true) {
        pos+=g.chars().flat_map(char::to_lowercase).map(char::len_utf8).sum::<usize>();
        if from.is_none() && pos>a {from=Some(offset)}
        if pos>=b {return Some(from?..offset+g.len())}
    }
    None
}

fn message_stamp(ts:i64)->String {
    if ts<=0{return String::new()}
    let Some((year,month,day))=live::day(ts) else{return String::new()};
    format!("{day:02}.{month:02}.{year:04}  {}",live::time(ts))
}
fn topic_caption(m:&Model,chat:i64,topic:Topic)->String {
    match topic {
        Topic::Main=>String::new(),
        Topic::Forum(id)=>m.ids.get(&chat).and_then(|&i|m.chats.get(i))
            .and_then(|c|c.forum.topics.iter().find(|t|t.id==id))
            .map(|t|t.name.as_str()).filter(|s|!s.trim().is_empty())
            .map_or_else(||format!("Тема {id}"),str::to_owned),
        Topic::Thread(_)=>"Обсуждение".into(),
        Topic::Saved(_)=>"Избранное".into(),
    }
}
impl ResultRow{
    pub(crate) fn context<'a>(&self,m:&'a Model)->Option<&'a MessageContext>{
        if m.stream||self.id==0{return None}
        m.find.context.get(&(self.chat,self.id))
    }
    pub(crate) fn accessible_name(&self,m:&Model)->String {
        if m.stream {return "Результат поиска".into()}
        let mut label=self.display_title(m).to_owned();
        if let Some(ctx)=self.context(m) {
            for value in [&ctx.stamp,&ctx.topic,&ctx.author] {
                if !value.is_empty(){label.push_str(" · ");label.push_str(value)}
            }
        }
        if !self.detail.is_empty(){label.push('\n');label.push_str(&self.detail)}
        label
    }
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
    pub(crate) fn start(&mut self, label: &str) {
        self.reset();
        self.active = true;
        self.label = label.into();
    }
    pub(crate) fn watch_bot(&mut self, r: &crate::resume::Resume) {
        self.bot_local = true;
        self.bot_snapshot = (r.bot.revision(), r.dev_archive.policy.revision());
    }

    // Only invalidate rows that actually changed. Keep the order and selected
    // item when other chats or message interaction counters are updated.
    pub(crate) fn validate_bot(&mut self, r: &crate::resume::Resume) -> bool {
        if !self.bot_local { return false; }
        let revision = (r.bot.revision(), r.dev_archive.policy.revision());
        if self.bot_snapshot == revision { return false; }
        let old = std::mem::replace(&mut self.bot_snapshot, revision);
        let selected = self.rows.get(self.selected).map(|row| (row.chat, row.id, row.topic));
        let offset = self.selected.saturating_sub(self.first);
        let n = self.rows.len();
        self.rows.retain(|row| {
            let key = (row.chat, row.id);
            let keep = r.bot_loaded && r.bot.unchanged(key, old.0)
                && !r.dev_archive.policy.denied(row.chat);
            if !keep { self.context.remove(&key); }
            keep
        });
        if n == self.rows.len() { return false; }
        self.index.clear();
        for (i,row) in self.rows.iter().enumerate() {
            self.index.insert((row.chat,row.id,row.topic),i);
        }
        let last = self.rows.len().saturating_sub(1);
        self.selected = selected.and_then(|k| self.index.get(&k).copied()).unwrap_or(self.selected.min(last));
        self.first = self.selected.saturating_sub(offset);
        true
    }

    pub fn pending(&self)->bool{!self.pending.is_empty()}
    pub(crate) fn tab_remote_available(&self)->bool{self.tab_mode&&!self.tab_searched&&!self.tab_query.trim().is_empty()&&!self.pending()&&!self.failed()}
    pub fn failed(&self)->bool{!self.failures.is_empty()}
    pub(crate) fn limit_reached(&self)->bool { self.capped }
    pub(crate) fn full_label(&self)->String {
        let status=self.status();
        if status.is_empty() || self.label==status {self.label.clone()} else {format!("{}\n{status}",self.label)}
    }
    pub(crate) fn compact_status(&self)->&'static str {
        if self.capped {"Лимит выдачи"}
        else if self.failed()&&!self.pending()&&!self.rows.is_empty() {"Найдено не всё"}
        else {self.status()}
    }
    pub fn status(&self)->&'static str{if self.capped{return "Достигнут лимит · уточни запрос"}match (self.pending(),self.failed(),self.rows.is_empty()){(true,_,true)=>"Ищу…",(true,_,false)=>"Ищу ещё…",(false,true,true)=>"Ошибка поиска",(false,true,false)=>"Частичные результаты",(false,false,true)=>"Нет результатов",_=>""}}
    pub(crate) fn has_context(&self)->bool{!self.context.is_empty()}
    pub(crate) fn add_context(&mut self,chat:i64,id:i64,date:i64,author:String,topic:String,query:&str) {
        let Some(row)=self.rows.last().filter(|r|r.id==id&&r.chat==chat&&id!=0)else{return};
        self.context.insert((chat,id), MessageContext{
            stamp:message_stamp(date),author:crate::notice_data::safe_text(&author,96),
            topic:crate::notice_data::safe_text(&topic,96),
            highlight:safe_match(&row.detail,query),
        });
    }
    pub(crate) fn push(&mut self, r: ResultRow) {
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
fn is_operator(word:&str)->bool {
    ["тип:","дата:","от:"].iter().any(|prefix|word.starts_with(prefix))
}
fn literal_query(text:&str)->String{
    let mut out=String::with_capacity(text.len());
    for word in text.split_inclusive(char::is_whitespace){
        if is_operator(word.trim_start_matches('\\')){out.push('\\')}
        out.push_str(word);
    }
    out
}
fn message_search_plan(q:&str,global:bool,chat:i64,me:i64,target:&Value)->Result<SearchPlan,&'static str>{
    let mut words=vec![];let mut filter=Value::Null;let mut sender=Value::Null;let mut author=None;let mut day=None;let mut author_seen=false;
    for part in q.split_whitespace(){
        if let Some(word)=part.strip_prefix('\\').filter(|s|is_operator(s.trim_start_matches('\\'))){
            words.push(word);
        }else if let Some(kind)=part.strip_prefix("тип:"){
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
const AUTHOR_LIMIT:usize=100;
const AUTHOR_PAGE:usize=6;
const AUTHOR_REFINE:usize=101;
const AUTHOR_PREVIOUS:usize=102;
const AUTHOR_NEXT:usize=103;
#[derive(Debug,PartialEq,Eq)]
enum AuthorChoice { Identity(bool,i64),Username(String),Name(String) }
fn author_choice(text:&str)->Option<AuthorChoice>{
    let text=text.trim();
    if text.is_empty(){return None}
    if let Some(name)=text.strip_prefix('@'){
        return (!name.is_empty()&&name.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_')).then(||AuthorChoice::Username(name.into()))
    }
    if let Ok(id)=text.parse::<i64>(){return (id!=0).then_some(AuthorChoice::Identity(id<0,id))}
    Some(AuthorChoice::Name(text.into()))
}
fn set_search_author(request:&mut Value,is_chat:bool,id:i64){
    request["sender_id"]=if is_chat{json!({"@type":"messageSenderChat","chat_id":id})}
        else{json!({"@type":"messageSenderUser","user_id":id})};
}
fn author_page(options:&[(usize,String)],first:usize,limited:bool)->Vec<(usize,String)>{
    let mut page=Vec::with_capacity(AUTHOR_PAGE+3);
    let refine=if limited {"Первые 100 · уточнить имя или ID"} else {"Уточнить имя или ID"};
    page.push((AUTHOR_REFINE,refine.to_owned()));
    if first>0{page.push((AUTHOR_PREVIOUS,"Предыдущие авторы".into()))}
    page.extend(options.iter().skip(first).take(AUTHOR_PAGE).cloned());
    if first+AUTHOR_PAGE<options.len(){page.push((AUTHOR_NEXT,"Следующие авторы".into()))}
    page
}
impl App {
    unsafe fn pick_search_author(&self,options:&[(usize,String)],identities:&[(bool,i64)],limited:bool,valid:impl Fn()->bool)->Option<AuthorChoice>{
        let mut first=0;
        while valid(){
            let page=author_page(options,first,limited);
            let g=self.geo.get();
            let pick=if options.is_empty(){AUTHOR_REFINE}else{popup::show(self.hwnd,&page,g.s(g.side/2),g.s(64))};
            if !valid(){break}
            match pick{
                AUTHOR_REFINE=>{
                    let hint=if limited {"Telegram показывает до 100 совпадений. Введи более точное имя, @адрес или ID. Остальные фильтры сохранятся."}
                        else if options.is_empty(){"Участники не найдены. Введи другое имя, @адрес или точный ID."}
                        else {"Введи более точное имя, @адрес или ID. Остальные фильтры сохранятся."};
                    let input=crate::modal::prompt(self.hwnd,"Уточнить автора",hint,false,100)?;
                    if let Some(choice)=author_choice(&input){return Some(choice)}
                    if valid(){self.alert("Введи имя, @адрес или ненулевой ID участника.");}
                }
                AUTHOR_NEXT=>first+=AUTHOR_PAGE,
                AUTHOR_PREVIOUS=>first=first.saturating_sub(AUTHOR_PAGE),
                n=>return identities.get(n.checked_sub(1)?).map(|&(c,id)|AuthorChoice::Identity(c,id)),
            }
        }
        None
    }
    pub(crate) unsafe fn search_limit_warning(&self){
        // Never allow a shortened address to be opened or sent as a query.
        SetWindowTextW(self.search,w!(""));
        self.alert("Длина запроса превышает 4096 знаков. Вставь более короткую ссылку целиком.");
    }
    pub(crate) unsafe fn search_sidebar_click(&self,x:i32,y:i32)->bool{
        use crate::sidebar_layout::{self as sl,FindHit};
        let g=self.geo.get();
        if self.nav.open.get()||!(sl::RAIL..g.side).contains(&x)||y<sl::FILTER_Y{return false}
        let hit={
            let m=self.model.borrow();
            if m.find.active {sl::find_hit(g,&m.find,x,y)}
            else if sl::global_search(g,&m).is_some_and(|r|crate::composer_geometry::contains(r,x,y)){
                Some(FindHit::Telegram)
            } else if y>=TOP && sl::empty_query(&m){
                crate::composer_geometry::contains(sl::footer_primary(g,&m),x,y).then_some(FindHit::LoadChats)
            } else {return false}
        };
        match hit{
            Some(FindHit::Row(i))=>self.result_click(i),
            Some(FindHit::More|FindHit::Retry)=>self.find_more(),
            Some(FindHit::Telegram)=>self.search_chats(),
            Some(FindHit::LoadChats)=>self.load_chats(false),
            None=>{}
        }
        true
    }
    pub(crate) unsafe fn find_wheel(&self,delta:i32)->bool{
        let g=self.geo.get();
        let more={
            let mut m=self.model.borrow_mut();
            let f=&mut m.find;
            if !f.active{return false}
            let cap=((g.h-crate::sidebar_layout::find_top(f))/crate::sidebar_layout::find_row_height(g,f)).max(1)as usize;
            let limit=f.rows.len().saturating_sub(cap);
            f.first=f.first.saturating_add_signed(-delta.signum() as isize).min(limit);
            f.selected=f.selected.max(f.first).min(f.first+cap-1).min(f.rows.len().saturating_sub(1));
            delta<0&&f.first==limit&&f.more&&!f.failed()&&!f.pending()
        };
        if more{self.find_more();}
        self.left_redraw();
        true
    }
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
        let mut m=self.model.borrow_mut();let f=&mut m.find;if f.rows.is_empty(){return}f.selected=f.selected.saturating_add_signed(delta as isize).min(f.rows.len()-1);let cap=((self.geo.get().h-crate::sidebar_layout::find_top(f))/crate::sidebar_layout::find_row_height(self.geo.get(),f)).max(1)as usize;if f.selected<f.first{f.first=f.selected}else if f.selected>=f.first+cap{f.first=f.selected+1-cap}drop(m);self.left_redraw();
    }
    pub unsafe fn find_enter(&self){
        let (tab,pending,empty,selected,first,failed)={let m=self.model.borrow();let f=&m.find;(f.tab_mode,f.pending(),f.rows.is_empty(),f.selected,f.first,f.failed())};
        if tab&&!pending&&empty&&!failed&&!self.model.borrow().find.tab_searched&&!get_text(self.search).trim().is_empty(){self.search_chats();return}if empty{if failed{self.find_more();}return}self.result_click(selected.saturating_sub(first));
    }
    pub unsafe fn find_tick(&self){
        self.chat_tabs_metadata_tick();self.folder_load_tick();self.picker_cache_tick();
        if self.model.borrow().find.bot_local {
            self.resume.borrow_mut().bot.prune(crate::resume::cutoff());
            self.refresh_local_bot_search();
        }
        let changed={let mut m=self.model.borrow_mut();let f=&mut m.find;let stale=f.pending.iter().filter_map(|(&id,(_,_,at))|(at.elapsed().as_secs()>=30).then_some(id)).collect::<Vec<_>>();for id in &stale{if let Some((q,k,_))=f.pending.remove(id){if !k.starts_with("metadata-"){f.failures.push((q,k));}}}!stale.is_empty()};if changed{self.left_redraw();}
    }
    pub unsafe fn search_chats(&self) {
        if self.locked.get() || self.model.borrow().stream{return}
        let text = get_text(self.search);
        let q = text.trim();
        if q.len()>SEARCH_EDIT_LIMIT || (["https://t.me/","http://t.me/","t.me/","tg://","https://telegram.me/","http://telegram.me/","telegram.me/"]
            .iter().any(|prefix|q.starts_with(prefix)) && crate::group_data::telegram_link(q).is_none()){
            self.alert("Проверь длину и формат ссылки или запроса. В Telegram ничего не отправлено.");return
        }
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
        if tab&&!self.model.borrow().find.tab_remote_available(){return}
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
        if self.locked.get() || self.model.borrow().stream{return}
        if {let m=self.model.borrow();m.bot&&m.ready}{
            self.search_local_bot_messages(global);
            return
        }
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
        let mut q=if answer.literal{literal_query(&answer.text)}else{answer.text};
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
            self.ask_find(json!({"@type":"searchChatMembers","chat_id":chat,"query":query,"limit":AUTHOR_LIMIT,"filter":{"@type":"chatMembersFilterMembers"}}),"author-members");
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
                let limited=v["members"].as_array().is_some_and(|rows|rows.len()>=AUTHOR_LIMIT)||number(&v["total_count"])>AUTHOR_LIMIT as i64;
                for item in v["members"].as_array().into_iter().flatten().take(AUTHOR_LIMIT){let Some((is_chat,id))=crate::group_data::sender(&item["member_id"])else{continue};let name=if is_chat{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone())}else{m.users.get(&id).cloned()};
                    if identities.iter().any(|(c,i)|*c==is_chat&&*i==id){continue}
                    identities.push((is_chat,id));options.push((identities.len(),format!("{} · {}",name.unwrap_or_else(||"Участник Telegram".into()),id)));
                }
                drop(m);
                if self.current_topic()!=topic||self.current_topic_target()!=target{return}if self.busy.get(){self.model.borrow_mut().find.failures.push((req.clone(),"author-members".into()));return}
                let profile=self.profile().map(|p|p.id);self.busy.set(true);
                let valid=|| !self.locked.get()&&self.profile().map(|p|p.id)==profile&&self.model.borrow().current_id()==Some(chat)
                    &&self.current_topic_target()==target&&self.model.borrow().find.generation==serial&&!self.model.borrow().stream;
                let pick=self.pick_search_author(&options,&identities,limited,valid);
                self.busy.set(self.locked.get());
                if !valid(){return}
                match pick {
                    Some(AuthorChoice::Identity(is_chat,id))=>{
                        set_search_author(&mut self.model.borrow_mut().find.request,is_chat,id);
                        self.find_date();
                    }
                    Some(AuthorChoice::Username(username))=>{self.ask_find(json!({"@type":"searchPublicChat","username":username}),"author");}
                    Some(AuthorChoice::Name(name))=>{let mut query=req;query["query"]=name.into();self.ask_find(query,"author-members");}
                    None=>{self.model.borrow_mut().find.label="Выбор отменён".into();}
                }
                self.left_redraw();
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
                    let author=m.author(&msg);
                    let caption=topic_caption(&m,chat,topic);
                    m.find.push(ResultRow {
                        chat,
                        id: msg.id,
                        title:name,
                        detail:crate::notice_data::safe_text(&crate::notice::preview(chat,&crate::rich::preview_message(&msg)),100),
                        contact: false,topic:if msg.topic["@type"]=="messageTopicForum"{i32::try_from(number(&msg.topic["forum_topic_id"])).unwrap_or(0)}else{0},
                    });
                    m.find.add_context(chat,msg.id,msg.date,author,caption,req["query"].as_str().unwrap_or(""));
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
            if self.model.borrow().find.bot_local { self.local_bot_result(&r); return; }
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


#[cfg(test)]
mod search_design_tests {
    use super::*;
    use crate::sidebar_layout::{self as sl,FindHit};

    #[test]
    #[ignore="explicit hidden native bot history test with an in-memory TDLib session"]
    fn native_bot_jump_uses_only_cached_row(){
        unsafe {
            let _apartment=crate::accessibility::Apartment::new();
            let _graphics=crate::rich_layout::ThreadGraphics;
            let a=crate::create().unwrap();
            assert_eq!(IsWindowVisible(a.hwnd),0);
            a.reset_model("Тестовый бот",true,false);
            let (session,commands,_events)=crate::network::memory_session();
            a.session.replace(Some(session));
            let ts=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()as i64;
            let raw=json!({"@type":"message","chat_id":1234,"id":42,"date":ts,"can_be_saved":true,
                "sender_id":{"@type":"messageSenderUser","user_id":1234},
                "content":{"@type":"messageText","text":{"text":"Локальный макет"}}});
            {
                let mut m=a.model.borrow_mut();
                m.ready=true;m.connected=true;m.me=111;m.bot=true;m.stream=false;
                m.handle(&json!({"@type":"chat","id":1234,"title":"Собеседник",
                    "type":{"@type":"chatTypePrivate","user_id":1234},"has_protected_content":false,
                    "positions":[{"list":crate::folders::list(0),"order":"77"}]}));
                m.sort_live();
                let i=m.ids[&1234];
                m.choose(i,String::new());
                m.find.start("Локально · 7 дней");
                m.find.bot_local=true;
                m.find.push(ResultRow{chat:1234,id:42,title:"Собеседник".into(),detail:"Локальный макет".into(),contact:false,topic:0});
                m.find.add_context(1234,42,ts,"Собеседник".into(),String::new(),"макет");
                let mut r=a.resume.borrow_mut();r.loaded=true;r.bot_loaded=true;
                r.bot.event(&raw,crate::resume::cutoff());
                assert!(r.bot.range((1234,42)..=(1234,42)).next().is_some());
            }
            a.result_click(0);
            {
                let m=a.model.borrow();
                assert!(!m.find.active);
                let c=m.selected().unwrap();
                assert_eq!(c.highlight,42);
                assert!(c.recent.iter().any(|r|r.data.id==42));
            }
            assert!(!commands.try_iter().any(|q|matches!(q["@type"].as_str(),Some(
                "searchMessages"|"searchChatMessages"|"getChatHistory"|"getMessage"|"getMessageThreadHistory"))));
            a.session.take();
            DestroyWindow(a.hwnd);
        }
    }

    #[test]
    fn visible_commands_are_disjoint_and_blank_space_is_inert() {
        let mut f=Search::default();
        f.start("Открыть во вкладке");
        f.tab_mode=true;
        f.tab_query="пример".into();
        for side in [248,308,350,410,600] {
            let mut g=Geo::from_pixels(1100,720,96);
            g.side=side;
            for more in [false,true] {
                f.more=more;
                let [local,remote]=sl::find_actions(g,&f);
                assert_eq!(local.is_some(),more);
                let network=remote.unwrap();
                for x in sl::RAIL..g.side {
                    for y in [42,60,78,85,118,TOP,TOP+30] {
                        assert_eq!(sl::find_hit(g,&f,x,y),None);
                    }
                }
                let [x,y,w,h]=network.rect;
                assert_eq!(sl::find_hit(g,&f,x+w/2,y+h/2),Some(FindHit::Telegram));
                assert_eq!(sl::find_hit(g,&f,x-1,y+1),None);
                if let Some(local)=local {
                    assert!(local.rect[0]+local.rect[2]<x);
                    assert_eq!(sl::find_hit(g,&f,local.rect[0]+2,y+2),Some(FindHit::More));
                }
                f.failures.push((Value::Null,"list".into()));
                let [retry,blocked]=sl::find_actions(g,&f);
                assert_eq!(retry.unwrap().hit,FindHit::Retry);assert!(blocked.is_none());
                f.pending.insert(1,(Value::Null,"list".into(),std::time::Instant::now()));
                assert!(sl::find_actions(g,&f).iter().all(Option::is_none));
                f.pending.clear();f.failures.clear();
            }
        }
    }

    #[test]
    fn completed_results_release_the_action_row_and_keep_hit_bounds() {
        let mut f=Search::default();
        f.start("Сообщения");
        let mut g=Geo::from_pixels(710,465,96);
        for id in 1..=4 {
            f.push(ResultRow{chat:123,id,title:"Группа".into(),detail:"Макет".into(),contact:false,topic:0});
            f.add_context(123,id,1734868800,"Автор".into(),"Ветка".into(),"макет");
        }
        for side in [248,308,350,410]{
            g.side=side;
            for more in [true,false]{
                f.more=more;
                let top=sl::find_top(&f);
                let h=sl::find_row_height(g,&f);
                assert_eq!(top,if more{TOP}else{76});
                assert_eq!(sl::find_hit(g,&f,sl::RAIL+12,top-1),None);
                assert_eq!(sl::find_hit(g,&f,sl::RAIL+12,top),Some(FindHit::Row(0)));
                assert_eq!(sl::find_hit(g,&f,sl::RAIL+12,top+h-1),Some(FindHit::Row(0)));
                assert_eq!(sl::find_hit(g,&f,sl::RAIL+12,top+h),Some(FindHit::Row(1)));
            }
        }
    }

    #[test]
    fn literal_operators_and_refined_author_retain_real_filters() {
        let input=r"Инструкция тип:пример дата:любая от:меня \тип:пример";
        let escaped=literal_query(input);
        let mut plan=message_search_plan(&format!("{escaped} тип:файл дата:2025-11-18"),false,-42,7,&topics::target(5)).unwrap();
        assert_eq!(plan.request["query"],input);
        assert_eq!(plan.day,Some((2025,11,18)));
        assert_eq!(plan.request["filter"]["@type"],"searchMessagesFilterDocument");
        let before=plan.request.clone();
        let AuthorChoice::Identity(chat,id)=author_choice("101").unwrap() else {panic!()};
        set_search_author(&mut plan.request,chat,id);
        assert_eq!(plan.request["sender_id"]["user_id"],101);
        for key in ["topic_id","chat_id","query","filter","limit"]{assert_eq!(plan.request[key],before[key])}
        assert_eq!(author_choice("@exact"),Some(AuthorChoice::Username("exact".into())));
        assert_eq!(author_choice("Анна Смирнова"),Some(AuthorChoice::Name("Анна Смирнова".into())));
        let options=(1..=AUTHOR_LIMIT).map(|i|(i,format!("Анна · {i}"))).collect::<Vec<_>>();
        let mut seen=Vec::new();
        for first in (0..options.len()).step_by(AUTHOR_PAGE) {
            let page=author_page(&options,first,true);
            assert!(page[0].1.contains("100")&&page[0].1.contains("ID"));
            assert!(page.len()<=AUTHOR_PAGE+3);
            seen.extend(page.iter().filter(|(id,_)|*id<=AUTHOR_LIMIT).map(|(id,_)|*id));
        }
        assert_eq!(seen,(1..=100).collect::<Vec<_>>());
        assert_eq!(message_search_plan(r"\тип:пример",true,0,7,&Value::Null).unwrap().request["query"],"тип:пример");
    }

    #[test]
    fn matches_only_use_redacted_graphemes_and_full_local_dates() {
        let phrase="До 👩🏽‍💻 готово";
        let hit=safe_match(phrase,"👩").unwrap();assert_eq!(&phrase[hit],"👩🏽‍💻");
        let hit=safe_match(phrase,"ГОТОВО").unwrap();assert_eq!(&phrase[hit],"готово");
        assert!(safe_match(crate::preview_privacy::HIDDEN,"скрыт").is_none());
        assert!(safe_match("••••••","секрет").is_none());
        let a=message_stamp(1734868800);let b=message_stamp(1766404800);
        assert!(a.contains("2024")&&a.contains(':')&&b.contains("2025"));
        let mut m=Model::new();m.find.start("Сообщения");
        m.find.push(ResultRow{chat:-9,id:1,title:"Проект".into(),detail:"Макет готов".into(),contact:false,topic:7});
        m.find.add_context(-9,1,1734868800,"Мария Белова".into(),"Планы".into(),"макет");
        let row=&m.find.rows[0];
        let caption=row.accessible_name(&m);
        assert!(caption.contains("Мария Белова")&&caption.contains("Планы")&&caption.contains("2024"));
        m.stream=true;
        assert!(row.context(&m).is_none());
        assert_eq!(row.accessible_name(&m),"Результат поиска");
    }
}

#[cfg(test)]
pub(crate) unsafe fn design_fixture(a:&App,tag:&str){
    use crate::sidebar_layout as sl;
    let g=a.geo.get();
    let (session,commands,_events)=crate::network::memory_session();
    a.session.replace(Some(session));
    let link=format!("https://t.me/project/235?track={}&thread=987","a".repeat(62));
    SetWindowTextW(a.search,w!(""));
    SendMessageW(a.search,windows_sys::Win32::UI::Controls::EM_REPLACESEL,0,accounts::wide(&link).as_ptr()as isize);
    assert_eq!(get_text(a.search),link);
    assert!(crate::group_data::telegram_link(&get_text(a.search)).unwrap().ends_with("&thread=987"));
    let query="@test_search_fixture";
    SetWindowTextW(a.search,accounts::wide(query).as_ptr());
    {let mut m=a.model.borrow_mut();m.find.reset();m.query=query.into();m.first=0;}
    assert!(sl::empty_query(&a.model.borrow()));
    assert_eq!(sl::global_search(g,&a.model.borrow()).unwrap()[1],TOP+60);
    crate::check::frame(a,&format!("sidebar-search-local-{tag}"));
    a.tab_search_changed(query);
    assert!(a.model.borrow().find.rows.is_empty());
    for (x,y) in [(sl::RAIL+14,60),(g.side-4,85),(g.side-1,104),(g.side-11,TOP+8)]{
        assert!(a.search_sidebar_click(x,y));
    }
    a.find_more();a.find_wheel(-120);
    assert!(!commands.try_iter().any(|q|q["@extra"]["op"]=="find"));
    let [x,y,w,h]=sl::find_actions(g,&a.model.borrow().find)[1].unwrap().rect;
    assert!(a.search_sidebar_click(x+w/2,y+h/2));
    assert_eq!(commands.try_iter().filter(|q|q["@type"]=="searchPublicChat").count(),1);
    a.search_sidebar_click(x+w/2,y+h/2);
    assert!(!commands.try_iter().any(|q|q["@extra"]["op"]=="find"));
    {
        let mut m=a.model.borrow_mut();let f=&mut m.find;
        f.start("Чаты и контакты · Telegram");
        f.push(ResultRow{chat:123,id:0,title:"Команда проекта".into(),detail:"Проверяем сборку".into(),contact:false,topic:0});
        f.failures.push((Value::Null,"list".into()));
    }
    crate::check::frame(a,&format!("sidebar-search-partial-{tag}"));
    SetWindowTextW(a.search,w!("макет"));
    {
        let mut m=a.model.borrow_mut();let f=&mut m.find;
        f.start("Сообщения · текущий чат");
        for (id,date,topic,author) in [(1,1734868800,"Дизайн","Катя"),(2,1766404800,"Разработка","Максим")]{
            f.push(ResultRow{chat:-9,id,title:"Группа проекта".into(),detail:"Новый макет готов".into(),contact:false,topic:id as i32});
            f.add_context(-9,id,date,author.into(),topic.into(),"макет");
        }
    }
    crate::check::frame(a,&format!("sidebar-search-context-{tag}"));
    a.model.borrow_mut().find.reset();
    SetWindowTextW(a.search,w!(""));
    a.session.take();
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
