//! Temporary history projection and a separate, read-only native auxiliary
//! conversation window. Existing TDLib session only; no viewMessages,
//! openChat, typing, composer, media requests or shared/recovery caches.
use super::*;
use crate::dialogs::Message;
use crate::reading_extras_data::{self as data,Filter,Lane,Mode,Projected,ReplyOwner};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};
const TIMER:usize=crate::timer_ids::READING_EXTRAS;
const ROW_CAP:usize=240;
const CLASS:&[u16]=&[72,97,100,97,108,82,101,97,100,105,110,103,87,105,110,100,111,119,0];
#[derive(Clone,PartialEq,Eq)]struct SessionKey{profile:String,me:i64}
#[derive(Clone,PartialEq,Eq)]struct FilterKey{session:SessionKey,chat:i64,target:Value}
struct FilterState{key:FilterKey,token:u64,kind:Filter,offset:i32,anchor:Option<(i64,i32)>,names:Option<BTreeSet<String>>,identity_pending:bool,identity_ok:bool,owners:BTreeMap<i64,ReplyOwner>,reply_pending:Vec<i64>,requested_at:Option<Instant>}
#[derive(Clone,Copy,PartialEq,Eq)]enum Check{Chat(i64),Basic(i64),Super(i64),Topic(i32),Page(i64)}

// Session-owned projected-text layout. DWrite holds only the already
// sanitized plain text. No shared rich rasters, links, or media requests.
struct SceneText { body:crate::rich_layout::SceneTextLayout, height:i32 }
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum LayoutStatus{Ready,Pending,Unavailable}
#[derive(Default)]
struct SceneLayout{
    key:Option<(i32,i32,u16)>,
    rows:BTreeMap<i64,SceneText>,
    renderer:crate::rich_layout::SceneRenderer,
    format:Option<crate::rich_layout::SceneFormat>,
    positions:Vec<(i64,i32,i32)>,
    total:i32,
    dirty:bool,
    failed:bool,
    #[cfg(test)]measures:usize,
}
impl SceneLayout{
    fn remove(&mut self,id:i64){self.rows.remove(&id);self.dirty=true;self.failed=false;}
    fn clear(&mut self){*self=Self::default();}
    fn ready(&self)->bool{self.key.is_some()&&!self.dirty&&!self.failed}
    fn unavailable(&mut self)->LayoutStatus{
        self.rows.clear();self.positions.clear();self.renderer.release();self.format=None;self.total=0;self.failed=true;
        LayoutStatus::Unavailable
    }
    // Native DWrite wrap/measure is reused verbatim for drawing. Keep
    // progressive budget as a second safeguard for very large projections.
    unsafe fn ensure(&mut self,rows:&BTreeMap<i64,Projected>,width:i32,dpi:i32)->LayoutStatus{
        let key=(width,dpi,crate::visual_system::text_scale());
        if self.key!=Some(key){
            self.rows.clear();self.positions.clear();self.renderer.release();self.format=None;
            self.key=Some(key);self.dirty=true;self.failed=false;
        }
        if self.failed{return LayoutStatus::Unavailable}
        if !self.dirty{return LayoutStatus::Ready}
        if self.format.is_none(){self.format=crate::rich_layout::SceneFormat::new(dpi);}
        if self.format.is_none(){return self.unavailable()}
        let began=Instant::now();
        let mut measured=0usize;
        for row in rows.values(){
            if self.rows.contains_key(&row.id){continue}
            if measured>=12||measured>0&&began.elapsed()>=Duration::from_millis(5){return LayoutStatus::Pending}
            let Some(body)=self.format.as_ref().and_then(|f|f.layout(&row.text,width-scale(24,dpi)))else{
                // No GDI long-row fallback: it would block the shared UI
                // thread and give incompatible scroll geometry. Explicit
                // unavailable status; refresh or a new DPI retries.
                return self.unavailable()
            };
            let height=(body.height.saturating_add(scale(38,dpi))).max(scale(55,dpi));
            self.rows.insert(row.id,SceneText{body,height});
            measured+=1;
            #[cfg(test)]{self.measures+=1;}
        }
        let mut total=0i32;
        self.positions.clear();
        for row in rows.values(){
            let height=self.rows[&row.id].height;
            self.positions.push((row.id,total,height));
            total=total.saturating_add(height+scale(8,dpi));
        }
        self.total=total;
        self.dirty=false;
        LayoutStatus::Ready
    }
}
#[derive(Clone,Copy)]struct Refresh{serial:u64,attempt:u8,due:Instant,inflight:bool}
impl Refresh{
    fn new(now:Instant)->Self{Self{serial:0,attempt:0,due:now,inflight:false}}
    fn retry(&mut self,now:Instant){self.inflight=false;self.attempt=self.attempt.saturating_add(1);self.due=now+Duration::from_secs(1u64<<self.attempt.min(5));}
}
struct Aux{hwnd:HWND,session:SessionKey,token:u64,chat:i64,lane:Lane,mode:Mode,title:String,policy:archive_data::Policy,verified:BTreeSet<i64>,group_keys:BTreeSet<(bool,i64)>,topic_ok:bool,pending:Option<(Check,Instant)>,ready:bool,blocked:bool,rows:BTreeMap<i64,Projected>,layout:SceneLayout,fonts:Option<((i32,u16),Fonts)>,deleted:BTreeSet<i64>,refreshing:BTreeMap<i64,Refresh>,refresh_serial:u64,mutated:BTreeSet<i64>,dirty:BTreeSet<i64>,cursor:i64,more:bool,offset:i32,max_offset:i32,pending_scroll:i32,page_after_layout:bool,visible:Option<(i64,i32)>,anchor:Option<(i64,i32)>,notice:&'static str}
impl Drop for Aux{fn drop(&mut self){config::wipe(&mut self.title);}}
#[derive(Default)]pub struct State{next:u64,filter:Option<FilterState>,aux:Option<Aux>,resetting:bool}
impl State{fn token(&mut self)->u64{self.next=self.next.wrapping_add(1).max(1);self.next}}
fn touches(m:&Message,id:i64)->bool{m.id==id&&!m.local_deleted&&!m.pending&&!m.failed}
fn belongs_to_me(m:&Message,me:i64)->bool{m.out||(m.sender_is_user&&m.sender==me)}
fn contains(r:[i32;4],x:i32,y:i32)->bool{(r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y)}
fn valid_member(a:&Aux)->bool{a.policy.allowed(a.chat)&&a.lane.origin().is_none_or(|id|a.policy.allowed(id))&&(!matches!(a.lane,Lane::Forum(_))||a.topic_ok)}
impl Aux{
    fn remove_row(&mut self,id:i64){self.rows.remove(&id);self.layout.remove(id);}
    fn insert_row(&mut self,id:i64,row:Projected){
        if self.rows.get(&id)==Some(&row){return}
        self.layout.remove(id);
        self.rows.insert(id,row);
    }
    fn clear_rows(&mut self){self.layout.clear();self.rows.clear();}
    fn remember(&mut self){if self.offset>0&&self.anchor.is_none(){self.anchor=self.visible}}
    fn block(&mut self,reason:&'static str){self.clear_rows();self.deleted.clear();self.refreshing.clear();self.mutated.clear();self.dirty.clear();self.pending=None;self.offset=0;self.max_offset=0;self.pending_scroll=0;self.page_after_layout=false;self.anchor=None;self.visible=None;self.ready=false;self.blocked=true;self.notice=reason;}
    fn add(&mut self,raw:&Value){let id=live::number(&raw["id"]);if id<=0||self.deleted.contains(&id){return}
        self.remember();if let Some(row)=data::project(raw,self.chat,&self.lane,self.mode){if self.rows.len()>=ROW_CAP&&self.offset>0&&self.rows.keys().next_back().is_some_and(|last|id>*last){self.notice="Есть новые сообщения · Обновить";return}self.insert_row(id,row);while self.rows.len()>ROW_CAP{if let Some(id)=self.rows.keys().next().copied(){self.remove_row(id);self.more=true;}}}else{self.remove_row(id);}}
    fn apply_page(&mut self,raw:&Value,from:i64)->bool{let Some(rows)=raw["messages"].as_array().filter(|_|raw["@type"]=="messages")else{return false};self.remember();let mut oldest=None;for row in rows.iter().take(100){let id=live::number(&row["id"]);if id<=0||!self.lane.accepts(self.chat,row)||from>0&&id>=from{continue}oldest=Some(oldest.map_or(id,|v:i64|v.min(id)));if self.deleted.contains(&id)||self.mutated.contains(&id)||self.refreshing.contains_key(&id){continue}if let Some(p)=data::project(row,self.chat,&self.lane,self.mode){self.insert_row(id,p);}}
        self.more=oldest.is_some();if let Some(o)=oldest{self.cursor=o;}while self.rows.len()>ROW_CAP{let id=if from>0{self.rows.keys().next_back().copied()}else{self.rows.keys().next().copied()};if let Some(id)=id{self.remove_row(id);}else{break}}true}
}
impl App{
    fn reading_session(&self)->Option<SessionKey>{if self.locked.get()||self.banner.session_locked.get(){return None}let m=self.model.try_borrow().ok()?;if !m.ready||m.demo||m.me<=0{return None}let me=m.me;drop(m);Some(SessionKey{profile:self.profile()?.id,me})}
    // Painting the header or hovering a button only needs the scope. Build
    // the TDLib topic object lazily for an actual filter or request.
    fn reading_filter_chat(&self, m: &Model) -> Option<i64> {
        if self.locked.get() || m.demo || !m.ready || m.me <= 0 {
            return None;
        }
        let chat = m.current_id()?;
        if crate::secret_data::is_secret(chat) {
            return None;
        }
        self.session.try_borrow().ok()?.as_ref()?;
        Some(chat)
    }
    fn reading_filter_key(&self, m: &Model) -> Option<FilterKey> {
        let chat = self.reading_filter_chat(m)?;
        let profile = self.session.try_borrow().ok()?.as_ref()?.profile.id.clone();
        let session = SessionKey { profile, me: m.me };
        Some(FilterKey { session, chat, target: m.selected()?.forum.target() })
    }
    pub(crate) fn reading_filter_active_for(&self, m: &Model) -> bool {
        self.reading.try_borrow().is_ok_and(|s| {
            s.filter.as_ref().is_some_and(|f| self.reading_filter_key(m).as_ref() == Some(&f.key))
        })
    }
    pub(crate) fn reading_filter_active(&self)->bool{self.model.try_borrow().is_ok_and(|m|self.reading_filter_active_for(&m))}
    pub(crate) fn reading_filter_height(&self,m:&Model)->i32{if self.reading_filter_active_for(m){44}else{0}}
    pub(crate) fn reading_filter_matches(&self,m:&Model,msg:&Message)->bool{
        let s=self.reading.borrow();let Some(f)=s.filter.as_ref()else{return true};if self.reading_filter_key(m).as_ref()!=Some(&f.key){return true}if msg.local_deleted||msg.id<=0||msg.pending||msg.failed{return false}
        match f.kind{
            Filter::Mention=>!msg.out&&data::mentions_me(&msg.format,m.me,f.names.as_ref().unwrap_or(&BTreeSet::new())),
            Filter::Reply=>{if msg.out{return false}let Some(r)=&msg.reply else{return false};if r.id<=0||r.chat==0{return false}if r.chat!=msg.chat_id{return r.sender==m.me&&m.me>0}m.selected().and_then(|c|c.recent.iter().find(|l|touches(&l.data,r.id))).map_or_else(||f.owners.get(&r.id)==Some(&ReplyOwner::Own),|l|belongs_to_me(&l.data,m.me))},
            Filter::Pinned=>msg.pinned,Filter::File=>msg.attachment.as_ref().is_some_and(|a|a.kind=="document"),Filter::Link=>data::has_link(&msg.format,msg.article.is_some()),
        }
    }
    pub(crate) fn reading_filter_button(&self,m:&Model)->bool{let g=self.geo.get();g.w-g.side>=405&&self.reading_filter_chat(m).is_some()}
    pub(crate) unsafe fn reading_filter_button_draw(&self,p:&Pen,m:&Model,t:&view::Theme,[x,y,w,h]:[i32;4]){let active=self.reading_filter_active_for(m);p.pill(x,y,w,h,16,if active{t.picked}else{t.field},t.base);p.text(x,y,w,h,"\u{e71c}",crate::gdi::ICON,if active{t.accent}else{t.ink},DT_CENTER);}
    pub(crate) fn reading_filter_hit(&self,x:i32,y:i32)->bool{if self.panel.open()||self.contact_is_open()||self.picker_open()||self.locked.get(){return false}let m=self.model.borrow();let g=self.geo.get();let top=HEAD+self.pinned_height(&m)+self.chat_tabs_height(&m);((10..46).contains(&y)&&self.header_buttons(&m).filter.is_some_and(|r|contains(r,x,y)))||(self.reading_filter_active_for(&m)&&contains([g.side,top,g.w-g.side,44],x,y))}
    pub(crate) unsafe fn reading_filter_click(&self,x:i32,y:i32)->bool{if !self.reading_filter_hit(x,y){return false}let g=self.geo.get();if y<HEAD{self.reading_filter_menu();return true}if x>=g.w-86{self.reading_filter_clear(true);}else if x>=g.w-173{self.load_history_edge(false);}else{self.reading_filter_menu();}true}
    /// Use the same half-open rectangles and live status as the painted strip.
    pub(crate) fn reading_filter_accessible(&self,m:&Model)->Vec<(String,String,[i32;4],bool)>{
        let mut out=vec![];
        if let Some(rect)=self.header_buttons(m).filter{out.push(("reading-filter".into(),"Фильтр ленты".into(),rect,self.reading_filter_active_for(m)));}
        if !self.reading_filter_active_for(m){return out}
        let s=self.reading.borrow();let Some(f)=s.filter.as_ref()else{return out};let Some(c)=m.selected()else{return out};
        let shown=c.recent.iter().filter(|l|self.reading_filter_matches(m,&l.data)).count();
        let hidden=c.recent.len().saturating_sub(shown);
        let status=if f.kind==Filter::Reply&&!f.reply_pending.is_empty(){" · проверяю ответы"}else if f.kind==Filter::Reply&&f.owners.values().any(|x|*x==ReplyOwner::Unknown){" · часть источников недоступна"}else if f.kind==Filter::Mention&&f.identity_pending{" · проверяю имена"}else if f.kind==Filter::Mention&&!f.identity_ok{" · имена не подтверждены"}else{""};
        let g=self.geo.get();let y=HEAD+self.pinned_height(m)+self.chat_tabs_height(m);
        out.push(("reading-filter-mode".into(),format!("{}; {shown} показано, {hidden} скрыто; без прочтения{status}",f.kind.label()),[g.side,y,g.w-g.side-173,44],true));
        out.push(("reading-filter-older".into(),if c.loading{"Загрузка…"}else if c.has_more{"Раньше"}else{"Нет старше"}.into(),[g.w-173,y,87,44],false));
        out.push(("reading-filter-clear".into(),"Снять фильтр".into(),[g.w-86,y,86,44],false));out
    }
    pub(crate) unsafe fn reading_filter_draw(&self,p:&Pen,m:&Model,t:&view::Theme){if !self.reading_filter_active_for(m){return}let s=self.reading.borrow();let Some(f)=s.filter.as_ref()else{return};let Some(chat)=m.selected()else{return};let shown=chat.recent.iter().filter(|l|self.reading_filter_matches(m,&l.data)).count();let hidden=chat.recent.len().saturating_sub(shown);let status=if f.kind==Filter::Reply&&!f.reply_pending.is_empty(){" · проверяю ответы"}else if f.kind==Filter::Reply&&f.owners.values().any(|x|*x==ReplyOwner::Unknown){" · часть источников недоступна"}else if f.kind==Filter::Mention&&f.identity_pending{" · проверяю @имена"}else if f.kind==Filter::Mention&&!f.identity_ok{" · @имена не подтверждены"}else{""};let g=p.g;let y=HEAD+self.pinned_height(m)+self.chat_tabs_height(m);p.fill(g.side,y,g.w-g.side,44,t.base);p.fill(g.side,y+43,g.w-g.side,1,t.line);p.text(g.side+12,y+2,(g.w-g.side-190).max(30),21,&format!("{} ▾",f.kind.label()),BOLD,t.accent,0);p.text(g.side+12,y+21,(g.w-g.side-190).max(30),21,&format!("Загружено: {shown} показано · {hidden} скрыто · без прочтения{status}"),SMALL,t.secondary,0);p.text(g.w-173,y,87,43,if chat.loading{"Загрузка…"}else if chat.has_more{"Раньше ↑"}else{"Нет старше"},SMALL,t.ink,DT_CENTER);p.text(g.w-86,y,86,43,"Снять Esc",BOLD,t.accent,DT_CENTER);}
    pub unsafe fn reading_filter_menu(&self){if self.locked.get()||self.busy.get(){return}if self.panel.open(){self.nav.suppress_read.set(true);self.close_settings();}let (key,anchor)= {let m=self.model.borrow();let Some(key)=self.reading_filter_key(&m)else{drop(m);self.alert("Открой обычный чат, чтобы фильтровать его ленту.");return};let anchor=m.selected().and_then(|c|c.visible.get());(key,anchor)};
        let blocked={let u=self.ui.borrow();!u.selected.is_empty()||!u.forward.is_empty()||u.batch.is_some()||u.zoom.is_some()||u.recording.is_some()||u.unread_jump.is_some()};if blocked||self.nav_seek_active(){self.alert("Сначала заверши выделение, просмотр, запись или переход по истории.");return}
        let current=self.reading.borrow().filter.as_ref().filter(|f|f.key==key).map(|f|f.kind);let mut items=vec![(1,format!("{}Все сообщения",if current.is_none(){"✓ "}else{""}))];items.extend(Filter::ALL.iter().enumerate().map(|(i,k)|(i+2,format!("{}{}",if current==Some(*k){"✓ "}else{""},k.label()))));let g=self.geo.get();self.busy.set(true);let pick=popup::show(self.hwnd,&items,g.s(g.w-252),g.s(HEAD));self.busy.set(self.locked.get());if self.model.try_borrow().ok().and_then(|m|self.reading_filter_key(&m)).as_ref()!=Some(&key){return}if pick==1{self.reading_filter_clear(true);return}let Some(kind)=pick.checked_sub(2).and_then(|i|Filter::ALL.get(i)).copied()else{return};let mut s=self.reading.borrow_mut();let (offset,anchor)=s.filter.take().filter(|f|f.key==key).map_or((self.scroll.get(),anchor),|f|(f.offset,f.anchor));let token=s.token();s.filter=Some(FilterState{key,token,kind,offset,anchor,names:None,identity_pending:false,identity_ok:false,owners:Default::default(),reply_pending:vec![],requested_at:None});drop(s);self.nav.suppress_read.set(true);if let Some(c)=self.model.borrow().selected(){c.anchor.set(None);c.visible.set(None);}self.scroll.set(0);self.nav.scroll.borrow_mut().clear();self.ui.borrow_mut().clear_hits();self.redraw();SetTimer(self.hwnd,TIMER,250,None);self.reading_filter_tick();
    }
    pub(crate) unsafe fn reading_filter_leave_for_tab(&self){if self.reading_filter_active(){self.reading_filter_clear(true);}}
    unsafe fn reading_filter_clear(&self,restore:bool){let f=self.reading.borrow_mut().filter.take();let Some(f)=f else{return};if restore{let m=self.model.borrow();if self.reading_filter_key(&m).as_ref()==Some(&f.key){if let Some(c)=m.selected(){c.anchor.set(f.anchor.filter(|(id,_)|c.recent.iter().any(|l|l.data.id==*id)));}self.scroll.set(f.offset);self.nav.suppress_read.set(true);}}self.nav.scroll.borrow_mut().clear();self.ui.borrow_mut().clear_hits();self.redraw();}
    unsafe fn reading_filter_tick(&self){let model=self.model.borrow();let key=self.reading_filter_key(&model);let mut s=self.reading.borrow_mut();let Some(f)=s.filter.as_mut()else{return};if key.as_ref()!=Some(&f.key){drop(s);drop(model);self.reading_filter_clear(false);return}
        if f.requested_at.is_some_and(|at|at.elapsed()>Duration::from_secs(12)){if f.identity_pending{f.names=Some(BTreeSet::new());f.identity_pending=false;}for id in f.reply_pending.drain(..){f.owners.insert(id,ReplyOwner::Unknown);}f.requested_at=None;self.redraw();}
        let request=if f.kind==Filter::Mention&&f.names.is_none()&&!f.identity_pending{f.identity_pending=true;f.requested_at=Some(Instant::now());Some(json!({"@type":"getMe","@extra":{"op":"reading_filter_identity","token":f.token}}))}else if f.kind==Filter::Reply&&f.reply_pending.is_empty(){let chat=model.selected().unwrap();let ids=chat.recent.iter().filter(|l|!l.data.out).filter_map(|l|l.data.reply.as_ref()).filter(|r|r.chat==f.key.chat&&r.id>0&&!f.owners.contains_key(&r.id)&&!chat.recent.iter().any(|l|touches(&l.data,r.id))).map(|r|r.id).collect::<BTreeSet<_>>().into_iter().take(50).collect::<Vec<_>>();if ids.is_empty(){None}else{f.reply_pending=ids.clone();f.requested_at=Some(Instant::now());Some(json!({"@type":"getMessages","chat_id":f.key.chat,"message_ids":ids,"@extra":{"op":"reading_filter_replies","token":f.token}}))}}else{None};drop(s);drop(model);if let Some(q)=request{if !self.send(q){let mut s=self.reading.borrow_mut();if let Some(f)=s.filter.as_mut(){if f.identity_pending{f.names=Some(Default::default());f.identity_pending=false;}for id in f.reply_pending.drain(..){f.owners.insert(id,ReplyOwner::Unknown);}f.requested_at=None;}self.redraw();}}
    }
    pub(crate) fn reading_scene_active(&self)->bool{self.reading.try_borrow().is_ok_and(|s|s.aux.as_ref().is_some_and(|a|a.mode==Mode::Scene))}
    pub(crate) fn reading_aux_window(&self,hwnd:HWND)->bool{self.reading.try_borrow().is_ok_and(|s|s.aux.as_ref().is_some_and(|a|a.hwnd==hwnd||unsafe{IsChild(a.hwnd,hwnd)!=0}))}
    pub unsafe fn reading_escape(&self)->bool{if self.reading_filter_active(){self.reading_filter_clear(true);return true}let h=self.reading.borrow().aux.as_ref().map(|a|a.hwnd);if let Some(h)=h{DestroyWindow(h);return true}false}
    fn reading_lane(m:&Model)->Option<Lane>{let c=m.selected()?;if let Some(scope)=&c.forum.scope{if scope.saved{return Some(Lane::Saved(scope.id))}return Some(Lane::Thread{thread:scope.id,origin_chat:if scope.origin_chat!=0{scope.origin_chat}else{scope.chat},origin_message:if scope.origin_message!=0{scope.origin_message}else{scope.id}})}if c.forum.active>0{Some(Lane::Forum(c.forum.active))}else{Some(Lane::All)}}
    pub unsafe fn reading_safe_scene_toggle(&self){if self.reading_scene_active(){let h=self.reading.borrow().aux.as_ref().map(|a|a.hwnd);if let Some(h)=h{DestroyWindow(h);}return}if self.locked.get()||self.busy.get(){return}if self.panel.open(){self.nav.suppress_read.set(true);self.close_settings();}if self.contact_is_open(){self.contact_close();}self.picker_close();self.hide_gallery();let Some(session)=self.reading_session()else{self.alert("Войди в обычный аккаунт, открой разрешённый чат.");return};let Some((chat,lane,name,context))=({let m=self.model.borrow();m.selected().and_then(|c|{let d=c.real.as_ref()?;(!m.bot&&!c.private&&!crate::secret_data::is_secret(d.id)).then(||Some((d.id,Self::reading_lane(&m)?,c.name.clone(),c.forum.title().unwrap_or("Весь чат").to_owned()))).flatten()})})else{self.alert("Стрим-сцена доступна для явно выбранного обычного незащищённого чата.");return};
        let detail=format!("Разрешить показ текста чата «{name}», область: {context}?\n\nВ OBS выбери только отдельное окно «Hadal · Стрим-сцена». В нём нет имён, фотографий, исходных ссылок, историй, цитат и композера. Основное окно и другие приложения не являются безопасной сценой; захват всего рабочего стола не защищён. Защита от стороннего захвата не гарантируется.");if !self.approve("Открыть отдельную стрим-сцену?",&detail,"Разрешить этот чат"){return}if self.reading_session().as_ref()!=Some(&session)||self.model.borrow().current_id()!=Some(chat)||Self::reading_lane(&self.model.borrow()).as_ref()!=Some(&lane){return}self.reading_aux_open(session,chat,lane,Mode::Scene,String::new());
    }
    unsafe fn reading_aux_open(&self,session:SessionKey,chat:i64,lane:Lane,mode:Mode,title:String){let old=self.reading.borrow().aux.as_ref().map(|a|a.hwnd);if let Some(h)=old{DestroyWindow(h);}if lane.request(chat,0).is_none(){return}self.nav.suppress_read.set(true);let wc=WNDCLASSW{lpfnWndProc:Some(aux_proc),hInstance:GetModuleHandleW(null()),lpszClassName:CLASS.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..zeroed()};RegisterClassW(&wc);let hwnd=CreateWindowExW(WS_EX_APPWINDOW,CLASS.as_ptr(),w!("Hadal · Стрим-сцена"),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,660,660,self.hwnd,null_mut(),GetModuleHandleW(null()),(self as *const App).cast());if hwnd.is_null(){self.alert("Не удалось открыть отдельное окно чтения.");return}
        let mut s=self.reading.borrow_mut();let token=s.token();s.aux=Some(Aux{hwnd,session,token,chat,lane,mode,title,policy:Default::default(),verified:Default::default(),group_keys:Default::default(),topic_ok:false,pending:None,ready:false,blocked:false,rows:Default::default(),layout:Default::default(),fonts:None,deleted:Default::default(),refreshing:Default::default(),refresh_serial:0,mutated:Default::default(),dirty:Default::default(),cursor:0,more:true,offset:0,max_offset:0,pending_scroll:0,page_after_layout:false,visible:None,anchor:None,notice:"Проверяю право доступа…"});drop(s);if mode==Mode::Scene{self.sync_notices();self.redraw();}ShowWindow(hwnd,SW_SHOW);SetFocus(hwnd);SetTimer(self.hwnd,TIMER,250,None);self.reading_aux_step();}
    unsafe fn reading_aux_closed(&self,hwnd:HWND){let (scene,resetting)={let mut s=self.reading.borrow_mut();if s.aux.as_ref().is_none_or(|a|a.hwnd!=hwnd){return}(s.aux.take().is_some_and(|a|a.mode==Mode::Scene),s.resetting)};if scene&&!resetting{self.sync_notices();self.redraw();}}
    pub(crate) unsafe fn reading_reset(&self){let hwnd={let mut s=self.reading.borrow_mut();s.filter=None;s.resetting=true;s.aux.as_ref().map(|a|a.hwnd)};if let Some(h)=hwnd{DestroyWindow(h);}self.reading.borrow_mut().resetting=false;KillTimer(self.hwnd,TIMER);}
    unsafe fn reading_aux_step(&self){let mut s=self.reading.borrow_mut();let Some(a)=s.aux.as_mut()else{return};if a.blocked||a.pending.is_some(){return}let mut req=None;for chat in [Some(a.chat),a.lane.origin().filter(|id|*id!=a.chat)].into_iter().flatten(){if !a.verified.contains(&chat){req=Some((Check::Chat(chat),json!({"@type":"getChat","chat_id":chat})));break}if a.policy.denied(chat){a.block("Доступ закрыт или включена защита.");let hwnd=a.hwnd;drop(s);InvalidateRect(hwnd,null(),0);UpdateWindow(hwnd);return}if !a.policy.allowed(chat){if let Some(q)=a.policy.verification_request(chat){let k=match q["@type"].as_str(){Some("getBasicGroup")=>Check::Basic(live::number(&q["basic_group_id"])),Some("getSupergroup")=>Check::Super(live::number(&q["supergroup_id"])),_=>Check::Chat(chat)};req=Some((k,q));break}}}
        if req.is_none(){if let Lane::Forum(id)=a.lane{if !a.topic_ok{req=Some((Check::Topic(id),json!({"@type":"getForumTopic","chat_id":a.chat,"forum_topic_id":id})));}}}
        if req.is_none(){if !valid_member(a){a.block("Не подтверждён доступ к выбранной области.");let hwnd=a.hwnd;drop(s);InvalidateRect(hwnd,null(),0);return}a.ready=true;if a.cursor==0&&a.rows.is_empty(){req=a.lane.request(a.chat,0).map(|q|(Check::Page(0),q));}}
        let Some((kind,mut q))=req else{return};q["@extra"]=json!({"op":"reading_aux_request","token":a.token});a.pending=Some((kind,Instant::now()));a.notice=if matches!(kind,Check::Page(_)){"Загружаю сообщения…"}else{"Проверяю право доступа…"};let hwnd=a.hwnd;drop(s);if !self.send(q){let mut s=self.reading.borrow_mut();if let Some(a)=s.aux.as_mut(){a.pending=None;a.notice="Запрос не отправлен · Обновить";}}InvalidateRect(hwnd,null(),0);
    }
    unsafe fn reading_aux_page(&self){let mut s=self.reading.borrow_mut();let Some(a)=s.aux.as_mut().filter(|a|a.ready&&!a.blocked&&a.more&&a.pending.is_none()&&valid_member(a)&&a.cursor>0)else{return};let Some(mut q)=a.lane.request(a.chat,a.cursor)else{return};a.pending=Some((Check::Page(a.cursor),Instant::now()));a.notice="Загружаю более ранние…";q["@extra"]=json!({"op":"reading_aux_request","token":a.token});let hwnd=a.hwnd;drop(s);if !self.send(q){if let Some(a)=self.reading.borrow_mut().aux.as_mut(){a.pending=None;a.notice="Запрос не принят · Обновить";}}InvalidateRect(hwnd,null(),0);}
    unsafe fn reading_aux_refresh(&self){let mut s=self.reading.borrow_mut();let token=s.token();let Some(a)=s.aux.as_mut()else{return};a.token=token;a.clear_rows();a.deleted.clear();a.refreshing.clear();a.mutated.clear();a.dirty.clear();a.policy=Default::default();a.verified.clear();a.group_keys.clear();a.topic_ok=false;a.pending=None;a.ready=false;a.blocked=false;a.cursor=0;a.more=true;a.offset=0;a.max_offset=0;a.pending_scroll=0;a.page_after_layout=false;a.visible=None;a.anchor=None;a.notice="Повторно проверяю доступ…";let hwnd=a.hwnd;drop(s);InvalidateRect(hwnd,null(),0);UpdateWindow(hwnd);self.reading_aux_step();}
    unsafe fn reading_aux_scroll(&self,delta:i32){let mut s=self.reading.borrow_mut();let Some(a)=s.aux.as_mut()else{return};if !a.layout.ready(){if a.ready&&!a.blocked&&!a.layout.failed{a.pending_scroll=a.pending_scroll.saturating_add(delta);InvalidateRect(a.hwnd,null(),0);}return}let next=a.offset.saturating_add(delta).clamp(0,a.max_offset);let more=delta>0&&next==a.max_offset&&a.more&&a.pending.is_none();a.offset=next;a.anchor=None;let hwnd=a.hwnd;drop(s);InvalidateRect(hwnd,null(),0);if more{self.reading_aux_page();}}
    unsafe fn reading_refresh_tick(&self){
        let now=Instant::now();
        let requests={let mut state=self.reading.borrow_mut();let Some(a)=state.aux.as_mut().filter(|a|a.ready&&!a.blocked&&valid_member(a)&&self.reading_session().as_ref()==Some(&a.session))else{return};
            for r in a.refreshing.values_mut(){if r.inflight&&r.due<=now{r.retry(now)}}
            let mut requests=vec![];
            for (&id,r) in a.refreshing.iter_mut().filter(|(_,r)|!r.inflight&&r.due<=now).take(4){
                a.refresh_serial=a.refresh_serial.wrapping_add(1).max(1);r.serial=a.refresh_serial;r.inflight=true;r.due=now+Duration::from_secs(18);
                requests.push((a.token,id,r.serial,a.chat));
            }requests};
        for (token,id,serial,chat) in requests{
            if !self.send(json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"reading_aux_item","token":token,"id":id,"serial":serial}})){
                if let Some(a)=self.reading.borrow_mut().aux.as_mut().filter(|a|a.token==token){if let Some(r)=a.refreshing.get_mut(&id).filter(|r|r.serial==serial){r.retry(now);}}
            }
        }
    }
    pub(crate) unsafe fn reading_tick(&self){self.reading_filter_tick();self.reading_refresh_tick();let mut close=None;let mut repaint=None;{let mut s=self.reading.borrow_mut();if let Some(a)=s.aux.as_mut(){if self.reading_session().as_ref()!=Some(&a.session){close=Some(a.hwnd);}else if a.pending.is_some_and(|(_,at)|at.elapsed()>Duration::from_secs(18)){let page=a.pending.take().is_some_and(|(k,_)|matches!(k,Check::Page(_)));if !page{a.block("Проверка доступа не завершилась · Обновить");}else{a.notice="Telegram не ответил · Обновить";}repaint=Some(a.hwnd);}}}if let Some(h)=close{DestroyWindow(h);}if let Some(h)=repaint{InvalidateRect(h,null(),0);}let s=self.reading.borrow();if s.aux.is_none()&&s.filter.is_none(){KillTimer(self.hwnd,TIMER);}}
    pub(crate) unsafe fn reading_extras_event(&self,v:&Value)->bool{
        let op=v["@extra"]["op"].as_str().unwrap_or_default();let token=v["@extra"]["token"].as_u64().unwrap_or_default();let ty=v["@type"].as_str().unwrap_or_default();
        if matches!(op,"reading_filter_identity"|"reading_filter_replies"){
            let model=self.model.borrow();let key=self.reading_filter_key(&model);let mut s=self.reading.borrow_mut();let Some(f)=s.filter.as_mut().filter(|f|f.token==token&&key.as_ref()==Some(&f.key))else{return true};if op=="reading_filter_identity"{f.identity_pending=false;f.identity_ok=ty=="user"&&live::number(&v["id"])==model.me;f.names=Some(data::usernames(v,model.me));}else{let ids=std::mem::take(&mut f.reply_pending);f.owners.extend(data::verify_replies(v,f.key.chat,&ids,model.me));}f.requested_at=None;drop(s);drop(model);self.redraw();return true
        }
        if op=="reading_aux_request"{
            let mut s=self.reading.borrow_mut();let Some(a)=s.aux.as_mut().filter(|a|a.token==token)else{return true};if self.reading_session().as_ref()!=Some(&a.session){return true}let Some((check,_))=a.pending.take()else{return true};let mut again=false;let ok=match check{
                Check::Chat(id)=>if data::exact_chat(id,v){a.policy.event(v);a.verified.insert(id);let kind=&v["type"];if kind["@type"]=="chatTypeSupergroup"{a.group_keys.insert((true,live::number(&kind["supergroup_id"])));}else if kind["@type"]=="chatTypeBasicGroup"{a.group_keys.insert((false,live::number(&kind["basic_group_id"])));}again=true;true}else{false},
                Check::Basic(id)=>if ty=="basicGroup"&&live::number(&v["id"])==id{a.policy.event(v);again=true;true}else{false},Check::Super(id)=>if ty=="supergroup"&&live::number(&v["id"])==id{a.policy.event(v);again=true;true}else{false},
                Check::Topic(id)=>if ty=="forumTopic"&&live::number(&v["info"]["chat_id"])==a.chat&&live::number(&v["info"]["forum_topic_id"])==i64::from(id)&&v["info"]["is_hidden"]==false{a.topic_ok=true;again=true;true}else{false},
                Check::Page(from)=>a.ready&&valid_member(a)&&a.apply_page(v,from)
            };if !ok{if matches!(check,Check::Page(_))&&valid_member(a){a.notice="Ошибка загрузки · Обновить";a.more=true;}else{a.block("Telegram не подтвердил обычный доступ или контент защищён.");}}else if !again{a.notice=if a.rows.is_empty(){"Нет доступных сообщений в этой части"}else{"Только чтение · без отметок"};}let hwnd=a.hwnd;drop(s);InvalidateRect(hwnd,null(),0);if again{self.reading_aux_step();}else{UpdateWindow(hwnd);}return true
        }
        if op=="reading_aux_item"{
            let id=live::number(&v["@extra"]["id"]);let serial=v["@extra"]["serial"].as_u64().unwrap_or_default();
            let mut s=self.reading.borrow_mut();
            if let Some(a)=s.aux.as_mut().filter(|a|a.token==token&&a.ready&&!a.blocked&&valid_member(a)){
                if self.reading_session().as_ref()!=Some(&a.session)||a.deleted.contains(&id){return true}
                if !a.refreshing.get(&id).is_some_and(|r|r.inflight&&r.serial==serial){return true}
                if a.dirty.remove(&id){a.refreshing.insert(id,Refresh::new(Instant::now()));return true}
                if ty=="message"&&live::number(&v["id"])==id&&a.lane.accepts(a.chat,v){
                    a.refreshing.remove(&id);a.add(v);InvalidateRect(a.hwnd,null(),0);
                }else if ty=="error"&&!matches!(v["code"].as_i64(),Some(400|401|403|404)){
                    if let Some(r)=a.refreshing.get_mut(&id){r.retry(Instant::now());}
                }else{a.refreshing.remove(&id);a.notice="Сообщение больше недоступно";}
            }return true
        }
        let mut filter_redraw=false;let mut paint=None;{
            let mut s=self.reading.borrow_mut();if let Some(f)=s.filter.as_mut(){if ty=="updateUser"&&live::number(&v["user"]["id"])==f.key.session.me&&f.kind==Filter::Mention{f.names=Some(data::usernames(&v["user"],f.key.session.me));f.identity_ok=true;filter_redraw=true;}if ty=="updateDeleteMessages"&&live::number(&v["chat_id"])==f.key.chat{for id in v["message_ids"].as_array().into_iter().flatten().map(live::number){f.owners.insert(id,ReplyOwner::Unknown);}filter_redraw=true;}}
            let Some(a)=s.aux.as_mut()else{drop(s);if filter_redraw{self.redraw();}return false};let chat=live::number(&v["chat_id"]);let target_chat=chat==a.chat;let check_chat=target_chat||a.lane.origin()==Some(chat);let group=match ty{"updateBasicGroup"=>Some((false,live::number(&v["basic_group"]["id"]))),"updateSupergroup"=>Some((true,live::number(&v["supergroup"]["id"]))),_=>None};
            if matches!(ty,"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime")&&check_chat||group.is_some_and(|g|a.group_keys.contains(&g)){a.policy.event(v);if a.policy.denied(a.chat)||a.lane.origin().is_some_and(|id|a.policy.denied(id)){a.block("Доступ изменился, показ очищен.");paint=Some((a.hwnd,true));}}
            if ty=="updateNewChat"{let id=live::number(&v["chat"]["id"]);if id==a.chat||a.lane.origin()==Some(id){let mut raw=v["chat"].clone();raw["@type"]=json!("chat");a.policy.event(v);if !data::exact_chat(id,&raw)||a.ready&&!valid_member(a){a.block("Доступ или защита чата изменились.");paint=Some((a.hwnd,true));}}}
            if ty=="updateForumTopicInfo"&&live::number(&v["info"]["chat_id"])==a.chat{let info=&v["info"];if let Lane::Forum(id)=a.lane{if live::number(&info["forum_topic_id"])==i64::from(id)&&info["is_hidden"]==true{a.block("Выбранная тема скрыта.");paint=Some((a.hwnd,true));}}}
            if a.ready&&!a.blocked&&valid_member(a){match ty{
                "updateNewMessage"|"updateMessageSendSucceeded"=>{let raw=&v["message"];if a.lane.accepts(a.chat,raw){a.add(raw);paint=Some((a.hwnd,false));}},
                "updateChatLastMessage" if target_chat=>{let raw=&v["last_message"];if a.lane.accepts(a.chat,raw){a.add(raw);paint=Some((a.hwnd,false));}},
                "updateDeleteMessages" if target_chat=>{a.remember();for id in v["message_ids"].as_array().into_iter().flatten().map(live::number){a.remove_row(id);a.refreshing.remove(&id);a.dirty.remove(&id);if v["from_cache"]!=true{a.deleted.insert(id);}}if a.deleted.len()>2048||a.mutated.len()>2048{a.block("Много удалений · повторно проверь область кнопкой Обновить.");}paint=Some((a.hwnd,true));},
                "updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent" if target_chat=>{let id=live::number(&v["message_id"]);if a.rows.contains_key(&id)||a.refreshing.contains_key(&id){a.mutated.insert(id);a.remember();a.remove_row(id);paint=Some((a.hwnd,true));if ty=="updateMessageEphemeralContent"{a.deleted.insert(id);a.refreshing.remove(&id);a.dirty.remove(&id);}else if a.refreshing.contains_key(&id){a.dirty.insert(id);}else if a.refreshing.len()<128{a.refreshing.insert(id,Refresh::new(Instant::now()));}else{a.block("Много изменений · повторно проверь область кнопкой Обновить.");}}},_=>{}
            }}
        }if let Some((h,immediate))=paint{InvalidateRect(h,null(),0);if immediate{UpdateWindow(h);}}if filter_redraw{self.redraw();}false
    }
}

unsafe extern "system" fn aux_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_NCCREATE{let c=&*(lp as *const CREATESTRUCTW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,c.lpCreateParams as isize);return 1}let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const App;if ptr.is_null(){return DefWindowProcW(hwnd,msg,wp,lp)}let app=&*ptr;
    match msg{
        WM_PAINT=>{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let pending=aux_paint(app,hwnd,dc);EndPaint(hwnd,&ps);if pending&&IsWindowVisible(hwnd)!=0&&IsIconic(hwnd)==0{InvalidateRect(hwnd,null(),0);}else if !pending{let page=app.reading.borrow_mut().aux.as_mut().filter(|a|a.hwnd==hwnd).is_some_and(|a|std::mem::take(&mut a.page_after_layout));if page{app.reading_aux_page();}}0},WM_PRINTCLIENT=>{aux_paint(app,hwnd,wp as HDC);0},WM_ERASEBKGND=>1,
        WM_MOUSEWHEEL=>{let delta=(wp>>16)as i16 as i32;app.reading_aux_scroll(scale(delta*2,GetDpiForWindow(hwnd).max(96)as i32));0},
        WM_GETMINMAXINFO=>{let mm=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(hwnd).max(96)as i32;mm.ptMinTrackSize.x=scale(470,dpi);mm.ptMinTrackSize.y=scale(320,dpi);0},
        WM_SIZE=>{if let Some(a)=app.reading.borrow_mut().aux.as_mut().filter(|a|a.hwnd==hwnd){a.remember();a.layout.dirty=true;}InvalidateRect(hwnd,null(),0);0},WM_DPICHANGED=>{if let Some(a)=app.reading.borrow_mut().aux.as_mut().filter(|a|a.hwnd==hwnd){a.remember();a.layout.dirty=true;}let r=*(lp as *const RECT);SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);InvalidateRect(hwnd,null(),0);0},
        WM_LBUTTONUP=>{let dpi=GetDpiForWindow(hwnd).max(96)as i32;let r=client(hwnd);let x=lp as i16 as i32;let y=(lp>>16)as i16 as i32;if y<scale(58,dpi){if x>=r.right-scale(100,dpi){DestroyWindow(hwnd);}else if x>=r.right-scale(205,dpi){app.reading_aux_refresh();}else if x>=r.right-scale(300,dpi){app.reading_aux_page();}}0},
        WM_KEYDOWN|WM_SYSKEYDOWN=>{let key=wp as u16;let ctrl=GetKeyState(VK_CONTROL as i32)<0;let alt=GetKeyState(VK_MENU as i32)<0;let shift=GetKeyState(VK_SHIFT as i32)<0;let chord=key|if ctrl{crate::hotkey_data::CTRL}else{0}|if alt{crate::hotkey_data::ALT}else{0}|if shift{crate::hotkey_data::SHIFT}else{0};let mode=app.reading.borrow().aux.as_ref().map(|a|a.mode);let action=app.preferences.get().hotkeys.action(chord,crate::hotkey_data::Context::Canvas,app.preferences.get().ctrl_enter);if key==VK_ESCAPE||matches!((mode,action),(Some(Mode::Scene),Some(crate::hotkey_data::Action::Stream))){DestroyWindow(hwnd);return 0}if msg==WM_SYSKEYDOWN{return DefWindowProcW(hwnd,msg,wp,lp)}let dpi=GetDpiForWindow(hwnd).max(96)as i32;match key{VK_UP=>app.reading_aux_scroll(scale(60,dpi)),VK_DOWN=>app.reading_aux_scroll(-scale(60,dpi)),VK_PRIOR=>app.reading_aux_scroll(client(hwnd).bottom-scale(100,dpi)),VK_NEXT=>app.reading_aux_scroll(-(client(hwnd).bottom-scale(100,dpi))),VK_HOME=>app.reading_aux_scroll(i32::MAX/2),VK_END=>app.reading_aux_scroll(-i32::MAX/2),VK_F5=>app.reading_aux_refresh(),_=>{}}0},
        WM_CLOSE=>{DestroyWindow(hwnd);0},WM_DESTROY=>{app.reading_aux_closed(hwnd);0},_=>DefWindowProcW(hwnd,msg,wp,lp)
    }
}
unsafe fn aux_paint(app:&App,hwnd:HWND,dc:HDC)->bool{
    if dc.is_null(){return false}let rect=client(hwnd);let dpi=GetDpiForWindow(hwnd).max(96)as i32;let sc=|x|scale(x,dpi);let t=view::theme();SetDCBrushColor(dc,rgb(t.wall));FillRect(dc,&rect,GetStockObject(DC_BRUSH));let mut s=app.reading.borrow_mut();let Some(a)=s.aux.as_mut().filter(|a|a.hwnd==hwnd)else{return false};let valid=app.reading_session().as_ref()==Some(&a.session)&&a.ready&&!a.blocked&&valid_member(a);
    if !valid {a.layout.clear();}
    let width=(rect.right-sc(44)).max(sc(90));
    if valid&&a.layout.key!=Some((width,dpi,crate::visual_system::text_scale())){a.remember();}
    let font_key=(dpi,crate::visual_system::text_scale());
    if a.fonts.as_ref().is_none_or(|(key,_)|*key!=font_key){a.fonts=Some((font_key,Fonts::new(dpi)));}
    let fonts=&a.fonts.as_ref().unwrap().1;
    let g=Geo::from_pixels(rect.right,rect.bottom,dpi);let pen=Pen{dc,g,fonts,underlay:None};
    pen.fill(0,0,g.w,58,t.base);let label="СТРИМ-СЦЕНА · 1 чат";pen.text(10,3,(g.w-315).max(30),24,label,BOLD,t.ink,0);pen.text(10,29,(g.w-315).max(30),23,"Только текст · окно для OBS",SMALL,t.secondary,0);for (x,w,text) in [(g.w-300,95,"Раньше"),(g.w-205,105,"Обновить"),(g.w-100,100,"Закрыть Esc")]{pen.pill(x+3,8,w-6,42,8,t.field,t.base);pen.text(x+3,8,w-6,42,text,SMALL,t.ink,DT_CENTER);}
    let top=sc(64);let bottom=(rect.bottom-sc(28)).max(top+1);let left=sc(16);let old=SelectObject(dc,fonts.0[BODY]);SetBkMode(dc,TRANSPARENT as i32);
    let status=if valid{a.layout.ensure(&a.rows,width,dpi)}else{LayoutStatus::Unavailable};
    let pending=valid&&status==LayoutStatus::Pending;
    if valid&&status==LayoutStatus::Ready{
        let pos=&a.layout.positions;
        let total=a.layout.total;
        a.max_offset=(total-(bottom-top)).max(0);if let Some((id,y))=a.anchor.take(){if let Some((_,at,_))=pos.iter().find(|p|p.0==id){a.offset=(y-bottom+total-*at).clamp(0,a.max_offset);}}let delta=std::mem::take(&mut a.pending_scroll);a.offset=a.offset.saturating_add(delta).clamp(0,a.max_offset);if delta>0&&a.offset==a.max_offset&&a.more&&a.pending.is_none(){a.page_after_layout=true;}let origin=if total<bottom-top{top}else{bottom-total+a.offset};let clip=SaveDC(dc);IntersectClipRect(dc,0,top,rect.right,bottom);a.visible=None;
        let first=pos.partition_point(|&(_,at,h)|origin.saturating_add(at).saturating_add(h)<=top);
        for &(id,at,h) in &pos[first..]{let y=origin.saturating_add(at);if y>=bottom{break}if a.visible.is_none(){a.visible=Some((id,y));}let row=&a.rows[&id];let bounds=RECT{left,top:y,right:left+width,bottom:y+h};SetDCBrushColor(dc,rgb(if row.out{t.own}else{t.field}));FillRect(dc,&bounds,GetStockObject(DC_BRUSH));let who=if row.out{"Вы"}else{"Входящее"};let head=format!("{} · {}",who,live::time(row.date));SetTextColor(dc,rgb(t.secondary));let head=accounts::wide(&head);let mut hdr=RECT{left:left+sc(12),top:y+sc(4),right:left+width-sc(12),bottom:y+sc(25)};SelectObject(dc,fonts.0[SMALL]);DrawTextW(dc,head.as_ptr(),(head.len()-1)as i32,&mut hdr,DT_SINGLELINE|DT_NOPREFIX|DT_END_ELLIPSIS);SelectObject(dc,fonts.0[BODY]);SetTextColor(dc,rgb(t.ink));let body=&a.layout.rows[&id].body;
            let text_rect=RECT{left:left+sc(12),top:y+sc(27),right:left+width-sc(12),bottom:y+h-sc(8)};
            let viewport=RECT{left:0,top,right:rect.right,bottom};
            if !a.layout.renderer.draw(dc,body,text_rect,viewport,t.ink,if row.out{t.own}else{t.field}){
                // Device/renderer failure never substitutes mismatched GDI
                // line breaks using DWrite heights.
                let _=pen.text(g.unit(text_rect.left),g.unit(text_rect.top),g.unit(width-sc(24)),24,"\u{422}\u{435}\u{43a}\u{441}\u{442} \u{43d}\u{435}\u{434}\u{43e}\u{441}\u{442}\u{443}\u{43f}\u{435}\u{43d}",SMALL,t.secondary,0);
            }}
        RestoreDC(dc,clip);if a.rows.is_empty(){pen.text(16,82,g.w-32,80,"В этой части нет разрешённых сообщений. «Раньше» или «Обновить».",SUB,t.secondary,DT_CENTER);}
    }else if pending{pen.text(16,84,g.w-32,90,"\u{418}\u{437}\u{43c}\u{435}\u{440}\u{44f}\u{44e} \u{441}\u{43e}\u{43e}\u{431}\u{449}\u{435}\u{43d}\u{438}\u{44f}...",SUB,t.secondary,DT_CENTER);}
    else if valid{pen.text(16,84,g.w-32,90,"DirectWrite: \u{43d}\u{435} \u{443}\u{434}\u{430}\u{43b}\u{43e}\u{441}\u{44c} \u{438}\u{437}\u{43c}\u{435}\u{440}\u{438}\u{442}\u{44c} \u{442}\u{435}\u{43a}\u{441}\u{442}. F5.",SUB,t.secondary,DT_CENTER);}
    else{pen.text(16,84,g.w-32,90,a.notice,SUB,t.secondary,DT_CENTER);}
    SelectObject(dc,old);pen.fill(0,g.h-27,g.w,27,t.base);pen.text(10,g.h-27,g.w-20,27,a.notice,SMALL,t.secondary,0);
    pending
}


#[cfg(test)]
#[test]
fn scene_layout_measures_only_changed_rows_on_scroll() {
    unsafe{
        let timer=Instant::now();
        let trace=|label:&str|eprintln!("[scene native] {label} {:.3}ms",timer.elapsed().as_secs_f64()*1000.);
        trace("COM begin");
        let apartment=crate::accessibility::Apartment::new();
        let graphics=crate::rich_layout::ThreadGraphics;
        trace("COM and graphics ready");
        let dc=CreateCompatibleDC(null_mut());assert!(!dc.is_null());
        let fonts=Fonts::new(96);let old=SelectObject(dc,fonts.0[BODY]);
        trace("DC and fonts ready");
        let mut rows:BTreeMap<i64,Projected>=(1..=240).map(|id|(id,Projected{
            id,date:0,out:false,sender:0,sender_chat:false,text:"Long mixed text from a synthetic message. ".repeat(120)
        })).collect();
        let mut layout=SceneLayout::default();
        let complete=|layout:&mut SceneLayout,rows:&BTreeMap<i64,Projected>,width:i32|{
            let initial=layout.measures;
            let mut milestone=60usize;
            for step in 0..=rows.len(){
                let before=layout.measures;
                let status=layout.ensure(rows,width,96);
                if step==0{trace(&format!("width {width}, first slice {} measures",layout.measures-before));}
                while layout.measures-initial>=milestone{
                    trace(&format!("width {width}, {milestone} measured"));milestone+=60;
                }
                assert!(layout.measures-before<=12);
                match status{
                    LayoutStatus::Ready=>return,
                    LayoutStatus::Pending=>{assert!(layout.measures>before);assert!(!layout.ready());},
                    LayoutStatus::Unavailable=>panic!("DirectWrite unavailable"),
                }
            }
            panic!("scene layout did not complete");
        };
        let row_height=(crate::rich_layout::scene_reference_height(&rows[&1].text,460-24,96).unwrap()+38).max(55);
        trace(&format!("independent DWrite reference ready: row height {row_height}px"));
        complete(&mut layout,&rows,460);
        assert_eq!(layout.measures,240);
        let total=layout.total;
        assert_eq!(total,240*(row_height+8));
        assert_eq!(layout.positions.len(),240);
        for (i,&(_,at,height)) in layout.positions.iter().enumerate(){assert_eq!(at,i as i32*(row_height+8));assert_eq!(height,row_height);}
        for _ in 0..100 {assert_eq!(layout.ensure(&rows,460,96),LayoutStatus::Ready);}
        assert_eq!(layout.measures,240);assert_eq!(layout.total,total);
        trace("100 unchanged calls complete");
        rows.get_mut(&120).unwrap().text="Edited".into();layout.remove(120);
        complete(&mut layout,&rows,460);assert_eq!(layout.measures,241);
        rows.remove(&1);layout.remove(1);
        complete(&mut layout,&rows,460);assert_eq!(layout.measures,241);
        trace("resize begin");
        complete(&mut layout,&rows,520);assert_eq!(layout.measures,480);
        let resized=(crate::rich_layout::scene_reference_height(&rows[&2].text,520-24,96).unwrap()+38).max(55);
        let edited=(crate::rich_layout::scene_reference_height(&rows[&120].text,520-24,96).unwrap()+38).max(55);
        assert_eq!(layout.total,238*(resized+8)+edited+8);
        trace("resize exact");
        // Verify the exact cached native layout is drawable through the
        // private D2D scratch surface on a real GDI bitmap. No rich raster.
        let bounds=RECT{left:0,top:0,right:640,bottom:300};
        let body_rect=RECT{left:10,top:10,right:506,bottom:290};
        // Screen-compatible DC from GetDC avoids monochrome compatible bitmap.
        let screen=GetDC(null_mut());assert!(!screen.is_null());
        let color_dc=CreateCompatibleDC(screen);assert!(!color_dc.is_null());
        let color_bmp=CreateCompatibleBitmap(screen,640,300);assert!(!color_bmp.is_null());
        let old_color=SelectObject(color_dc,color_bmp);assert!(!old_color.is_null());
        SetDCBrushColor(color_dc,rgb(0x223344));FillRect(color_dc,&bounds,GetStockObject(DC_BRUSH));
        assert!(layout.renderer.draw(color_dc,&layout.rows[&2].body,body_rect,bounds,0xffffff,0x223344));
        let mut changed=false;
        for y in 10..110{for x in 10..400{if GetPixel(color_dc,x,y)!=rgb(0x223344){changed=true;break}}if changed{break}}
        assert!(changed,"native scene text was not drawn");
        layout.renderer.release();SelectObject(color_dc,old_color);DeleteObject(color_bmp);DeleteDC(color_dc);ReleaseDC(null_mut(),screen);
        trace("native draw complete");
        layout.clear();assert!(layout.rows.is_empty());assert!(layout.positions.is_empty());
        SelectObject(dc,old);drop(fonts);DeleteDC(dc);
        trace("scene/layout/font/DC teardown complete");
        drop(graphics);trace("thread graphics dropped");
        drop(apartment);trace("COM dropped");
    }
}
