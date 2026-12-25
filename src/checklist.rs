//! Interactive TDLib checklist editor. The native dialog stages changes locally;
//! all mutations are validated against fresh message and rights responses.
use super::*;
use crate::checklist_data::{self as data,Draft,Limits,Mutation,Rights};
use serde_json::{json,Value};
use std::sync::atomic::{AtomicU64,Ordering};
use windows_sys::Win32::UI::Controls::{EM_SETLIMITTEXT,BST_CHECKED,BST_UNCHECKED};
static SERIAL:AtomicU64=AtomicU64::new(1);
fn token()->u64{SERIAL.fetch_add(1,Ordering::Relaxed)}
fn n(v:&Value)->i64{live::number(v)}
#[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord)]
struct Context{profile:String,chat:i64,topic:i32,id:i64}
struct Request{
    token:u64,ctx:Context,limits:[Option<i64>;3],premium:Option<bool>,message:Option<Value>,props:Option<Value>,
    mutation:Option<Mutation>,expected:Option<Value>,verify:bool,started:std::time::Instant,
}
struct Recovery{ctx:Context,draft:Draft,pending_id:i64,failed:bool}
#[derive(Default)]
pub struct State{request:Option<Request>,recoveries:std::collections::BTreeMap<u64,Recovery>,mutating:Option<(u64,Context,std::time::Instant)>,edit_recovery:std::collections::BTreeMap<Context,Draft>}
const OPTIONS:[&str;3]=["checklist_title_length_max","checklist_task_text_length_max","checklist_task_count_max"];
impl App{
    fn checklist_context(&self,id:i64)->Option<Context>{
        let profile=self.profile()?.id;let m=self.model.borrow();
        if self.locked.get()||!m.ready||m.bot||m.demo||m.stream{return None}
        let c=m.selected()?;let chat=m.current_id()?;
        if c.private||c.real.as_ref().is_some_and(|d|d.kind=="secret"){return None}
        if id>0&&!m.row(id).is_some_and(|r|!r.data.protected&&!r.data.restricted&&!r.data.pending){return None}
        Some(Context{profile,chat,topic:c.forum.active,id})
    }
    pub fn checklist_available(&self)->bool{self.checklist_context(0).is_some()&&self.model.borrow().can_write()}
    pub unsafe fn create_checklist(&self){if self.checklist_available(){self.checklist_begin(0)}else{self.alert("Чеклист в этом чате недоступен.");}}
    pub unsafe fn open_checklist(&self,id:i64){self.checklist_begin(id);}
    fn checklist_valid(&self,c:&Context)->bool{self.checklist_context(c.id).as_ref()==Some(c)}
    pub fn checklist_reset(&self){self.checklist_state.replace(Default::default());}
    unsafe fn checklist_begin(&self,id:i64){
        let Some(ctx)=self.checklist_context(id)else{return};
        {
            let mut s=self.checklist_state.borrow_mut();
            if s.request.as_ref().is_some_and(|r|r.started.elapsed().as_secs()>30){s.request=None;}
            if s.mutating.as_ref().is_some_and(|(_,_,at)|at.elapsed().as_secs()>30){s.mutating=None;}
            if s.request.is_some()||s.mutating.is_some(){drop(s);self.alert("Подождите завершения текущего запроса.");return}
        }
        let t=token();self.checklist_state.borrow_mut().request=Some(Request{token:t,ctx:ctx.clone(),limits:[None;3],premium:None,message:None,props:None,mutation:None,expected:None,verify:false,started:std::time::Instant::now()});
        if !self.checklist_requests(t,&ctx,false){self.checklist_state.borrow_mut().request=None;self.alert("Telegram недоступен.");}
    }
    fn checklist_requests(&self,t:u64,c:&Context,verify:bool)->bool{
        let req=|mut v:Value,step:&str|{
            v["@extra"]=json!({"op":"checklist_fetch","token":t,"step":step,"chat":c.chat,"id":c.id});
            self.send(v)
        };
        if !req(json!({"@type":"getMe"}),"premium"){return false}
        if !verify{for (i,name) in OPTIONS.iter().enumerate(){if !req(json!({"@type":"getOption","name":name}),&i.to_string()){return false}}}
        if c.id>0{
            if !req(json!({"@type":"getMessage","chat_id":c.chat,"message_id":c.id}),"message"){return false}
            if !req(json!({"@type":"getMessageProperties","chat_id":c.chat,"message_id":c.id}),"props"){return false}
        }
        true
    }
    unsafe fn checklist_ready(&self,r:Request){
        if !self.checklist_valid(&r.ctx)||self.busy.get(){return}
        let limits=Limits::new(r.limits[0].unwrap_or(0),r.limits[1].unwrap_or(0),r.limits[2].unwrap_or(0));
        let Some(limits)=limits else{self.alert("Telegram не предоставил актуальные ограничения чеклиста.");return};
        let premium=r.premium==Some(true);
        let ctx=r.ctx;let id=ctx.id;
        if id==0{
            if !premium{self.alert("Для создания чеклистов требуется Telegram Premium.");return}
            if !self.model.borrow().can_write(){return}
            let recovery=self.checklist_state.borrow().recoveries.iter().rev().find(|(_,r)|r.failed&&r.ctx==ctx).map(|(t,r)|(*t,r.draft.clone()));
            let draft=recovery.as_ref().map_or_else(Draft::empty,|(_,d)|d.clone());
            let prior=self.busy.replace(true);let result=Dialog::run(self,&ctx,draft,limits,Rights{add:true,mark:false,edit:true},true);self.busy.set(prior||self.locked.get());
            if let Some((Mutation::Create(input),draft))=result{
                if self.checklist_valid(&ctx)&&self.model.borrow().can_write()&&self.approve("Отправить чеклист?","Список будет отправлен в текущий чат Telegram. Черновик текста останется на месте.","Отправить"){
                    if !self.checklist_valid(&ctx){return}
                    if self.checklist_send_new(ctx,draft,input){if let Some((old,_))=recovery{self.checklist_state.borrow_mut().recoveries.remove(&old);}}
                }else if self.checklist_valid(&ctx){self.checklist_remember_failed(ctx,draft);}
            }
            return
        }
        let Some(msg)=r.message.filter(|v|data::ordinary_message(v,ctx.chat,id))else{self.alert("Чеклист недоступен или изменились ограничения доступа.");return};
        let props=r.props.unwrap_or_default();
        let Some(draft)=Draft::parse(&msg["content"]["list"])else{self.alert("Telegram прислал некорректный список задач.");return};
        let rights=Rights::parse(&props,premium);
        if r.verify{
            // The server exposes no CAS edit token. Re-read immediately before
            // sending and refuse full replacement if any task/caption changed.
            let expected=r.expected.unwrap_or_default();
            if expected["list"]!=msg["content"]["list"]||expected["markup"]!=msg["reply_markup"]||expected["edit_date"]!=msg["edit_date"]{
                self.alert("Чеклист изменился на другом устройстве. Изменения не отправлены; открой новый список.");return
            }
            let request=match r.mutation{
                Some(Mutation::Edit(checklist)) if rights.edit=>json!({"@type":"editMessageChecklist","chat_id":ctx.chat,"message_id":id,"checklist":checklist,"reply_markup":msg["reply_markup"]}),
                Some(Mutation::Add(tasks)) if rights.add=>json!({"@type":"addChecklistTasks","chat_id":ctx.chat,"message_id":id,"tasks":tasks}),
                Some(Mutation::Mark{done,undone}) if rights.mark=>json!({"@type":"markChecklistTasksAsDone","chat_id":ctx.chat,"message_id":id,"marked_as_done_task_ids":done,"marked_as_not_done_task_ids":undone}),
                _=>{self.alert("Telegram больше не разрешает изменять этот чеклист.");return}
            };
            let mut request=request;request["@extra"]=json!({"op":"checklist_mutation","token":r.token,"chat":ctx.chat,"id":id});
            if self.send(request){self.checklist_state.borrow_mut().mutating=Some((r.token,ctx,std::time::Instant::now()));}else{self.alert("Не удалось отправить изменения. Чеклист не менялся локально.");}
            return
        }
        // Keep a failed/concurrent edit as a separate local recovery preview;
        // never silently overwrite a newer server list. The user can compare
        // it and manually reapply only intended changes.
        let old=self.checklist_state.borrow().edit_recovery.get(&ctx).cloned();
        if let Some(old)=old{
            let mut preview=crate::rich_semantics::masked(data::text(&old.title),&old.title);
            for task in &old.tasks{preview.push_str(&format!("\n{}  {}",if task.done{"✓"}else{"○"},crate::rich_semantics::masked(data::text(&task.text),&task.text)));}
            let busy=self.busy.replace(true);
            modal::confirm(self.hwnd,"Несохранённые изменения · предыдущий черновик",&preview,"Открыть актуальный список");
            self.busy.set(busy||self.locked.get());if !self.checklist_valid(&ctx){return}
        }
        let prior=self.busy.replace(true);
        let result=Dialog::run(self,&ctx,draft,limits,rights,false);
        self.busy.set(prior||self.locked.get());
        let Some((mutation,recovery))=result else{return};
        if !self.checklist_valid(&ctx){return}
        {
            let mut state=self.checklist_state.borrow_mut();
            if state.edit_recovery.len()>=32&&!state.edit_recovery.contains_key(&ctx){drop(state);self.alert("Слишком много несохранённых правок чеклистов. Сначала восстановите один из черновиков.");return}
            state.edit_recovery.insert(ctx.clone(),recovery);
        }
        let t=token();
        let expected=json!({"list":msg["content"]["list"],"markup":msg["reply_markup"],"edit_date":msg["edit_date"]});
        self.checklist_state.borrow_mut().request=Some(Request{token:t,ctx:ctx.clone(),limits:r.limits,premium:None,message:None,props:None,
            mutation:Some(mutation),expected:Some(expected),verify:true,started:std::time::Instant::now()});
        if !self.checklist_requests(t,&ctx,true){self.checklist_state.borrow_mut().request=None;self.alert("Проверить право на изменение не удалось.");}
    }
    fn checklist_remember_failed(&self,ctx:Context,draft:Draft){
        let mut s=self.checklist_state.borrow_mut();if s.recoveries.len()>=32{if let Some(old)=s.recoveries.iter().find(|(_,r)|r.failed).map(|(t,_)|*t){s.recoveries.remove(&old);}else{return}}
        s.recoveries.insert(token(),Recovery{ctx,draft,pending_id:0,failed:true});
    }
    unsafe fn checklist_send_new(&self,ctx:Context,draft:Draft,input:Value)->bool{
        if !self.send_mode_valid(){self.alert("Время запланированной отправки прошло.");self.checklist_remember_failed(ctx,draft);return false}
        if self.checklist_state.borrow().recoveries.len()>=32{self.alert("Слишком много незавершённых отправок чеклистов.");self.checklist_remember_failed(ctx,draft);return false}
        let reply=self.ui.borrow().reply;
        let seq={let mut b=self.book.borrow_mut();match b.allocate(ctx.chat,None,""){Ok(q)=>{b.set_topic(q,ctx.topic);q},Err(e)=>{drop(b);self.alert(&e);self.checklist_remember_failed(ctx,draft);return false}}};
        let t=token();let mut req=json!({"@type":"sendMessage","chat_id":ctx.chat,"input_message_content":{"@type":"inputMessageChecklist","checklist":input},
            "options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},"@extra":{"op":"send","seq":seq,"chat":ctx.chat,"sticker":true,"checklist_token":t}});
        self.bind_topic(&mut req);if let Some(id)=reply{self.bind_reply(&mut req,id);self.book.borrow_mut().reply(seq,id);}
        self.apply_send_mode(&mut req);
        self.checklist_state.borrow_mut().recoveries.insert(t,Recovery{ctx:ctx.clone(),draft,pending_id:0,failed:false});
        if !self.send(req){self.book.borrow_mut().cancel(seq);if let Some(r)=self.checklist_state.borrow_mut().recoveries.get_mut(&t){r.failed=true};self.alert("Не удалось отправить. Список сохранён до повторного открытия чеклиста.");return false}
        self.ui.borrow_mut().reply=None;self.refresh_ui();true
    }
    pub unsafe fn checklist_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");let ty=v["@type"].as_str().unwrap_or("");
        if op=="send"&&ex["checklist_token"].is_u64(){
            let t=ex["checklist_token"].as_u64().unwrap_or_default();let mut s=self.checklist_state.borrow_mut();
            if let Some(r)=s.recoveries.get_mut(&t){if ty=="error"{r.failed=true;}else if ty=="message"&&n(&v["chat_id"])==r.ctx.chat{if v["sending_state"].is_null(){s.recoveries.remove(&t);}else{r.pending_id=n(&v["id"]);}}}
            return false
        }
        if matches!(ty,"updateMessageSendSucceeded"|"updateMessageSendFailed"){
            let chat=n(&v["message"]["chat_id"]);let old=n(&v["old_message_id"]);let mut s=self.checklist_state.borrow_mut();
            if let Some(t)=s.recoveries.iter().find(|(_,r)|r.ctx.chat==chat&&r.pending_id==old&&old!=0).map(|(t,_)|*t){
                if ty=="updateMessageSendSucceeded"{s.recoveries.remove(&t);}else if let Some(r)=s.recoveries.get_mut(&t){r.failed=true;}
            }
            return false
        }
        if !op.starts_with("checklist_"){return false}
        let t=ex["token"].as_u64().unwrap_or_default();
        if op=="checklist_fetch"{
            let mut state=self.checklist_state.borrow_mut();
            if !state.request.as_ref().is_some_and(|r|r.token==t){return true}
            if ty=="error"{let msg=v["message"].as_str().unwrap_or("Telegram не ответил");state.request=None;drop(state);if !self.locked.get(){self.alert(msg);}return true}
            let r=state.request.as_mut().unwrap();
            match ex["step"].as_str().unwrap_or("") {
                "premium"=>{if ty=="user"{r.premium=Some(v["is_premium"]==true)}else{r.premium=Some(false)}},
                "message"=>r.message=Some(v.clone()),"props"=>r.props=Some(v.clone()),
                "0"|"1"|"2"=>{let i=ex["step"].as_str().unwrap().parse::<usize>().unwrap();r.limits[i]=Some(if ty=="optionValueInteger"{n(&v["value"])}else{0});},
                _=>return true
            }
            let ready=r.premium.is_some()&&r.limits.iter().all(Option::is_some)&&(r.ctx.id==0||r.message.is_some()&&r.props.is_some());
            if ready{let r=state.request.take().unwrap();drop(state);self.checklist_ready(r);}
            return true
        }
        if op=="checklist_mutation"{
            let c={let mut s=self.checklist_state.borrow_mut();if s.mutating.as_ref().is_some_and(|(a,_,_)|*a==t){s.mutating.take().map(|(_,c,_)|c)}else{None}};
            if let Some(c)=c.filter(|c|self.checklist_valid(c)){
                if ty=="error"{self.alert(v["message"].as_str().unwrap_or("Telegram отклонил изменение."));}else if matches!(ty,"ok"|"message"){self.checklist_state.borrow_mut().edit_recovery.remove(&c);}
                self.send(json!({"@type":"getMessage","chat_id":c.chat,"message_id":c.id,"@extra":{"op":"checklist_refresh","chat":c.chat,"id":c.id}}));
            }
            return true
        }
        if op=="checklist_refresh"{
            if let Some(c)=self.checklist_context(n(&ex["id"])){if data::ordinary_message(v,c.chat,c.id){self.model.borrow_mut().handle(v);self.redraw();}}
            return true
        }
        true
    }
}

// Native modal editor with staged mutation modes, no optimistic server writes.
#[derive(Clone,Copy,PartialEq,Eq)]
enum Mode{Browse,Create,Edit,Add,Mark}
const TITLE_ID:i32=100;const LIST:i32=101;const TASK:i32=102;
const ADD_TASK:i32=103;const EDIT_TASK:i32=104;const REMOVE_TASK:i32=105;const UP:i32=106;const DOWN:i32=107;const TOGGLE:i32=108;
const MARK_MODE:i32=109;const ADD_MODE:i32=110;const EDIT_MODE:i32=111;const OTHER_ADD:i32=112;const OTHER_MARK:i32=113;const INFO:i32=114;
struct Dialog<'a>{
    app:&'a App,ctx:&'a Context,original:Draft,draft:RefCell<Draft>,limits:Limits,rights:Rights,
    mode:Cell<Mode>,result:RefCell<Option<(Mutation,Draft)>>,font:Cell<HFONT>
}
impl Drop for Dialog<'_>{fn drop(&mut self){let f=self.font.get();if !f.is_null(){unsafe{DeleteObject(f);}}}}
impl<'a> Dialog<'a>{
    unsafe fn run(app:&'a App,ctx:&'a Context,draft:Draft,limits:Limits,rights:Rights,create:bool)->Option<(Mutation,Draft)>{
        let d=Self{app,ctx,original:draft.clone(),draft:RefCell::new(draft),limits,rights,mode:Cell::new(if create{Mode::Create}else{Mode::Browse}),result:Default::default(),font:Cell::new(null_mut())};
        let style=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN;
        let template=[style,0,0,0,0,0];
        DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),app.hwnd,Some(proc),&d as *const _ as isize);
        d.result.take()
    }
    unsafe fn child(hwnd:HWND,class:*const u16,id:i32,style:u32,text:&str)->HWND{
        CreateWindowExW(0,class,accounts::wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,0,0,1,1,hwnd,id as HMENU,GetModuleHandleW(null()),null())
    }
    unsafe fn setup(&self,h:HWND){
        SetWindowTextW(h,w!("Hadal · Чеклист Telegram"));
        let edits=[(TITLE_ID,w!("EDIT"),WS_BORDER|WS_TABSTOP|ES_AUTOHSCROLL as u32,""),(TASK,w!("EDIT"),WS_BORDER|WS_TABSTOP|ES_AUTOHSCROLL as u32,"")];
        for (id,class,style,label) in edits{Self::child(h,class,id,style,label);}
        Self::child(h,w!("LISTBOX"),LIST,WS_BORDER|WS_TABSTOP|WS_VSCROLL|LBS_NOTIFY as u32,"");
        Self::child(h,w!("STATIC"),INFO,0,"");
        for (id,label) in[(ADD_TASK,"Добавить"),(EDIT_TASK,"Изменить"),(REMOVE_TASK,"Удалить"),(UP,"↑"),(DOWN,"↓"),(TOGGLE,"✓ / ○"),(MARK_MODE,"Отметки"),(ADD_MODE,"Добавить задачи"),(EDIT_MODE,"Редактировать список"),(IDOK,"Сохранить"),(IDCANCEL,"Закрыть")]{
            Self::child(h,w!("BUTTON"),id,WS_TABSTOP|BS_PUSHBUTTON as u32,label);
        }
        for(id,label)in[(OTHER_ADD,"Другие могут добавлять задачи"),(OTHER_MARK,"Другие могут отмечать задачи")]{Self::child(h,w!("BUTTON"),id,WS_TABSTOP|BS_AUTOCHECKBOX as u32,label);}
        SendMessageW(GetDlgItem(h,TITLE_ID),EM_SETLIMITTEXT,self.limits.title*2,0);
        SendMessageW(GetDlgItem(h,TASK),EM_SETLIMITTEXT,self.limits.task*2,0);
        let mut anchor:RECT=zeroed();GetWindowRect(self.app.hwnd,&mut anchor);let dpi=GetDpiForWindow(self.app.hwnd).max(96)as i32;
        let width=scale(660,dpi);let height=scale(620,dpi);
        SetWindowPos(h,null_mut(),anchor.left+(anchor.right-anchor.left-width)/2,anchor.top+(anchor.bottom-anchor.top-height)/2,width,height,SWP_NOZORDER);
        self.layout(h);self.mode(h,self.mode.get());SetTimer(h,crate::timer_ids::CHECKLIST_WINDOW,300,None);SetFocus(GetDlgItem(h,LIST));
    }
    unsafe fn layout(&self,h:HWND){
        let r=client(h);let g=Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(h).max(96)as i32);
        let font=CreateFontW(-g.s(15),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,crate::gdi::text_face());
        let old=self.font.replace(font);
        let place=|id:i32,x:i32,y:i32,w:i32,hg:i32|{let c=GetDlgItem(h,id);if !c.is_null(){SendMessageW(c,WM_SETFONT,font as usize,0);MoveWindow(c,g.s(x),g.s(y),g.s(w.max(1)),g.s(hg.max(1)),1);}};
        let w=g.w.max(360);let ht=g.h.max(420);let margin=16;
        place(INFO,margin,8,w-32,38);place(TITLE_ID,margin,50,w-32,32);place(LIST,margin,90,w-32,ht-292);
        let task_y=ht-194;place(TASK,margin,task_y,w-32,30);
        let sw=((w-32-5*6)/6).max(45);
        for (i,id) in [ADD_TASK,EDIT_TASK,REMOVE_TASK,UP,DOWN,TOGGLE].into_iter().enumerate(){place(id,margin+i as i32*(sw+6),task_y+36,sw,28);}
        let half=(w-38)/2;place(OTHER_ADD,margin,ht-126,half,28);place(OTHER_MARK,margin+half+6,ht-126,half,28);
        let mw=((w-32-12)/3).max(80);for(i,id)in[MARK_MODE,ADD_MODE,EDIT_MODE].into_iter().enumerate(){place(id,margin+i as i32*(mw+6),ht-96,mw,28);}
        place(IDOK,w-268,ht-48,120,32);place(IDCANCEL,w-140,ht-48,124,32);
        if !old.is_null(){DeleteObject(old);}
    }
    fn can_modify(&self)->bool{matches!(self.mode.get(),Mode::Create|Mode::Edit)}
    unsafe fn refresh(&self,h:HWND,selected:Option<usize>){
        let d=self.draft.borrow();let list=GetDlgItem(h,LIST);
        SendMessageW(list,LB_RESETCONTENT,0,0);
        for task in &d.tasks{let display=crate::rich_semantics::masked(data::text(&task.text),&task.text);let label=format!("{}  {}",if task.done{"✓"}else{"○"},display);
            SendMessageW(list,LB_ADDSTRING,0,accounts::wide(&label).as_ptr()as isize);}
        if let Some(i)=selected.filter(|i|*i<d.tasks.len()){SendMessageW(list,LB_SETCURSEL,i,0);}
        let mode=self.mode.get();
        let count=d.tasks.iter().filter(|r|r.done).count();
        let hint=match mode{Mode::Browse=>"Выберите действие ниже. Данные Telegram.",Mode::Create=>"Новый чеклист Telegram. Добавьте задачи.",Mode::Edit=>"Правка списка. При изменении текста форматирование этой строки сбрасывается.",Mode::Add=>"Добавьте новые задачи. Существующие защищены от изменений.",Mode::Mark=>"Выберите строки и переключите отметки. Изменения применятся после сохранения."};
        SetWindowTextW(GetDlgItem(h,INFO),accounts::wide(&format!("{hint}  {count}/{}",d.tasks.len())).as_ptr());
        drop(d);self.selection(h);
    }
    unsafe fn selected(h:HWND)->Option<usize>{let i=SendMessageW(GetDlgItem(h,LIST),LB_GETCURSEL,0,0);usize::try_from(i).ok()}
    unsafe fn selection(&self,h:HWND){
        let mode=self.mode.get();let d=self.draft.borrow();let i=Self::selected(h);let valid=i.is_some_and(|i|i<d.tasks.len());let new=i.is_some_and(|i|i>=self.original.tasks.len());
        let edit=self.can_modify()||mode==Mode::Add&&new;
        EnableWindow(GetDlgItem(h,EDIT_TASK),(valid&&edit)as i32);
        EnableWindow(GetDlgItem(h,REMOVE_TASK),(valid&&edit)as i32);
        EnableWindow(GetDlgItem(h,UP),(valid&&edit&&i.unwrap_or(0)>if mode==Mode::Add{self.original.tasks.len()}else{0})as i32);
        EnableWindow(GetDlgItem(h,DOWN),(valid&&edit&&i.unwrap_or(0)+1<d.tasks.len())as i32);
        EnableWindow(GetDlgItem(h,TOGGLE),(valid&&mode==Mode::Mark)as i32);
        if let Some(task)=i.and_then(|i|d.tasks.get(i)).filter(|_|edit){SetWindowTextW(GetDlgItem(h,TASK),accounts::wide(data::text(&task.text)).as_ptr());}
        else{SetWindowTextW(GetDlgItem(h,TASK),w!(""));}
    }
    unsafe fn mode(&self,h:HWND,mode:Mode){
        self.mode.set(mode);let d=self.draft.borrow();
        let edit=matches!(mode,Mode::Create|Mode::Edit);
        let title=if edit{data::text(&d.title).to_owned()}else{crate::rich_semantics::masked(data::text(&d.title),&d.title)};
        SetWindowTextW(GetDlgItem(h,TITLE_ID),accounts::wide(&title).as_ptr());EnableWindow(GetDlgItem(h,TITLE_ID),edit as i32);
        let can_add=edit||mode==Mode::Add;
        EnableWindow(GetDlgItem(h,TASK),can_add as i32);EnableWindow(GetDlgItem(h,ADD_TASK),can_add as i32);
        for(id,v)in[(OTHER_ADD,d.others_add),(OTHER_MARK,d.others_mark)]{EnableWindow(GetDlgItem(h,id),edit as i32);SendMessageW(GetDlgItem(h,id),BM_SETCHECK,if v{BST_CHECKED}else{BST_UNCHECKED}as usize,0);}
        for(id,v)in[(MARK_MODE,self.rights.mark),(ADD_MODE,self.rights.add),(EDIT_MODE,self.rights.edit)]{EnableWindow(GetDlgItem(h,id),(mode==Mode::Browse&&v)as i32);}
        EnableWindow(GetDlgItem(h,IDOK),(mode!=Mode::Browse)as i32);drop(d);self.refresh(h,None);
    }
    unsafe fn command(&self,h:HWND,id:i32,notify:usize){
        if !self.app.checklist_valid(self.ctx){EndDialog(h,0);return}
        if id==IDCANCEL{EndDialog(h,0);return}
        if id==LIST&&notify==LBN_SELCHANGE as usize{self.selection(h);return}
        if id==LIST&&notify==LBN_DBLCLK as usize&&self.mode.get()==Mode::Mark{self.command(h,TOGGLE,0);return}
        if id==IDOK{
            let mut d=self.draft.borrow_mut();let mode=self.mode.get();
            if self.can_modify(){d.update_title(&get_text(GetDlgItem(h,TITLE_ID)));d.others_add=SendMessageW(GetDlgItem(h,OTHER_ADD),BM_GETCHECK,0,0)==BST_CHECKED as isize;
                d.others_mark=SendMessageW(GetDlgItem(h,OTHER_MARK),BM_GETCHECK,0,0)==BST_CHECKED as isize;}
            let mutation=match mode {
                Mode::Create=>d.input(self.limits).map(Mutation::Create),Mode::Edit=>d.input(self.limits).map(Mutation::Edit),
                Mode::Add=>d.additions(&self.original,self.limits).map(Mutation::Add),Mode::Mark=>d.marks(&self.original).map(|(done,undone)|Mutation::Mark{done,undone}),Mode::Browse=>None,
            };
            if let Some(m)=mutation{self.result.replace(Some((m,d.clone())));drop(d);EndDialog(h,1);}
            else{modal::notice(h,"Чеклист","Проверьте заголовок, задачи и ограничения Telegram или внесите изменение.");}
            return
        }
        match id{MARK_MODE if self.mode.get()==Mode::Browse&&self.rights.mark=>{self.mode(h,Mode::Mark);return},ADD_MODE if self.mode.get()==Mode::Browse&&self.rights.add=>{self.mode(h,Mode::Add);return},EDIT_MODE if self.mode.get()==Mode::Browse&&self.rights.edit=>{self.mode(h,Mode::Edit);return},_=>{}}
        let mode=self.mode.get();let mut d=self.draft.borrow_mut();let i=Self::selected(h).filter(|i|*i<d.tasks.len());let edit=self.can_modify()||mode==Mode::Add&&i.is_some_and(|i|i>=self.original.tasks.len());
        let next=match id{
            ADD_TASK if self.can_modify()||mode==Mode::Add=>{let s=get_text(GetDlgItem(h,TASK));if !d.push(s.trim(),self.limits){modal::notice(h,"Чеклист","Задача пуста, превышен лимит длины или количества.");return}Some(d.tasks.len()-1)}
            EDIT_TASK if edit=>{let Some(i)=i else{return};if !d.edit_task(i,&get_text(GetDlgItem(h,TASK)),self.limits){modal::notice(h,"Чеклист","Проверьте текст задачи.");return}Some(i)}
            REMOVE_TASK if edit=>{let Some(i)=i else{return};d.tasks.remove(i);i.checked_sub(1).or(Some(0))}
            UP if edit=>{let Some(i)=i.filter(|i|*i>if mode==Mode::Add{self.original.tasks.len()}else{0})else{return};d.tasks.swap(i,i-1);Some(i-1)}
            DOWN if edit=>{let Some(i)=i.filter(|i|i+1<d.tasks.len())else{return};d.tasks.swap(i,i+1);Some(i+1)}
            TOGGLE if mode==Mode::Mark=>{let Some(i)=i else{return};d.tasks[i].done=!d.tasks[i].done;Some(i)}
            _=>return
        };
        drop(d);self.refresh(h,next);
        if id==ADD_TASK{SetWindowTextW(GetDlgItem(h,TASK),w!(""));SetFocus(GetDlgItem(h,TASK));}
    }
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);let d=&*(lp as *const Dialog);d.setup(h);if IsWindow(h)!=0{crate::visual_system::dialog_theme(h);}return 0}
    let p=GetWindowLongPtrW(h,GWLP_USERDATA) as *const Dialog;if p.is_null(){return 0}let d=&*p;
    match msg{
        WM_SIZE|WM_DPICHANGED=>d.layout(h),
        WM_GETMINMAXINFO=>{let m=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(h).max(96)as i32;m.ptMinTrackSize.x=scale(560,dpi);m.ptMinTrackSize.y=scale(520,dpi);},
        WM_COMMAND=>d.command(h,(wp&0xffff)as i32,wp>>16),WM_TIMER if wp==crate::timer_ids::CHECKLIST_WINDOW=>{if !d.app.checklist_valid(d.ctx){EndDialog(h,0);}},WM_DESTROY=>{KillTimer(h,crate::timer_ids::CHECKLIST_WINDOW);},WM_CLOSE=>{EndDialog(h,0);},_=>return 0
    }1
}
