//! Server-authorized public poll voters. No access for anonymous polls and no
//! guesses based on votes, reactions, or local contact identity.
use super::*;
use crate::poll_voters_data as data;
use serde_json::{Value,json};
use std::sync::atomic::{AtomicU64,Ordering};
static SERIAL:AtomicU64=AtomicU64::new(1);
fn n(v:&Value)->i64{live::number(v)}
const CHANGED:u32=WM_APP+197;
const OPTIONS:i32=101;const VOTERS:i32=102;const MORE:i32=103;const REFRESH:i32=104;const INFO:i32=105;
struct Session{
    token:u64,profile:String,chat:i64,topic:i32,id:i64,poll:Value,option:usize,option_key:String,
    pages:data::Pages,pending:Option<u64>,refresh:Option<u64>,status:String,window:HWND,revision:u64,requested:std::time::Instant,
}
#[derive(Default)]pub struct State{session:Option<Session>}
fn options(p:&Value)->Vec<(usize,String,String)>{
    crate::bot_social_data::options(p).into_iter().enumerate().map(|(i,v)|(i,v["id"].as_str().unwrap_or("").into(),crate::rich_semantics::masked(v["text"]["text"].as_str().unwrap_or("Вариант"),&v["text"]))).collect()
}
impl App{
    fn poll_view_allowed(&self,s:&Session)->bool{
        if self.locked.get()||self.profile().as_ref().map(|p|&p.id)!=Some(&s.profile){return false}
        let m=self.model.borrow();m.ready&&!m.stream&&!m.bot&&m.current_id()==Some(s.chat)
            &&m.selected().is_some_and(|c|!c.private&&c.forum.active==s.topic)
            &&m.row(s.id).is_some_and(|r|!r.data.restricted&&!r.data.protected&&!r.data.pending)
    }
    pub fn poll_voters_reset(&self){
        let old=self.poll_voters_state.borrow_mut().session.take();if let Some(old)=old{if !old.window.is_null(){unsafe{PostMessageW(old.window,WM_CLOSE,0,0);}}}
    }
    pub unsafe fn open_poll_voters(&self,chat:i64,id:i64){
        let Some(profile)=self.profile().map(|p|p.id)else{return};let topic=self.current_topic();
        let Some(poll)=self.model.borrow().row(id).and_then(|r|crate::bot_social::poll(&r.data).cloned()).filter(data::allowed)else{return};
        let t=SERIAL.fetch_add(1,Ordering::Relaxed);
        let s=Session{token:t,profile,chat,topic,id,poll,option:0,option_key:String::new(),pages:Default::default(),pending:None,refresh:Some(t),status:"Загрузка опроса…".into(),window:null_mut(),revision:0,requested:std::time::Instant::now()};
        if !self.poll_view_allowed(&s)||self.busy.get(){return}
        self.poll_voters_reset();self.poll_voters_state.borrow_mut().session=Some(s);
        if !self.send(json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"poll_voters_message","token":t,"request":t}})){self.poll_voters_reset();self.alert("Telegram недоступен.");}
    }
    fn poll_notify(s:&Session){if !s.window.is_null(){unsafe{PostMessageW(s.window,CHANGED,0,0);}}}
    unsafe fn poll_voters_fetch(&self,reset:bool){
        let mut state=self.poll_voters_state.borrow_mut();let Some(s)=state.session.as_mut()else{return};
        if !self.poll_view_allowed(s)||!data::allowed(&s.poll)||s.refresh.is_some(){return}
        if reset{s.pages=Default::default();s.pending=None;}
        if s.pending.is_some()||s.pages.finished{return}
        let valid=options(&s.poll).into_iter().find(|(i,key,_)|*i==s.option&&key==&s.option_key);
        if valid.is_none(){return}
        let t=SERIAL.fetch_add(1,Ordering::Relaxed);let offset=s.pages.offset;
        s.pending=Some(t);s.requested=std::time::Instant::now();s.status="Загрузка участников…".into();
        let req=json!({"@type":"getPollVoters","chat_id":s.chat,"message_id":s.id,"option_id":s.option,"offset":offset,"limit":50,
            "@extra":{"op":"poll_voters_page","token":s.token,"request":t,"option":s.option,"option_key":s.option_key,"offset":offset}});
        if !self.send(req){s.pending=None;s.status="Telegram недоступен. Можно повторить.".into();}
        Self::poll_notify(s);
    }
    unsafe fn poll_voters_refresh(&self){
        let mut state=self.poll_voters_state.borrow_mut();let Some(s)=state.session.as_mut()else{return};
        if !self.poll_view_allowed(s){return}
        let t=SERIAL.fetch_add(1,Ordering::Relaxed);s.refresh=Some(t);s.requested=std::time::Instant::now();s.pending=None;s.pages=Default::default();s.status="Обновление опроса…".into();
        if !self.send(json!({"@type":"getMessage","chat_id":s.chat,"message_id":s.id,"@extra":{"op":"poll_voters_message","token":s.token,"request":t}})){s.refresh=None;s.status="Не удалось обновить.".into();}
        Self::poll_notify(s);
    }
    fn update_poll(&self,poll:&Value,chat:i64,id:i64){
        let mut st=self.poll_voters_state.borrow_mut();let Some(s)=st.session.as_mut()else{return};
        if s.chat!=chat||s.id!=id{return}
        if n(&poll["id"])!=n(&s.poll["id"]){s.poll=Value::Null;s.pages=Default::default();s.pending=None;s.status="Опрос изменился. Обновите список.".into();s.revision+=1;Self::poll_notify(s);return}
        if !data::allowed(poll){s.poll=Value::Null;s.pages=Default::default();s.pending=None;s.status="Telegram больше не позволяет получать участников.".into();s.revision+=1;Self::poll_notify(s);return}
        if s.poll==*poll{return}
        s.poll=poll.clone();let opts=options(poll);let chosen=opts.iter().find(|(_,key,_)|*key==s.option_key).or(opts.first());
        if let Some((i,key,_))=chosen{s.option=*i;s.option_key=key.clone();}
        s.pages=Default::default();s.pending=None;s.status="Голосование изменилось. Обновляю…".into();s.revision+=1;Self::poll_notify(s);
        drop(st);unsafe{self.poll_voters_fetch(true);}
    }
    pub unsafe fn poll_voters_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if ty=="updateMessageContent"{
            let(c,id)=(n(&v["chat_id"]),n(&v["message_id"]));
            self.update_poll(&v["new_content"]["poll"],c,id);
            // Content no longer a poll: revoke the viewer.
            if v["new_content"]["@type"]!="messagePoll"{let mut st=self.poll_voters_state.borrow_mut();if let Some(s)=st.session.as_mut().filter(|s|s.chat==c&&s.id==id){s.poll=Value::Null;s.pages=Default::default();s.pending=None;s.status="Опрос больше недоступен.".into();s.revision+=1;Self::poll_notify(s);}}
            return false
        }
        if ty=="updatePoll"{let target=self.poll_voters_state.borrow().session.as_ref().filter(|s|n(&s.poll["id"])==n(&v["poll"]["id"])).map(|s|(s.chat,s.id));if let Some((c,id))=target{self.update_poll(&v["poll"],c,id);}return false}
        if !op.starts_with("poll_voters_"){return false}
        let t=ex["token"].as_u64().unwrap_or_default();let request=ex["request"].as_u64();
        let mut state=self.poll_voters_state.borrow_mut();let Some(s)=state.session.as_mut().filter(|s|s.token==t)else{return true};
        if !self.poll_view_allowed(s){drop(state);self.poll_voters_reset();return true}
        if op=="poll_voters_message"{
            if s.refresh!=request{return true}s.refresh=None;
            let p=&v["content"]["poll"];let valid=ty=="message"&&n(&v["chat_id"])==s.chat&&n(&v["id"])==s.id&&v["can_be_saved"]==true&&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null()&&data::allowed(p);
            if !valid{s.poll=Value::Null;s.pages=Default::default();s.status="Опрос недоступен или Telegram не разрешает список голосов.".into();s.revision+=1;let open=!s.window.is_null();Self::poll_notify(s);drop(state);if !open{self.poll_voters_reset();self.alert("Telegram не разрешает просмотр голосовавших.");}return true}
            s.poll=p.clone();let opts=options(p);let Some((i,key,_))=opts.iter().find(|(_,key,_)|key==&s.option_key).or(opts.first())else{return true};s.option=*i;s.option_key=key.clone();s.pages=Default::default();s.revision+=1;s.status.clear();
            let open=!s.window.is_null();Self::poll_notify(s);drop(state);
            if open{self.poll_voters_fetch(true);}else if !self.busy.get(){self.poll_voters_dialog(t);}else{self.poll_voters_reset();}
            return true
        }
        if op=="poll_voters_page"{
            if s.pending!=request||ex["option"].as_u64()!=Some(s.option as u64)||ex["option_key"]!=s.option_key||n(&ex["offset"])!=s.pages.offset as i64{return true}
            s.pending=None;
            if ty=="error"{s.status="Telegram не вернул эту страницу. Можно обновить или повторить.".into();}
            else if !s.pages.append(v){s.pages=Default::default();s.status="Число голосов изменилось. Нажмите «Обновить».".into();}
            else{s.status=format!("Показано {} из {}{}",s.pages.rows.len(),s.pages.total,if s.pages.offset>=5000{" · предел просмотра"}else if s.pages.finished&&s.pages.rows.len()!=s.pages.total as usize{" · список изменился, обновите"}else{""});}
            s.revision+=1;Self::poll_notify(s);return true
        }
        true
    }
    unsafe fn poll_voters_dialog(&self,t:u64){
        let d=Viewer{app:self,t,font:Cell::new(null_mut()),options_revision:Cell::new(0)};
        let style=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN;
        let tpl=[style,0,0,0,0,0];let prior=self.busy.replace(true);
        DialogBoxIndirectParamW(GetModuleHandleW(null()),tpl.as_ptr().cast(),self.hwnd,Some(proc),&d as *const _ as isize);
        if self.poll_voters_state.borrow().session.as_ref().is_some_and(|s|s.token==t){self.poll_voters_state.borrow_mut().session=None;}
        self.busy.set(prior||self.locked.get());
    }
}
struct Viewer<'a>{app:&'a App,t:u64,font:Cell<HFONT>,options_revision:Cell<u64>}
impl Drop for Viewer<'_>{fn drop(&mut self){let f=self.font.get();if !f.is_null(){unsafe{DeleteObject(f);}}}}
impl Viewer<'_>{
    unsafe fn init(&self,h:HWND){
        SetWindowTextW(h,w!("Hadal · Кто голосовал"));
        let child=|class,id:i32,style:u32,label:&str|CreateWindowExW(0,class,accounts::wide(label).as_ptr(),WS_VISIBLE|WS_CHILD|style,0,0,1,1,h,id as HMENU,GetModuleHandleW(null()),null());
        child(w!("COMBOBOX"),OPTIONS,WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32,"");
        child(w!("LISTBOX"),VOTERS,WS_BORDER|WS_VSCROLL|WS_TABSTOP|LBS_NOINTEGRALHEIGHT as u32,"");
        child(w!("STATIC"),INFO,0,"");
        child(w!("BUTTON"),MORE,WS_TABSTOP|BS_PUSHBUTTON as u32,"Ещё");
        child(w!("BUTTON"),REFRESH,WS_TABSTOP|BS_PUSHBUTTON as u32,"Обновить");
        child(w!("BUTTON"),IDCANCEL,WS_TABSTOP|BS_PUSHBUTTON as u32,"Закрыть");
        if let Some(s)=self.app.poll_voters_state.borrow_mut().session.as_mut(){s.window=h;}
        let mut r:RECT=zeroed();GetWindowRect(self.app.hwnd,&mut r);let dpi=GetDpiForWindow(h).max(96)as i32;let(w,hg)=(scale(620,dpi),scale(540,dpi));
        SetWindowPos(h,null_mut(),r.left+(r.right-r.left-w)/2,r.top+(r.bottom-r.top-hg)/2,w,hg,SWP_NOZORDER);
        self.layout(h);self.update(h);self.app.poll_voters_fetch(true);SetTimer(h,crate::timer_ids::POLL_VOTERS_WINDOW,300,None);SetFocus(GetDlgItem(h,OPTIONS));
    }
    unsafe fn layout(&self,h:HWND){
        let r=client(h);let g=Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(h).max(96)as i32);
        let f=CreateFontW(-g.s(16),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,crate::gdi::text_face());let old=self.font.replace(f);
        let place=|id:i32,x:i32,y:i32,w:i32,hg:i32|{let c=GetDlgItem(h,id);if !c.is_null(){SendMessageW(c,WM_SETFONT,f as usize,0);MoveWindow(c,g.s(x),g.s(y),g.s(w.max(1)),g.s(hg.max(1)),1);}};
        place(OPTIONS,16,12,g.w-32,180);place(VOTERS,16,48,g.w-32,g.h-148);place(INFO,16,g.h-92,g.w-32,32);
        place(MORE,16,g.h-47,110,32);place(REFRESH,132,g.h-47,130,32);place(IDCANCEL,g.w-136,g.h-47,120,32);
        if !old.is_null(){DeleteObject(old);}
    }
    unsafe fn update(&self,h:HWND){
        let st=self.app.poll_voters_state.borrow();let Some(s)=st.session.as_ref().filter(|s|s.token==self.t)else{EndDialog(h,0);return};
        if !self.app.poll_view_allowed(s){EndDialog(h,0);return}
        let combo=GetDlgItem(h,OPTIONS);
        if self.options_revision.get()!=s.revision{
            self.options_revision.set(s.revision);SendMessageW(combo,CB_RESETCONTENT,0,0);
            for (_,_,label) in options(&s.poll){SendMessageW(combo,CB_ADDSTRING,0,accounts::wide(&label).as_ptr()as isize);}
            SendMessageW(combo,CB_SETCURSEL,s.option,0);
        }
        let list=GetDlgItem(h,VOTERS);let top=SendMessageW(list,LB_GETTOPINDEX,0,0).max(0);
        SendMessageW(list,LB_RESETCONTENT,0,0);
        let m=self.app.model.borrow();
        for v in &s.pages.rows{
            let label=if v.chat{m.ids.get(&v.id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||format!("Чат Telegram {}",v.id))}
                else{m.users.get(&v.id).cloned().unwrap_or_else(||format!("Пользователь Telegram {}",v.id))};
            let label=if v.date>0{format!("{} · {}",label,live::time(v.date))}else{label};
            SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&label).as_ptr()as isize);
        }
        SendMessageW(list,LB_SETTOPINDEX,top as usize,0);
        SetWindowTextW(GetDlgItem(h,INFO),accounts::wide(&s.status).as_ptr());EnableWindow(GetDlgItem(h,MORE),(data::allowed(&s.poll)&&!s.pages.finished&&s.pending.is_none()&&s.refresh.is_none())as i32);
        EnableWindow(GetDlgItem(h,REFRESH),(s.refresh.is_none())as i32);
    }
    unsafe fn tick(&self,h:HWND){
        let mut st=self.app.poll_voters_state.borrow_mut();let Some(s)=st.session.as_mut().filter(|s|s.token==self.t)else{drop(st);EndDialog(h,0);return};
        if !self.app.poll_view_allowed(s){drop(st);EndDialog(h,0);return}
        if (s.pending.is_some()||s.refresh.is_some())&&s.requested.elapsed().as_secs()>30{
            s.pending=None;s.refresh=None;s.status="Telegram не ответил вовремя. Повторите запрос.".into();drop(st);self.update(h);
        }
    }
    unsafe fn select(&self,h:HWND){
        let i=SendMessageW(GetDlgItem(h,OPTIONS),CB_GETCURSEL,0,0);let Ok(i)=usize::try_from(i)else{return};
        let mut state=self.app.poll_voters_state.borrow_mut();let Some(s)=state.session.as_mut().filter(|s|s.token==self.t)else{return};
        if let Some((i,key,_))=options(&s.poll).into_iter().find(|(j,_,_)|*j==i){s.option=i;s.option_key=key;drop(state);self.app.poll_voters_fetch(true);}
    }
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);(&*(lp as *const Viewer)).init(h);if IsWindow(h)!=0{crate::visual_system::dialog_theme(h);}return 0}
    let p=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Viewer;if p.is_null(){return 0}let v=&*p;
    match msg{WM_SIZE|WM_DPICHANGED=>v.layout(h),CHANGED=>v.update(h),WM_COMMAND=>match (wp&0xffff)as i32{
        OPTIONS if wp>>16==CBN_SELCHANGE as usize=>v.select(h),MORE=>v.app.poll_voters_fetch(false),REFRESH=>v.app.poll_voters_refresh(),IDCANCEL=>{EndDialog(h,0);},_=>{}},
        WM_TIMER if wp==crate::timer_ids::POLL_VOTERS_WINDOW=>v.tick(h),WM_DESTROY=>{KillTimer(h,crate::timer_ids::POLL_VOTERS_WINDOW);},WM_CLOSE=>{EndDialog(h,0);},WM_GETMINMAXINFO=>{let m=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(h).max(96)as i32;m.ptMinTrackSize.x=scale(400,dpi);m.ptMinTrackSize.y=scale(360,dpi);},_=>return 0}1
}
