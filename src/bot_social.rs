//! Native inline keyboards, polls, bot commands and reaction/inline queries.
//! UI hit targets are tied to the actual visible message and revalidated.
use super::*;
use crate::{bot_social_data as data, dialogs::Message, live::number};
use serde_json::{json,Value};
use std::collections::{BTreeSet,HashMap};
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::{Duration,Instant};
type Rect=[i32;4];
const KY:i32=32;
const PY:i32=34;
const NEXT:usize=9001;
const BACK:usize=9002;
const SEARCH:usize=9003;
const INLINE_HEADER:usize=9004;
static TOKENS:AtomicU64=AtomicU64::new(1);
fn token()->u64{TOKENS.fetch_add(1,Ordering::Relaxed)}
fn hit(r:Rect,x:i32,y:i32)->bool{(r[0]..r[0]+r[2]).contains(&x)&&(r[1]..r[1]+r[3]).contains(&y)}
fn clipped([x,y,w,h]:Rect,bottom:i32)->Option<Rect>{
    let top=y.max(HEAD);let end=(y+h).min(bottom);
    (w>0&&end>top).then_some([x,top,w,end-top])
}
fn label(v:&Value)->String{let s=data::text(&v["text"]);crate::rich_layout::masked(s,v)}

// A modal guard may run on every keystroke. Recheck one exact cell without
// materializing (and cloning) all the other rows in the bot's keyboard.
fn matches_reply_button(markup:&Value,b:&data::Button) -> bool {
    if data::tag(markup)!="replyMarkupShowKeyboard" || b.row>=100 || b.col>=32 || b.label.is_empty() {
        return false;
    }
    let cell = &markup["rows"][b.row][b.col];
    cell["text"].as_str()==Some(b.label.as_str()) && cell["type"]==b.kind &&
        b.label.encode_utf16().take(4097).count()<=4096
}
#[test]
fn manual_location_request_stays_bound_to_the_same_keyboard_cell() {
    let markup = json!({"@type":"replyMarkupShowKeyboard","rows":[[],[
        {"text":"Текст","type":{"@type":"keyboardButtonTypeText"}},
        {"text":"Точка","type":{"@type":"keyboardButtonTypeRequestLocation"}}
    ]]});
    let b = data::button(&markup,false,1,1).unwrap();
    assert!(matches_reply_button(&markup,&b));
    for (field,new_value) in [("text",json!("Другая")),("type",json!({"@type":"keyboardButtonTypeText"}))] {
        let mut updated = markup.clone();
        updated["rows"][1][1][field] = new_value;
        assert!(!matches_reply_button(&updated,&b));
    }
    let mut moved=markup.clone();
    moved["rows"][1].as_array_mut().unwrap().remove(0);
    assert!(!matches_reply_button(&moved,&b));
    assert!(!matches_reply_button(&Value::Null,&b));
}
#[derive(Clone,Debug)]
pub enum Action {
    Inline(data::Button), PollOption(i32,String), PollSubmit, PollReset, PollExplanation, PollVoters,
    Reaction(String), ReactionsMore, DicePlay, Comments,

}
#[derive(Clone)]
pub struct Hit {pub rect:Rect,pub id:i64,pub action:Action}
#[derive(Clone)]
struct InlineSession{token:u64,chat:i64,topic:i32,bot:i64,bot_chat:i64,name:String,query:String,draft:String}
/// Append pages into one native popup, keeping per-page query IDs and stable
/// result slots. The popup's nested Win32 loop continues dispatching TDLib
/// responses while the user scrolls or navigates with the keyboard.
mod inline_grid{
    use super::*;
    struct Slot{choice:usize,rect:Rect,label:String,file:Option<media::File>,visual:bool,selectable:bool}
    struct Layout{slots:Vec<Slot>,full:i32,revision:u64}
    struct Menu<'a>{app:&'a App,session:&'a InlineSession,pages:std::rc::Rc<RefCell<data::InlinePages>>,g:Geo,fonts:Fonts,layout:RefCell<Layout>,scroll:Cell<i32>,hot:Cell<usize>,closed:Cell<bool>}
    const NONE:usize=usize::MAX;
    const PAD:i32=8;
    fn build(p:&data::InlinePages,width:i32)->Layout{
        let inner=width-PAD*2-5;let cols=(inner/114).clamp(1,4);let cw=(inner-(cols-1)*6)/cols;
        let mut slots=vec![];let mut y=PAD;let mut col=0;
        if let Some(header)=p.header.as_ref(){let label=match header{data::InlineHeader::Start{label,..}|data::InlineHeader::WebApp{label,..}=>label};slots.push(Slot{choice:INLINE_HEADER,rect:[PAD,y,inner,42],label:label.clone(),file:None,visual:false,selectable:true});y+=48;}
        for (i,item) in p.items.iter().enumerate(){
            let visual=item.visual;if !visual&&col>0{y+=122;col=0;}
            let (x,w,h)=if visual{(PAD+col*(cw+6),cw,116)}else{(PAD,inner,40)};
            let file=item.thumbnail.as_ref().and_then(media::File::parse);
            slots.push(Slot{choice:5000+i,rect:[x,y,w,h],label:item.label.clone(),file,visual,selectable:true});
            if visual{col+=1;if col==cols{y+=122;col=0;}}else{y+=46;}
        }
        if col>0{y+=122;}
        if p.pending.is_some()||p.next.is_some()||p.status.is_some(){
            let label=if p.pending.is_some(){"Загружаем продолжение…"}else if let Some(status)=p.status.as_ref(){status}else{"Загрузить больше ↓"};
            slots.push(Slot{choice:NEXT,rect:[PAD,y,inner,42],label:label.to_string(),file:None,visual:false,selectable:p.pending.is_none()&&p.next.is_some()});y+=48;
        }
        Layout{slots,full:y+PAD,revision:p.revision}
    }
    impl Menu<'_>{
        fn overflow(&self)->i32{(self.layout.borrow().full-self.g.h).max(0)}
        fn sync(&self){let p=self.pages.borrow();let old_revision=self.layout.borrow().revision;if old_revision==p.revision{return}
            let hot=self.hot.get();let new=build(&p,self.g.w);
            // Result IDs/indexes do not change while pages append. Loading
            // footer can move, so never retain its moving focus automatically.
            let hot=if hot!=NEXT&&new.slots.iter().any(|r|r.choice==hot&&r.selectable){hot}else{NONE};
            self.hot.set(hot);self.layout.replace(new);self.scroll.set(self.scroll.get().clamp(0,self.overflow()));
        }
        fn point(&self,x:i32,y:i32)->usize{
            let x=self.g.unit(x);let y=self.g.unit(y);if y<PAD||y>=self.g.h-PAD{return NONE}
            self.layout.borrow().slots.iter().find(|s|s.selectable&&hit(s.rect,x,y+self.scroll.get())).map_or(NONE,|s|s.choice)
        }
        fn focus(&self,choice:usize){if let Some(s)=self.layout.borrow().slots.iter().find(|s|s.choice==choice&&s.selectable){
            let y=s.rect[1];let end=y+s.rect[3]+PAD-self.g.h;
            // Avoid borrowing layout again while holding this reference.
            self.scroll.set(self.scroll.get().max(end).min(y-PAD).max(0));self.hot.set(choice);
        }}
        fn next_focus(&self,key:u16)->Option<usize>{
            let layout=self.layout.borrow();let rows=layout.slots.iter().filter(|s|s.selectable).collect::<Vec<_>>();if rows.is_empty(){return None}
            let at=rows.iter().position(|s|s.choice==self.hot.get());
            let i=match key{VK_HOME=>0,VK_END=>rows.len()-1,_ if at.is_none()=>0,VK_TAB=>(at.unwrap()+1)%rows.len(),
                VK_UP|VK_DOWN|VK_LEFT|VK_RIGHT=>{let (dx,dy)=match key{VK_UP=>(0,-1),VK_DOWN=>(0,1),VK_LEFT=>(-1,0),_=>(1,0)};
                    let rects=rows.iter().map(|s|s.rect).collect::<Vec<_>>();data::inline_neighbor(&rects,at.unwrap(),dx,dy).unwrap_or(at.unwrap())},
                VK_PRIOR|VK_NEXT=>{let at=at.unwrap();let old=rows[at].rect[1];let dest=old+if key==VK_PRIOR{-self.g.h+56}else{self.g.h-56};
                    rows.iter().enumerate().filter(|(i,_)|if key==VK_PRIOR{*i<at}else{*i>at}).min_by_key(|(_,s)|(s.rect[1]-dest).abs()).map_or(at,|(i,_)|i)},
                _=>return None};Some(rows[i].choice)
        }
        fn load_more(&self,explicit:bool){
            if !self.app.inline_current(self.session){return}
            if !explicit&&(self.scroll.get()+180<self.overflow()||self.pages.borrow().status.is_some()){return}
            let t=token();let offset=self.pages.borrow_mut().begin(t);let Some(offset)=offset else{return};
            let mut request=data::inline_request(self.session.bot,self.session.chat,&self.session.query,&offset,t);
            request["@extra"]["op"]=json!("bot_inline_append");request["@extra"]["session"]=json!(self.session.token);
            if !self.app.send(request){self.pages.borrow_mut().complete(t,None);}self.sync();
        }
        unsafe fn paint(&self,dc:HDC,area:RECT){self.sync();let g=self.g;let t=view::theme();paint_buffered(dc,area,|dc|{
                let p=Pen{dc,g,fonts:&self.fonts,underlay:None};p.fill(0,0,g.w,g.h,t.base);
                let saved=SaveDC(dc);IntersectClipRect(dc,0,g.s(PAD),g.s(g.w),g.s(g.h-PAD));
                let live=self.app.inline_current(self.session);let thumbs=live&&self.app.preferences.get().effective_thumbnails()&&self.app.model.borrow().selected().is_some_and(|c|!c.private);
                for s in &self.layout.borrow().slots{let [x,mut y,w,h]=s.rect;y-=self.scroll.get();if y+h<=PAD||y>=g.h-PAD{continue}
                    let color=if s.choice==self.hot.get(){t.picked}else{t.field};p.pill(x,y,w,h,7,color,t.base);
                    if s.visual{
                        if !thumbs||!s.file.as_ref().is_some_and(|f|self.app.preview(&p,f,[x+4,y+4,w-8,h-31],5)){p.text(x+4,y+4,w-8,h-31,&s.label,SUB,t.secondary,DT_CENTER);}
                        p.text(x+4,y+h-25,w-8,20,&s.label,SMALL,t.ink,DT_CENTER);
                    }else{p.text(x+10,y,w-20,h,&s.label,SUB,if s.selectable{t.ink}else{t.secondary},DT_LEFT);}
                }RestoreDC(dc,saved);
                let overflow=self.overflow();if overflow>0{let track=g.h-2*PAD;let h=(track*track/(track+overflow)).max(15);let y=PAD+self.scroll.get()*(track-h)/overflow;p.fill(g.w-5,y,3,h,t.secondary);}
            });}
        unsafe fn track(&self,hwnd:HWND)->usize{
            let mut msg:MSG=zeroed();let mut pressed=NONE;
            while !self.closed.get()&&GetCapture()==hwnd&&self.app.inline_current(self.session){
                match GetMessageW(&mut msg,null_mut(),0,0){-1=>break,0=>{PostQuitMessage(msg.wParam as i32);break},_=>{}}
                if self.closed.get()||GetCapture()!=hwnd{DispatchMessageW(&msg);break}
                self.sync();match msg.message{
                    WM_KEYDOWN=>match msg.wParam as u16{
                        VK_ESCAPE|VK_APPS=>break,VK_RETURN|VK_SPACE=>{let current=self.hot.get();if current==NEXT{self.load_more(true);InvalidateRect(hwnd,null(),0);}else if current!=NONE{return current}},
                        key=>{if let Some(choice)=self.next_focus(key){self.focus(choice);self.load_more(false);InvalidateRect(hwnd,null(),0);}}
                    },WM_KEYUP|WM_CHAR|WM_CONTEXTMENU|WM_RBUTTONUP=>{},
                    WM_SYSKEYDOWN|WM_SYSCHAR|WM_RBUTTONDOWN|WM_MBUTTONDOWN|WM_XBUTTONDOWN|WM_NCLBUTTONDOWN|WM_NCRBUTTONDOWN=>break,
                    WM_MOUSEWHEEL=>{let delta=(msg.wParam>>16)as i16 as i32;self.scroll.set((self.scroll.get()-delta.signum()*96).clamp(0,self.overflow()));pressed=NONE;if delta<0{self.load_more(false);}InvalidateRect(hwnd,null(),0);},
                    WM_MOUSEMOVE|WM_LBUTTONDOWN|WM_LBUTTONUP=>{
                        let i=if msg.hwnd==hwnd{self.point(msg.lParam as i16 as i32,(msg.lParam>>16)as i16 as i32)}else{NONE};
                        if self.hot.replace(i)!=i{InvalidateRect(hwnd,null(),0);}
                        if msg.message==WM_LBUTTONDOWN{if i==NONE{let x=msg.lParam as i16 as i32;let y=(msg.lParam>>16)as i16 as i32;if msg.hwnd!=hwnd||x<0||y<0||x>=self.g.s(self.g.w)||y>=self.g.s(self.g.h){break}}pressed=i;}
                        if msg.message==WM_LBUTTONUP&&pressed!=NONE{let old=pressed;pressed=NONE;if old==i{if i==NEXT{self.load_more(true);InvalidateRect(hwnd,null(),0);}else{return i}}}
                    },_=>{TranslateMessage(&msg);DispatchMessageW(&msg);self.sync();}
                }
            }0
        }
    }
    unsafe extern "system" fn wnd(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
        let ptr=GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu;
        let Some(m)=ptr.as_ref()else{return DefWindowProcW(hwnd,msg,wp,lp)};match msg{
            WM_ERASEBKGND=>1,WM_MOUSEACTIVATE=>MA_NOACTIVATE as isize,
            WM_PAINT=>{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);m.paint(dc,ps.rcPaint);EndPaint(hwnd,&ps);0},
            WM_TIMER if wp==crate::timer_ids::INLINE_GRID_WINDOW=>{m.sync();InvalidateRect(hwnd,null(),0);0},
            WM_ACTIVATEAPP if wp!=0=>DefWindowProcW(hwnd,msg,wp,lp),
            WM_CANCELMODE|WM_CAPTURECHANGED|WM_CLOSE|WM_DPICHANGED|WM_ACTIVATEAPP|WM_DESTROY=>{m.closed.set(true);PostMessageW(null_mut(),WM_NULL,0,0);0},
            WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);DefWindowProcW(hwnd,msg,wp,lp)},_=>DefWindowProcW(hwnd,msg,wp,lp),}
    }
    pub unsafe fn show(app:&App,session:&InlineSession,pages:std::rc::Rc<RefCell<data::InlinePages>>)->usize{
        let (x,y)=app.social_place();let mut anchor=POINT{x,y};if ClientToScreen(app.hwnd,&mut anchor)==0{return 0}
        let mut monitor:MONITORINFO=zeroed();monitor.cbSize=std::mem::size_of::<MONITORINFO>()as u32;
        if GetMonitorInfoW(MonitorFromPoint(anchor,MONITOR_DEFAULTTONEAREST),&mut monitor)==0{return 0}
        let work=monitor.rcWork;let class=w!("Hadal.InlineMediaGrid");let instance=GetModuleHandleW(null());
        let wc=WNDCLASSW{style:CS_DROPSHADOW,lpfnWndProc:Some(wnd),hInstance:instance,hCursor:LoadCursorW(null_mut(),IDC_ARROW),lpszClassName:class,..zeroed()};
        if RegisterClassW(&wc)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return 0}
        let hwnd=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,class,w!("Результаты inline-бота"),WS_POPUP,anchor.x,anchor.y,1,1,app.hwnd,null_mut(),instance,null());if hwnd.is_null(){return 0}
        let dpi=GetDpiForWindow(hwnd).max(96)as i32;let margin=scale(5,dpi);let w=((work.right-work.left-2*margin)*96/dpi).min(476);let maxh=((work.bottom-work.top-2*margin)*96/dpi).min(500);if w<170||maxh<120{DestroyWindow(hwnd);return 0}
        let layout=build(&pages.borrow(),w);if layout.slots.is_empty(){DestroyWindow(hwnd);return 0}
        let h=maxh.min(if pages.borrow().next.is_some(){maxh}else{layout.full.max(72)});let g=Geo{w,h,dpi,side:0,extra:0,channel_width:0,counter:0};let menu=Menu{app,session,pages,g,fonts:Fonts::new(dpi),layout:RefCell::new(layout),scroll:Cell::new(0),hot:Cell::new(NONE),closed:Cell::new(false)};
        let width=g.s(w);let height=g.s(h);let left=anchor.x.clamp(work.left+margin,(work.right-margin-width).max(work.left+margin));let top=(anchor.y-height-g.s(5)).clamp(work.top+margin,(work.bottom-margin-height).max(work.top+margin));
        let d=g.s(18);let region=CreateRoundRectRgn(0,0,width+1,height+1,d,d);if !region.is_null()&&SetWindowRgn(hwnd,region,0)==0{DeleteObject(region);}
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,(&menu as *const Menu)as isize);
        let picked=if SetWindowPos(hwnd,HWND_TOP,left,top,width,height,SWP_NOACTIVATE|SWP_NOOWNERZORDER|SWP_SHOWWINDOW)!=0{
            SetTimer(hwnd,crate::timer_ids::INLINE_GRID_WINDOW,300,None);UpdateWindow(hwnd);SetCapture(hwnd);menu.track(hwnd)
        }else{0};menu.closed.set(true);if GetCapture()==hwnd{ReleaseCapture();}KillTimer(hwnd,crate::timer_ids::INLINE_GRID_WINDOW);
        if IsWindow(hwnd)!=0{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);DestroyWindow(hwnd);}picked
    }
}
#[derive(Clone)]
struct PlayClock{token:u64,born:Instant,last:Instant,elapsed:u32,started:bool}
impl PlayClock{
    fn new()->Self{let now=Instant::now();{static TOKEN:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(1);Self{token:TOKEN.fetch_add(1,std::sync::atomic::Ordering::Relaxed),born:now,last:now,elapsed:0,started:false}}}
    fn step(&mut self,active:bool)->u32{
        let now=Instant::now();
        if self.started&&active{self.elapsed=self.elapsed.saturating_add(now.saturating_duration_since(self.last).as_millis().min(100) as u32).min(6000);}
        self.last=now;self.elapsed
    }
    fn drawn(&mut self,ready:bool){if ready{self.started=true;}}
    fn expired(&self)->bool{self.elapsed>=6000||(!self.started&&self.born.elapsed()>Duration::from_secs(20))}
}
#[derive(Clone)]
struct Effect{message:i64,file:crate::media::File,webm:bool,clock:PlayClock}
#[derive(Default)]
pub struct State{
    pub hits:Vec<Hit>,
    poll_draft:HashMap<i64,(i64,BTreeSet<String>)>,
    pending:HashMap<i64,u64>,
    pub reaction_target:Option<(i64,i64,Vec<String>,bool)>,
    command_token:Option<u64>,
    reply_token:Option<u64>,
    inline:Option<InlineSession>,
    inline_pages:Option<std::rc::Rc<RefCell<data::InlinePages>>>,
    mini_link_token:Option<u64>,
    mini_return_token:Option<u64>,
    reactor_token:Option<u64>,
    own_info_token:Option<u64>,
    reaction_token:Option<u64>,
    paid_token:Option<u64>,
    paid_available:bool,
    dice_play:HashMap<i64,(i64,PlayClock)>,
    effect:Option<Effect>,
}
impl State {
    fn mark(&mut self,id:i64,t:u64)->bool {
        if self.pending.contains_key(&id)||self.pending.len()>=32{return false}
        self.pending.insert(id,t);true
    }
    fn finish(&mut self,id:i64,t:u64)->bool{
        if self.pending.get(&id)==Some(&t){self.pending.remove(&id);true}else{false}
    }
}
pub fn poll(msg:&Message)->Option<&Value>{
    (!msg.restricted && data::tag(&msg.format["poll"])=="poll").then_some(&msg.format["poll"])
}
pub fn keyboard(msg:&Message)->Vec<Vec<data::Button>>{
    if msg.restricted || msg.pending || msg.failed{return vec![]}
    data::buttons(&msg.format["markup"],true).into_iter()
        .flat_map(|row|row.chunks(4).map(|part|part.to_vec()).collect::<Vec<_>>()).collect()
}
pub fn large(msg:&Message,text:&str)->bool{
    !msg.restricted&&msg.attachment.is_none()&&
    (msg.format["dice"].is_object()||data::large_emoji(text,&msg.format))
}
pub fn extra_height(msg:&Message,stream:bool)->i32{
    if stream{return 0}
    let kb=keyboard(msg);
    let mut h=if kb.is_empty(){0}else{6+KY*kb.len() as i32};
    if let Some(p)=poll(msg){
        h+=PY*data::options(p).len() as i32+72;
        if !data::text(&p["type"]["explanation"]["text"]).is_empty(){h+=30}
        if !msg.protected&&crate::poll_voters_data::allowed(p){h+=34}
    }
    h
}
pub unsafe fn draw_large(p:&Pen,a:&App,msg:&Message,text:&str,[x,y,w,h]:Rect,bg:u32,color:u32,bottom:i32){
    let dice=&msg.format["dice"];
    let emblem=if dice.is_object(){data::text(&dice["emoji"])}else{text.trim()};
    let art_h=if dice.is_object(){h-23}else{h};
    let rect=p.g.rect(x,y,w,art_h);
    let allow=!msg.protected && a.model.borrow().selected().is_some_and(|c|!c.private);
    let motion=a.preferences.get().effective_motion();
    let mut drawn=false;
    if allow && dice.is_object() && a.preferences.get().effective_thumbnails() {
        let value=number(&dice["value"]);
        let state=if value>0{&dice["final_state"]}else{&dice["initial_state"]};
        let components=data::dice_components(state);
        let side=art_h.min(w);
        let box_=[x+(w-side)/2,y,side,side];
        // An explicitly clicked pending roll continues with the server's
        // final state when its value arrives, never a locally random frame.
        let play={
            let mut ui=a.ui.borrow_mut();
            if !motion{ui.bot_social.dice_play.remove(&msg.id);None}
            else if let Some((old,clock))=ui.bot_social.dice_play.get_mut(&msg.id){
                if *old!=value{*old=value;*clock=PlayClock::new();}
                let elapsed=clock.step(a.active.get());
                if !clock.expired(){Some((elapsed,clock.token))}else{ui.bot_social.dice_play.remove(&msg.id);None}
            }else{None}
        };
        let mut complete=!components.is_empty();
        for sticker in &components{
            let kind=data::tag(&sticker["format"]);
            let frame=match kind{
                "stickerFormatTgs"=>crate::media::File::parse(&sticker["sticker"]).is_some_and(|f|{
                    if let Some((elapsed,token))=play{a.tgs_once(p,&f,box_,None,elapsed,token)}
                    else if value>0{a.tgs_result(p,&f,box_,None)}
                    else{a.tgs_preview(p,&f,box_,None,false)}
                }),
                "stickerFormatWebm"=>crate::media::File::parse(&sticker["sticker"]).is_some_and(|f|{
                    if let Some((elapsed,token))=play{a.webm_once(p,&f,box_,None,elapsed,token)}
                    else if value>0{a.webm_result(p,&f,box_,None)}
                    else{a.webm_preview(p,&f,box_,None,false)}
                }),
                "stickerFormatWebp"=>crate::media::File::parse(&sticker["sticker"]).is_some_and(|f|a.preview(p,&f,box_,0)),
                _=>crate::media::File::parse(&sticker["thumbnail"]["file"]).is_some_and(|f|a.preview(p,&f,box_,0)),
            };
            complete&=frame;
        }
        // Never show a partially decoded slot machine or mistake an initial
        // frame for a result. Fallback keeps the actual numerical value.
        if !complete && !components.is_empty(){p.fill(box_[0],box_[1],box_[2],box_[3],bg);}
        drawn=complete;
        if let Some((_,clock))=a.ui.borrow_mut().bot_social.dice_play.get_mut(&msg.id){clock.drawn(complete);}
        if motion && !components.is_empty() && !msg.pending && !msg.failed {
            if let Some(rect)=clipped([x,y,w,art_h],bottom){
                a.ui.borrow_mut().bot_social.hits.push(Hit{rect,id:msg.id,action:Action::DicePlay});
            }
        }
    }
    if !drawn {
        if let Some(asset)=crate::emoji_art::lookup(emblem){
            drawn=crate::emoji_art::draw(p.dc,rect,asset,p.g.s(art_h.min(w)-4),None);
        }
        if !drawn && !crate::rich_layout::draw_emoji_sized(p.dc,rect,emblem,p.g.dpi,color,bg,art_h.min(w)-4){
            p.text(x,y,w,art_h,emblem,TITLE,color,DT_CENTER);
        }
    }
    if dice.is_object(){
        let value=number(&dice["value"]);
        let s=data::dice_label(value);
        p.text(x,y+art_h,w,23,&s,SUB,color,DT_CENTER);
    }
}
/// A TDLib animated-emoji click can return a different, real TGS effect. Keep
/// it ephemeral (one current message), never substitute it into the saved
/// media object or permit exporting it.
pub unsafe fn draw_effect(p:&Pen,a:&App,msg:&Message,rect:Rect,bg:u32)->bool{
    if msg.restricted||msg.protected||!a.preferences.get().effective_motion()||!a.model.borrow().selected().is_some_and(|c|!c.private){return false}
    let play={
        let mut ui=a.ui.borrow_mut();
        let Some(effect)=ui.bot_social.effect.as_mut().filter(|v|v.message==msg.id)else{return false};
        let elapsed=effect.clock.step(a.active.get());
        if effect.clock.expired(){ui.bot_social.effect=None;return false}
        (effect.file.clone(),elapsed,effect.webm,effect.clock.token)
    };
    let ready=if play.2{a.webm_once(p,&play.0,rect,None,play.1,play.3)}else{a.tgs_once(p,&play.0,rect,None,play.1,play.3)};
    let _=bg;
    if let Some(effect)=a.ui.borrow_mut().bot_social.effect.as_mut().filter(|v|v.message==msg.id){effect.clock.drawn(ready);}
    ready
}
/// Draw interactive content inside the message bubble using the same snapshot
/// from which the cached row height was computed.
pub unsafe fn draw(p:&Pen,a:&App,t:&view::Theme,msg:&Message,[x,mut y,w,_]:Rect,bottom:i32,bg:u32){
    if a.model.borrow().stream{return}
    let mut hits=Vec::new();
    let pending=a.ui.borrow().bot_social.pending.contains_key(&msg.id);
    let active=!pending && !msg.pending && !msg.failed && a.model.borrow().ready&&!a.model.borrow().bot;
    if let Some(poll)=poll(msg){
        let voting=active&&data::can_vote(poll);
        let chosen=data::chosen(poll);
        let multi=poll["allows_multiple_answers"]==true;
        let select=a.ui.borrow().bot_social.poll_draft.get(&msg.id)
            .filter(|(id,_)|*id==number(&poll["id"])).map(|(_,set)|set.clone())
            .unwrap_or_else(||data::stable_choices(poll,&chosen));
        let visible=poll["can_see_results"]==true;
        let quiz=data::tag(&poll["type"])=="pollTypeQuiz";
        let result=if poll["is_closed"]==true{"Закрыт"}else if quiz{"Викторина"}else if poll["is_anonymous"]==true{"Анонимный опрос"}else{"Публичный опрос"};
        let label=format!("{result} · {} голосов",number(&poll["total_voter_count"]).max(0));
        p.text(x,y,w,24,&label,SMALL,t.secondary,DT_LEFT);y+=24;
        let options=data::options(poll);
        for at in data::order(poll){
            let opt=options[at];let i=at as i32;
            let selected=select.contains(data::text(&opt["id"]));
            let actual=chosen.contains(&i);
            let correct=visible && quiz && poll["type"]["correct_option_ids"].as_array()
                .is_some_and(|ids|ids.iter().any(|id|number(id)==i as i64));
            let ink=if correct{0x8cdf9e}else if actual&&visible&&quiz&&!correct{0xff9999}else{t.ink};
            let fill=if selected{t.picked}else{t.field};
            p.pill(x,y,w,PY-5,8,fill,bg);
            if visible{
                let pct=number(&opt["vote_percentage"]).clamp(0,100) as i32;
                let width=((w-12)*pct/100).max(0);
                if width>0{p.fill(x+6,y+PY-9,width,2,t.secondary);}
            }
            p.text(x+4,y,23,PY-5,if selected{"✓"}else{"○"},SUB,ink,DT_CENTER);
            let stat=if visible{format!("{}% · {}",number(&opt["vote_percentage"]).clamp(0,100),number(&opt["voter_count"]).max(0))}else{String::new()};
            let right=if visible && w>190{80}else if visible{45}else{0};
            p.text(x+29,y,(w-32-right).max(1),PY-5,&self::label(&opt["text"]),SUB,ink,DT_LEFT);
            if right>0{p.text(x+w-right,y,right-3,PY-5,&stat,SMALL,t.secondary,DT_RIGHT);}
            if voting {
                if let Some(rect)=clipped([x,y,w,PY-5],bottom){
                    hits.push(Hit{rect,id:msg.id,action:Action::PollOption(i,data::text(&opt["id"]).to_owned())});
                }
            }
            y+=PY;
        }
        let status=if pending{"Отправляю голос…"}else if poll["is_closed"]==true{"Опрос завершён"}else if voting&&multi{"Подтвердить голос"}else if voting&&!chosen.is_empty()&&!quiz{"Отменить голос"}else if voting{"Нажми на ответ"}else{"Голосование недоступно"};
        let option=if pending || !voting{None}else if multi&&select!=data::stable_choices(poll,&chosen)&&(!select.is_empty()||!chosen.is_empty()){Some(Action::PollSubmit)}else if !chosen.is_empty()&&poll["allows_revoting"]==true&&!quiz{Some(Action::PollReset)}else{None};
        let status=if matches!(option,Some(Action::PollReset)){"Отменить голос"}else{status};
        if option.is_some(){p.pill(x,y+3,w,28,8,t.picked,bg);}
        p.text(x,y+3,w,28,status,SUB,t.ink,DT_CENTER);
        if let (Some(action),Some(rect))=(option,clipped([x,y+3,w,28],bottom)){hits.push(Hit{rect,id:msg.id,action});}
        y+=48;
        if !data::text(&poll["type"]["explanation"]["text"]).is_empty(){
            p.pill(x,y,w,26,8,t.field,bg);
            p.text(x,y,w,26,"Пояснение к викторине",SUB,t.ink,DT_CENTER);
            if visible {
                if let Some(rect)=clipped([x,y,w,26],bottom){hits.push(Hit{rect,id:msg.id,action:Action::PollExplanation});}
            }
            y+=30;
        }
        if !msg.protected&&crate::poll_voters_data::allowed(poll){
            p.pill(x,y,w,29,8,t.field,bg);p.text(x,y,w,29,"Кто голосовал ›",SUB,t.ink,DT_CENTER);
            if active{if let Some(rect)=clipped([x,y,w,29],bottom){hits.push(Hit{rect,id:msg.id,action:Action::PollVoters});}}
            y+=34;
        }
    }
    let kb=keyboard(msg);
    if !kb.is_empty(){y+=6;}
    for row in kb {
        let n=row.len() as i32;
        let step=w/n.max(1);
        for (i,b) in row.into_iter().enumerate(){
            let bx=x+step*i as i32;
            let bw=(if i as i32==n-1{x+w-bx}else{step}-3).max(1);
            let enabled=active&&!data::disabled(&b);
            p.pill(bx,y,bw,KY-4,7,if enabled{t.picked}else{t.field},bg);
            let label=if pending{"…"}else{&b.label};
            p.text(bx+4,y,(bw-8).max(1),KY-4,label,SUB,if enabled{t.ink}else{t.soft},DT_CENTER);
            if enabled{if let Some(rect)=clipped([bx,y,bw,KY-4],bottom){hits.push(Hit{rect,id:msg.id,action:Action::Inline(b)});}}
        }
        y+=KY;
    }
    a.ui.borrow_mut().bot_social.hits.extend(hits);
}
impl App {
    fn social_current(&self,chat:i64,id:i64)->bool{
        let m=self.model.borrow();
        !self.locked.get()&&m.ready&&!m.stream&&m.current_id()==Some(chat)&&(id==0||m.row(id).is_some_and(|r|!r.data.restricted&&!r.data.pending&&!r.data.failed))
    }
    fn social_message(&self,chat:i64,id:i64)->Option<Message>{
        if !self.social_current(chat,id){return None}
        self.model.borrow().row(id).map(|r|r.data.clone())
    }
    fn social_place(&self)->(i32,i32){
        let g=self.geo.get();let r=g.editor();(r.left,r.top)
    }
    unsafe fn social_popup(&self,items:&[(usize,String)])->usize{
        if self.locked.get()||self.busy.get()||items.is_empty(){return 0}
        let (x,y)=self.social_place();
        self.busy.set(true);let n=popup::show(self.hwnd,items,x,y);self.busy.set(self.locked.get());if self.locked.get(){0}else{n}
    }
    unsafe fn social_prompt(&self,title:&str,hint:&str,secret:bool,max:usize)->Option<String>{
        if self.locked.get()||self.busy.get(){return None}
        self.busy.set(true);let mut x=modal::prompt(self.hwnd,title,hint,secret,max);self.busy.set(self.locked.get());
        if self.locked.get(){if let Some(mut value)=x.take(){config::wipe(&mut value);}}x
    }
    unsafe fn social_url(&self,chat:i64,url:&str,title:&str){
        if data::safe_telegram_link(url){self.telegram_deep_link(url);return}
        if !data::safe_url(url){self.alert("Недопустимый адрес.");return}
        if self.approve(title,url,"Открыть")&&self.social_current(chat,0){
            let done=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(url).as_ptr(),null(),null(),SW_SHOWNORMAL);
            if done as isize<=32{self.alert("Не удалось открыть ссылку.")}
        }
    }
    /// Internal Telegram deep links always stay on the native route. MiniApp
    /// launch classification and shared-folder checks are server-verified.
    pub unsafe fn telegram_deep_link(&self,url:&str)->bool{
        if !data::safe_telegram_link(url){return false}
        let Some(verified)=crate::group_data::telegram_link(url)else{return false};
        if self.open_folder_invite(&verified)||self.open_mini_link(&verified){return true}
        self.group_link_native(&verified)
    }
    fn mini_context(&self,chat:i64,topic:i32)->bool{
        let m=self.model.borrow();!self.locked.get()&&m.ready&&!m.bot&&!m.stream&&m.current_id().unwrap_or_default()==chat&&m.selected().map_or(0,|c|c.forum.active)==topic
    }
    pub unsafe fn miniapp_inline_return(&self,bot:i64,request:data::MiniSwitch){
        let chat=self.model.borrow().current_id().unwrap_or_default();let topic=self.current_topic();if bot<=0||!self.mini_context(chat,topic){return}
        let t=token();self.ui.borrow_mut().bot_social.mini_return_token=Some(t);
        if !self.send(json!({"@type":"getUser","user_id":bot,"@extra":{"op":"mini_inline_return","token":t,"chat":chat,"topic":topic,"bot":bot,"query":request.query,"chat_types":request.types}})){
            self.ui.borrow_mut().bot_social.mini_return_token=None;self.alert("Telegram недоступен. Inline-запрос не вставлен.");}
    }
    fn target_kind(m:&Model,c:&Chat)->Option<&'static str>{match c.real.as_ref()?.kind.as_str(){"private"|"saved"=>Some(if m.bot_users.contains(&c.peer_user){"bots"}else{"users"}),"group"=>Some("groups"),"channel"=>Some("channels"),_=>None}}
    unsafe fn mini_return_event(&self,v:&Value,ex:&Value)->bool{
        if ex["op"]!="mini_inline_return"{return false}
        let chat=number(&ex["chat"]);let topic=number(&ex["topic"])as i32;let t=ex["token"].as_u64();
        let fresh=||t.is_some()&&self.ui.borrow().bot_social.mini_return_token==t&&self.mini_context(chat,topic);
        if !fresh(){return true}
        let Some(request)=data::mini_switch(&json!({"query":ex["query"],"chat_types":ex["chat_types"]}))else{self.ui.borrow_mut().bot_social.mini_return_token=None;return true};
        let bot=number(&ex["bot"]);let name=v["usernames"]["active_usernames"].as_array().and_then(|a|a.first()).and_then(Value::as_str);
        let Some(name)=name.filter(|n|data::tag(v)=="user"&&number(&v["id"])==bot&&v["type"]["@type"]=="userTypeBot"&&v["type"]["is_inline"]==true&&data::text(&v["restriction_info"]["restriction_reason"]).is_empty()&&data::inline_input(&format!("@{n} ")).is_some())else{
            self.ui.borrow_mut().bot_social.mini_return_token=None;self.alert("Бот не поддерживает inline-запросы или его имя недоступно.");return true};
        let draft=format!("@{name} {}",request.query);let profile=self.profile();
        let candidate=if request.types.is_empty(){
            {let m=self.model.borrow();m.ids.get(&chat).copied().filter(|i|m.may_send(*i)).map(|i|(chat,i))}
        }else{
            let rows={let m=self.model.borrow();m.chats.iter().enumerate().filter_map(|(i,c)|{
                let id=c.real.as_ref()?.id;let kind=Self::target_kind(&m,c)?;
                (m.may_send(i)&&request.types.iter().any(|t|t==kind)).then(||(id,i,format!("{} · {}",c.name,id)))
            }).collect::<Vec<_>>()};let items=rows.iter().enumerate().map(|(i,(_,_,name))|(1000+i,name.clone())).collect::<Vec<_>>();
            if rows.is_empty(){self.alert("Нет доступных чатов подходящего типа.");None}else{self.social_popup(&items).checked_sub(1000).and_then(|i|rows.get(i)).map(|(id,i,_)|(*id,*i))}
        };
        let Some((target,index))=candidate else{self.ui.borrow_mut().bot_social.mini_return_token=None;return true};
        if !fresh()||!self.approve("Вставить inline-запрос?",&format!("{draft}\nЗапрос будет передан только боту @{name}; геопозиция не передаётся."),"Вставить")||!fresh(){self.ui.borrow_mut().bot_social.mini_return_token=None;return true}
        self.ui.borrow_mut().bot_social.mini_return_token=None;
        if self.model.borrow().current_id()!=Some(target){self.select(index);}
        if self.profile()!=profile||self.model.borrow().current_id()!=Some(target)||self.locked.get()||!self.model.borrow().can_write(){return true}
        if self.ui.borrow().edit.is_some()||!self.ui.borrow().uploads.is_empty()||!self.ui.borrow().forward.is_empty(){self.alert("Есть незавершённая отправка. Inline-запрос не заменил её.");return true}
        let old=get_text(self.editor);let target_topic=self.current_topic();
        if !old.is_empty()&&old!=draft&&!self.approve("Заменить черновик?","В выбранном чате уже есть текст. Замена произойдёт только после этого подтверждения.","Заменить"){return true}
        if self.profile()!=profile||!self.mini_context(target,target_topic)||get_text(self.editor)!=old||self.ui.borrow().edit.is_some()||!self.ui.borrow().uploads.is_empty(){return true}
        self.ui.borrow_mut().format=Value::Null;self.update_input(&accounts::wide(&draft));SetFocus(self.editor);self.inline_search();true
    }
    pub unsafe fn open_verified_mini_link(&self,link:&Value)->bool{
        if !matches!(data::tag(link),"internalLinkTypeMainWebApp"|"internalLinkTypeWebApp"|"internalLinkTypeAttachmentMenuBot"){return false}
        let chat=self.model.borrow().current_id().unwrap_or_default();let topic=self.current_topic();if !self.mini_context(chat,topic)||self.busy.get(){return true}
        let t=token();self.ui.borrow_mut().bot_social.mini_link_token=Some(t);
        self.mini_link_response(link,&json!({"op":"mini_link_type","token":t,"chat":chat,"topic":topic}));true
    }
    pub unsafe fn open_mini_link(&self,url:&str)->bool{
        if !data::mini_link_candidate(url){return false}
        let chat=self.model.borrow().current_id().unwrap_or_default();
        if !self.mini_context(chat,self.current_topic())||self.busy.get(){return true}
        let t=token();self.ui.borrow_mut().bot_social.mini_link_token=Some(t);
        let topic=self.current_topic();
        if !self.send(json!({"@type":"getInternalLinkType","link":url,"@extra":{"op":"mini_link_type","token":t,"chat":chat,"topic":topic,"link":url}})){
            self.ui.borrow_mut().bot_social.mini_link_token=None;self.alert("Telegram недоступен. Mini App не открыто.");
        }true
    }
    fn mini_link_send(&self,mut req:Value,ex:&Value,op:&str)->bool{
        req["@extra"]=ex.clone();req["@extra"]["op"]=json!(op);self.send(req)
    }
    fn mini_params(ex:&Value)->Value{
        let mode=match ex["mode"]["@type"].as_str(){Some("webAppOpenModeCompact")=>"webAppOpenModeCompact",Some("webAppOpenModeFullScreen")=>"webAppOpenModeFullScreen",_=>"webAppOpenModeFullSize"};
        json!({"@type":"webAppOpenParameters","theme":crate::miniapp::theme_parameters(),"application_name":"Hadal","mode":{"@type":mode}})
    }
    fn mini_fresh(&self,ex:&Value)->bool{
        self.mini_context(number(&ex["chat"]),number(&ex["topic"])as i32)&&!self.busy.get()&&ex["token"].as_u64().is_some()&&self.ui.borrow().bot_social.mini_link_token==ex["token"].as_u64()
    }
    fn mini_cancel(&self,ex:&Value){if self.ui.borrow().bot_social.mini_link_token==ex["token"].as_u64(){self.ui.borrow_mut().bot_social.mini_link_token=None;}}
    unsafe fn mini_fail(&self,ex:&Value,message:&str){self.mini_cancel(ex);self.alert(message);}
    fn attach_supported(m:&Model,c:&Chat,info:&Value)->bool{
        let Some(d)=c.real.as_ref()else{return false};match d.kind.as_str(){
            "saved"=>info["supports_self_chat"]==true,
            "private" if c.peer_user==m.me=>info["supports_self_chat"]==true,
            "private" if m.bot_users.contains(&c.peer_user)=>info["supports_bot_chats"]==true,
            "private"=>info["supports_user_chats"]==true,
            "group"=>info["supports_group_chats"]==true,"channel"=>info["supports_channel_chats"]==true,_=>false,
        }
    }
    fn attach_target_allowed(m:&Model,c:&Chat,types:&Value)->bool{
        if types.is_null(){return true}let field=match Self::target_kind(m,c){Some("users")=>"allow_user_chats",Some("bots")=>"allow_bot_chats",Some("groups")=>"allow_group_chats",Some("channels")=>"allow_channel_chats",_=>return false};types[field]==true
    }
    unsafe fn attachment_choose_target(&self,ex:&Value){
        if !self.mini_fresh(ex){return}
        let target=&ex["target"];
        match data::tag(target){
            "targetChatCurrent"=>{self.attachment_target_ready(ex,number(&ex["chat"]),0,0);},
            "targetChatChosen"=>{
                let rows={let m=self.model.borrow();m.chats.iter().enumerate().filter_map(|(i,c)|{
                    let id=c.real.as_ref()?.id;(m.may_send(i)&&Self::attach_supported(&m,c,&ex["attach_info"])&&Self::attach_target_allowed(&m,c,&target["types"])).then(||(id,format!("{} · {id}",c.name)))
                }).collect::<Vec<_>>()};
                if rows.is_empty(){self.mini_fail(ex,"Нет подходящего чата для этого Mini App.");return}
                let choices=rows.iter().enumerate().map(|(i,(_,label))|(1000+i,label.clone())).collect::<Vec<_>>();
                if let Some((chat,_))=self.social_popup(&choices).checked_sub(1000).and_then(|i|rows.get(i)){if self.mini_fresh(ex){self.attachment_target_ready(ex,*chat,0,0);}}else{self.mini_cancel(ex);}
            },"targetChatInternalLink"=>{let link=&target["link"];
                let sent=match data::tag(link){
                    "internalLinkTypePublicChat"=>self.mini_link_send(json!({"@type":"searchPublicChat","username":link["chat_username"]}),ex,"mini_link_target_chat"),
                    "internalLinkTypeSavedMessages"=>self.mini_link_send(json!({"@type":"createPrivateChat","user_id":self.model.borrow().me,"force":false}),ex,"mini_link_target_chat"),
                    "internalLinkTypeMessage"=>self.mini_link_send(json!({"@type":"getMessageLinkInfo","url":link["url"]}),ex,"mini_link_target_message"),
                    "internalLinkTypeChatInvite"=>self.mini_link_send(json!({"@type":"checkChatInviteLink","invite_link":link["invite_link"]}),ex,"mini_link_target_invite"),
                    _=>false};if !sent{self.mini_fail(ex,"Telegram не указал доступный целевой чат для Mini App.");}
            },_=>self.mini_fail(ex,"Неподдерживаемый тип целевого чата Mini App."),
        }
    }
    unsafe fn attachment_target_ready(&self,ex:&Value,target:i64,message:i64,topic:i32){
        if !self.mini_fresh(ex){return}
        let checked={let m=self.model.borrow();m.ids.get(&target).and_then(|i|m.chats.get(*i).filter(|c|m.may_send(*i)&&Self::attach_supported(&m,c,&ex["attach_info"])).map(|c|(*i,c.name.clone())))};
        let Some((index,title))=checked else{self.mini_fail(ex,"Этот Mini App не может быть использован в выбранном чате.");return};
        if !self.approve("Открыть Mini App в чате?",&format!("@{} · {}",data::text(&ex["name"]),title),"Открыть")||!self.mini_fresh(ex){self.mini_cancel(ex);return}
        let profile=self.profile();if self.model.borrow().current_id()!=Some(target){self.select(index);}
        if self.profile()!=profile||self.model.borrow().current_id()!=Some(target)||self.locked.get(){self.mini_cancel(ex);return}
        if topic>0&&self.current_topic()!=topic{self.switch_topic(topic);}
        if message>0{if topic>0{self.jump_same_topic(target,message,topic);}else{self.jump(target,message,true);}}
        if self.profile()!=profile||self.model.borrow().current_id()!=Some(target)||self.locked.get()||topic>0&&self.current_topic()!=topic{self.mini_cancel(ex);return}
        let mut active=ex.clone();active["chat"]=json!(target);active["topic"]=json!(self.current_topic());self.ui.borrow_mut().bot_social.mini_link_token=ex["token"].as_u64();
        self.mini_install_or_launch(&active);
    }
    pub fn attachment_menu_available(&self)->bool{let m=self.model.borrow();m.ready&&!m.bot&&!m.stream&&m.attachment_bots.iter().any(|b|b["is_added"]==true)}
    pub unsafe fn attachment_menu_open(&self){
        let (chat,topic,bots)={let m=self.model.borrow();(m.current_id().unwrap_or_default(),m.selected().map_or(0,|c|c.forum.active),m.attachment_bots.clone())};
        if !self.mini_context(chat,topic){return}
        let installed=bots.iter().filter(|b|b["is_added"]==true&&number(&b["bot_user_id"])>0).collect::<Vec<_>>();
        let choices=installed.iter().enumerate().map(|(i,b)|(1000+i,format!("{} · Mini App",data::text(&b["name"])))).collect::<Vec<_>>();
        let Some(bot)=self.social_popup(&choices).checked_sub(1000).and_then(|i|installed.get(i))else{return};
        let id=number(&bot["bot_user_id"]);let name=data::text(&bot["name"]);let supported={let m=self.model.borrow();m.selected().is_some_and(|c|m.may_send(m.active)&&Self::attach_supported(&m,c,bot))};
        let mut actions=vec![(2,"Удалить из меню вложений…".into())];if supported{actions.insert(0,(1,"Открыть Mini App".into()));}
        match self.social_popup(&actions){
            1 if self.mini_context(chat,topic)=>{let t=token();self.ui.borrow_mut().bot_social.mini_link_token=Some(t);if !self.send(json!({"@type":"getUser","user_id":id,"@extra":{"op":"mini_link_user","token":t,"chat":chat,"topic":topic,"bot":id,"name":name,"attach":true,"url":"","target":{"@type":"targetChatCurrent"}}})){
                self.ui.borrow_mut().bot_social.mini_link_token=None;self.alert("Telegram недоступен.");}},
            2=>{let me=self.model.borrow().me;if self.approve("Удалить Mini App из меню?",name,"Удалить")&&self.mini_context(chat,topic)&&self.model.borrow().me==me{
                if !self.send(json!({"@type":"toggleBotIsAddedToAttachmentMenu","bot_user_id":id,"is_added":false,"allow_write_access":false,"@extra":{"op":"mini_menu_remove","me":me,"bot":id}})){self.alert("Telegram недоступен.");}}},_=>{}
        }
    }
    unsafe fn mini_install_or_launch(&self,ex:&Value){
        if !self.mini_fresh(ex){return}
        let info=&ex["attach_info"];let name=data::text(&ex["name"]);let bot=number(&ex["bot"]);
        if !info.is_null()&&info["is_added"]!=true{
            if !self.approve("Добавить Mini App в меню вложений?",&format!("@{name} — стороннее приложение Telegram. Открывая его, ты принимаешь условия использования Mini Apps Telegram. Бот будет добавлен в меню вложений и, если поддерживается, боковое меню."),"Принять и добавить")||!self.mini_fresh(ex){self.mini_cancel(ex);return}
            let write=info["request_write_access"]==true&&self.approve("Разрешить сообщения от бота?",&format!("@{name} просит право присылать тебе сообщения. «Отмена» добавит приложение без этого права."),"Разрешить");
            if !self.mini_fresh(ex){return}let mut active=ex.clone();active["write"]=json!(write);active["write_asked"]=json!(info["request_write_access"]==true);
            if !self.mini_link_send(json!({"@type":"toggleBotIsAddedToAttachmentMenu","bot_user_id":bot,"is_added":true,"allow_write_access":write}),&active,"mini_link_installed"){self.mini_fail(ex,"Не удалось добавить Mini App.");}
        }else{self.mini_start_verified(ex);}
    }
    unsafe fn mini_start_verified(&self,ex:&Value){
        if !self.mini_fresh(ex){return}let bot=number(&ex["bot"]);let chat=number(&ex["chat"]);let name=data::text(&ex["name"]);let params=Self::mini_params(ex);
        let q=if ex["attach"]==true{
            let mut q=json!({"@type":"openWebApp","chat_id":chat,"bot_user_id":bot,"url":ex["url"],"parameters":params,"topic_id":null,"reply_to":null});self.bind_topic(&mut q);if let Some(id)=self.ui.borrow().reply{self.bind_reply(&mut q,id);}q
        }else if ex["main"]==true{json!({"@type":"getMainWebApp","chat_id":chat,"bot_user_id":bot,"start_parameter":ex["start"],"parameters":params})}
        else{
            let write=if ex["write_asked"]==true{ex["write"]==true}else{ex["request_write_access"]==true&&self.approve("Разрешить боту присылать сообщения?",&format!("@{name} просит право присылать тебе сообщения. «Отмена» откроет Mini App без этого права."),"Разрешить")};
            json!({"@type":"getWebAppLinkUrl","chat_id":chat,"bot_user_id":bot,"web_app_short_name":ex["short"],"start_parameter":ex["start"],"allow_write_access":write,"parameters":params})
        };
        if self.mini_fresh(ex)&&!self.mini_link_send(q,ex,"mini_link_url"){self.mini_fail(ex,"Telegram не смог открыть Mini App.");}
    }
    unsafe fn mini_link_response(&self,v:&Value,ex:&Value)->bool{
        let op=data::text(&ex["op"]);if !op.starts_with("mini_link_"){return false}
        if !self.mini_fresh(ex){if data::tag(v)=="webAppInfo"{let launch=number(&v["launch_id"]);if launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}}return true}
        if data::tag(v)=="error"{self.mini_fail(ex,"Не удалось подтвердить или открыть Mini App через Telegram. Внешний браузер не открывался.");return true}
        let bot=number(&ex["bot"]);let chat=number(&ex["chat"]);let name=data::text(&ex["name"]);
        match op{
            "mini_link_type"=>{
                let kind=data::tag(v);if !matches!(kind,"internalLinkTypeMainWebApp"|"internalLinkTypeWebApp"|"internalLinkTypeAttachmentMenuBot"){
                    self.mini_cancel(ex);self.group_link_native(data::text(&ex["link"]));return true
                }
                let name=data::text(&v["bot_username"]);let short=data::text(&v["web_app_short_name"]);let start=data::text(&v["start_parameter"]);
                if name.is_empty()||name.len()>64||short.len()>64||start.len()>512{self.mini_fail(ex,"Некорректная ссылка Mini App.");return true}
                let mut active=ex.clone();active["name"]=json!(name);active["short"]=json!(short);active["start"]=json!(start);active["main"]=json!(kind=="internalLinkTypeMainWebApp");active["mode"]=v["mode"].clone();
                active["attach"]=json!(kind=="internalLinkTypeAttachmentMenuBot");active["target"]=v["target_chat"].clone();active["url"]=json!(data::text(&v["url"]));
                if !self.mini_link_send(json!({"@type":"searchPublicChat","username":name}),&active,"mini_link_chat"){self.mini_fail(ex,"Бот недоступен.");}
            },"mini_link_chat"=>{
                let bot=number(&v["type"]["user_id"]);if data::tag(v)!="chat"||v["type"]["@type"]!="chatTypePrivate"||bot<=0{self.mini_fail(ex,"Ссылка не относится к боту.");return true}
                let mut active=ex.clone();active["bot"]=json!(bot);if !self.mini_link_send(json!({"@type":"getUser","user_id":bot}),&active,"mini_link_user"){self.mini_fail(ex,"Не удалось проверить бота.");}
            },"mini_link_user"=>{
                if data::tag(v)!="user"||number(&v["id"])!=bot||v["type"]["@type"]!="userTypeBot"||!data::text(&v["restriction_info"]["restriction_reason"]).is_empty(){self.mini_fail(ex,"Этот бот недоступен.");return true}
                let can_attach=v["type"]["can_be_added_to_attachment_menu"]==true;let mut active=ex.clone();active["can_attach"]=json!(can_attach);
                if let Some(username)=v["usernames"]["active_usernames"].as_array().and_then(|a|a.first()).and_then(Value::as_str){active["name"]=json!(username);}
                if active["attach"]==true{
                    if !can_attach{self.mini_fail(ex,"Бот не поддерживает меню вложений.");return true}
                    if !self.mini_link_send(json!({"@type":"getAttachmentMenuBot","bot_user_id":bot}),&active,"mini_link_attachment"){self.mini_fail(ex,"Не удалось проверить Mini App.");}
                }else if active["main"]==true{
                    if v["type"]["has_main_web_app"]!=true{self.mini_fail(ex,"У бота нет основного Mini App.");return true}
                    if !self.approve("Открыть Mini App?",&format!("@{name} · стороннее приложение Telegram."),"Открыть")||!self.mini_fresh(ex){self.mini_cancel(ex);return true}
                    if can_attach{if !self.mini_link_send(json!({"@type":"getAttachmentMenuBot","bot_user_id":bot}),&active,"mini_link_attachment"){self.mini_fail(ex,"Не удалось проверить меню приложения.");}}else{self.mini_start_verified(&active);}
                }else if !self.mini_link_send(json!({"@type":"searchWebApp","bot_user_id":bot,"web_app_short_name":active["short"]}),&active,"mini_link_found"){self.mini_fail(ex,"Mini App недоступно.");}
            },"mini_link_found"=>{
                if data::tag(v)!="foundWebApp"||v["web_app"]["short_name"]!=ex["short"]{self.mini_fail(ex,"Mini App не найдено.");return true}
                let title=data::bounded(data::text(&v["web_app"]["title"]),128);if !self.approve("Открыть Mini App?",&format!("@{name} · {title}\\nСтороннее приложение Telegram."),"Открыть")||!self.mini_fresh(ex){self.mini_cancel(ex);return true}
                let mut active=ex.clone();active["request_write_access"]=v["request_write_access"].clone();
                if ex["can_attach"]==true{if !self.mini_link_send(json!({"@type":"getAttachmentMenuBot","bot_user_id":bot}),&active,"mini_link_attachment"){self.mini_fail(ex,"Не удалось проверить меню приложения.");}}else{self.mini_start_verified(&active);}
            },"mini_link_attachment"=>{
                if data::tag(v)!="attachmentMenuBot"||number(&v["bot_user_id"])!=bot{self.mini_fail(ex,"Telegram не подтвердил приложение меню вложений.");return true}
                let mut active=ex.clone();let mut info=json!({});for key in ["supports_self_chat","supports_user_chats","supports_bot_chats","supports_group_chats","supports_channel_chats","is_added","request_write_access"]{info[key]=v[key].clone();}active["attach_info"]=info;
                if ex["attach"]==true{self.attachment_choose_target(&active);}else{self.mini_install_or_launch(&active);}
            },"mini_link_target_message"=>{
                let target=number(&v["chat_id"]);let message=number(&v["message"]["id"]);if data::tag(v)!="messageLinkInfo"||target==0||message==0{self.mini_fail(ex,"Целевое сообщение недоступно.");return true}
                let mut active=ex.clone();active["target_message"]=json!(message);active["target_topic"]=json!(if v["topic_id"]["@type"]=="messageTopicForum"{number(&v["topic_id"]["forum_topic_id"])}else{0});
                if !self.mini_link_send(json!({"@type":"getChat","chat_id":target}),&active,"mini_link_target_chat"){self.mini_fail(ex,"Не удалось открыть целевой чат.");}
            },"mini_link_target_invite"=>{
                if data::tag(v)!="chatInviteLinkInfo"||!v["subscription_info"].is_null(){self.mini_fail(ex,"Целевая ссылка недоступна или требует платной подписки.");return true}
                let id=number(&v["chat_id"]);let available={let m=self.model.borrow();m.ids.get(&id).is_some_and(|i|m.may_send(*i))};if id!=0&&available{self.attachment_target_ready(ex,id,0,0);return true}
                if v["creates_join_request"]==true{self.mini_fail(ex,"Для целевого чата сначала нужна одобренная заявка на вступление.");return true}
                let invite=&ex["target"]["link"]["invite_link"];
                if self.approve("Присоединиться к целевому чату?",data::text(&v["title"]),"Вступить")&&self.mini_fresh(ex){if !self.mini_link_send(json!({"@type":"joinChatByInviteLink","invite_link":invite}),ex,"mini_link_target_chat"){self.mini_fail(ex,"Не удалось присоединиться.");}}else{self.mini_cancel(ex);}
            },"mini_link_target_chat"=>{
                let id=number(&v["id"]);if data::tag(v)!="chat"||id==0{self.mini_fail(ex,"Целевой чат недоступен.");return true}
                self.model.borrow_mut().chat_update(v);self.attachment_target_ready(ex,id,number(&ex["target_message"]),number(&ex["target_topic"])as i32);
            },"mini_link_installed"=>{
                if data::tag(v)!="ok"{self.mini_fail(ex,"Telegram не подтвердил установку Mini App.");return true}
                self.mini_start_verified(ex);
            },"mini_link_url"=>{
                self.mini_cancel(ex);let launch=number(&v["launch_id"]);
                if !data::web_app_url(v).is_some_and(|u|self.miniapp_open(u,chat,launch,bot,"",bot>0)){
                    if launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}self.alert("Не удалось открыть встроенное Mini App.");}
            },_=>self.mini_cancel(ex),
        }true
    }
    unsafe fn social_request(&self,id:i64,mut q:Value)->bool{
        let t=token();
        if !self.ui.borrow_mut().bot_social.mark(id,t){
            if q["payload"]["@type"]=="callbackQueryPayloadDataWithPassword"{config::clear_value(&mut q);}
            return false
        }
        q["@extra"]["token"]=json!(t);
        if !self.send(q){
            self.ui.borrow_mut().bot_social.finish(id,t);self.alert("Telegram недоступен.");return false
        }
        self.redraw();true
    }
    pub unsafe fn social_history_click(&self,x:i32,y:i32)->bool{
        let hit=self.ui.borrow().bot_social.hits.iter().find(|h|hit(h.rect,x,y)).cloned();
        let Some(h)=hit else{return false};
        let chat=self.model.borrow().current_id().unwrap_or_default();
        if matches!(h.action, Action::Comments) {
            let available = {
                let m = self.model.borrow();
                !m.bot && !m.stream && m.ready && m.row(h.id).is_some_and(|r|
                    r.data.chat_id == chat && r.data.has_comments())
            };
            if available { self.discussion(h.id); }
            return true;
        }
        let Some(msg)=self.social_message(chat,h.id) else{return true};
        if self.ui.borrow().bot_social.pending.contains_key(&h.id){return true}
        match h.action{
            Action::Inline(button)=>{
                if data::button(&msg.format["markup"],true,button.row,button.col).as_ref()!=Some(&button){self.alert("Клавиатура уже изменилась.");return true}
                self.social_button(chat,&msg,&button,true)
            }
            Action::Reaction(key)=>{
                if msg.reactions.iter().any(|(s,_,_)|s==&key)&&!self.model.borrow().bot{self.react_choice(chat,msg.id,&key);}
            }
            Action::ReactionsMore=>self.reaction_summary(chat,msg.id),
            Action::Comments => {}
            Action::DicePlay=>{
                if self.preferences.get().effective_motion()&&msg.format["dice"].is_object()&&!msg.protected
                    &&self.model.borrow().selected().is_some_and(|c|!c.private){
                    let mut ui=self.ui.borrow_mut();
                    if ui.bot_social.dice_play.len()>=8{ui.bot_social.dice_play.clear();}
                    ui.bot_social.dice_play.insert(msg.id,(number(&msg.format["dice"]["value"]),PlayClock::new()));
                    drop(ui);self.redraw();
                }
            }
            Action::PollVoters=>self.open_poll_voters(chat,msg.id),
            Action::PollExplanation=>if let Some(p)=poll(&msg){
                if p["can_see_results"]==true{self.alert(&label(&p["type"]["explanation"]));}
            },
            action=>{
                if let Some(p)=poll(&msg){
                    if !data::can_vote(p){return true}
                    let pid=number(&p["id"]);
                    let multi=p["allows_multiple_answers"]==true;
                    let chosen=data::chosen(p);
                    let ids=match action {
                        Action::PollOption(i,ref oid)=>{
                            if data::options(p).get(i as usize).is_none_or(|o|data::text(&o["id"])!=oid){return true}
                            if multi{
                                let mut ui=self.ui.borrow_mut();let entry=ui.bot_social.poll_draft.entry(msg.id).or_insert_with(||(pid,data::stable_choices(p,&chosen)));
                                if entry.0!=pid{*entry=(pid,data::stable_choices(p,&chosen));}
                                if oid.is_empty(){return true}if !entry.1.remove(oid){entry.1.insert(oid.clone());}
                                drop(ui);self.redraw();return true
                            }else{vec![i]}
                        }
                        Action::PollSubmit=>{let draft=self.ui.borrow().bot_social.poll_draft.get(&msg.id).filter(|(id,_)|*id==pid).map(|(_,v)|v.clone());let Some(ids)=draft.and_then(|v|data::stable_indices(p,&v))else{self.ui.borrow_mut().bot_social.poll_draft.remove(&msg.id);self.alert("Варианты опроса изменились. Выбери заново.");self.redraw();return true};ids},
                        Action::PollReset=>vec![],
                        _=>return true
                    };
                    if let Some(q)=data::vote(chat,msg.id,p,ids){self.social_request(msg.id,q);}
                }
            }
        }
        true
    }
    fn button_current(&self,chat:i64,id:i64,b:&data::Button,inline:bool)->bool{
        if inline {
            self.social_message(chat,id).and_then(|m|data::button(&m.format["markup"],true,b.row,b.col)).as_ref()==Some(b)
        }else if self.social_current(chat,0){
            let m=self.model.borrow();
            m.selected().is_some_and(|c|c.reply_keyboard_id==id && matches_reply_button(&c.reply_keyboard,b))
        }else{false}
    }
    /// Manual location sharing has no dependency on the Windows location
    /// provider. The visible button (if any) and the destination must survive
    /// both dialogs. Only the exact coordinates in the review may be used.
    pub(crate) unsafe fn confirmed_coordinates(&self, chat:i64, topic:i32, button:Option<(i64,&data::Button)>) -> Option<(i32,i32)> {
        let epoch = self.account_ui.session_epoch();
        let sender = self.model.borrow().selected()?.reply_keyboard_sender;
        let allowed = || {
            if self.locked.get() || self.account_ui.session_epoch() != epoch || self.current_topic() != topic {
                return false;
            }
            let m = self.model.borrow();
            m.ready && !m.demo && !m.stream && m.current_id() == Some(chat) && m.may_send(m.active) &&
                button.is_none_or(|(id,b)| !m.bot && sender > 0 && m.selected().is_some_and(|c|
                    c.reply_keyboard_sender == sender && c.reply_keyboard_id == id && matches_reply_button(&c.reply_keyboard,b)))
        };
        if self.busy.get() || !allowed() { return None; }
        self.busy.set(true);
        let point = accounts::coordinate_fields(self.hwnd,&allowed);
        self.busy.set(self.locked.get());
        let (lat,lon) = point?;
        if !allowed() { return None; }
        let title = self.model.borrow().selected().map(|c| notice_data::safe_text(&c.name,80))?;
        let title = if title.trim().is_empty() { format!("Чат {chat}") } else { title };
        let heading = if button.is_some() { "Передать координаты боту?" } else { "Поделиться координатами?" };
        let bot = if button.is_some() { format!("\nID бота · {sender}") } else { String::new() };
        let mut detail = format!("Получатель · {title}{bot}\n\nШирота   {:.6}°\nДолгота   {:.6}°\n\nБудет отправлена одна точка без обновлений.",
            lat as f64/1e6,lon as f64/1e6);
        self.busy.set(true);
        let approved = modal::guarded_confirm(self.hwnd,heading,&detail,"Отправить",&allowed);
        self.busy.set(self.locked.get());
        config::wipe(&mut detail);
        (approved && allowed()).then_some((lat,lon))
    }
    unsafe fn social_button(&self,chat:i64,msg:&Message,b:&data::Button,inline:bool){
        if self.model.borrow().bot||data::disabled(b)||!self.button_current(chat,msg.id,b,inline){return}
        let id=msg.id;let kind=&b.kind;let ty=data::tag(kind);
        let title=format!("{} · {}",if inline{"Кнопка бота"}else{"Клавиатура бота"},b.label);
        match ty{
            "inlineKeyboardButtonTypeCallback"=>{
                if let Some(q)=data::callback(chat,id,kind){self.social_request(id,q);}
            }
            "inlineKeyboardButtonTypeCallbackWithPassword"=>{
                // Telegram documents this as the account's 2FA password.
                // Never feed it to a generic callback; request a secure native
                // password dialog only after explicitly showing the context.
                if !self.approve("Подтверждение Telegram","Эта кнопка требует облачный пароль Telegram. Пароль обрабатывает TDLib, а не бот.","Продолжить"){return}
                if let Some(mut password)=self.social_prompt("Облачный пароль Telegram",&title,true,512){
                    if self.button_current(chat,id,b,true) {
                        if let Some(q)=data::callback_password(chat,id,kind,&password){self.social_request(id,q);}
                    }
                    config::wipe(&mut password);
                }
            }
            "inlineKeyboardButtonTypeUrl"=>self.social_url(chat,data::text(&kind["url"]),"Открыть ссылку бота?"),
            "inlineKeyboardButtonTypeLoginUrl"=>{
                let button_id=number(&kind["id"]);
                if button_id!=0 && self.approve("Войти через Telegram?",data::text(&kind["url"]),"Проверить")&&self.button_current(chat,id,b,true){
                    self.social_request(id,json!({"@type":"getLoginUrlInfo","chat_id":chat,"message_id":id,"button_id":button_id,
                        "@extra":{"op":"bot_login_info","chat":chat,"id":id,"button_id":button_id}}));
                }
            }
            "inlineKeyboardButtonTypeWebApp"|"keyboardButtonTypeWebApp"=>{
                self.social_web_app(chat,msg.sender,data::text(&kind["url"]),inline,id,&b.label);
            }
            "inlineKeyboardButtonTypeCallbackGame"=>{
                let name=data::text(&msg.format["game_short_name"]);
                if !name.is_empty() && self.button_current(chat,id,b,true){
                    self.social_request(id,json!({"@type":"getCallbackQueryAnswer","chat_id":chat,"message_id":id,
                        "payload":{"@type":"callbackQueryPayloadGame","game_short_name":name},
                        "@extra":{"op":"bot_callback","chat":chat,"id":id}}));
                }
            }
            "inlineKeyboardButtonTypeCopyText"=>{
                if !msg.protected&&!self.model.borrow().selected().is_none_or(|c|c.private) {
                    if let Err(e)=file_ui::clipboard(self.hwnd,data::text(&kind["text"])){self.alert(&e);}
                }
            }
            "inlineKeyboardButtonTypeUser"=>{
                let user=number(&kind["user_id"]);
                if user>0&&self.approve("Открыть профиль?",&format!("Пользователь Telegram {user}"),"Открыть"){
                    self.send(json!({"@type":"createPrivateChat","user_id":user,"force":false,
                        "@extra":{"op":"bot_open_user","chat":chat,"id":id}}));
                }
            }
            "inlineKeyboardButtonTypeSwitchInline"=>{
                // Resolve the actual bot user. A chosen-chat request never
                // sends anything or changes a chat until a named target is
                // selected explicitly.
                let bot=msg.sender;
                let target=&kind["target_chat"];
                if bot>0&&matches!(data::tag(target),"targetChatCurrent"|"targetChatChosen"){
                    self.send(json!({"@type":"getUser","user_id":bot,"@extra":{"op":"bot_switch","chat":chat,"id":id,
                        "query":data::text(&kind["query"]),"bot":bot,"target":target}}));
                }else{self.alert("Этот вариант требует открыть внутреннюю ссылку Telegram; выбери чат и введи запрос вручную.")}
            }
            "keyboardButtonTypeText"=>{
                if self.social_current(chat,0)&&self.model.borrow().may_send(self.model.borrow().active) {
                    // Send the button's exact text, without replacing an
                    // unrelated draft or reusing its formatting/attachments.
                    let q=network::text_request(chat,&b.label,0);
                    let reply=(msg.format["markup"]["force_reply"]==true).then_some(id);
                    self.social_send(chat,q,reply,false);
                }
            }
            "keyboardButtonTypeRequestPhoneNumber"=>{
                if self.approve("Поделиться своим номером?","Hadal запросит данные твоего аккаунта у Telegram, покажет номер и имя для отдельного подтверждения. Без подтверждения боту ничего не отправится.","Показать данные"){
                    if self.button_current(chat,id,b,false){
                        self.social_request(id,json!({"@type":"getMe","@extra":{"op":"bot_contact","chat":chat,"id":id,
                            "row":b.row,"col":b.col,"label":b.label}}));
                    }
                }
            }
            "keyboardButtonTypeRequestLocation"=>{
                if let Some((lat,lon)) = self.confirmed_coordinates(chat,self.current_topic(),Some((id,b))) {
                    self.social_send_content(chat,json!({"@type":"inputMessageLocation","location":{
                        "@type":"location","latitude":lat as f64/1e6,"longitude":lon as f64/1e6,"horizontal_accuracy":0.0
                    }}),None,false);
                }
            }
            "keyboardButtonTypeRequestUsers"|"keyboardButtonTypeRequestChat"=>self.share_to_bot(chat,id,b),
            "keyboardButtonTypeRequestPoll"=>self.create_poll(kind["force_regular"]==true,kind["force_quiz"]==true),
            _=>self.alert("Этот тип кнопки Telegram требует отдельного режима и сейчас недоступен.")
        }
    }
    unsafe fn share_to_bot(&self,chat:i64,id:i64,b:&data::Button){
        let kind=&b.kind;
        let users=data::tag(kind)=="keyboardButtonTypeRequestUsers";
        let candidates={
            let m=self.model.borrow();
            let mut rows=if users{
                m.users.iter().filter(|(uid,_)|**uid>0
                    &&(kind["restrict_user_is_bot"]!=true || m.bot_users.contains(uid)==(kind["user_is_bot"]==true))
                    &&(kind["restrict_user_is_premium"]!=true || m.premium_users.contains(uid)==(kind["user_is_premium"]==true)))
                    .map(|(uid,name)|(*uid,name.clone())).collect::<Vec<_>>()
            }else{
                m.chats.iter().filter_map(|c|{
                    let d=c.real.as_ref()?;
                    let allowed=if kind["chat_is_channel"]==true{d.kind=="channel"}else{d.kind=="group"};
                    allowed.then(||(d.id,d.title.clone()))
                }).collect::<Vec<_>>()
            };
            rows.sort_by(|a,b|a.1.cmp(&b.1));rows.truncate(500);rows
        };
        if candidates.is_empty(){self.alert("Нет известных Hadal подходящих получателей.");return}
        let max=if users{number(&kind["max_quantity"]).clamp(1,10) as usize}else{1};
        let mut selected=Vec::<usize>::new();
        loop{
            let mut menu=candidates.iter().enumerate().map(|(i,(_,name))|(5000+i,format!("{} {name}",if selected.contains(&i){"✓"}else{"○"}))).collect::<Vec<_>>();
            if !selected.is_empty(){menu.push((NEXT,format!("Продолжить · {}",selected.len())));}
            let n=self.social_popup(&menu);
            if n==NEXT&&!selected.is_empty(){break}
            let Some(i)=n.checked_sub(5000).filter(|i|*i<candidates.len())else{return};
            if let Some(at)=selected.iter().position(|k|*k==i){selected.remove(at);}
            else if selected.len()<max{selected.push(i)}
            if max==1&&!selected.is_empty(){break}
        }
        if !self.button_current(chat,id,b,false){self.alert("Клавиатура уже изменилась.");return}
        let ids=selected.iter().map(|i|candidates[*i].0).collect::<Vec<_>>();
        let names=selected.iter().map(|i|format!("{} · ID {}",candidates[*i].1,candidates[*i].0)).collect::<Vec<_>>().join("\n");
        let fields=if users{
            [("Имя","request_name"),("Username","request_username"),("Фото","request_photo")]
        }else{[("Название","request_title"),("Username","request_username"),("Фото","request_photo")]};
        let fields=fields.into_iter().filter(|(_,key)|kind[*key]==true).map(|(name,_)|name).collect::<Vec<_>>().join(", ");
        let label=format!("Бот получит идентификаторы:\n{names}\nДополнительные запрошенные данные: {}",if fields.is_empty(){"нет"}else{&fields});
        let mut req=if users{
            json!({"@type":"shareUsersWithBot","shared_user_ids":ids})
        }else{json!({"@type":"shareChatWithBot","shared_chat_id":ids[0]})};
        req["source"]=json!({"@type":"keyboardButtonSourceMessage","chat_id":chat,"message_id":id});
        req["button_id"]=json!(number(&kind["id"]));req["only_check"]=json!(true);
        req["@extra"]=json!({"op":"bot_share_check","chat":chat,"id":id,"request":req.clone(),"label":label,
            "row":b.row,"col":b.col,"kind":b.kind});
        self.social_request(id,req);
    }
    unsafe fn social_web_app(&self,chat:i64,bot:i64,url:&str,inline:bool,id:i64,label:&str){
        if self.open_mini_link(url){return}
        let Some(origin) = crate::fix_data::mini_origin(url).filter(|_| bot>0 && data::safe_url(url)) else {
            self.alert("Недопустимый адрес мини-приложения.");
            return;
        };
        let epoch=self.account_ui.session_epoch();
        let topic=self.current_topic();
        let details=format!("ID бота · {bot}\nСайт · {origin}\n\nМини-приложение откроется в отдельном окне Hadal.");
        if !self.social_current(chat,0) || !self.approve("Открыть мини-приложение?",&details,"Открыть") ||
            self.account_ui.session_epoch()!=epoch || !self.social_current(chat,0) || self.current_topic()!=topic {return}
        let expected=if inline{"inlineKeyboardButtonTypeWebApp"}else{"keyboardButtonTypeWebApp"};
        let valid=if id==0{self.model.borrow().selected().is_some_and(|c|c.peer_user==bot)}else if inline{
            self.social_message(chat,id).is_some_and(|m|m.sender==bot&&data::buttons(&m.format["markup"],true).iter().flatten().any(|b|data::tag(&b.kind)==expected&&data::text(&b.kind["url"])==url&&b.label==label))
        }else{self.model.borrow().selected().is_some_and(|c|c.reply_keyboard_id==id&&c.reply_keyboard_sender==bot&&data::buttons(&c.reply_keyboard,false).iter().flatten().any(|b|data::tag(&b.kind)==expected&&data::text(&b.kind["url"])==url&&b.label==label))};
        if !valid{return}
        let params=json!({"@type":"webAppOpenParameters","theme":crate::miniapp::theme_parameters(),"application_name":"Hadal","mode":{"@type":"webAppOpenModeFullSize"}});
        let mut req=if inline{json!({"@type":"openWebApp","chat_id":chat,"bot_user_id":bot,"url":url,"parameters":params,"topic_id":null,"reply_to":null})}
            else{json!({"@type":"getWebAppUrl","bot_user_id":bot,"url":url,"parameters":params})};
        req["@extra"]=json!({"op":"bot_web_app","chat":chat,"id":id,"bot":bot,"label":label,"topic":self.current_topic()});
        if inline{self.bind_topic(&mut req);if let Some(reply)=self.ui.borrow().reply{self.bind_reply(&mut req,reply);}}
        self.social_request(id,req);
    }
    unsafe fn social_send_content(&self,chat:i64,content:Value,reply:Option<i64>,clear:bool)->bool{
        let q=json!({"@type":"sendMessage","chat_id":chat,"input_message_content":content,"options":{"@type":"messageSendOptions",
            "allow_paid_broadcast":false,"paid_message_star_count":0}});
        self.social_send(chat,q,reply,clear)
    }
    unsafe fn social_send(&self,chat:i64,mut q:Value,reply:Option<i64>,clear:bool)->bool{
        if !self.social_current(chat,0)||!self.model.borrow().can_write(){return false}
        if !self.send_mode_valid(){self.alert("Время запланированной отправки прошло.");return false}
        if !self.validate_reply_quote(){return false}
        let target=match self.composition_target(chat,reply){Ok(t)=>t,Err(e)=>{self.alert(&e);return false}};
        let mut book=self.book.borrow_mut();
        let recovery=q["input_message_content"]["text"]["text"].as_str().unwrap_or("");
        let seq=match book.allocate(chat,None,recovery){Ok(n)=>n,Err(e)=>{drop(book);self.alert(&e);return false}};
        book.set_topic(seq,self.current_topic());drop(book);
        q["@extra"]=json!({"op":"send","seq":seq,"chat":chat,"sticker":recovery.is_empty()});
        self.apply_send_mode(&mut q);
        self.bind_topic(&mut q);if let Some(id)=reply{self.bind_reply(&mut q,id);self.book.borrow_mut().reply(seq,id);}
        q["topic_id"]=target.clone();{let mut book=self.book.borrow_mut();if let Some(payload)=q.as_object_mut().and_then(|m|m.remove("_hadal_inline_recovery")){let mut fmt=self.ui.borrow().format.clone();fmt["_hadal_remote"]=payload;book.format(seq,fmt);}book.destination(seq,chat,self.current_topic(),&target);}
        if !self.send(q){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен.");return false}
        if reply.is_some(){self.ui.borrow_mut().reply=None;}
        if clear {
            self.ui.borrow_mut().reply=None;self.ui.borrow_mut().format=Value::Null;
            self.update_input(&accounts::wide(""));
        }
        self.refresh_ui();true
    }
    pub unsafe fn stop_poll(&self,chat:i64,id:i64,can_edit:bool){
        if !can_edit{return}
        let Some(msg)=self.social_message(chat,id)else{return};
        if !poll(&msg).is_some_and(|p|p["is_closed"]==false){return}
        if self.approve("Закрыть опрос?","Голосование завершится для всех участников.","Закрыть")&&self.social_current(chat,id){
            self.social_request(id,json!({"@type":"stopPoll","chat_id":chat,"message_id":id,"reply_markup":null,
                "@extra":{"op":"bot_poll_stop","chat":chat,"id":id}}));
        }
    }
    pub unsafe fn create_poll(&self,regular:bool,quiz_only:bool){
        let chat=self.model.borrow().current_id().unwrap_or_default();
        if !self.social_current(chat,0)||!self.model.borrow().can_poll(){self.alert("Создание опроса в этом чате недоступно.");return}
        let Some(question)=self.social_prompt("Новый опрос","Введите вопрос",false,300)else{return};
        let mut options=Vec::new();
        loop {
            let prompt=if options.len()>=2{"Введи следующий вариант или нажми «Отмена», чтобы закончить."}else{"Введи вариант ответа. Нужно не меньше двух."};
            let value=self.social_prompt("Вариант ответа",prompt,false,100);
            match value{Some(v) if !v.trim().is_empty()&& !options.contains(&v.trim().to_owned())=>options.push(v.trim().to_owned()),
                Some(_)=>{self.alert("Вариант пуст или повторяется.");continue},None if options.len()<2=>return,None=>break}
            if options.len()==10{break}
        }
        let menu=if quiz_only{vec![(3,"Викторина".into())]}else if regular{vec![(1,"Один ответ".into()),(2,"Несколько ответов".into())]}
            else{vec![(1,"Один ответ".into()),(2,"Несколько ответов".into()),(3,"Викторина".into())]};
        let mode=self.social_popup(&menu);if mode==0{return}
        let quiz=if mode==3{
            let choices=options.iter().enumerate().map(|(i,s)|(1000+i,format!("Верный ответ · {s}"))).collect::<Vec<_>>();
            let n=self.social_popup(&choices);if n<1000||n-1000>=options.len(){return}Some(n-1000)
        }else{None};
        let anonymous=match self.social_popup(&[(1,"Анонимный опрос".into()),(2,"Публичный опрос".into())]){1=>true,2=>false,_=>return};
        let Some(content)=data::poll_content(&question,&options,anonymous,mode==2,quiz)else{self.alert("Проверь вопрос и варианты.");return};
        let text=format!("{question}\n\n{}",options.join("\n"));
        if self.approve("Опубликовать опрос?",&text,"Отправить")&&self.social_current(chat,0)&&self.model.borrow().can_poll(){
            let reply=self.ui.borrow().reply;self.social_send_content(chat,content,reply,false);
        }
    }
    pub fn reply_keyboard_available(&self)->bool{
        let m=self.model.borrow();m.ready&&!m.bot&&!m.stream&&m.selected().is_some_and(|c|c.reply_keyboard_id>0)
    }
    pub unsafe fn reply_keyboard(&self){
        let (chat,id,markup)={
            let m=self.model.borrow();let Some(c)=m.selected()else{return};
            (m.current_id().unwrap_or_default(),c.reply_keyboard_id,c.reply_keyboard.clone())};
        if !self.social_current(chat,0)||id<=0{return}
        if markup.is_null(){
            let t=token();self.ui.borrow_mut().bot_social.reply_token=Some(t);
            if !self.send(json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"bot_keyboard","chat":chat,"id":id,"token":t}})){
                self.ui.borrow_mut().bot_social.reply_token=None;self.alert("Telegram недоступен.");
            }
        }else{self.show_reply_keyboard(chat,id,markup);}
    }
    unsafe fn show_reply_keyboard(&self,chat:i64,id:i64,markup:Value){
        if !self.social_current(chat,0){return}
        let rows=data::buttons(&markup,false);
        let list=rows.into_iter().flatten().filter(|b|!data::disabled(b)).collect::<Vec<_>>();
        let mut menu=list.iter().enumerate().map(|(i,b)|(1000+i,b.label.clone())).collect::<Vec<_>>();
        menu.push((BACK,"Закрыть клавиатуру".into()));
        let picked=self.social_popup(&menu);
        let Some(b)=picked.checked_sub(1000).and_then(|i|list.get(i))else{return};
        let current=self.model.borrow().selected().filter(|c|c.reply_keyboard_id==id).map(|c|c.reply_keyboard.clone());
        if !self.social_current(chat,0)||current.as_ref().and_then(|m|data::button(m,false,b.row,b.col)).as_ref()!=Some(b){self.alert("Клавиатура уже изменилась.");return}
        let sender=self.model.borrow().selected().map_or(0,|c|c.reply_keyboard_sender);
        let msg=Message{id,chat_id:chat,sender,date:0,format:json!({"markup":markup}),..Default::default()};
        self.social_button(chat,&msg,b,false);
    }
    pub unsafe fn social_composer_menu(&self){
        if !self.show_editor(){return}
        let mut menu=vec![(1,"Прикрепить файл".into()),(2,"Команды бота".into()),(3,"Inline-поиск (@бот)".into())];
        if self.reply_keyboard_available(){menu.push((4,"Клавиатура бота".into()));}
        if self.attachment_menu_available(){menu.push((8,"Mini Apps…".into()));}
        if self.model.borrow().can_poll(){menu.push((5,"Создать опрос".into()));}
        if self.model.borrow().can_sticker(){menu.push((6,"Игровой эмодзи…".into()));}
        if self.checklist_available(){menu.push((7,"Создать чеклист".into()));}
        match self.social_popup(&menu){1=>self.pick_file(),2=>self.bot_commands(false),3=>self.inline_search(),4=>self.reply_keyboard(),5=>self.create_poll(false,false),6=>self.dice_menu(),8=>self.attachment_menu_open(),7=>self.create_checklist(),_=>{}}
    }
    unsafe fn dice_menu(&self){
        let chat=self.model.borrow().current_id().unwrap_or_default();
        if !self.social_current(chat,0)||!self.model.borrow().can_sticker(){return}
        let choices=["🎲 Кубик","🎯 Дартс","🏀 Баскетбол","⚽ Футбол","🎳 Боулинг","🎰 Игровой автомат"];
        let menu=choices.iter().enumerate().map(|(i,s)|(5000+i,(*s).into())).collect::<Vec<_>>();
        let n=self.social_popup(&menu);
        let Some(s)=n.checked_sub(5000).and_then(|i|choices.get(i)).and_then(|s|s.split_once(' ').map(|(e,_)|e))else{return};
        if data::dice_emoji(s)&&self.social_current(chat,0)&&self.model.borrow().can_sticker(){
            let reply=self.ui.borrow().reply;self.social_send_content(chat,json!({"@type":"inputMessageDice","emoji":s,"clear_draft":false}),reply,false);
        }
    }
    pub unsafe fn bot_text_changed(&self){
        if self.updating.get()||self.busy.get(){return}
        if GetWindowTextLengthW(self.editor)==1&&{let m=self.model.borrow();m.selected().is_some_and(|c|m.bot_users.contains(&c.peer_user))}&&crate::editor_snapshot::read(self.editor).text=="/"{
            self.bot_commands(true);
        }else if self.ui.borrow().bot_social.inline.is_some(){
            let old=self.ui.borrow().bot_social.inline.as_ref().map(|v|v.draft.clone()).unwrap_or_default();
            if crate::editor_snapshot::read(self.editor).text!=old{let mut ui=self.ui.borrow_mut();ui.bot_social.inline=None;ui.bot_social.inline_pages=None;}
        }
    }
    pub unsafe fn bot_commands(&self,typed:bool){
        let (chat,peer)={
            let m=self.model.borrow();if m.bot||!m.ready||m.stream{return}
            (m.current_id().unwrap_or_default(),m.selected().map_or(0,|c|c.peer_user))};
        if peer<=0||!self.social_current(chat,0){if !typed{self.alert("Команды доступны в диалоге с ботом.");}return}
        if self.ui.borrow().bot_social.command_token.is_some(){return}
        let t=token();self.ui.borrow_mut().bot_social.command_token=Some(t);
        if !self.send(json!({"@type":"getUserFullInfo","user_id":peer,"@extra":{"op":"bot_commands","chat":chat,"peer":peer,"token":t,"typed":typed}})){
            self.ui.borrow_mut().bot_social.command_token=None;if !typed{self.alert("Telegram недоступен.");}
        }
    }
    pub unsafe fn own_bot_info(&self){
        if self.locked.get(){return}
        let me={let m=self.model.borrow();if !m.ready||!m.bot{return}m.me};
        if me<=0{return}
        let t=token();self.ui.borrow_mut().bot_social.own_info_token=Some(t);
        self.send(json!({"@type":"getUserFullInfo","user_id":me,"@extra":{"op":"bot_own_info","me":me,"token":t}}));
    }
    pub unsafe fn inline_input_ready(&self)->bool{
        self.show_editor()&&!self.model.borrow().bot&&data::inline_input(&get_text(self.editor)).is_some()
    }
    pub unsafe fn inline_search(&self){
        let current=get_text(self.editor);
        let draft=if data::inline_input(&current).is_some(){current.clone()}else{
            let Some(s)=self.social_prompt("Inline-бот","Введи @username запрос. Например, @gif кот",false,300)else{return};s};
        let Some((name,query))=data::inline_input(&draft)else{self.alert("Нужен формат @username запрос.");return};
        let chat=self.model.borrow().current_id().unwrap_or_default();
        if !self.social_current(chat,0)||!self.model.borrow().can_write()||self.model.borrow().bot{return}
        if self.ui.borrow().edit.is_some()||!self.ui.borrow().uploads.is_empty()||!self.ui.borrow().forward.is_empty(){self.alert("Заверши текущую отправку или редактирование.");return}
        if !self.approve("Поиск через inline-бота",&format!("@{name}\nЗапрос: {query}\nГеопозиция не передаётся."),"Найти"){return}
        if !self.social_current(chat,0){return}
        let t=token();let topic=self.current_topic();
        self.ui.borrow_mut().bot_social.inline_pages=None;self.ui.borrow_mut().bot_social.inline=Some(InlineSession{token:t,chat,topic,bot:0,bot_chat:0,name:name.clone(),query,draft:current});
        if !self.send(json!({"@type":"searchPublicChat","username":name,"@extra":{"op":"bot_inline_lookup","chat":chat,"token":t}})){
            self.ui.borrow_mut().bot_social.inline=None;self.alert("Telegram недоступен.");
        }
    }
    fn inline_current(&self,v:&InlineSession)->bool{
        self.social_current(v.chat,0)&&self.current_topic()==v.topic&&unsafe{get_text(self.editor)}==v.draft
            &&self.ui.borrow().bot_social.inline.as_ref().is_some_and(|s|s.token==v.token)
    }
    pub fn reactor_request(&self,chat:i64,id:i64,offset:&str)->bool{
        let t=token();self.ui.borrow_mut().bot_social.reactor_token=Some(t);
        let ok=self.send(json!({"@type":"getMessageAddedReactions","chat_id":chat,"message_id":id,"reaction_type":null,"offset":offset,"limit":50,
            "@extra":{"op":"bot_reactors","chat":chat,"id":id,"token":t}}));
        if !ok{self.ui.borrow_mut().bot_social.reactor_token=None;}ok
    }
    /// Overflow shows all aggregate counters rather than silently hiding
    /// reactions or presenting only the available-reaction picker.
    unsafe fn reaction_summary(&self,chat:i64,id:i64){
        let Some(msg)=self.social_message(chat,id)else{return};
        let observed=msg.reactions.clone();let bot=self.model.borrow().bot;
        let mut items=observed.iter().enumerate().map(|(i,(key,n,mine))|{
            let label=if let Some(custom)=crate::social::custom_id(key).filter(|id|!self.reaction_custom_known(*id)){format!("Эмодзи #{custom}")}else{self.reaction_label(key)};
            (40000+i,format!("{}{} · {n}",if *mine{"✓ "}else{""},label))
        }).collect::<Vec<_>>();
        if msg.format["reactors"]==true&&!msg.restricted{items.push((39998,"Кто отреагировал…".into()));}
        if !bot&&!msg.pending&&!msg.failed&&!msg.restricted{items.push((39999,"Добавить реакцию…".into()));}
        if items.is_empty(){return}
        let pick=self.social_popup(&items);if !self.social_current(chat,id){return}
        match pick{39998=>{if self.social_message(chat,id).is_some_and(|m|m.format["reactors"]==true&&!m.restricted){if !self.reactor_request(chat,id,""){self.alert("Telegram недоступен.");}}},39999 if !bot=>self.reaction_picker(chat,id,vec![],false),_=>{if !bot{if let Some((key,_,_))=pick.checked_sub(40000).and_then(|i|observed.get(i)){if self.social_message(chat,id).is_some_and(|m|m.reactions.iter().any(|(s,_,_)|s==key)){self.react_choice(chat,id,key);}}}}}
    }
    pub unsafe fn reaction_picker(&self,chat:i64,id:i64,available:Vec<String>,custom:bool){
        if !self.social_current(chat,id){return}
        if available.is_empty()&&!custom{
            let t=token();self.ui.borrow_mut().bot_social.reaction_token=Some(t);
            let mut r=crate::social::available(chat,id);r["@extra"]=json!({"op":"bot_reaction_picker","chat":chat,"id":id,"token":t});
            if !self.send(r){self.ui.borrow_mut().bot_social.reaction_token=None;self.alert("Telegram недоступен.");}
            return
        }
        let unknown=available.iter().filter_map(|s|crate::social::custom_id(s)).filter(|id|!self.reaction_custom_known(*id))
            .take(100).map(|id|id.to_string()).collect::<Vec<_>>();
        if !unknown.is_empty(){
            let t=token();self.ui.borrow_mut().bot_social.reaction_token=Some(t);
            if self.send(json!({"@type":"getCustomEmojiStickers","custom_emoji_ids":unknown,
                "@extra":{"op":"bot_reaction_labels","chat":chat,"id":id,"token":t,"allowed":available,"custom":custom}})){return}
            self.ui.borrow_mut().bot_social.reaction_token=None;
        }
        self.reaction_picker_ready(chat,id,available,custom);
    }
    unsafe fn reaction_picker_ready(&self,chat:i64,id:i64,available:Vec<String>,custom:bool){
        if !self.social_current(chat,id){return}
        let mut items=available.iter().enumerate().map(|(i,e)|{
            let label=if let Some(id)=crate::social::custom_id(e).filter(|id|!self.reaction_custom_known(*id)){format!("Эмодзи #{id}")}else{self.reaction_label(e)};
            (5000+i,format!("Реакция · {label}"))
        }).collect::<Vec<_>>();
        if custom{items.push((SEARCH,"Пользовательские эмодзи…".into()));}
        if self.ui.borrow().bot_social.paid_available{items.push((9004,"Платная реакция · Stars…".into()));}
        if items.is_empty(){self.alert("Нет разрешённых реакций.");return}
        let pick=self.social_popup(&items);
        if pick==9004{self.paid_reaction(chat,id);return}
        if pick==SEARCH&&custom&&self.social_current(chat,id){
            self.picker_close();
            self.ui.borrow_mut().bot_social.reaction_target=Some((chat,id,available,custom));
            self.picker_toggle();return
        }
        if let Some(s)=pick.checked_sub(5000).and_then(|i|available.get(i)){
            self.react_choice(chat,id,s);
        }
    }
    pub unsafe fn paid_reaction(&self,chat:i64,id:i64){
        if !self.social_current(chat,id)||self.model.borrow().bot{return}
        if self.ui.borrow().bot_social.paid_token.is_some(){return}
        let t=token();self.ui.borrow_mut().bot_social.paid_token=Some(t);
        let mut r=crate::social::available(chat,id);r["@extra"]=json!({"op":"bot_paid_available","chat":chat,"id":id,"token":t});
        if !self.send(r){self.ui.borrow_mut().bot_social.paid_token=None;self.alert("Telegram недоступен.");}
    }
    pub unsafe fn reaction_target_choice(&self,emoji:&str,custom:Option<i64>)->bool{
        let target=self.ui.borrow().bot_social.reaction_target.clone();
        let Some((chat,id,allowed,allow_custom))=target else{return false};
        let key=custom.map_or_else(||emoji.to_owned(),|id|format!("custom:{id}"));
        let mine=self.social_message(chat,id).is_some_and(|m|m.reactions.iter().any(|(s,_,mine)|*mine&&*s==key));
        if !mine&&!allowed.contains(&key)&&!(custom.is_some()&&allow_custom){
            self.alert("Telegram не разрешает эту реакцию на выбранном сообщении.");return true
        }
        self.react_choice(chat,id,&key);self.picker_close();true
    }
    pub unsafe fn react_choice(&self,chat:i64,id:i64,key:&str){
        let Some(msg)=self.social_message(chat,id)else{return};
        if key==crate::social::PAID_KEY{if let Some((_,count,_))=msg.reactions.iter().find(|(k,_,_)|k==key){self.alert(&format!("Платные реакции: {count} ⭐. Для отправки Stars используй отдельное подтверждаемое действие."));}return;}
        let remove=msg.reactions.iter().any(|(e,_,mine)|e==key&&*mine);
        if !self.send(crate::social::react(chat,id,key,remove)){self.alert("Telegram недоступен.");}
    }
    pub unsafe fn social_key(&self,key:u16,_focus:HWND)->bool{
        if key==VK_ESCAPE && self.ui.borrow().bot_social.inline.is_some(){self.ui.borrow_mut().bot_social.inline=None;return true}
        false
    }
}
impl App {
    /// Consume only our own correlated Telegram responses. Stale chat/topic,
    /// draft, menu and message IDs never cause a send or open.
    pub unsafe fn bot_social_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=data::text(&ex["op"]);
        let t=ex["token"].as_u64().unwrap_or_default();
        let chat=number(&ex["chat"]);let id=number(&ex["id"]);
        let error=v["@type"]=="error";
        if data::tag(v)=="updateAttachmentMenuBots"{
            let mut m=self.model.borrow_mut();if !m.bot{m.attachment_bots=v["bots"].as_array().into_iter().flatten().filter(|b|data::tag(b)=="attachmentMenuBot"&&number(&b["bot_user_id"])>0).take(100).cloned().collect();}return true
        }
        if op=="mini_menu_remove"{if !self.locked.get()&&self.model.borrow().me==number(&ex["me"]){if data::tag(v)=="ok"{self.model.borrow_mut().attachment_bots.retain(|b|number(&b["bot_user_id"])!=number(&ex["bot"]));}else{self.alert("Telegram не удалил приложение.");}}return true}
        if self.mini_link_response(v,ex)||self.mini_return_event(v,ex){return true}
        if op=="bot_inline_append"{
            let (state,pages)={let ui=self.ui.borrow();(ui.bot_social.inline.clone(),ui.bot_social.inline_pages.clone())};
            if let (Some(state),Some(pages))=(state,pages){if state.token==ex["session"].as_u64().unwrap_or_default()&&state.chat==chat&&self.inline_current(&state){pages.borrow_mut().complete(t,(!error).then_some(v));}}
            return true
        }
        if data::tag(v)=="updateWebAppMessageSent"{self.miniapp_message_sent(number(&v["web_app_launch_id"]));return true}
        if op=="miniapp_data"||op=="inline_start_done"{if error&&self.social_current(chat,0){self.alert(if op=="miniapp_data"{"Telegram отклонил данные Mini App."}else{"Не удалось запустить бота."});}if op=="miniapp_data"||error{return true}}
        match op{
            "bot_callback"|"bot_login_info"|"bot_login_url"|"bot_web_app"|"bot_poll_vote"|"bot_poll_stop"|"bot_animated"|"bot_contact"|"bot_share_check"|"bot_share_done"=> {
                let fresh=self.ui.borrow_mut().bot_social.finish(id,t);
                if !fresh||(op=="bot_web_app"&&(number(&ex["topic"])as i32!=self.current_topic()||self.busy.get()))||(!self.social_current(chat,if id==0{0}else{id}) && !(matches!(op,"bot_web_app"|"bot_contact"|"bot_share_check"|"bot_share_done")&&id>0&&self.model.borrow().selected().is_some_and(|c|c.reply_keyboard_id==id)&&self.social_current(chat,0))){
                    if op=="bot_web_app"&&data::tag(v)=="webAppInfo"{let launch=number(&v["launch_id"]);if launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}}
                    return true
                }
                if error{
                    if op=="bot_animated" && v["code"]==404{return true}
                    if !self.busy.get(){self.alert(match op{
                    "bot_callback"=>"Бот не ответил или отклонил действие.",
                    "bot_login_info"|"bot_login_url"=>"Telegram не разрешил вход по этой кнопке.",
                    "bot_web_app"=>"Веб-приложение недоступно.",
                    "bot_animated"=>"Отдельная анимация недоступна.",
                    "bot_contact"=>"Не удалось получить контакт аккаунта.",
                    "bot_share_check"|"bot_share_done"=>"Telegram не разрешил передать выбранные сведения.",
                    _=>"Telegram отклонил действие с опросом."});}return true}
                match op{
                    "bot_callback"=>{
                        let s=data::bounded(data::text(&v["text"]),4096);
                        if !s.is_empty()&&!self.busy.get(){self.alert(&s)}
                        let url=data::text(&v["url"]);
                        if !url.is_empty()&&!self.busy.get(){self.social_url(chat,url,"Бот предложил открыть ссылку");}
                    }
                    "bot_login_info"=>{
                        if data::tag(v)=="loginUrlInfoOpen"{
                            self.social_url(chat,data::text(&v["url"]),"Открыть ссылку Telegram?");
                        }else if data::tag(v)=="loginUrlInfoRequestConfirmation"{
                            let domain=data::text(&v["domain"]);
                            if !domain.is_empty()&&self.approve("Войти через Telegram?", &format!("Сайт: {domain}\nTelegram передаст данные авторизации. Право отправлять сообщения от этого бота не запрашивается."),"Разрешить вход")&&self.social_current(chat,id){
                                let button=number(&ex["button_id"]);
                                self.social_request(id,json!({"@type":"getLoginUrl","chat_id":chat,"message_id":id,"button_id":button,
                                    "allow_write_access":false,"@extra":{"op":"bot_login_url","chat":chat,"id":id}}));
                            }
                        }
                    }
                    "bot_web_app"=>{
                        let launch=number(&v["launch_id"]);
                        if !data::web_app_url(v).is_some_and(|url|self.miniapp_open(url,chat,launch,number(&ex["bot"]),data::text(&ex["label"]),number(&ex["bot"])>0)){
                            if launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}
                            self.alert("Не удалось открыть встроенное Mini App.");
                        }
                    }
                    "bot_login_url"=>{
                        // Returned URL can contain a signed Telegram init
                        // payload. Don't display/copy/log secrets in the UI.
                        let url=data::text(&v["url"]);
                        if data::tag(v)=="httpUrl"&&data::safe_url(url)&&url.starts_with("https://") {
                            let host=url[8..].split(['/','?','#']).next().unwrap_or("");
                            if self.approve("Открыть защищённую ссылку?",host,"Открыть")&&self.social_current(chat,0){
                                let opened=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(url).as_ptr(),null(),null(),SW_SHOWNORMAL);
                                if opened as isize<=32{self.alert("Не удалось открыть приложение.");}
                            }
                        }else{self.alert("Telegram вернул недопустимую ссылку.");}
                        if data::tag(v)=="webAppInfo" && number(&v["launch_id"])!=0{
                            // Unexpected launch response is not an ordinary login URL.
                            // Release it without opening a browser.
                            self.send(json!({"@type":"closeWebApp","web_app_launch_id":number(&v["launch_id"]).to_string()}));
                        }
                    }
                    "bot_contact"=>{
                        let user=number(&v["id"]);
                        let phone=data::text(&v["phone_number"]);
                        let first=data::text(&v["first_name"]);let last=data::text(&v["last_name"]);
                        if user<=0||user!=self.model.borrow().me||phone.is_empty() {
                            self.alert("Telegram не предоставил номер аккаунта.");return true
                        }
                        let fresh=||self.social_current(chat,0)&&self.model.borrow().selected().is_some_and(|c|c.reply_keyboard_id==id&&
                            data::button(&c.reply_keyboard,false,number(&ex["row"]) as usize,number(&ex["col"]) as usize).is_some_and(|b|b.label==ex["label"].as_str().unwrap_or_default()&&data::tag(&b.kind)=="keyboardButtonTypeRequestPhoneNumber"));
                        if fresh()&&self.approve("Передать свой контакт боту?",&format!("{} {}\nТелефон: {}",first,last,phone),"Передать")&&fresh(){
                            self.social_send_content(chat,json!({"@type":"inputMessageContact","contact":{"@type":"contact",
                                "phone_number":phone,"first_name":first,"last_name":last,"vcard":"","user_id":user}}),None,false);
                        }
                    }
                    "bot_share_check"=>{
                        let title=data::text(&ex["label"]);
                        if self.approve("Передать сведения боту?",title,"Передать")&&self.social_current(chat,0){
                            let mut q=ex["request"].clone();
                            if q.is_object()&&self.model.borrow().selected().is_some_and(|c|c.reply_keyboard_id==id&&data::button(&c.reply_keyboard,false,number(&ex["row"]) as usize,number(&ex["col"]) as usize).is_some_and(|b|b.kind==ex["kind"])){
                                q["only_check"]=json!(false);q["@extra"]=json!({"op":"bot_share_done","chat":chat,"id":id});
                                self.social_request(id,q);
                            }
                        }
                    }
                    "bot_share_done"=>self.alert("Telegram подтвердил передачу выбранных сведений."),
                    "bot_poll_vote"|"bot_poll_stop"=>{
                        self.ui.borrow_mut().bot_social.poll_draft.remove(&id);
                        // Request the actual final message rather than inventing
                        // counts/percentages if the update is delayed.
                        self.send(json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":{"op":"bot_poll_refresh","chat":chat,"id":id}}));
                    }
                    "bot_animated"=>{
                        if self.preferences.get().effective_motion() && self.active.get() {
                            if let Some(msg)=self.social_message(chat,id){
                                if !msg.protected&&self.model.borrow().selected().is_some_and(|c|!c.private)
                                    &&matches!(v["format"]["@type"].as_str(),Some("stickerFormatTgs"|"stickerFormatWebm")){
                                    if let Some(file)=crate::media::File::parse(&v["sticker"]){
                                        self.ui.borrow_mut().bot_social.effect=Some(Effect{message:id,file,webm:v["format"]["@type"]=="stickerFormatWebm",clock:PlayClock::new()});
                                        self.redraw();return true
                                    }
                                }
                                // No server-provided animation: do not fake an effect or open video.
                            }
                        }
                    }
                    _=>{}
                }
                return true
            }
            "bot_poll_refresh"=>{
                if !error&&data::tag(v)=="message"&&number(&v["chat_id"])==chat&&number(&v["id"])==id&&self.social_current(chat,id){
                    self.model.borrow_mut().handle(v);
                }
                return true
            }
            "bot_keyboard"=>{
                if self.ui.borrow().bot_social.reply_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.reply_token=None;
                if !self.social_current(chat,0){return true}
                if error||number(&v["id"])!=id||number(&v["chat_id"])!=chat||data::tag(&v["reply_markup"])!="replyMarkupShowKeyboard"{
                    self.alert("Клавиатура бота недоступна.");return true
                }
                let markup=v["reply_markup"].clone();
                {
                    let mut m=self.model.borrow_mut();let i=m.active;let c=&mut m.chats[i];
                    if c.reply_keyboard_id!=id{return true}
                    c.reply_keyboard=markup.clone();c.reply_keyboard_sender=number(&v["sender_id"]["user_id"]);
                }
                if !self.busy.get(){self.show_reply_keyboard(chat,id,markup);}
                return true
            }
            "bot_commands"=>{
                if self.ui.borrow().bot_social.command_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.command_token=None;
                if !self.social_current(chat,0)||self.busy.get()||ex["typed"]==true&&get_text(self.editor)!="/"{return true}
                let peer=number(&ex["peer"]);
                if self.model.borrow().selected().is_none_or(|c|c.peer_user!=peer){return true}
                let info=&v["bot_info"];
                let commands=data::commands(info);
                let mut menu=commands.iter().enumerate().map(|(i,(cmd,desc))|(1000+i,format!("/{cmd} · {desc}"))).collect::<Vec<_>>();
                let url=data::text(&info["menu_button"]["url"]);
                if url.starts_with("https://"){menu.push((SEARCH,format!("Меню · {}",data::text(&info["menu_button"]["text"]))));}
                if menu.is_empty(){if ex["typed"]!=true{self.alert("Бот не предоставил меню команд.");}return true}
                let draft=get_text(self.editor);
                let choice=self.social_popup(&menu);
                if self.social_current(chat,0)&&get_text(self.editor)==draft{
                    if choice==SEARCH{self.social_web_app(chat,peer,url,true,0,"");}
                    else if let Some((cmd,_))=choice.checked_sub(1000).and_then(|i|commands.get(i)){
                        // Replace only the slash command prefix; preserve an
                        // existing argument string. No command autoexecutes.
                        let arguments=if draft.starts_with('/') {draft.split_once(char::is_whitespace).map(|(_,a)|a).unwrap_or("")}else{draft.as_str()};
                        self.ui.borrow_mut().format=Value::Null;
                        self.update_input(&accounts::wide(&format!("/{cmd} {arguments}")));
                        SetFocus(self.editor);
                    }
                }
                return true
            }
            "bot_own_info"=>{
                if self.locked.get()||self.ui.borrow().bot_social.own_info_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.own_info_token=None;
                let me=number(&ex["me"]);if self.model.borrow().me!=me||!self.model.borrow().bot{return true}
                if error{self.alert("Не удалось получить данные бота.");return true}
                let info=&v["bot_info"];
                let cmds=data::commands(info).iter().map(|(c,d)|format!("/{c} — {d}")).collect::<Vec<_>>().join("\n");
                let s=format!("Бот · ID {me}\n\n{}\n{}\n\nКоманды:\n{}",data::bounded(data::text(&info["short_description"]),512),
                    data::bounded(data::text(&info["description"]),1024),if cmds.is_empty(){"Нет опубликованных команд"}else{&cmds});
                self.alert(&s);return true
            }
            "bot_switch"=>{
                if !self.social_current(chat,id)||error||number(&v["id"])!=number(&ex["bot"]){return true}
                let name=v["usernames"]["active_usernames"].as_array().and_then(|a|a.first()).and_then(Value::as_str);
                if let Some(name)=name.filter(|_|v["type"]["is_inline"]==true) {
                    let draft=format!("@{name} {}",data::text(&ex["query"]));
                    if ex["target"]["@type"]=="targetChatChosen"{
                        let types=&ex["target"]["types"];
                        let candidates={
                            let m=self.model.borrow();
                            m.order.iter().copied().filter_map(|i|{
                                let c=m.chats.get(i)?;let d=c.real.as_ref()?;
                                if !m.may_send(i){return None}
                                let allowed=match d.kind.as_str(){
                                    "group"=>types["allow_group_chats"]==true,
                                    "channel"=>types["allow_channel_chats"]==true,
                                    "private"|"saved"=>if m.bot_users.contains(&c.peer_user){types["allow_bot_chats"]==true}else{types["allow_user_chats"]==true},
                                    _=>false
                                };
                                allowed.then(||(d.id,d.title.clone()))
                            }).take(500).collect::<Vec<_>>()
                        };
                        let items=candidates.iter().enumerate().map(|(i,(_,name))|(5000+i,name.clone())).collect::<Vec<_>>();
                        if let Some((target,title))=self.social_popup(&items).checked_sub(5000).and_then(|i|candidates.get(i)){
                            if self.social_current(chat,id)&&self.approve("Вставить запрос в этот чат?",&format!("{title}\n{draft}"),"Выбрать"){
                                let idx=self.model.borrow().ids.get(target).copied();
                                if let Some(idx)=idx{self.select(idx);}
                            }else{return true}
                        }else{return true}
                    }
                    if self.model.borrow().can_write() && (get_text(self.editor).is_empty()||self.approve("Заменить черновик?", &draft,"Вставить")) {
                        self.update_input(&accounts::wide(&draft));self.inline_search();
                    }
                }
                return true
            }
            "bot_inline_lookup"|"bot_inline_user"|"bot_inline_results"=>{
                let Some(mut state)=self.ui.borrow().bot_social.inline.clone().filter(|s|s.token==t)else{return true};
                if !self.inline_current(&state){return true}
                if error{
                    self.ui.borrow_mut().bot_social.inline=None;self.alert("Inline-бот недоступен или запрос отклонён.");return true
                }
                if op=="bot_inline_lookup"{
                    let bot=number(&v["type"]["user_id"]);
                    if data::tag(v)!="chat"||v["type"]["@type"]!="chatTypePrivate"||bot<=0{
                        self.ui.borrow_mut().bot_social.inline=None;self.alert("Этот адрес не является inline-ботом.");return true
                    }
                    let expected={let ui=self.ui.borrow();number(&ui.format["_hadal_inline_expected_bot"])};if expected>0&&expected!=bot{self.ui.borrow_mut().bot_social.inline=None;self.alert("Адрес inline-бота теперь принадлежит другому пользователю. Запрос не отправлен.");return true}
                    state.bot=bot;state.bot_chat=number(&v["id"]);if state.bot_chat==0{return true}self.model.borrow_mut().chat_update(v);self.ui.borrow_mut().bot_social.inline=Some(state.clone());
                    if !self.send(json!({"@type":"getUser","user_id":bot,"@extra":{"op":"bot_inline_user","chat":chat,"token":t}})){
                        self.ui.borrow_mut().bot_social.inline=None;self.alert("Telegram недоступен.");
                    }
                }else if op=="bot_inline_user"{
                    if data::tag(v)!="user"||number(&v["id"])!=state.bot||v["type"]["@type"]!="userTypeBot"||v["type"]["is_inline"]!=true||!data::text(&v["restriction_info"]["restriction_reason"]).is_empty(){
                        self.ui.borrow_mut().bot_social.inline=None;self.alert("Пользователь не поддерживает inline-запросы.");return true
                    }
                    if !self.send(data::inline_request(state.bot,chat,&state.query,"",t)){
                        self.ui.borrow_mut().bot_social.inline=None;self.alert("Telegram недоступен.");
                    }
                }else{
                    let Some(pages)=data::InlinePages::first(v)else{self.ui.borrow_mut().bot_social.inline=None;return true};
                    if pages.items.is_empty()&&pages.header.is_none()&&pages.next.is_none(){self.ui.borrow_mut().bot_social.inline=None;self.alert("Inline-бот не вернул результатов.");return true}
                    if self.busy.get(){self.ui.borrow_mut().bot_social.inline=None;return true}
                    let pages=std::rc::Rc::new(RefCell::new(pages));self.ui.borrow_mut().bot_social.inline_pages=Some(pages.clone());
                    self.busy.set(true);let choice=inline_grid::show(self,&state,pages.clone());self.busy.set(self.locked.get());
                    if !self.inline_current(&state){return true}
                    self.ui.borrow_mut().bot_social.inline_pages=None;
                    let header=pages.borrow().header.clone();
                    if choice==INLINE_HEADER{
                        match header{
                            Some(data::InlineHeader::Start{label,parameter})=>{
                                if self.approve("Открыть личный чат и запустить бота?",&format!("@{} · {label}\nБоту будет отправлена команда /start с параметром из результата.",state.name),"Запустить")&&self.inline_current(&state){
                                    let idx=self.model.borrow().ids.get(&state.bot_chat).copied();
                                    if let Some(idx)=idx{self.select(idx);if self.model.borrow().current_id()==Some(state.bot_chat){
                                        if !self.send(json!({"@type":"sendBotStartMessage","bot_user_id":state.bot,"chat_id":state.bot_chat,"parameter":parameter,"@extra":{"op":"inline_start_done","chat":state.bot_chat}})){self.alert("Не удалось отправить /start.");}
                                    }}else{self.alert("Личный чат бота недоступен.");}
                                }
                            },
                            Some(data::InlineHeader::WebApp{label,url})=>{
                                // Inline header apps use getWebAppUrl, never sendWebAppData
                                // which belongs exclusively to keyboard-button launches.
                                if self.approve("Открыть Mini App?",&format!("@{} · {label}\n{}",state.name,url),"Открыть")&&self.inline_current(&state){
                                    let params=json!({"@type":"webAppOpenParameters","theme":crate::miniapp::theme_parameters(),"application_name":"Hadal","mode":{"@type":"webAppOpenModeFullSize"}});
                                    self.social_request(0,json!({"@type":"getWebAppUrl","bot_user_id":state.bot,"url":url,"parameters":params,
                                        "@extra":{"op":"bot_web_app","chat":chat,"id":0,"bot":state.bot,"label":"","topic":state.topic,"inline_return":true}}));
                                }
                            },_=>{}
                        }
                        self.ui.borrow_mut().bot_social.inline=None;
                    }else{
                        self.ui.borrow_mut().bot_social.inline=None;
                        let selected=choice.checked_sub(5000).and_then(|i|pages.borrow().items.get(i).cloned());
                        if let Some(item)=selected{
                            let label=&item.label;let url=item.url.as_str();
                            let description=format!("@{}\n{label}{}",state.name,if url.is_empty(){String::new()}else{format!("\n{url}")});
                            if self.approve("Отправить результат?", &description,"Отправить")
                                &&self.social_current(chat,0)&&self.current_topic()==state.topic&&get_text(self.editor)==state.draft{
                                if let Some(mut req)=data::inline_send(chat,item.query,&item.id){
                                    req["_hadal_inline_recovery"]=json!({"kind":"inline","bot":state.bot,"name":state.name,"query":state.query,"query_id":req["query_id"],"result":req["result_id"]});
                                    let reply=self.ui.borrow().reply;let clear=data::inline_input(&state.draft).is_some();
                                    self.social_send(chat,req,reply,clear);
                                }
                            }
                        }
                    }
                }
                return true
            }
            "bot_paid_available"|"bot_paid_max"|"bot_paid_clear"|"bot_paid_add"|"bot_paid_commit"|"bot_paid_cancel"=>{
                let matching=self.ui.borrow().bot_social.paid_token==Some(t);
                if !matching{
                    // If navigation cancelled the UI after the local pending
                    // Stars were queued, drop those pending reactions. Never
                    // commit from a stale menu/response.
                    if op=="bot_paid_add"&&!error{
                        self.send(json!({"@type":"removePendingPaidMessageReactions","chat_id":chat,"message_id":id}));
                    }
                    return true
                }
                if !self.social_current(chat,id)||self.busy.get(){
                    self.ui.borrow_mut().bot_social.paid_token=None;
                    if op=="bot_paid_add"&&!error{self.send(json!({"@type":"removePendingPaidMessageReactions","chat_id":chat,"message_id":id}));}
                    return true
                }
                if error{
                    self.ui.borrow_mut().bot_social.paid_token=None;
                    if op=="bot_paid_commit" {
                        // A transport failure can leave status unknown;
                        // never automatically retry spending.
                        self.alert("Статус списания Stars неизвестен. Проверь историю Telegram; повтор автоматически не выполняется.");
                    }else{self.alert("Telegram отклонил операцию со Stars. Автоматической покупки нет.");}
                    return true
                }
                let req=match op{
                    "bot_paid_available"=>{
                        if !crate::social::paid_available(v){self.ui.borrow_mut().bot_social.paid_token=None;self.alert("Платные реакции недоступны.");return true}
                        json!({"@type":"getOption","name":"paid_reaction_star_count_max","@extra":{"op":"bot_paid_max","chat":chat,"id":id,"token":t}})
                    }
                    "bot_paid_max"=>{
                        let max=number(&v["value"]);
                        if max<=0{self.ui.borrow_mut().bot_social.paid_token=None;self.alert("Telegram не предоставил лимит Stars.");return true}
                        let Some(answer)=self.social_prompt("Платная реакция",&format!("Сколько уже имеющихся Telegram Stars потратить? От 1 до {max}. Новые Stars никогда автоматически не покупаются."),false,12)else{
                            self.ui.borrow_mut().bot_social.paid_token=None;return true};
                        let amount=answer.trim().parse::<i64>().ok().filter(|n|(1..=max).contains(n));
                        let Some(amount)=amount else{self.ui.borrow_mut().bot_social.paid_token=None;self.alert("Недопустимое количество Stars.");return true};
                        if !self.approve("Подготовить платную реакцию?", &format!("Списать ровно {amount} Stars после окончательного подтверждения? Сначала будут отменены прежние неотправленные платные реакции на это сообщение."),"Подготовить")||!self.social_current(chat,id){
                            self.ui.borrow_mut().bot_social.paid_token=None;return true
                        }
                        json!({"@type":"removePendingPaidMessageReactions","chat_id":chat,"message_id":id,
                            "@extra":{"op":"bot_paid_clear","chat":chat,"id":id,"token":t,"amount":amount}})
                    }
                    "bot_paid_clear"=>json!({"@type":"addPendingPaidMessageReaction","chat_id":chat,"message_id":id,
                        "star_count":number(&ex["amount"]),"type":null,
                        "@extra":{"op":"bot_paid_add","chat":chat,"id":id,"token":t,"amount":ex["amount"]}}),
                    "bot_paid_add"=>{
                        let amount=number(&ex["amount"]);
                        let yes=self.approve("Подтверди списание Stars",&format!("Потратить {amount} Telegram Stars на это сообщение?"),"Отправить платную реакцию")&&self.social_current(chat,id);
                        json!({"@type":if yes{"commitPendingPaidMessageReactions"}else{"removePendingPaidMessageReactions"},"chat_id":chat,"message_id":id,
                            "@extra":{"op":if yes{"bot_paid_commit"}else{"bot_paid_cancel"},"chat":chat,"id":id,"token":t}})
                    }
                    "bot_paid_commit"|"bot_paid_cancel"=>{
                        self.ui.borrow_mut().bot_social.paid_token=None;
                        self.alert(if op=="bot_paid_commit"{"Telegram подтвердил платную реакцию."}else{"Платная реакция отменена."});
                        return true
                    }
                    _=>return true
                };
                if !self.send(req){
                    self.ui.borrow_mut().bot_social.paid_token=None;
                    if op=="bot_paid_add"{self.send(json!({"@type":"removePendingPaidMessageReactions","chat_id":chat,"message_id":id}));}
                    self.alert("Telegram недоступен. Списание не повторяется автоматически.");
                }
                return true
            }
            "bot_reaction_labels"=>{
                if self.ui.borrow().bot_social.reaction_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.reaction_token=None;
                if !self.social_current(chat,id)||self.busy.get(){return true}
                if !error{self.cache_reaction_customs(v);}
                let available=ex["allowed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).take(512).collect::<Vec<_>>();
                self.reaction_picker_ready(chat,id,available,ex["custom"]==true);
                return true
            }
            "bot_reaction_picker"=>{
                if self.ui.borrow().bot_social.reaction_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.reaction_token=None;
                if !self.social_current(chat,id)||self.busy.get(){return true}
                let custom=v["allow_custom_emoji"]==true&&self.premium_reactions();
                let paid=crate::social::paid_available(v);
                self.ui.borrow_mut().bot_social.paid_available=paid;
                let mut available=crate::social::all_candidates(v,self.premium_reactions());
                if let Some(msg)=self.social_message(chat,id){
                    for (key,_,mine) in msg.reactions{
                        if mine&&key!=crate::social::PAID_KEY&&!available.contains(&key){available.insert(0,key);}
                    }
                }
                if error||available.is_empty()&&!custom&&!paid {self.alert("Нет разрешённых реакций.");return true}
                if available.is_empty()&&!custom&&paid{
                    if self.social_popup(&[(9004,"Платная реакция · Stars…".into())])==9004{self.paid_reaction(chat,id);}
                }else{self.reaction_picker(chat,id,available,custom);}
                return true
            }
            "bot_reactors"=>{
                if self.ui.borrow().bot_social.reactor_token!=Some(t){return true}
                self.ui.borrow_mut().bot_social.reactor_token=None;
                if !self.social_current(chat,id)||self.busy.get(){return true}
                if error{self.alert("Telegram не предоставил список участников.");return true}
                let mut lines=Vec::new();
                {
                    let m=self.model.borrow();
                    for r in v["reactions"].as_array().into_iter().flatten().take(50){
                        let name=if r["sender_id"]["@type"]=="messageSenderUser"{
                            let user=number(&r["sender_id"]["user_id"]);
                            m.users.get(&user).cloned().unwrap_or_else(||format!("Пользователь {user}"))
                        }else{let cid=number(&r["sender_id"]["chat_id"]);m.ids.get(&cid).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||"Канал".into())};
                        let emoji=match r["type"]["@type"].as_str(){
                            Some("reactionTypeCustomEmoji")=>self.reaction_label(&format!("custom:{}",number(&r["type"]["custom_emoji_id"]))),
                            Some("reactionTypeEmoji")=>data::text(&r["type"]["emoji"]).to_owned(),_=>"Реакция".into()};
                        lines.push(format!("{emoji} · {name}"));
                    }
                }
                let desc=format!("Всего: {}\n\n{}",number(&v["total_count"]),lines.join("\n"));
                if !data::text(&v["next_offset"]).is_empty(){
                    if self.approve("Кто отреагировал",&desc,"Далее")&&self.social_current(chat,id){
                        self.reactor_request(chat,id,data::text(&v["next_offset"]));
                    }
                }else{self.alert(&desc);}
                return true
            }
            "bot_open_user"=>{
                if !error&&data::tag(v)=="chat"&&self.social_current(chat,id){
                    let target=number(&v["id"]);let idx={
                        let mut m=self.model.borrow_mut();m.chat_update(v);m.ids.get(&target).copied()};
                    if let Some(idx)=idx{self.select(idx);}
                }return true
            }
            _=>{}
        }
        false
    }
    pub unsafe fn animated_click(&self,msg:&Message)->bool{
        if msg.format["animated_emoji_kind"].is_null()&&msg.attachment.as_ref().is_none_or(|a|a.kind!="animated_emoji"){return false}
        if crate::visual_system::motion_enabled(self.preferences.get().effective_motion())&&!msg.protected&&self.social_current(msg.chat_id,msg.id){
            self.animated_sound(msg);
            self.social_request(msg.id,json!({"@type":"clickAnimatedEmojiMessage","chat_id":msg.chat_id,"message_id":msg.id,
                "@extra":{"op":"bot_animated","chat":msg.chat_id,"id":msg.id}}));
        }
        true
    }
}
