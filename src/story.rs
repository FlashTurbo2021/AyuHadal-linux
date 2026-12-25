//! Active-story list and authorization-bound native viewer. A view is reported
//! only after pixels or native playback are actually ready, and closed once.
use super::*;
use crate::{story_data::{self as data,Active,Key},native_reader_media::ResultAction};
use serde_json::{json,Value};
use std::{collections::BTreeMap,sync::atomic::{AtomicU64,Ordering}};
static SERIAL:AtomicU64=AtomicU64::new(1);
fn token()->u64{SERIAL.fetch_add(1,Ordering::Relaxed)}
fn n(v:&Value)->i64{live::number(v)}
#[derive(Clone)]
enum Pending{Index{archive:bool},List{chat:i64,wanted:Option<i32>},Message{chat:i64,id:i64},Story(Key)}
struct View{key:Key,token:u64,identity:Value,revoked:bool,opened:bool,report_error:bool}
#[derive(Default)]pub struct State{
    active:BTreeMap<i64,Active>,pending:Option<(u64,String,Pending)>,view:Option<View>,done:[bool;2],
}
impl App{
    fn story_profile(&self)->Option<String>{let p=self.profile()?;let m=self.model.borrow();(!self.locked.get()&&m.ready&&!m.demo&&!m.bot&&!m.stream).then_some(p.id)}
    fn story_title(&self,chat:i64)->String{
        let m=self.model.borrow();m.ids.get(&chat).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).or_else(||m.users.get(&chat).cloned()).unwrap_or_else(||format!("Чат Telegram {chat}"))
    }
    unsafe fn story_menu(&self,items:&[(usize,String)])->usize{
        if self.locked.get()||self.busy.get()||items.is_empty(){return 0}
        let profile=self.story_profile();let prior=self.busy.replace(true);
        let picked=Picker::run(self.hwnd,items);
        self.busy.set(prior||self.locked.get());if self.story_profile()==profile{picked}else{0}
    }
    fn story_request(&self,mut request:Value,kind:Pending)->bool{
        let Some(profile)=self.story_profile()else{return false};
        let mut s=self.story_state.borrow_mut();
        if s.view.is_some(){return false}
        let t=token();s.pending=Some((t,profile,kind));request["@extra"]=json!({"op":"story_read","token":t});
        if !self.send(request){s.pending=None;return false}true
    }
    pub unsafe fn story_index(&self,archive:bool){
        if self.story_profile().is_none(){return}
        // TDLib advances the chosen list; updates populate the server-authorized snapshots.
        let any=self.story_state.borrow().active.values().any(|a|a.archive==archive&&a.order>0&&!a.stories.is_empty());
        if any||self.story_state.borrow().done[archive as usize]{self.story_show_index(archive);}
        else{self.story_load_index(archive);}
    }
    unsafe fn story_load_index(&self,archive:bool){
        let ty=if archive{"storyListArchive"}else{"storyListMain"};
        if !self.story_request(json!({"@type":"loadActiveStories","story_list":{"@type":ty}}),Pending::Index{archive}){self.alert("Не удалось запросить список историй.");}
    }
    unsafe fn story_show_index(&self,mut archive:bool){
        loop{
            if self.story_profile().is_none(){return}
            let (mut list,done)={let s=self.story_state.borrow();(s.active.values().filter(|a|a.archive==archive&&a.order>0&&!a.stories.is_empty()).cloned().collect::<Vec<_>>(),s.done[archive as usize])};
            list.sort_by_key(|a|std::cmp::Reverse((a.order,a.chat)));
            let mut items=list.iter().take(2048).enumerate().map(|(i,a)|(i+100,format!("{} · {} историй ({} новых)",self.story_title(a.chat),a.stories.len(),a.stories.iter().filter(|v|v.id>a.max_read).count()))).collect::<Vec<_>>();
            if !done{items.push((2,"Загрузить ещё…".into()));}
            items.push((1,if archive{"Истории из основного списка".into()}else{"Истории из архива".into()}));
            match self.story_menu(&items){
                1=>{archive=!archive;let s=self.story_state.borrow();let loaded=s.done[archive as usize]||s.active.values().any(|a|a.archive==archive&&!a.stories.is_empty());drop(s);if !loaded{self.story_load_index(archive);return}},
                2=>{self.story_load_index(archive);return},
                n if n>=100=>{if let Some(a)=list.get(n-100){self.story_chat(a.chat);}return},
                _=>return,
            }
        }
    }
    pub unsafe fn story_chat(&self,chat:i64){
        if chat==0||!self.story_request(json!({"@type":"getChatActiveStories","chat_id":chat}),Pending::List{chat,wanted:None}){self.alert("Истории этого чата недоступны.");}
    }
    pub unsafe fn story_message(&self,chat:i64,id:i64){
        let m=self.model.borrow();let valid=m.current_id()==Some(chat)&&m.row(id).is_some_and(|r|!r.data.restricted&&!r.data.protected);drop(m);
        if !valid{return}
        if !self.story_request(json!({"@type":"getMessage","chat_id":chat,"message_id":id}),Pending::Message{chat,id}){self.alert("Не удалось запросить историю.");}
    }
    unsafe fn story_choose(&self,a:Active,wanted:Option<i32>){
        if a.stories.is_empty(){self.alert("Нет доступных активных историй.");return}
        if let Some(id)=wanted{let key=Key{chat:a.chat,id};if a.contains(key){self.story_fetch(key);}else{self.alert("Эта история истекла, удалена или недоступна.");}return}
        let menu=a.stories.iter().enumerate().map(|(i,s)|{
            let date=live::day(s.date).map(|(y,m,d)|format!("{d:02}.{m:02}.{y} {}",live::time(s.date))).unwrap_or_default();
            (100+i,format!("{} · {}{}{}",if s.id>a.max_read{"Новая"}else{"Просмотрена"},date,if s.close_friends{" · близкие друзья"}else{""},if s.live{" · эфир"}else{""}))
        }).collect::<Vec<_>>();let n=self.story_menu(&menu);
        if let Some(s)=n.checked_sub(100).and_then(|i|a.stories.get(i)){self.story_fetch(Key{chat:a.chat,id:s.id});}
    }
    unsafe fn story_fetch(&self,key:Key){
        if !self.story_state.borrow().active.get(&key.chat).is_some_and(|a|a.contains(key)){self.alert("История больше не активна.");return}
        if !self.story_request(json!({"@type":"getStory","story_poster_chat_id":key.chat,"story_id":key.id,"only_local":false}),Pending::Story(key)){self.alert("Не удалось открыть историю.");}
    }
    fn story_view_valid(&self,t:u64,key:Key,profile:&str)->bool{
        if self.story_profile().as_deref()!=Some(profile){return false}
        let s=self.story_state.borrow();s.view.as_ref().is_some_and(|v|v.token==t&&v.key==key&&!v.revoked)&&s.active.get(&key.chat).is_some_and(|a|a.contains(key))
    }
    fn story_mark_visible(&self,t:u64,key:Key){
        let mut s=self.story_state.borrow_mut();let Some(v)=s.view.as_mut().filter(|v|v.token==t&&v.key==key&&!v.revoked&&!v.opened)else{return};
        if self.send(json!({"@type":"openStory","story_poster_chat_id":key.chat,"story_id":key.id,"@extra":{"op":"story_visible","token":t}})){v.opened=true;}else{v.report_error=true;}
    }
    fn story_close_view(&self,v:View){
        if v.opened{let _=self.send(json!({"@type":"closeStory","story_poster_chat_id":v.key.chat,"story_id":v.key.id,"@extra":{"op":"story_closed","token":v.token}}));}
    }
    pub fn story_reset(&self){
        let old={let mut s=self.story_state.borrow_mut();let old=s.view.take();*s=State::default();old};
        if let Some(v)=old{self.story_close_view(v);}
    }
    unsafe fn story_show(&self,t:u64,profile:String,key:Key,story:&Value){
        let snapshot=self.story_state.borrow().active.get(&key.chat).cloned();
        if !snapshot.as_ref().is_some_and(|a|data::authorized(story,key,a,self.model.borrow().me)){self.alert("История истекла, удалена или недоступна.");return}
        let active=snapshot.unwrap();let(prev,next)=(active.adjacent(key,false),active.adjacent(key,true));
        let Some(item)=crate::reader_media_data::story(&story["content"])else{
            let mut choices=vec![(1,"Закрыть".into())];if prev.is_some(){choices.push((2,"Предыдущая история".into()));}if next.is_some(){choices.push((3,"Следующая история".into()));}
            let live=story["content"]["@type"]=="storyContentLive";let group_call_id=n(&story["content"]["group_call_id"]);
            if live&&(1..=i32::MAX as i64).contains(&group_call_id){choices.insert(0,(4,"Смотреть прямой эфир · без микрофона и камеры".into()));}
            else{self.alert("Формат истории недоступен или Telegram не дал файл.");}
            match self.story_menu(&choices){
                2=>if let Some(k)=prev{self.story_fetch(k)},3=>if let Some(k)=next{self.story_fetch(k)},
                4 if live&&self.story_state.borrow().active.get(&key.chat).is_some_and(|a|a.contains(key))=>self.open_live_story(key.chat,group_call_id as i32,key.id,story["can_be_forwarded"]!=true),
                _=>{}
            }return
        };
        if self.busy.get(){return}
        let protected=story["can_be_forwarded"]!=true;let caption=crate::rich_semantics::masked(story["caption"]["text"].as_str().unwrap_or(""),&story["caption"]);
        self.story_state.borrow_mut().view=Some(View{key,token:t,identity:data::identity(story),revoked:false,opened:false,report_error:false});
        let title=format!("{} · История{}",self.story_title(key.chat),if protected{" · защищена"}else{""});let valid=||self.story_view_valid(t,key,&profile);
        let marked=||{if valid(){self.story_mark_visible(t,key);}};
        let action=self.reader_media_view(self.hwnd,item,&title,&caption,protected,prev.is_some(),next.is_some(),&valid,&marked);
        let still_valid=valid();
        let old={let mut s=self.story_state.borrow_mut();if s.view.as_ref().is_some_and(|v|v.token==t){s.view.take()}else{None}};
        let report_error=old.as_ref().is_some_and(|v|v.report_error);if let Some(v)=old{self.story_close_view(v);}
        if report_error&&still_valid{self.alert("Telegram не подтвердил отметку просмотра истории.");}
        if !still_valid{return}
        let latest=self.story_state.borrow().active.get(&key.chat).cloned();
        if let Some(a)=latest{match action{ResultAction::Prev=>if let Some(k)=a.adjacent(key,false){self.story_fetch(k)},ResultAction::Next=>if let Some(k)=a.adjacent(key,true){self.story_fetch(k)},_=>{}}}
    }
    pub unsafe fn story_event(&self,v:&Value)->bool{
        let ty=v["@type"].as_str().unwrap_or("");let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");
        if ty=="updateChatActiveStories"{
            if let Some(a)=Active::parse(&v["active_stories"]){let mut s=self.story_state.borrow_mut();
                if let Some(view)=s.view.as_mut().filter(|v|v.key.chat==a.chat&&!a.contains(v.key)){view.revoked=true;}
                if a.stories.is_empty(){s.active.remove(&a.chat);}else{
                    if s.active.len()>=2048&&!s.active.contains_key(&a.chat){if let Some(old)=s.active.iter().filter(|(id,_)|s.view.as_ref().is_none_or(|v|v.key.chat!=**id)).min_by_key(|(_,a)|a.order).map(|(i,_)|*i){s.active.remove(&old);}}
                    s.active.insert(a.chat,a);
                }
            }return false
        }
        if ty=="updateStoryDeleted"{
            let key=Key{chat:n(&v["story_poster_chat_id"]),id:n(&v["story_id"])as i32};let mut s=self.story_state.borrow_mut();
            if let Some(a)=s.active.get_mut(&key.chat){a.stories.retain(|v|v.id!=key.id);}
            if let Some(view)=s.view.as_mut().filter(|v|v.key==key){view.revoked=true;}return false
        }
        if ty=="updateStory"{
            let story=&v["story"];let key=Key{chat:n(&story["poster_chat_id"]),id:n(&story["id"])as i32};let mut s=self.story_state.borrow_mut();
            if let Some(view)=s.view.as_mut().filter(|v|v.key==key){if data::identity(story)!=view.identity{view.revoked=true;}}return false
        }
        if op=="story_visible"{let t=ex["token"].as_u64().unwrap_or_default();if ty=="error"{if let Some(s)=self.story_state.borrow_mut().view.as_mut().filter(|v|v.token==t){s.report_error=true;}}return true}
        if op=="story_closed"{return true}
        if op!="story_read"{return false}
        let t=ex["token"].as_u64().unwrap_or_default();let pending={let mut s=self.story_state.borrow_mut();if s.pending.as_ref().is_some_and(|(a,_,_)|*a==t){s.pending.take()}else{None}};
        let Some((_,profile,pending))=pending.filter(|(_,p,_)|self.story_profile().as_ref()==Some(p))else{return true};
        match pending{
            Pending::Index{archive}=>{if ty=="error"{if n(&v["code"])==404{self.story_state.borrow_mut().done[archive as usize]=true;}else{self.alert("Не удалось получить список историй.");return true}}self.story_show_index(archive);}
            Pending::List{chat,wanted}=>{
                let Some(a)=Active::parse(v).filter(|a|a.chat==chat)else{self.alert("Telegram не вернул доступные истории этого чата.");return true};
                self.story_state.borrow_mut().active.insert(chat,a.clone());self.story_choose(a,wanted);
            }
            Pending::Message{chat,id}=>{
                let c=&v["content"];let poster=n(&c["story_poster_chat_id"]);let sid=n(&c["story_id"]);
                let valid=ty=="message"&&n(&v["chat_id"])==chat&&n(&v["id"])==id&&self.model.borrow().current_id()==Some(chat)&&v["can_be_saved"]==true&&v["self_destruct_type"].is_null()&&v["ephemeral_content"].is_null()&&c["@type"]=="messageStory"&&poster!=0&&(1..=i32::MAX as i64).contains(&sid);
                if valid{if !self.story_request(json!({"@type":"getChatActiveStories","chat_id":poster}),Pending::List{chat:poster,wanted:Some(sid as i32)}){self.alert("Не удалось проверить срок истории.");}}
            }
            Pending::Story(key)=>self.story_show(t,profile,key,v),
        }true
    }
}

// Scrollable, searchable story list. Unlike the reaction/menu popup, this
// supports hundreds of stories and keyboard navigation without truncation.
const LIST:i32=111;const SEARCH:i32=112;
struct Picker<'a>{items:&'a[(usize,String)],visible:RefCell<Vec<usize>>,result:Cell<usize>,font:Cell<HFONT>}
impl Drop for Picker<'_>{fn drop(&mut self){let f=self.font.get();if !f.is_null(){unsafe{DeleteObject(f);}}}}
impl<'a> Picker<'a>{
    unsafe fn run(parent:HWND,items:&'a[(usize,String)])->usize{
        let p=Self{items,visible:Default::default(),result:Cell::new(0),font:Default::default()};
        let tpl=[WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN,0,0,0,0,0];
        DialogBoxIndirectParamW(GetModuleHandleW(null()),tpl.as_ptr().cast(),parent,Some(picker_proc),&p as *const _ as isize);p.result.get()
    }
    unsafe fn init(&self,h:HWND){
        SetWindowTextW(h,w!("Hadal · Истории Telegram"));
        let child=|class,id:i32,style:u32,text:&str|CreateWindowExW(0,class,accounts::wide(text).as_ptr(),WS_VISIBLE|WS_CHILD|style,0,0,1,1,h,id as HMENU,GetModuleHandleW(null()),null());
        let search=child(w!("EDIT"),SEARCH,WS_BORDER|WS_TABSTOP|ES_AUTOHSCROLL as u32,"");
        SendMessageW(search,EM_SETCUEBANNER,1,w!("Поиск историй или чата")as isize);
        child(w!("LISTBOX"),LIST,WS_BORDER|WS_TABSTOP|WS_VSCROLL|LBS_NOTIFY as u32,"");
        child(w!("BUTTON"),IDOK,WS_TABSTOP|BS_PUSHBUTTON as u32,"Открыть");child(w!("BUTTON"),IDCANCEL,WS_TABSTOP|BS_PUSHBUTTON as u32,"Закрыть");
        let mut r:RECT=zeroed();GetWindowRect(GetWindow(h,GW_OWNER),&mut r);let dpi=GetDpiForWindow(h).max(96)as i32;let(w,hg)=(scale(570,dpi),scale(540,dpi));
        SetWindowPos(h,null_mut(),r.left+(r.right-r.left-w)/2,r.top+(r.bottom-r.top-hg)/2,w,hg,SWP_NOZORDER);
        self.layout(h);self.filter(h);SetFocus(search);
    }
    unsafe fn layout(&self,h:HWND){
        let r=client(h);let g=Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(h).max(96)as i32);
        let f=CreateFontW(-g.s(16),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,crate::gdi::text_face());let old=self.font.replace(f);
        let place=|id:i32,x:i32,y:i32,w:i32,hg:i32|{let c=GetDlgItem(h,id);if !c.is_null(){SendMessageW(c,WM_SETFONT,f as usize,0);MoveWindow(c,g.s(x),g.s(y),g.s(w.max(1)),g.s(hg.max(1)),1);}};
        place(SEARCH,16,16,g.w-32,30);place(LIST,16,54,g.w-32,g.h-110);place(IDOK,g.w-264,g.h-46,120,30);place(IDCANCEL,g.w-138,g.h-46,122,30);
        if !old.is_null(){DeleteObject(old);}
    }
    unsafe fn filter(&self,h:HWND){
        let query=get_text(GetDlgItem(h,SEARCH)).trim().to_lowercase();let list=GetDlgItem(h,LIST);
        SendMessageW(list,LB_RESETCONTENT,0,0);let mut visible=self.visible.borrow_mut();visible.clear();
        for (i,label) in self.items{if *i<100||query.is_empty()||label.to_lowercase().contains(&query){SendMessageW(list,LB_ADDSTRING,0,accounts::wide(label).as_ptr()as isize);visible.push(*i);}}
        if !visible.is_empty(){SendMessageW(list,LB_SETCURSEL,0,0);}
    }
    unsafe fn choose(&self,h:HWND){
        let i=SendMessageW(GetDlgItem(h,LIST),LB_GETCURSEL,0,0);
        if let Some(id)=usize::try_from(i).ok().and_then(|i|self.visible.borrow().get(i).copied()){self.result.set(id);EndDialog(h,1);}
    }
}
unsafe extern "system" fn picker_proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);(&*(lp as *const Picker)).init(h);if IsWindow(h)!=0{crate::visual_system::dialog_theme(h);}return 0}
    let p=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Picker;if p.is_null(){return 0}let p=&*p;
    match msg{WM_SIZE|WM_DPICHANGED=>p.layout(h),WM_COMMAND=>match (wp&0xffff)as i32{
        SEARCH if wp>>16==EN_CHANGE as usize=>p.filter(h),LIST if wp>>16==LBN_DBLCLK as usize=>p.choose(h),IDOK=>p.choose(h),IDCANCEL=>{EndDialog(h,0);},_=>{}},
        WM_CLOSE=>{EndDialog(h,0);},WM_GETMINMAXINFO=>{let m=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(h).max(96)as i32;m.ptMinTrackSize.x=scale(400,dpi);m.ptMinTrackSize.y=scale(360,dpi);},_=>return 0}1
}
