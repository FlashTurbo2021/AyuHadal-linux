//! Isolated, native Secret Chat window. TDLib alone owns the cryptographic
//! session and encrypted database. No conversation is inserted into the
//! regular model, drafts, notification preview, gallery cache, archive or MCP.
use super::*;
#[path="secret_media.rs"] mod secret_media;
#[path="secret_send.rs"] mod secret_send;
use secret_media::MediaView;
use crate::secret_data as data;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};
use windows_sys::core::PCWSTR;
const CLASS:&[u16]=&[72,97,100,97,108,83,101,99,114,101,116,87,105,110,100,111,119,0];
const TIMER:usize=crate::timer_ids::SECRET_CHAT;const EDIT:usize=400;const SEND:usize=401;const KEY:usize=402;const TTL:usize=403;const MORE:usize=404;const END:usize=405;const DELETE:usize=406;const LATEST:usize=407;const SPOILER:usize=408;const MEDIA:usize=409;const ATTACH:usize=410;
#[derive(Default)]struct Meta{title:String,user:i64,ttl:i32,can_send:bool,media_permissions:u16,key:Vec<u8>,state:&'static str,layer:i32,verified:bool}
struct Row{id:i64,out:bool,date:i64,text:String,hidden:Option<String>,expiry:Option<Instant>,ttl:Option<u64>,status:&'static str,read:bool,media:Option<data::Media>,media_name:Option<String>}
impl Drop for Row{fn drop(&mut self){config::wipe(&mut self.text);if let Some(v)=self.hidden.as_mut(){config::wipe(v);}if let Some(v)=self.media_name.as_mut(){config::wipe(v);}}}
struct ChatWindow{hwnd:HWND,edit:HWND,chat:i64,generation:u64,rows:BTreeMap<i64,Row>,expired:BTreeSet<i64>,deadlines:BTreeMap<i64,Instant>,offset:usize,visible:Vec<i64>,hits:Vec<(RECT,i64)>,selected:Option<i64>,fingerprint:bool,history_pending:bool,view_pending:Option<(u64,Vec<i64>,Instant)>,view_serial:u64,older:bool,send_pending:bool,delete_pending:Option<i64>,notice:String,font:HFONT,media:Option<MediaView>,attachment:Option<secret_send::AttachmentPreparation>}
impl ChatWindow{
    fn ingest(&mut self,mut row:Row,replace:bool){
        if self.expired.contains(&row.id){return}if let Some(&known)=self.deadlines.get(&row.id){row.expiry=Some(row.expiry.map_or(known,|x|x.min(known)));}
        if let Some(at)=row.expiry{self.deadlines.insert(row.id,at);if at<=Instant::now(){self.expired.insert(row.id);return}}
        if replace{if let Some(old)=self.rows.get(&row.id){row.read|=old.read;}self.rows.insert(row.id,row);}else{self.rows.entry(row.id).or_insert(row);}
    }
}
impl Drop for ChatWindow{fn drop(&mut self){config::wipe(&mut self.notice);unsafe{DeleteObject(self.font);}}}
#[derive(Default)]pub struct State{chats:BTreeMap<i64,Meta>,win:Option<ChatWindow>,generation:u64,create_pending:bool,expired:BTreeMap<i64,BTreeSet<i64>>,deadlines:BTreeMap<i64,BTreeMap<i64,Instant>>,known_files:BTreeSet<i64>,cleanup:BTreeSet<i64>,cleanup_ready:bool,cleanup_last:Option<Instant>,uploads:BTreeMap<i32,secret_send::UploadLease>,upload_seq:i32}
fn row(v:&Value)->Option<Row>{let id=data::num(&v["id"]);if id==0{return None}let c=&v["content"];let media=data::media(v);
    let media_name=(c["@type"]=="messageDocument").then(||crate::account_data::label(&c["document"]["file_name"],160));
    let mut text=if let Some(m)=media{let label=if m.hold{" · удерживай для просмотра"}else{" · выбери «Медиа»"};let mut line=format!("{}{label}",m.kind.label());if !m.hold{if let Some(name)=&media_name{if !name.is_empty(){line.push_str("\n");line.push_str(name);}}if !c["caption"]["text"].as_str().unwrap_or_default().is_empty(){let mut caption=crate::rich_semantics::masked(c["caption"]["text"].as_str().unwrap_or_default(),&c["caption"]);if !caption.is_empty(){line.push_str("\n");line.extend(caption.chars().take(4096));}config::wipe(&mut caption);}}line}else if data::text_visible(v)&&v["self_destruct_type"]["@type"]!="messageSelfDestructTypeImmediately"{c["text"]["text"].as_str().unwrap_or_default().to_owned()}else{match c["@type"].as_str().unwrap_or(""){
        "messageChatSetMessageAutoDeleteTime"=>format!("Таймер самоуничтожения: {} сек.",data::num(&c["message_auto_delete_time"])),
        "messageExpiredPhoto"|"messageExpiredVideo"|"messageExpiredVideoNote"|"messageExpiredVoiceNote"=>"Время просмотра истекло".into(),
        "messagePhoto"|"messageVideo"|"messageDocument"|"messageAudio"|"messageVoiceNote"|"messageVideoNote"|"messageAnimation"=>if data::immediate(v){"Одноразовый формат не поддерживается протоколом секретного чата".into()}else{"Защищённое медиа · нет доступного файла/формата".into()},
        "messageSticker"=>"Стикер".into(),_=>"Защищённое сообщение Telegram".into(),
    }};
    if text.len()>32*1024{let mut end=32*1024;while !text.is_char_boundary(end){end-=1}text.truncate(end)}
    let hidden=if data::text_visible(v)&&v["self_destruct_type"]["@type"]!="messageSelfDestructTypeImmediately"{
        let masked=crate::rich_semantics::masked(&text,&c["text"]);if masked!=text{Some(std::mem::replace(&mut text,masked))}else{None}
    }else{None};
    let expiry=data::lifespan(v).map(|s|Instant::now()+Duration::from_secs_f64(s.min(366.*86400.)));
    let status=match v["sending_state"]["@type"].as_str(){Some("messageSendingStatePending")=>"Отправляю…",Some("messageSendingStateFailed")=>"Не отправлено",_=>""};
    Some(Row{id,out:v["is_outgoing"]==true,date:data::num(&v["date"]),text,hidden,expiry,ttl:data::destruct_seconds(v),status,read:false,media,media_name})
}
fn state_label(s:&Meta)->&'static str{match s.state{"ready"=>"Секретный чат · сквозное шифрование TDLib","pending"=>"Ожидание согласия другого устройства","closed"=>"Секретный чат закрыт",_=>"Получаю состояние от Telegram…"}}
unsafe fn place(w:&ChatWindow){let mut r:RECT=zeroed();GetClientRect(w.hwnd,&mut r);let width=r.right.max(520);let height=r.bottom.max(350);let pad=12;let rowh=32;let controls=[(MORE,85),(LATEST,95),(KEY,135),(TTL,100),(SPOILER,90),(MEDIA,90),(DELETE,80),(END,105)];let total=controls.iter().map(|(_,n)|*n).sum::<i32>();let mut x=pad;for (id,wid) in controls{let w2=(wid*(width-pad*2)/total).max(64)-3;MoveWindow(GetDlgItem(w.hwnd,id as i32),x,82,w2,rowh,1);x+=w2+3;}MoveWindow(w.edit,pad,height-82,width-243,65,1);MoveWindow(GetDlgItem(w.hwnd,ATTACH as i32),width-225,height-82,96,65,1);MoveWindow(GetDlgItem(w.hwnd,SEND as i32),width-125,height-82,110,65,1);if let Some(m)=&w.media{m.place(secret_media::media_rect(w.hwnd));}}
unsafe extern "system" fn secure_edit(hwnd:HWND,msg:u32,wp:usize,lp:isize,_id:usize,_arg:usize)->isize{
    // Never let an EDIT's default context menu or accelerator export contents.
    if matches!(msg,WM_COPY|WM_CUT|WM_CONTEXTMENU|WM_DROPFILES)||(msg==WM_CHAR&&matches!(wp,3|24))||(msg==WM_KEYDOWN&&GetKeyState(VK_CONTROL as i32)<0&&matches!(wp as u16,0x43|0x58|VK_INSERT))||(msg==WM_KEYDOWN&&GetKeyState(VK_SHIFT as i32)<0&&wp as u16==VK_DELETE){return 0}
    DefSubclassProc(hwnd,msg,wp,lp)
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_NCCREATE{let cs=&*(lp as *const CREATESTRUCTW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,cs.lpCreateParams as isize);return 1}
    let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const App;if ptr.is_null(){return DefWindowProcW(hwnd,msg,wp,lp)}let a=&*ptr;
    match msg{
        WM_PAINT=>{a.secret_paint(hwnd);0},WM_ERASEBKGND=>1,
        WM_SIZE=>{if let Some(w)=a.secret.borrow().win.as_ref().filter(|w|w.hwnd==hwnd){place(w)}InvalidateRect(hwnd,null(),0);0},
        WM_TIMER if wp==TIMER=>{a.secret_tick(hwnd);0},
        WM_MOUSEWHEEL=>{if let Some(w)=a.secret.borrow_mut().win.as_mut().filter(|w|w.hwnd==hwnd){let n=((wp>>16)as i16)as i32;w.offset=(w.offset as i32+n.signum()*140).clamp(0,20_000_000)as usize;}InvalidateRect(hwnd,null(),0);0},
        WM_LBUTTONDOWN=>{let x=(lp&0xffff)as i16 as i32;let y=((lp>>16)&0xffff)as i16 as i32;if a.secret_hold_down(hwnd,x,y){return 0}DefWindowProcW(hwnd,msg,wp,lp)},
        WM_CAPTURECHANGED|WM_CANCELMODE=>{a.secret_hold_release(hwnd);0},
        WM_ACTIVATE if wp&0xffff==WA_INACTIVE as usize=>{a.secret_media_close();0},
        WM_LBUTTONUP=>{if a.secret_hold_release(hwnd){return 0}let x=(lp&0xffff)as i16 as i32;let y=((lp>>16)&0xffff)as i16 as i32;if let Some(w)=a.secret.borrow_mut().win.as_mut().filter(|w|w.hwnd==hwnd){w.selected=w.hits.iter().find(|(r,_)|x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom).map(|(_,id)|*id).filter(|id|!w.view_pending.as_ref().is_some_and(|(_,ids,_)|ids.contains(id)&&w.rows.get(id).is_some_and(|r|r.ttl.is_some())));}InvalidateRect(hwnd,null(),0);0},
        WM_COMMAND=>{if wp>>16==0&&matches!(wp&0xffff,SEND|KEY|TTL|MORE|END|DELETE|LATEST|SPOILER|MEDIA|ATTACH){a.secret_command(hwnd,wp&0xffff);}0},
        WM_CLOSE=>{DestroyWindow(hwnd);0},WM_DESTROY=>{KillTimer(hwnd,TIMER);a.secret_window_closed(hwnd);0},
        _=>DefWindowProcW(hwnd,msg,wp,lp)
    }
}
impl App{
    fn secret_allowed(&self)->bool{!self.locked.get()&&self.profile().is_some()&&{let m=self.model.borrow();m.ready&&!m.bot&&!m.stream&&!m.demo}}
    fn secret_req(&self,chat:i64,generation:u64,action:&str,mut req:Value)->bool{
        if !self.secret_allowed()&&!matches!(action,"close"|"media_cancel"|"media_cleanup_get"|"media_delete"){config::clear_value(&mut req);return false}
        if chat!=0&&!data::is_secret(chat){config::clear_value(&mut req);return false}
        let token=req["@extra"]["view_token"].as_u64().unwrap_or(0);let mid=data::num(&req["message_id"]);let file=data::num(&req["file_id"]);let sending=data::num(&req["options"]["sending_id"]);req["@extra"]=json!({"op":"secret_chat","chat":chat,"generation":generation,"action":action,"message":mid,"file":file,"sending_id":sending,"view_token":token});self.send(req)
    }
    pub unsafe fn secret_create(&self,user:i64){
        if !self.secret_allowed()||user<=0{return}
        let user_name={let m=self.model.borrow();if m.me==user||m.bot_users.contains(&user){return}m.users.get(&user).cloned().unwrap_or_else(||format!("Пользователь {user}"))};
        if self.secret.borrow().create_pending{return}
        if !self.approve("Создать секретный чат?",&format!("{user_name}\nTelegram создаст отдельный зашифрованный чат для этих двух устройств. Это не обычный личный диалог. Ключ нужно сверить с собеседником."),"Создать")||!self.secret_allowed(){return}
        if self.secret_req(0,0,"create",json!({"@type":"createNewSecretChat","user_id":user})){self.secret.borrow_mut().create_pending=true;}else{self.alert("Не удалось создать секретный чат.");}
    }
    pub unsafe fn secret_chats(&self){
        if !self.secret_allowed(){return}
        let ids=self.secret.borrow().chats.iter().map(|(&id,m)|(id,format!("{} · {}",if m.title.is_empty(){format!("Пользователь {}",m.user)}else{m.title.clone()},match m.state{"ready"=>"Готов","pending"=>"Ожидание","closed"=>"Закрыт",_=>"Проверяю"}))).collect::<Vec<_>>();
        let mut items=vec![(1,"Создать секретный чат…".into()),(2,"Загрузить ещё из основных чатов".into()),(3,"Загрузить ещё из архива".into())];items.extend(ids.iter().enumerate().map(|(i,(_,n))|(1000+i,n.clone())));
        let g=self.geo.get();let choice=popup::show(self.hwnd,&items,g.s((g.side+g.w-260)/2),g.s(HEAD+20));
        match choice{
            1=>{let users={let m=self.model.borrow();let mut users=m.chats.iter().filter(|c|c.real.as_ref().is_some_and(|d|d.kind=="private")&&c.peer_user>0&&c.peer_user!=m.me&&!m.bot_users.contains(&c.peer_user)).map(|c|(c.peer_user,c.name.clone())).collect::<Vec<_>>();users.sort_by(|a,b|a.1.cmp(&b.1));users.dedup_by_key(|u|u.0);users};if users.is_empty(){self.alert("Открой обычный диалог пользователя или найди его в Контактах, затем выбери «Секретный чат».");return}let options=users.iter().enumerate().map(|(i,(_,n))|(100+i,n.clone())).collect::<Vec<_>>();let n=popup::show(self.hwnd,&options,g.s((g.side+g.w-260)/2),g.s(HEAD+20));if n>=100{if let Some((id,_))=users.get(n-100){self.secret_create(*id);}}},
            2|3=>{self.secret_req(0,0,"load",json!({"@type":"loadChats","chat_list":{"@type":if choice==2{"chatListMain"}else{"chatListArchive"}},"limit":100}));},
            n if n>=1000=>{if let Some((id,_))=ids.get(n-1000){self.secret_open(*id);}},_=>{}
        }
    }
    unsafe fn secret_open(&self,chat:i64){
        if !self.secret_allowed()||!data::is_secret(chat)||!self.secret.borrow().chats.contains_key(&chat){return}
        if self.invisible(chat) {
            // A secret chat's read receipts start its self-destruct timers.
            // Never disclose a read silently or suppress those timers.
            let profile = self.profile();
            if !self.approve("Открыть секретный чат с отметкой о прочтении?",
                "В секретном чате отметки Telegram запускают таймеры удаления. На время этого просмотра «Невидимка» действовать не будет.",
                "Открыть с прочтением") || self.profile() != profile
                || !self.secret_allowed() || !self.secret.borrow().chats.contains_key(&chat) { return; }
        }
        let old=self.secret.borrow().win.as_ref().map(|w|w.hwnd);if let Some(h)=old{DestroyWindow(h);}
        let generation={let mut s=self.secret.borrow_mut();s.generation=s.generation.wrapping_add(1).max(1);s.generation};
        let cls=WNDCLASSW{lpfnWndProc:Some(proc),hInstance:GetModuleHandleW(null()),lpszClassName:CLASS.as_ptr(),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..zeroed()};RegisterClassW(&cls);
        let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,CLASS.as_ptr(),w!("Секретный чат · Hadal"),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,760,650,self.hwnd,null_mut(),GetModuleHandleW(null()),(self as *const App).cast());
        if hwnd.is_null(){self.alert("Не удалось создать окно секретного чата.");return}
        // Exclude the window from supported Windows capture APIs. No normal
        // chat previews/tasks are used; external cameras/admin cannot be blocked.
        if (SetWindowDisplayAffinity(hwnd,WDA_EXCLUDEFROMCAPTURE)==0&&SetWindowDisplayAffinity(hwnd,WDA_MONITOR)==0)||!secret_media::capture_protected(hwnd){DestroyWindow(hwnd);self.alert("Windows не разрешила защитить окно от системного захвата. Чат не открывается.");return}
        let child=|class:PCWSTR,title:PCWSTR,id:usize,style:u32|CreateWindowExW(0,class,title,WS_CHILD|WS_VISIBLE|style,0,0,1,1,hwnd,id as HMENU,GetModuleHandleW(null()),null());
        let edit=child(w!("EDIT"),w!(""),EDIT,WS_TABSTOP|WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_AUTOVSCROLL as u32|ES_WANTRETURN as u32);
        if edit.is_null()||SetWindowSubclass(edit,Some(secure_edit),1,0)==0{DestroyWindow(hwnd);self.alert("Не удалось создать защищённый редактор.");return}
        SendMessageW(edit,EM_SETLIMITTEXT,4096,0);
        let font=CreateFontW(-18,0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,gdi::text_face());if font.is_null(){DestroyWindow(hwnd);return;}SendMessageW(edit,WM_SETFONT,font as usize,1);
        for (id,label) in [(SEND,w!("Отправить")),(ATTACH,w!("Вложение")),(KEY,w!("Сверить ключ")),(TTL,w!("Таймер TTL")),(MORE,w!("Раньше")),(LATEST,w!("Последние")),(SPOILER,w!("Спойлер")),(MEDIA,w!("Медиа")),(END,w!("Закрыть чат")),(DELETE,w!("Удалить"))]{let b=child(w!("BUTTON"),label,id,WS_TABSTOP|BS_PUSHBUTTON as u32);if b.is_null(){DeleteObject(font);DestroyWindow(hwnd);return}SendMessageW(b,WM_SETFONT,font as usize,1);}
        let (expired,deadlines)={let mut s=self.secret.borrow_mut();(s.expired.remove(&chat).unwrap_or_default(),s.deadlines.remove(&chat).unwrap_or_default())};
        self.secret.borrow_mut().win=Some(ChatWindow{hwnd,edit,chat,generation,rows:BTreeMap::new(),expired,deadlines,offset:0,visible:vec![],hits:vec![],selected:None,fingerprint:false,history_pending:false,view_pending:None,view_serial:0,older:true,send_pending:false,delete_pending:None,notice:"Загружаю состояние…".into(),font,media:None,attachment:None});
        if let Some(w)=self.secret.borrow().win.as_ref(){place(w)}
        ShowWindow(hwnd,SW_SHOW);SetTimer(hwnd,TIMER,200,None);SetFocus(edit);
        self.secret_req(chat,generation,"open",json!({"@type":"openChat","chat_id":chat}));
        if let Some(id)=data::secret_id(chat){self.secret_req(chat,generation,"key",json!({"@type":"getSecretChat","secret_chat_id":id}));}
        self.secret_req(chat,generation,"meta",json!({"@type":"getChat","chat_id":chat}));self.secret_load(false);
    }
    unsafe fn secret_load(&self,older:bool){
        let pair={let mut s=self.secret.borrow_mut();if s.win.as_ref().and_then(|w|s.chats.get(&w.chat)).is_some_and(|m|m.state=="closed"){return}let Some(w)=s.win.as_mut()else{return};if w.history_pending||older&&!w.older{return}let from=if older{w.rows.keys().next().copied().unwrap_or_default()}else{0};w.history_pending=true;(w.chat,w.generation,from)};
        if !self.secret_req(pair.0,pair.1,if older{"older"}else{"history"},json!({"@type":"getChatHistory","chat_id":pair.0,"from_message_id":pair.2,"offset":0,"limit":50,"only_local":false})){if let Some(w)=self.secret.borrow_mut().win.as_mut(){w.history_pending=false;w.notice="Запрос истории не отправлен".into();}}
    }
    unsafe fn secret_window_closed(&self,hwnd:HWND){
        if self.secret.borrow().win.as_ref().is_some_and(|w|w.hwnd==hwnd){self.secret_media_close();}let old={let mut s=self.secret.borrow_mut();if s.win.as_ref().is_none_or(|w|w.hwnd!=hwnd){return}s.win.take()};
        if let Some(mut w)=old{SetWindowTextW(w.edit,w!(""));SendMessageW(w.edit,WM_CLEAR,0,0);{let mut s=self.secret.borrow_mut();s.expired.entry(w.chat).or_default().append(&mut w.expired);s.deadlines.entry(w.chat).or_default().append(&mut w.deadlines);}self.secret_req(w.chat,w.generation,"close",json!({"@type":"closeChat","chat_id":w.chat}));}
    }
    pub unsafe fn secret_reset(&self){let h=self.secret.borrow().win.as_ref().map(|w|w.hwnd);if let Some(h)=h{DestroyWindow(h);}self.secret.replace(State::default());}
    pub unsafe fn secret_lock_close(&self){let h=self.secret.try_borrow().ok().and_then(|s|s.win.as_ref().map(|w|w.hwnd));if let Some(h)=h{DestroyWindow(h);}}
    unsafe fn secret_paint(&self,hwnd:HWND){
        let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let mut r:RECT=zeroed();GetClientRect(hwnd,&mut r);let t=view::theme();SetDCBrushColor(dc,rgb(t.wall));FillRect(dc,&r,GetStockObject(DC_BRUSH));
        if !self.secret_allowed(){EndPaint(hwnd,&ps);return}
        let mut s=self.secret.borrow_mut();let State{chats,win,..}=&mut *s;let Some(w)=win.as_mut().filter(|w|w.hwnd==hwnd)else{EndPaint(hwnd,&ps);return};let Some(m)=chats.get(&w.chat)else{EndPaint(hwnd,&ps);return};SelectObject(dc,w.font);SetBkMode(dc,TRANSPARENT as i32);
        let draw=|text:&str,mut rect:RECT,color:u32,flags:u32|{SetTextColor(dc,rgb(color));let mut u=accounts::wide(text);DrawTextW(dc,u.as_ptr(),(u.len()-1)as i32,&mut rect,flags|DT_NOPREFIX);for c in &mut u{std::ptr::write_volatile(c,0);}};
        draw(if m.title.is_empty(){"Секретный диалог"}else{&m.title},RECT{left:12,top:8,right:r.right-12,bottom:32},t.ink,DT_SINGLELINE|DT_END_ELLIPSIS);
        draw(&format!("{}   ·   TTL {} с   ·   {}",state_label(m),m.ttl,if m.verified{"Ключ сверён"}else{"Ключ не сверён"}),RECT{left:12,top:35,right:r.right-12,bottom:58},t.secondary,DT_SINGLELINE|DT_END_ELLIPSIS);
        draw(&w.notice,RECT{left:12,top:60,right:r.right-12,bottom:80},t.secondary,DT_SINGLELINE|DT_END_ELLIPSIS);
        w.visible.clear();w.hits.clear();let bottom=r.bottom-90;
        if let Some(mv)=&w.media{let r=secret_media::media_rect(hwnd);mv.paint(dc,r);let head=secret_media::hold_rect(hwnd);SetDCBrushColor(dc,rgb(t.field));FillRect(dc,&head,GetStockObject(DC_BRUSH));draw(mv.status(),head,t.ink,DT_CENTER|DT_VCENTER|DT_SINGLELINE|DT_END_ELLIPSIS);}else if w.fingerprint{if let Some((side,pattern))=data::fingerprint(&m.key){let colors:[u32;4]=[0xffffff,0xd5e6f3,0x2d5775,0x2f99c9];let cell=((bottom-130).min(r.right-24)/side as i32).clamp(4,22);let left=(r.right-side as i32*cell)/2;let top=122;
            for i in 0..pattern.len(){let x=left+(i%side)as i32*cell;let y=top+(i/side)as i32*cell;SetDCBrushColor(dc,colors[pattern[i]as usize].swap_bytes()>>8);FillRect(dc,&RECT{left:x,top:y,right:x+cell,bottom:y+cell},GetStockObject(DC_BRUSH));}
            let hex=m.key.iter().take(32).map(|v|format!("{v:02X}")).collect::<Vec<_>>().join(" ");draw(&hex,RECT{left:24,top:top+side as i32*cell+8,right:r.right-24,bottom:bottom},t.ink,DT_WORDBREAK|DT_CENTER);
        }else{draw("Telegram ещё не предоставил визуализацию ключа.",RECT{left:12,top:135,right:r.right-12,bottom:bottom},t.secondary,DT_WORDBREAK);}}
        else{
            let saved=SaveDC(dc);IntersectClipRect(dc,0,119,r.right,bottom);
            let heights=w.rows.values().rev().map(|row|{let mut measure:RECT=RECT{left:0,top:0,right:(r.right-72).max(100),bottom:0};let mut u=accounts::wide(&row.text);DrawTextW(dc,u.as_ptr(),(u.len()-1)as i32,&mut measure,DT_WORDBREAK|DT_CALCRECT|DT_NOPREFIX);for c in &mut u{std::ptr::write_volatile(c,0);} (measure.bottom+34).max(45)}).collect::<Vec<_>>();
            let total=heights.iter().copied().sum::<i32>();w.offset=w.offset.min((total-(bottom-119).max(1)).max(0)as usize);let mut y=bottom+w.offset as i32;
            for (row,h) in w.rows.values().rev().zip(heights){let top=y-h;if top>=bottom{y=top;continue}if y<119{break}let rect=RECT{left:if row.out{32}else{12},top:top+2,right:if row.out{r.right-12}else{r.right-32},bottom:y-3};SetDCBrushColor(dc,rgb(if w.selected==Some(row.id){0x43526a}else if row.out{t.own}else{t.field}));FillRect(dc,&rect,GetStockObject(DC_BRUSH));
                let timer=row.expiry.map(|at|format!(" · {} с",at.saturating_duration_since(Instant::now()).as_secs())).unwrap_or_default();draw(&format!("{} · {} {}{}{}",if row.out{"Вы"}else{"Собеседник"},live::time(row.date),row.status,timer,if row.hidden.is_some(){" · Спойлер"}else{""}),RECT{left:rect.left+8,top:rect.top+4,right:rect.right-8,bottom:rect.top+24},t.secondary,DT_SINGLELINE|DT_END_ELLIPSIS);
                let pending=row.ttl.is_some()&&w.view_pending.as_ref().is_some_and(|(_,ids,_)|ids.contains(&row.id));draw(if pending{"Ожидаю подтверждение Telegram…"}else{&row.text},RECT{left:rect.left+8,top:rect.top+25,right:rect.right-8,bottom:rect.bottom},t.ink,DT_WORDBREAK);
                w.visible.push(row.id);if !pending{w.hits.push((RECT{top:rect.top.max(119),bottom:rect.bottom.min(bottom),..rect},row.id));}y=top;if y<119{break}
            }RestoreDC(dc,saved);
        }
        let can=m.state=="ready"&&m.can_send&&m.verified&&!w.send_pending&&!w.fingerprint&&w.media.is_none();EnableWindow(w.edit,can as i32);EnableWindow(GetDlgItem(hwnd,SEND as i32),can as i32);EnableWindow(GetDlgItem(hwnd,ATTACH as i32),(m.state=="ready"&&m.verified&&m.media_permissions!=0&&!w.send_pending&&!w.fingerprint&&w.media.is_none())as i32);EnableWindow(GetDlgItem(hwnd,TTL as i32),(m.state=="ready"&&m.verified)as i32);EnableWindow(GetDlgItem(hwnd,MORE as i32),(!w.history_pending&&w.older&&!w.fingerprint)as i32);EnableWindow(GetDlgItem(hwnd,DELETE as i32),(w.selected.is_some()&&w.delete_pending.is_none()&&!w.fingerprint&&m.state=="ready")as i32);EnableWindow(GetDlgItem(hwnd,LATEST as i32),(!w.history_pending&&!w.fingerprint&&m.state!="closed")as i32);EnableWindow(GetDlgItem(hwnd,SPOILER as i32),(!w.fingerprint&&w.selected.and_then(|id|w.rows.get(&id)).is_some_and(|r|r.hidden.is_some()))as i32);
        EnableWindow(GetDlgItem(hwnd,MEDIA as i32),(w.media.is_some()||(!w.send_pending&&!w.fingerprint&&m.verified&&w.selected.and_then(|id|w.rows.get(&id)).is_some_and(|r|r.media.is_some())))as i32);SetWindowTextW(GetDlgItem(hwnd,MEDIA as i32),if w.media.is_some(){w!("Закрыть")}else{w!("Медиа")});SetWindowTextW(GetDlgItem(hwnd,KEY as i32),if w.fingerprint{w!("Сверено / назад")}else{w!("Сверить ключ")});EndPaint(hwnd,&ps);
    }
    unsafe fn secret_tick(&self,hwnd:HWND){
        if !self.secret_allowed()||!secret_media::capture_protected(hwnd){DestroyWindow(hwnd);return}
        let now=Instant::now();let active=GetForegroundWindow()==hwnd||IsChild(hwnd,GetForegroundWindow())!=0;
        if active{self.secret_attachment_poll();}self.secret_media_tick(active);self.secret_media_retry();let mut viewed=vec![];let expired;
        {let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut().filter(|w|w.hwnd==hwnd)else{return};let ids=w.rows.iter().filter_map(|(&id,r)|r.expiry.is_some_and(|x|x<=now).then_some(id)).collect::<Vec<_>>();expired=!ids.is_empty();for id in ids{w.rows.remove(&id);w.expired.insert(id);if w.selected==Some(id){w.selected=None;}}
            if active&&!w.fingerprint&&w.media.is_none()&&w.view_pending.is_none(){for id in &w.visible{if let Some(r)=w.rows.get_mut(id){if !r.read&&!r.out{viewed.push(*id);}}}}
        }
        let timed_out={let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut().filter(|w|w.hwnd==hwnd)else{return};if w.view_pending.as_ref().is_some_and(|(_,_,at)|at.elapsed()>=Duration::from_secs(15)){w.view_pending.take().map(|(_,ids,_)|{for id in &ids{w.rows.remove(id);}if w.selected.is_some_and(|id|ids.contains(&id)){w.selected=None;}w.notice="Чтение не подтверждено · проверяю сообщения".into();(w.chat,w.generation,ids)})}else{None}};
        if let Some((chat,generation,ids))=timed_out{for id in ids{self.secret_req(chat,generation,"view_recheck",json!({"@type":"getMessage","chat_id":chat,"message_id":id}));}if !self.secret_media_valid(){self.secret_media_close();}InvalidateRect(hwnd,null(),0);return}
        if !viewed.is_empty(){let request={let mut s=self.secret.borrow_mut();let Some(w)=s.win.as_mut().filter(|w|w.hwnd==hwnd&&w.view_pending.is_none())else{return};w.view_serial=w.view_serial.wrapping_add(1).max(1);let token=w.view_serial;w.view_pending=Some((token,viewed.clone(),now));w.selected=None;(w.chat,w.generation,token)};
          if !self.secret_req(request.0,request.1,"view",json!({"@type":"viewMessages","chat_id":request.0,"message_ids":viewed,"source":{"@type":"messageSourceChatHistory"},"force_read":false,"@extra":{"view_token":request.2}})){let ids={let mut s=self.secret.borrow_mut();if let Some(w)=s.win.as_mut(){let ids=w.view_pending.take().map(|(_,ids,_)|ids).unwrap_or_default();for id in &ids{w.rows.remove(id);}w.notice="Чтение не отправлено · проверяю сообщения".into();ids}else{vec![]}};for id in ids{self.secret_req(request.0,request.1,"view_recheck",json!({"@type":"getMessage","chat_id":request.0,"message_id":id}));}}InvalidateRect(hwnd,null(),0);
        }

        if expired||self.secret.borrow().win.as_ref().is_some_and(|w|w.rows.values().any(|r|r.expiry.is_some())){InvalidateRect(hwnd,null(),0);}
    }
    unsafe fn secret_command(&self,hwnd:HWND,id:usize){
        if !self.secret_allowed(){DestroyWindow(hwnd);return}
        let (chat,generation,edit,finger,hash,ready,can,selected,sending)={let s=self.secret.borrow();let Some(w)=s.win.as_ref().filter(|w|w.hwnd==hwnd)else{return};let Some(m)=s.chats.get(&w.chat)else{return};(w.chat,w.generation,w.edit,w.fingerprint,m.key.clone(),m.state=="ready",m.can_send&&m.verified,w.selected,w.send_pending)};
        if id!=MEDIA&&self.secret.borrow().win.as_ref().is_some_and(|w|w.media.is_some()){self.secret_media_close();}
        match id{
            MEDIA=>{let can_export={let s=self.secret.borrow();s.win.as_ref().is_some_and(|w|w.media.is_none()&&w.selected.and_then(|id|w.rows.get(&id)).and_then(|r|r.media).is_some_and(|d|d.export))};if can_export{let options=[(1,"Защищённый просмотр".into()),(2,"Сохранить разрешённый файл…".into())];let n=popup::show(hwnd,&options,20,114);if n!=0{self.secret_media_command(n==2);}}else{self.secret_media_command(false);}InvalidateRect(hwnd,null(),0);},
            ATTACH=>self.secret_attach(hwnd),
            KEY=>{if finger{if ready&&data::fingerprint(&hash).is_some()&&self.approve("Сверить ключ","Подтверди только если собеседник сравнил узор или шестнадцатеричный отпечаток на своём устройстве. Иначе нажми отмену — ключ не считается сверенным.","Совпадает"){let mut s=self.secret.borrow_mut();if let Some(m)=s.chats.get_mut(&chat).filter(|m|m.key==hash&&m.state=="ready"){m.verified=true;}}if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==generation){w.fingerprint=false;}}else{if let Some(w)=self.secret.borrow_mut().win.as_mut(){w.fingerprint=true;}}InvalidateRect(hwnd,null(),0);},
            MORE=>self.secret_load(true),
            LATEST=>{if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|!w.history_pending){w.rows.clear();w.offset=0;w.selected=None;w.older=true;}self.secret_load(false);},
            SPOILER=>{let Some(id)=selected else{return};if self.approve("Раскрыть спойлер?","Содержимое выбранного сообщения будет показано только внутри защищённого окна. Таймер не останавливается.","Показать")&&self.secret_allowed(){if let Some(r)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==generation).and_then(|w|w.rows.get_mut(&id)){if let Some(hidden)=r.hidden.take(){config::wipe(&mut r.text);r.text=hidden;}}InvalidateRect(hwnd,null(),0);}},
            SEND if ready&&can&&!sending=>{let mut text=get_text(edit);if text.trim().is_empty(){config::wipe(&mut text);return}let req=json!({"@type":"sendMessage","chat_id":chat,"topic_id":null,"reply_to":null,"options":{"@type":"messageSendOptions","protect_content":false,"allow_paid_broadcast":false,"paid_message_star_count":0},"reply_markup":null,"input_message_content":{"@type":"inputMessageText","text":{"@type":"formattedText","text":text,"entities":[]},"link_preview_options":{"@type":"linkPreviewOptions","is_disabled":true},"clear_draft":false}});config::wipe(&mut text);if self.secret_req(chat,generation,"send",req){if let Some(w)=self.secret.borrow_mut().win.as_mut(){w.send_pending=true;w.notice="Ожидаю ответа Telegram…".into();}EnableWindow(edit,0);InvalidateRect(hwnd,null(),0);}},
            TTL if ready&&can=>{let options=[(1,"Выключить таймер".into()),(2,"1 секунда".into()),(3,"5 секунд".into()),(4,"30 секунд".into()),(5,"1 минута".into()),(6,"1 час".into()),(7,"1 день".into()),(8,"1 неделя".into()),(9,"Задать секунды".into())];let n=popup::show(hwnd,&options,20,114);let secs=match n{1=>0,2=>1,3=>5,4=>30,5=>60,6=>3600,7=>86400,8=>604800,9=>{let Some(v)=modal::prompt(hwnd,"TTL","Количество секунд (0–31536000)",false,9)else{return};let Ok(n)=v.trim().parse::<i32>()else{return};if !(0..=31536000).contains(&n){return}n},_=>return};if self.secret_allowed()&&self.approve("Таймер самоуничтожения",&format!("Установить TTL {secs} секунд для новых сообщений секретного чата? 0 отключает таймер. Telegram применит только подтверждённое изменение."),"Установить"){self.secret_req(chat,generation,"ttl",json!({"@type":"setChatMessageAutoDeleteTime","chat_id":chat,"message_auto_delete_time":secs}));}},
            DELETE if ready=>{if let Some(id)=selected{if self.secret.borrow().win.as_ref().is_some_and(|w|w.delete_pending.is_none())&&self.secret_req(chat,generation,"delete_check",json!({"@type":"getMessageProperties","chat_id":chat,"message_id":id})){if let Some(w)=self.secret.borrow_mut().win.as_mut(){w.delete_pending=Some(id);}}}},
            END=>{if self.approve("Закрыть секретный чат?","Telegram завершит этот секретный сеанс для двух устройств. Возобновить его невозможно; обычная переписка не затрагивается.","Завершить")&&self.secret_allowed(){if let Some(i)=data::secret_id(chat){self.secret_req(chat,generation,"end",json!({"@type":"closeSecretChat","secret_chat_id":i}));}}},_=>{}
        }
    }
    pub unsafe fn secret_event(&self,v:&mut Value)->bool{
        if self.secret_media_event(v){config::clear_value(v);return true}
        let ty=v["@type"].as_str().unwrap_or("");let op=v["@extra"]["op"]=="secret_chat";
        let chat=if ty=="updateNewChat"{data::num(&v["chat"]["id"])}else if ty=="chat"{data::num(&v["id"])}else if matches!(ty,"updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"){data::num(&v["message"]["chat_id"])}else{data::num(&v["chat_id"])};
        let extra_chat=data::num(&v["@extra"]["chat"]);
        let secret=data::is_secret(chat)||data::is_secret(extra_chat)||matches!(ty,"updateSecretChat"|"secretChat")||op;
        if !secret{
            // Global message-search responses must never expose a secret-chat
            // result to the ordinary find/archive/recovery model.
            if let Some(arr)=v.get_mut("messages").and_then(Value::as_array_mut){arr.retain_mut(|m|{let safe=!data::is_secret(data::num(&m["chat_id"]));if !safe{let mut ids=BTreeSet::new();data::files(m,&mut ids);self.secret.borrow_mut().known_files.extend(&ids);self.files.borrow_mut().exclude_secret_ids(&ids);config::clear_value(m);}safe});}
            return false;
        }
        // The only notification path for secret chats is a transient,
        // generic signal. No secret body, sender, media or navigation leaves
        // this boundary. Metadata is evaluated before the event is wiped.
        match ty{
            "updateNewChat"|"chat"|"updateChatNotificationSettings"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateDeleteMessages"|"updateMessageContent"|"updateMessageEdited"=>self.notice_metadata(v),
            "updateNotificationGroup"=>self.notify(v),
            "updateSecretChat"|"secretChat"=>{let raw=if ty=="secretChat"{&*v}else{&v["secret_chat"]};if raw["state"]["@type"]=="secretChatStateClosed"{if let Some(id)=i32::try_from(data::num(&raw["id"])).ok().and_then(data::chat_id){self.notice_forget_chat(id);}}},
            _=>{}
        }
        self.secret_upload_event(v);let mut ids=BTreeSet::new();match ty{"updateNewChat"=>data::files(&v["chat"]["last_message"],&mut ids),"chat"=>data::files(&v["last_message"],&mut ids),"updateMessageContent"=>data::files(&v["new_content"],&mut ids),"updateMessageEphemeralContent"=>data::files(&v["ephemeral_content"],&mut ids),"updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"=>data::files(&v["message"],&mut ids),"messages"=>data::files(&v["messages"],&mut ids),"message"=>data::files(v,&mut ids),_=>{}}if !ids.is_empty(){self.secret.borrow_mut().known_files.extend(&ids);self.files.borrow_mut().exclude_secret_ids(&ids);}self.secret_event_inner(v,chat,extra_chat,op);if !self.secret_media_valid(){self.secret_media_close();}config::clear_value(v);true
    }
    unsafe fn secret_event_inner(&self,v:&Value,chat:i64,extra_chat:i64,op:bool){
        let ty=v["@type"].as_str().unwrap_or("");let action=v["@extra"]["action"].as_str().unwrap_or("");let generation=v["@extra"]["generation"].as_u64().unwrap_or_default();
        if matches!(ty,"updateSecretChat"|"secretChat"){
            let raw=if ty=="secretChat"{v}else{&v["secret_chat"]};let Some(id)=i32::try_from(data::num(&raw["id"])).ok().and_then(data::chat_id)else{return};
            let mut s=self.secret.borrow_mut();let m=s.chats.entry(id).or_default();m.user=data::num(&raw["user_id"]);let key=raw["key_hash"].as_str().and_then(|s|crate::calls_data::b64_decode(s,36)).unwrap_or_default();if m.key!=key{m.verified=false;}m.key=key;m.layer=data::num(&raw["layer"])as i32;m.state=match raw["state"]["@type"].as_str(){Some("secretChatStateReady")=>"ready",Some("secretChatStatePending")=>"pending",Some("secretChatStateClosed")=>"closed",_=>""};let closed=m.state=="closed";
            if closed{s.uploads.retain(|_,u|u.chat!=id);s.expired.remove(&id);s.deadlines.remove(&id);if let Some(w)=s.win.as_mut().filter(|w|w.chat==id){w.rows.clear();w.expired.clear();w.deadlines.clear();w.visible.clear();w.selected=None;w.attachment=None;w.send_pending=false;SetWindowTextW(w.edit,w!(""));}}
            if let Some(w)=s.win.as_ref().filter(|w|w.chat==id){InvalidateRect(w.hwnd,null(),0);}return
        }
        if matches!(ty,"updateNewChat"|"chat")&&data::is_secret(chat){
            let raw=if ty=="chat"{v}else{&v["chat"]};if raw["type"]["@type"]!="chatTypeSecret"||data::secret_id(chat).map(i64::from)!=Some(data::num(&raw["type"]["secret_chat_id"])){return}
            {let mut s=self.secret.borrow_mut();let m=s.chats.entry(chat).or_default();m.user=data::num(&raw["type"]["user_id"]);m.title=crate::account_data::label(&raw["title"],150);m.ttl=data::num(&raw["message_auto_delete_time"]).max(0)as i32;m.can_send=raw["permissions"]["can_send_basic_messages"]==true;m.media_permissions=data::media_permissions(&raw["permissions"]);if action=="create"{s.create_pending=false;}if let Some(w)=s.win.as_ref().filter(|w|w.chat==chat){InvalidateRect(w.hwnd,null(),0);}}
            if action=="create"&&self.secret_allowed(){self.secret_open(chat);}return
        }
        if action=="create"{if ty=="error"{self.secret.borrow_mut().create_pending=false;if self.secret_allowed(){self.alert("Telegram отклонил создание секретного чата.");}}return}
        if action=="load"{if self.secret_allowed(){if ty=="error"{self.alert("Больше чатов не загружено или Telegram отклонил запрос.");}else{self.secret_chats();}}return}
        if ty=="updateChatTitle"||ty=="updateChatPermissions"||ty=="updateChatMessageAutoDeleteTime"{let mut s=self.secret.borrow_mut();if let Some(m)=s.chats.get_mut(&chat){match ty{"updateChatTitle"=>m.title=crate::account_data::label(&v["title"],150),"updateChatPermissions"=>{m.can_send=v["permissions"]["can_send_basic_messages"]==true;m.media_permissions=data::media_permissions(&v["permissions"]);},_=>m.ttl=data::num(&v["message_auto_delete_time"]).max(0)as i32}}if let Some(w)=s.win.as_ref().filter(|w|w.chat==chat){InvalidateRect(w.hwnd,null(),0);}return}
        if !self.secret_allowed(){return}
        if action=="delete_check"&&ty=="messageProperties"{
            let id=data::num(&v["@extra"]["message"]);let valid={let s=self.secret.borrow();s.win.as_ref().is_some_and(|w|w.chat==extra_chat&&w.generation==generation&&w.selected==Some(id)&&w.delete_pending==Some(id)&&w.rows.contains_key(&id))};
            let all=v["can_be_deleted_for_all_users"]==true;let local=v["can_be_deleted_only_for_self"]==true;let mut sent=false;
            if valid&&(all||local){let g=self.geo.get();let mut items=vec![];if all{items.push((1,"Удалить у обоих участников".into()));}if local{items.push((2,"Удалить только у себя".into()));}let n=popup::show(self.hwnd,&items,g.s(g.side+40),g.s(HEAD+20));if n!=0&&self.approve("Удалить сообщение?","Выбранное сообщение будет удалено через Telegram.","Удалить")&&self.secret.borrow().win.as_ref().is_some_and(|w|w.chat==extra_chat&&w.generation==generation&&w.selected==Some(id)&&w.delete_pending==Some(id)&&w.rows.contains_key(&id)){sent=self.secret_req(extra_chat,generation,"delete",json!({"@type":"deleteMessages","chat_id":extra_chat,"message_ids":[id],"revoke":n==1}));}}
            if !sent{if let Some(w)=self.secret.borrow_mut().win.as_mut().filter(|w|w.generation==generation&&w.delete_pending==Some(id)){w.delete_pending=None;InvalidateRect(w.hwnd,null(),0);}}return
        }
        let mut s=self.secret.borrow_mut();if ty=="updateDeleteMessages"&&s.win.as_ref().is_none_or(|w|w.chat!=chat){if v["from_cache"]!=true{for id in v["message_ids"].as_array().into_iter().flatten().map(data::num){s.expired.entry(chat).or_default().insert(id);}}return}if s.win.as_ref().and_then(|w|s.chats.get(&w.chat)).is_some_and(|m|m.state=="closed"){return}let Some(w)=s.win.as_mut().filter(|w|if op{w.chat==extra_chat&&w.generation==generation}else{w.chat==chat})else{return};
        if action=="view"{let token=v["@extra"]["view_token"].as_u64().unwrap_or(0);if w.view_pending.as_ref().is_none_or(|(t,_,_)|*t!=token){return}let (_,ids,at)=w.view_pending.take().unwrap();let mut verify=vec![];if ty=="ok"{for id in ids{if let Some(r)=w.rows.get_mut(&id){r.read=true;if let Some(ttl)=r.ttl.filter(|_|r.media.is_none_or(|m|!m.hold)){let expiry=data::confirmed_deadline(at,Some(ttl),false,true).unwrap();r.expiry=Some(r.expiry.map_or(expiry,|x|x.min(expiry)));w.deadlines.insert(id,r.expiry.unwrap());verify.push(id);}}}}else{for id in ids{w.rows.remove(&id);verify.push(id);}w.notice="Чтение не подтверждено · проверяю сообщения".into();}let req=(w.chat,w.generation,w.hwnd);drop(s);for id in verify{self.secret_req(req.0,req.1,"view_recheck",json!({"@type":"getMessage","chat_id":req.0,"message_id":id}));}InvalidateRect(req.2,null(),0);return}
        if ty=="error"{if matches!(action,"history"|"older"){w.history_pending=false;}if matches!(action,"send"|"send_media"){w.send_pending=false;}if matches!(action,"delete"|"delete_check"){w.delete_pending=None;}w.notice="Telegram отклонил запрос. Изменение не подтверждено.".into();InvalidateRect(w.hwnd,null(),0);return}
        match ty{
            "messages" if matches!(action,"history"|"older")=>{let before=w.rows.len();let current=w.chat;for raw in v["messages"].as_array().into_iter().flatten().filter(|raw|data::num(&raw["chat_id"])==current){if let Some(r)=row(raw){w.ingest(r,false);}}w.history_pending=false;if action=="older"&&w.rows.len()==before{w.older=false;}if action=="older"{w.offset=w.offset.saturating_add(100);}w.notice.clear();},
            "message" if matches!(action,"refresh"|"view_recheck")=>{if data::num(&v["chat_id"])==w.chat&&data::num(&v["id"])==data::num(&v["@extra"]["message"]){if let Some(r)=row(v){w.ingest(r,true);}}},
            "message" if matches!(action,"send"|"send_media")=>{if data::num(&v["chat_id"])==w.chat{if let Some(r)=row(v){w.ingest(r,true);}}w.send_pending=false;SetWindowTextW(w.edit,w!(""));w.offset=0;w.notice.clear();},
            "updateNewMessage"|"updateMessageSendSucceeded"|"updateMessageSendFailed"=>{let old=data::num(&v["old_message_id"]);if old!=0{w.rows.remove(&old);}if let Some(r)=row(&v["message"]){w.ingest(r,true);}if ty=="updateMessageSendFailed"{w.notice="Сообщение не отправлено. Повторить можно только вручную.".into();}},
            "updateDeleteMessages"=>{for id in v["message_ids"].as_array().into_iter().flatten().map(data::num){w.rows.remove(&id);if v["from_cache"]!=true{w.expired.insert(id);}if w.selected==Some(id){w.selected=None;}}},
            "updateMessageContent"=>{let id=data::num(&v["message_id"]);if v["new_content"]["@type"].as_str().is_some_and(|t|t.starts_with("messageExpired")){w.rows.remove(&id);w.expired.insert(id);}else if let Some(old)=w.rows.get_mut(&id){config::wipe(&mut old.text);old.text="Содержимое обновлено · получаю состояние…".into();if let Some(s)=old.hidden.as_mut(){config::wipe(s);}old.hidden=None;old.media=None;let req=(w.chat,w.generation);let hwnd=w.hwnd;let close=w.media.as_ref().is_some_and(|m|m.mid==id);drop(s);if close{self.secret_media_close();}self.secret_req(req.0,req.1,"refresh",json!({"@type":"getMessage","chat_id":req.0,"message_id":id}));InvalidateRect(hwnd,null(),0);return}},
            "updateMessageContentOpened"=>{let id=data::num(&v["message_id"]);if let Some(r)=w.rows.get_mut(&id){if let Some(ttl)=r.ttl{let at=Instant::now()+Duration::from_secs(ttl.min(366*86400));r.expiry=Some(r.expiry.map_or(at,|x|x.min(at)));w.deadlines.insert(id,r.expiry.unwrap());}let req=(w.chat,w.generation,w.hwnd);drop(s);self.secret_req(req.0,req.1,"refresh",json!({"@type":"getMessage","chat_id":req.0,"message_id":id}));InvalidateRect(req.2,null(),0);return}},
            "updateMessageEphemeralContent"=>{let id=data::num(&v["message_id"]);w.rows.remove(&id);w.expired.insert(id);},
            "updateChatReadOutbox"=>{let last=data::num(&v["last_read_outbox_message_id"]);let now=Instant::now();for r in w.rows.values_mut().filter(|r|r.out&&r.id<=last&&!r.read){r.read=true;if let Some(ttl)=r.ttl.filter(|_|r.media.is_none_or(|m|!m.hold)){let expiry=now+Duration::from_secs(ttl.min(366*86400));r.expiry=Some(r.expiry.map_or(expiry,|x|x.min(expiry)));if let Some(expiry)=r.expiry{w.deadlines.insert(r.id,expiry);}}}},
            "ok" if action=="view"=>{},"ok" if action=="ttl"=>{w.notice="Telegram подтвердил таймер".into();},"ok" if action=="delete"=>{w.delete_pending=None;w.notice="Telegram подтвердил удаление".into();},"ok" if action=="end"=>{let h=w.hwnd;drop(s);DestroyWindow(h);return;},_=>{}
        }
        // Only a bounded, RAM-only page of history; no automatic download,
        // no duplicate raw payloads, and expired rows are wiped on removal.
        while w.rows.len()>400{let id=if action=="older"{w.rows.keys().next_back().copied()}else{w.rows.keys().next().copied()};if let Some(id)=id{w.rows.remove(&id);}else{break}}InvalidateRect(w.hwnd,null(),0);
    }
}
