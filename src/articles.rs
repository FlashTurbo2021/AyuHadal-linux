//! Telegram link previews and Instant View: only TDLib-provided data, no HTML,
//! browser engine or script execution. Images reuse the bounded thumbnail cache.
//! Direct external media is transferred only after explicit user permission;
//! rendering stays in the native media viewer, not a WebView.
use super::*;
use crate::dialogs::Message;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

pub const CARD_H: i32 = 126;
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

mod data;
#[path="articles/direct_fetch.rs"] mod direct_fetch;
#[path="articles/webp_anim.rs"] pub(crate) mod webp_anim;
pub use data::{Preview, preview_options};
use data::{Block, Kind, Page, safe_url};


const CACHE_TTL:std::time::Duration=std::time::Duration::from_secs(30);
const CACHE_BYTES:usize=512*1024;
// Single-entry per-app cache, tied to the exact profile, chat, source message,
// change revision and TDLib instant_view_version. Parsed native tables and
// reloadable TDLib media references are cached, never decoded media or paths.
pub struct PageCache{
    profile:String,chat:i64,message:i64,revision:u64,url:String,version:i64,
    created:std::time::Instant,blocks:Vec<Block>,
}
impl PageCache{
    fn new(profile:&str,chat:i64,message:i64,revision:u64,url:&str,version:i64,blocks:&[Block])->Option<Self>{
        if version<=0||profile.is_empty()||!safe_url(url)||blocks.is_empty(){return None}
        let mut bytes=blocks.len().saturating_mul(std::mem::size_of::<Block>()).saturating_add(profile.len()).saturating_add(url.len());
        for b in blocks{bytes=bytes.saturating_add(b.cache_bytes()?);if bytes>CACHE_BYTES{return None}}
        let mut blocks=blocks.to_vec();for b in &mut blocks{b.remove_file_state();}
        Some(Self{profile:profile.into(),chat,message,revision,url:url.into(),version,created:std::time::Instant::now(),blocks})
    }
    fn matches(&self,profile:&str,chat:i64,message:i64,revision:u64,url:&str,version:i64)->bool{
        self.created.elapsed()<CACHE_TTL&&self.profile==profile&&self.chat==chat&&self.message==message&&self.revision==revision&&self.url==url&&self.version==version
    }
}
impl Drop for PageCache{
    fn drop(&mut self){for block in &mut self.blocks{block.wipe_cache_text();}config::wipe(&mut self.profile);config::wipe(&mut self.url);}
}
pub struct MapRequest{token:u64,owner:HWND,profile:String,point:data::MapPoint,result:Option<Result<crate::reader_media_data::Item,String>>}
impl App{
    pub fn article_map_reset(&self){self.article_map.replace(None);self.article_cache.replace(None);}
    pub(crate) fn article_cache_tick(&self){
        let valid=self.article_cache.borrow().as_ref().is_none_or(|entry|entry.created.elapsed()<CACHE_TTL&&self.article_access(entry.chat,entry.message,entry.revision,&entry.profile)&&self.article_cache_version(entry.message,&entry.url)==Some(entry.version));
        if !valid{self.article_cache.replace(None);}
    }
    fn article_cache_version(&self,id:i64,url:&str)->Option<i64>{
        let m=self.model.borrow();
        let row=m.row(id)?;
        if m.selected()?.private||row.data.protected||row.data.restricted||row.data.local_deleted||!row.data.archive_safe||!self.resume.borrow().dev_archive.policy.allowed(row.data.chat_id){return None}
        row.data.article.as_ref().filter(|v|v.url==url&&v.instant_version>0).map(|p|p.instant_version)
    }
}
impl Preview {
    pub unsafe fn paint(&self, p: &Pen, a: &App, t: &view::Theme, [x,y,w,h]: [i32;4], bg: u32, allow_photo: bool) {
        p.fill(x, y+5, 2, h-10, t.accent);
        let image = allow_photo && self.thumb.is_some() && w >= 170;
        let width = w - if image { 83 } else { 13 };
        p.text(x+9, y+4, width, 18, &self.site, SMALL, t.secondary, 0);
        p.text(x+9, y+22, width, 22, &self.title, BOLD, t.ink, 0);
        if width > 0 && !self.description.is_empty() {
            let words: Vec<u16> = self.description.encode_utf16().collect();
            SelectObject(p.dc,p.fonts.0[SUB]);
            SetTextColor(p.dc,rgb(t.ink));
            DrawTextW(p.dc,words.as_ptr(),words.len() as i32,&mut p.g.rect(x+9,y+44,width,44),
                DT_WORDBREAK | DT_NOPREFIX | DT_END_ELLIPSIS | DT_EDITCONTROL);
        }
        if image {
            let r = [x+w-70,y+6,64,64];
            p.pill(r[0],r[1],r[2],r[3],7,t.field,bg);
            if a.preferences.get().effective_thumbnails() {
                a.preview(p, self.thumb.as_ref().unwrap(), r, 7);
            }
        }
        p.text(x+9,y+90,w-18,30,if self.instant { "Читать статью · Instant View ›" } else { "Открыть ссылку ›" }, BOLD, t.accent, 0);
    }
}

impl App {
    pub unsafe fn toggle_link_preview(&self) {
        if !self.model.borrow().can_write() { return; }
        {
            let mut ui = self.ui.borrow_mut();
            if !ui.uploads.is_empty() || ui.edit.as_ref().is_some_and(|e| e.caption || e.sending) {
                return;
            }
            let fmt = if ui.edit.is_some() { &mut ui.editing } else { &mut ui.format };
            let mut options = preview_options(fmt, false);
            let enabled = options["is_disabled"] == true;
            options["is_disabled"] = json!(!enabled);
            fmt["preview"] = options;
        }
        self.redraw();
    }

    pub unsafe fn article_click(&self, x: i32, y: i32) -> bool {
        let hit = self.ui.borrow().article_hits.iter().find(|(r,_)|
            (r[0]..r[0]+r[2]).contains(&x) && (r[1]..r[1]+r[3]).contains(&y)).map(|(_,id)|*id);
        let Some(id) = hit else { return false; };
        let row = self.model.borrow().row(id).map(|r| r.data.clone());
        let Some(Message { article: Some(preview), chat_id, restricted: false, .. }) = row else { return true; };
        let revision=self.transfer_revision(chat_id,id);let profile=self.profile().map(|p|p.id).unwrap_or_default();
        if self.resume.borrow().dev_archive.policy.denied(chat_id){return true}
        if !preview.instant {
            self.article_external(&preview.url,chat_id,id,revision,&profile);
            return true;
        }
        self.article_cache_tick();
        if self.article_access(chat_id,id,revision,&profile)&&!self.busy.get()&&!self.panel.open(){
            let cached=self.article_cache_version(id,&preview.url).and_then(|version|{
                self.article_cache.borrow().as_ref().filter(|e|e.matches(&profile,chat_id,id,revision,&preview.url,version)).map(|e|e.blocks.clone())
            });
            if let Some(blocks)=cached{
                self.ui.borrow_mut().article_pending=None;
                self.busy.set(true);
                let action=Reader::run(self,blocks,&preview.url,false,chat_id,id);
                self.busy.set(self.locked.get());
                if let Some(link)=action{self.article_external(&link,chat_id,id,revision,&profile);}
                return true
            }
        }
        self.article_cache.replace(None);
        let token = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        if self.send(json!({"@type":"getWebPageInstantView","url":preview.url,
            "only_local":false,"@extra":{"op":"article","chat":chat_id,"id":id,"token":token}})) {
            self.ui.borrow_mut().article_pending = Some((token,chat_id,id,preview.url,revision,profile));
        } else {
            self.alert("Не удалось запросить статью у Telegram.");
        }
        true
    }

    fn article_access(&self,chat:i64,id:i64,revision:u64,profile:&str)->bool{
        if self.locked.get()||self.profile().map(|p|p.id).unwrap_or_default()!=profile||self.transfer_revision(chat,id)!=revision||self.resume.borrow().dev_archive.policy.denied(chat){return false}
        let m=self.model.borrow();!m.stream&&m.current_id()==Some(chat)&&m.row(id).is_some_and(|r|r.data.chat_id==chat&&!r.data.restricted&&!r.data.local_deleted&&r.data.article.is_some())
    }
    unsafe fn article_external(&self, url: &str,chat:i64,id:i64,revision:u64,profile:&str) {
        if !self.article_access(chat,id,revision,profile){return}
        if self.telegram_deep_link(url){return}
        if safe_url(url) && self.approve("Открыть ссылку в браузере?",url,"Открыть") && self.article_access(chat,id,revision,profile) {
            self.article_launch(url);
        }
    }

    unsafe fn article_launch(&self, url: &str) {
        if safe_url(url) {
            let opened = windows_sys::Win32::UI::Shell::ShellExecuteW(
                self.hwnd,w!("open"),accounts::wide(url).as_ptr(),null(),null(),SW_SHOWNORMAL);
            if opened as isize <= 32 { self.alert("Не удалось открыть ссылку."); }
        }
    }

    pub unsafe fn article_event(&self, v: &Value) -> bool {
        // Privacy-sensitive updates remove the optional page immediately;
        // the cached reader is never a source of authorization after a change.
        if matches!(v["@type"].as_str(),Some("updateDeleteMessages"|"updateMessageContent"|"updateMessageEdited"|"updateMessageEphemeralContent"|"updateChatHasProtectedContent"|"updateChatMessageAutoDeleteTime"|"updateSupergroup"|"updateBasicGroup"|"updateAuthorizationState"|"updateNewChat")){
            self.article_cache.replace(None);
        }
        let ex = &v["@extra"];
        if ex["op"]=="article_map"{
            let token=ex["token"].as_u64().unwrap_or_default();
            let mut map=self.article_map.borrow_mut();
            if let Some(p)=map.as_mut().filter(|p|p.token==token&&self.profile().as_ref().map(|v|&v.id)==Some(&p.profile)&&!self.locked.get()&&IsWindow(p.owner)!=0){
                p.result=Some(if v["@type"]=="error"{Err("Telegram не вернул карту.".into())}else{
                    crate::reader_media_data::file_item(v,crate::reader_media_data::Kind::Map,p.point.width,p.point.height,"Карта Telegram".into())
                        .filter(|item|item.file.size<=1024*1024).ok_or("Карта недоступна.".into())});
                InvalidateRect(p.owner,null(),0);
            }
            return true
        }
        if ex["op"] != "article" { return false; }
        let token = ex["token"].as_u64().unwrap_or_default();
        let pending = {
            let mut ui = self.ui.borrow_mut();
            if ui.article_pending.as_ref().is_none_or(|p| p.0 != token) { return true; }
            ui.article_pending.take()
        };
        let Some((_,chat,id,url,revision,profile)) = pending else { return true; };
        if !self.article_access(chat,id,revision,&profile){return true}
        let (valid, protected) = {
            let m = self.model.borrow();
            let row = m.row(id);
            let valid = !m.stream && m.current_id() == Some(chat) && row.is_some_and(|r|
                !r.data.restricted && r.data.article.as_ref().is_some_and(|p|p.url == url));
            (valid,m.selected().is_some_and(|c|c.private) || row.is_some_and(|r|r.data.protected))
        };
        if !valid || self.resume.borrow().dev_archive.policy.denied(chat) || self.busy.get() || self.panel.open() { return true; }
        let blocks = Page::parse(v);
        if blocks.is_empty() {
            if self.telegram_deep_link(&url){return true}
            let text = format!("Telegram не вернул Instant View.\nОткрыть исходную ссылку?\n{url}");
            if self.approve("Статья недоступна",&text,"Открыть") && self.article_access(chat,id,revision,&profile) {
                self.article_launch(&url);
            }
        } else {
            if !protected&&v["is_full"]==true {
                if let Some(version)=self.article_cache_version(id,&url){
                    self.article_cache.replace(PageCache::new(&profile,chat,id,revision,&url,version,&blocks));
                }
            }
            self.busy.set(true);
            let action = Reader::run(self, blocks, &url, protected,chat,id);
            self.busy.set(self.locked.get());
            if let Some(link) = action { self.article_external(&link,chat,id,revision,&profile); }
        }
        true
    }
}

type RichKey=(usize,usize); // block, table cell (usize::MAX outside a table)
type Disclosure=crate::rich_semantics::Disclosure;
use std::collections::{BTreeMap,BTreeSet};
use crate::rich_layout::Layout;

enum Measured { Empty, Text(Layout), Table(Grid), AlbumCaption(Layout) }
struct Row{top:i32,h:i32,measure:Measured}
struct GridCell{layout:Layout,rect:[i32;4],text_x:i32,text_y:i32}
struct Grid{cells:Vec<GridCell>,width:i32,height:i32}
#[derive(Clone)]
enum Click { Link(String), Reveal(RichKey,Disclosure), Details(usize), Visual(usize,usize), Direct(usize), AlbumPage(usize,i32), Map(usize), Pan(usize,i32) }
#[derive(Clone)]
struct Target{r:RECT,action:Click}

struct Reader<'a> {
    app: &'a App,
    blocks: Vec<Block>,
    url: &'a str,
    protected: bool,
    profile: String,
    chat:i64,
    message:i64,
    revision:u64,
    returns:RefCell<Vec<i32>>,
    rows: RefCell<Vec<Row>>,
    offset: Cell<i32>,
    total: Cell<i32>,
    size: Cell<(i32,i32)>,
    fonts: RefCell<Option<Fonts>>,
    result: RefCell<Option<String>>,
    waiting: Cell<bool>,
    open:RefCell<BTreeSet<usize>>,
    disclosed:RefCell<BTreeMap<RichKey,BTreeSet<Disclosure>>>,
    photos:RefCell<BTreeSet<(usize,usize)>>,
    slides:RefCell<BTreeMap<usize,usize>>,
    pending_map:Cell<Option<(u64,usize)>>,
    direct_job:RefCell<Option<direct_fetch::Job>>,
    pans:RefCell<BTreeMap<usize,i32>>,
    targets:RefCell<Vec<Target>>,
    jump:Cell<Option<usize>>,
}
const FOOT: i32 = 52;
const HEADLINE: i32 = 55;
const BODY_PAD: i32 = 28;
const READER_TIMER: usize = crate::timer_ids::ARTICLE;
impl<'a> Reader<'a> {
    unsafe fn run(app: &'a App, blocks: Vec<Block>, url: &'a str, protected: bool,chat:i64,message:i64) -> Option<String> {
        let open=blocks.iter().enumerate().filter_map(|(i,b)|matches!(b,Block::Details{open:true,..}).then_some(i)).collect();
        let reader = Self {app,blocks,url,protected,profile:app.profile().map(|p|p.id).unwrap_or_default(),chat,message,revision:app.transfer_revision(chat,message),returns:Default::default(),rows:RefCell::new(Vec::new()),offset:Cell::new(0),
            total:Cell::new(0),size:Cell::new((0,0)),fonts:RefCell::new(None),result:RefCell::new(None),waiting:Cell::new(false),
            open:RefCell::new(open),disclosed:Default::default(),photos:Default::default(),slides:Default::default(),pending_map:Cell::new(None),direct_job:Default::default(),pans:Default::default(),targets:Default::default(),jump:Cell::new(None)};
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_VSCROLL;
        let template = [style, 0, 0, 0, 0, 0];
        let enabled=IsWindowEnabled(app.hwnd)!=0;
        DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),app.hwnd,
            Some(reader_proc), (&reader as *const Reader) as isize);
        if enabled && IsWindow(app.hwnd)!=0 && IsWindowEnabled(app.hwnd)==0 {EnableWindow(app.hwnd,1);}
        reader.result.take()
    }
    unsafe fn geo(hwnd: HWND) -> Geo {
        let r=client(hwnd);
        Geo{side:0,..Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(hwnd).max(96) as i32)}
    }
    fn visible_height(g:Geo)->i32 {(g.h-HEADLINE-FOOT).max(24)}
    fn text_room(g:Geo,depth:i32)->i32{(g.w-2*BODY_PAD-depth*16).max(80)}
    fn logical_height(g:Geo,l:&Layout)->i32 {((l.height*96+g.dpi-1)/g.dpi).max(20)}
    unsafe fn rich(&self,dc:HDC,g:Geo,rich:&data::Rich,kind:Kind,width:i32,key:RichKey)->Layout{
        let disclosed=self.disclosed.borrow();let empty=BTreeSet::new();
        let size=match kind{Kind::Title=>23.,Kind::Heading=>18.,Kind::Detail=>14.,_=>16.};
        if let Some(f)=self.fonts.borrow().as_ref(){SelectObject(dc,f.0[match kind{Kind::Title=>TITLE,Kind::Heading=>NAME,Kind::Detail=>SUB,_=>BODY}]);}
        Layout::new_article(dc,&rich.text,&rich.format(kind),g.s(width.max(12)),g.dpi,disclosed.get(&key).unwrap_or(&empty),self.protected,size)
    }
    unsafe fn grid(&self,dc:HDC,g:Geo,table:&data::Table,width:i32,index:usize)->Grid{
        // Fixed minimum column width keeps captions readable. A wide grid
        // scrolls independently; never squeeze columns into unreadable text.
        let col=(width/table.cols.max(1)as i32).clamp(124,220);
        let mut heights=vec![38;table.rows];
        let mut cells=Vec::with_capacity(table.cells.len());
        for (i,c) in table.cells.iter().enumerate(){
            let w=col*c.span_x as i32;
            let l=self.rich(dc,g,&c.rich,if c.header{Kind::Heading}else{Kind::Body},w-16,(index,i));
            let h=Self::logical_height(g,&l)+16;
            if c.span_y==1{heights[c.row]=heights[c.row].max(h);}
            cells.push(GridCell{layout:l,rect:[c.col as i32*col,0,w,h],text_x:8,text_y:8});
        }
        // Satisfy multi-row rectangular cells after single-row measurements.
        for (i,c) in table.cells.iter().enumerate().filter(|(_,c)|c.span_y>1){
            let h:i32=heights[c.row..c.row+c.span_y].iter().sum();
            if cells[i].rect[3]>h{heights[c.row+c.span_y-1]+=cells[i].rect[3]-h;}
        }
        let mut ys=vec![0];
        for h in heights{ys.push(ys.last().copied().unwrap_or(0)+h);}
        for (i,c) in table.cells.iter().enumerate(){
            let cell=&mut cells[i];
            cell.rect[1]=ys[c.row];cell.rect[3]=ys[c.row+c.span_y]-ys[c.row];
            let text_w=g.unit(cell.layout.width);
            let text_h=Self::logical_height(g,&cell.layout);
            cell.text_x=match c.align.as_str(){"pageBlockHorizontalAlignmentCenter"=>(cell.rect[2]-text_w)/2,"pageBlockHorizontalAlignmentRight"=>cell.rect[2]-text_w-8,_=>8}.max(8);
            cell.text_y=match c.valign.as_str(){"pageBlockVerticalAlignmentMiddle"=>(cell.rect[3]-text_h)/2,"pageBlockVerticalAlignmentBottom"=>cell.rect[3]-text_h-8,_=>8}.max(8);
        }
        Grid{cells,width:col*table.cols as i32,height:*ys.last().unwrap_or(&0)}
    }
    unsafe fn layout(&self,hwnd: HWND,dc:HDC,g:Geo) {
        if self.size.get()==(g.w,g.dpi) {return;}
        self.fonts.replace(Some(Fonts::new(g.dpi)));
        self.size.set((g.w,g.dpi));
        let fonts=self.fonts.borrow();let f=fonts.as_ref().unwrap();
        let mut y=14;
        let mut rows=self.rows.borrow_mut();
        rows.clear();
        let open=self.open.borrow();let mut hidden_until=0;
        for (i,b) in self.blocks.iter().enumerate() {
            if i<hidden_until{rows.push(Row{top:y,h:0,measure:Measured::Empty});continue}
            let width=Self::text_room(g,b.depth());
            let (h,measure)=match b {
                Block::Media{visual,..}=>{
                    let h=if matches!(visual.item.kind,crate::reader_media_data::Kind::Audio|crate::reader_media_data::Kind::Voice|crate::reader_media_data::Kind::Document){68}else{(width*2/3).clamp(120,300)};
                    (h,Measured::Empty)
                }
                Block::DirectEmbed{embed,..}=>{
                    let format=embed.source.format;
                    let h=if format.is_some_and(|f|matches!(f.kind(),crate::reader_media_data::Kind::Audio)){88}
                        else if embed.width>0&&embed.height>0{((width as i64*embed.height as i64/embed.width as i64)as i32).clamp(128,300)+38}
                        else{(width*2/3).clamp(128,300)+38};
                    (h,Measured::Empty)
                }
                Block::Album{slideshow,items,..}=>{
                    let h=if *slideshow{(width*2/3).clamp(140,330)}else{let tile=(width/3).clamp(90,180);tile*(if items.len()>2{2}else{1})+8};
                    let caption=if *slideshow{let start=self.slides.borrow().get(&i).copied().unwrap_or(0).min(items.len().saturating_sub(1));items.get(start).filter(|v|!v.caption.text.trim().is_empty()).map(|v|self.rich(dc,g,&v.caption,Kind::Body,width-16,(i,start)))}else{None};
                    if let Some(c)=caption{(h+48+Self::logical_height(g,&c)+12,Measured::AlbumCaption(c))}else{(h+48,Measured::Empty)}
                }
                Block::Map{point,..}=>(((width as i64*point.height as i64/point.width.max(1)as i64)as i32).clamp(116,280),Measured::Empty),
                Block::Date{..}=>(22,Measured::Empty),
                Block::Anchor{..}=>(0,Measured::Empty),
                Block::Text{kind:Kind::Divider,..}=>(12,Measured::Empty),
                Block::Text{content,kind,..}=>{
                    let l=self.rich(dc,g,content,*kind,width,(i,usize::MAX));
                    (Self::logical_height(g,&l)+8,Measured::Text(l))
                }
                Block::Details{content,end,..}=>{
                    if !open.contains(&i){hidden_until=*end;}
                    let l=self.rich(dc,g,content,Kind::Heading,width-36,(i,usize::MAX));
                    ((Self::logical_height(g,&l)+14).max(36),Measured::Text(l))
                }
                Block::Table{table,..}=>{
                    let grid=self.grid(dc,g,table,width,i);
                    (grid.height+if grid.width>width{34}else{0},Measured::Table(grid))
                }
                Block::Link{label,..}=>{
                    let words:Vec<u16>=label.encode_utf16().collect();
                    SelectObject(dc,f.0[BOLD]);let mut r=g.rect(0,0,width,0);
                    DrawTextW(dc,words.as_ptr(),words.len() as i32,&mut r,DT_WORDBREAK|DT_NOPREFIX|DT_CALCRECT|DT_EDITCONTROL);
                    (((r.bottom*96 +g.dpi-1)/g.dpi).max(20)+8,Measured::Empty)
                }
            };
            rows.push(Row{top:y,h,measure});
            if h>0{y=y.saturating_add(h+10);}
        }
        self.total.set(y+14);
        let offset=self.jump.take().and_then(|i|rows.get(i)).map(|r|r.top).unwrap_or(self.offset.get());
        drop(rows);self.scroll_to(hwnd,offset);
    }
    unsafe fn scroll_to(&self,hwnd:HWND,offset:i32) {
        let g=Self::geo(hwnd);
        let page=Self::visible_height(g);
        self.offset.set(offset.clamp(0,(self.total.get()-page).max(0)));
        self.targets.borrow_mut().clear();
        let info=SCROLLINFO{cbSize:std::mem::size_of::<SCROLLINFO>() as u32,
            fMask:SIF_RANGE|SIF_PAGE|SIF_POS,nMin:0,nMax:(self.total.get()-1).max(0),
            nPage:page as u32,nPos:self.offset.get(),nTrackPos:0};
        windows_sys::Win32::UI::Controls::SetScrollInfo(hwnd,SB_VERT,&info,1);
        InvalidateRect(hwnd,null(),0);
    }
    fn invalidate_layout(&self,hwnd:HWND){self.size.set((0,0));self.targets.borrow_mut().clear();unsafe{InvalidateRect(hwnd,null(),0);}}
    fn clipped(mut r:RECT,clip:RECT)->Option<RECT>{
        r.left=r.left.max(clip.left);r.top=r.top.max(clip.top);r.right=r.right.min(clip.right);r.bottom=r.bottom.min(clip.bottom);
        (r.right>r.left&&r.bottom>r.top).then_some(r)
    }
    fn add_hit(hits:&mut Vec<Target>,r:RECT,clip:RECT,action:Click){
        if let Some(r)=Self::clipped(r,clip){hits.push(Target{r,action});}
    }
    unsafe fn paint_rich(&self,p:&Pen,layout:&Layout,r:RECT,viewport:RECT,ink:u32,bg:u32,key:RichKey,hits:&mut Vec<Target>)->bool{
        let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];
        let customs=layout.draw(p,r,viewport,ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,key.0 as u64^key.1 as u64,0);
        for link in links{if !link.url.is_empty(){Self::add_hit(hits,link.rect,viewport,Click::Link(link.url));}}
        if !self.protected{for (r,key_disclosure) in spoilers{Self::add_hit(hits,r,viewport,Click::Reveal(key,key_disclosure));}}
        let mut waiting=false;
        if !self.protected&&self.app.preferences.get().effective_thumbnails(){
            for (id,rect) in customs{if !self.app.custom_emoji_preview(p,id,rect,bg){waiting=true;}}
            let rich=match self.blocks.get(key.0){
                Some(Block::Text{content,..}|Block::Details{content,..})=>Some(content),
                Some(Block::Table{table,..})=>table.cells.get(key.1).map(|c|&c.rich),
                Some(Block::Album{items,..})=>items.get(key.1).map(|v|&v.caption),
                _=>None,
            };
            if let Some(rich)=rich{
                for (id,slot,rect) in layout.article_icons(p,r,viewport){
                    if let Some((_,file))=rich.icons.iter().find(|(n,_)|*n==id){
                        let [x,y,w,h]=rect;p.fill(slot[0],slot[1],slot[2],slot[3],bg);
                        if !self.app.popup_emoji_preview(p,file,rect,bg){
                            let failed=self.app.decode_failed(file);p.text(x,y,w,h,if failed{"×"}else{"…"},SMALL,ink,DT_CENTER);waiting|=!failed;
                        }
                    }
                }
            }
        }
        waiting
    }
    unsafe fn paint_grid(&self,p:&Pen,t:&view::Theme,grid:&Grid,table:&data::Table,index:usize,[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        let g=p.g;let mut waiting=false;
        let max=(grid.width-w).max(0);
        let pan=self.pans.borrow().get(&index).copied().unwrap_or(0).clamp(0,max);
        let bar=if max>0{34}else{0};
        if max>0 {
            p.pill(x,y,w,28,5,t.field,t.base);
            p.text(x+4,y,30,28,"‹",BOLD,if pan>0{t.ink}else{t.secondary},DT_CENTER);
            p.text(x+w-34,y,30,28,"›",BOLD,if pan<max{t.ink}else{t.secondary},DT_CENTER);
            let label=format!("Таблица · {}%",(100i64*pan as i64/max as i64).clamp(0,100));
            p.text(x+36,y,w-72,28,&label,SUB,t.secondary,DT_CENTER);
            Self::add_hit(hits,g.rect(x,y,36,28),viewport,Click::Pan(index,-160));
            Self::add_hit(hits,g.rect(x+w-36,y,36,28),viewport,Click::Pan(index,160));
        }
        let Some(clip)=Self::clipped(g.rect(x,y+bar,w,h-bar),viewport)else{return false};
        let saved=SaveDC(p.dc);if saved==0{return false}
        IntersectClipRect(p.dc,clip.left,clip.top,clip.right,clip.bottom);
        for (j,cell) in grid.cells.iter().enumerate(){
            let [cx,cy,cw,ch]=cell.rect;
            let left=x+cx-pan;let top=y+bar+cy;
            let r=g.rect(left,top,cw,ch);
            let Some(cell_clip)=Self::clipped(r,clip)else{continue};
            let c=&table.cells[j];
            let background=if c.header{t.field}else if table.striped&&c.row%2==1{t.field}else{t.base};
            p.fill(left,top,cw,ch,background);
            if table.border||c.header{p.fill(left,top,cw,1,t.line);p.fill(left,top,1,ch,t.line);p.fill(left+cw-1,top,1,ch,t.line);p.fill(left,top+ch-1,cw,1,t.line);}
            let rect=g.rect(left+cell.text_x,top+cell.text_y,(cw-cell.text_x-8).max(12),(ch-cell.text_y-4).max(12));
            waiting|=self.paint_rich(p,&cell.layout,rect,cell_clip,t.ink,background,(index,j),hits);
        }
        RestoreDC(p.dc,saved);
        waiting
    }
    unsafe fn paint_visual(&self,p:&Pen,t:&view::Theme,v:&data::Visual,key:(usize,usize),[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        let g=p.g;let mut waiting=false;
        p.pill(x,y,w,h,7,t.field,t.base);
        let hidden=v.spoiler&&!self.photos.borrow().contains(&key);
        let heavy=matches!(v.item.kind,crate::reader_media_data::Kind::Audio|crate::reader_media_data::Kind::Voice|crate::reader_media_data::Kind::Document);
        if hidden{
            p.text(x+6,y+5,w-12,h-10,if self.protected{"Скрытое медиа"}else{"Показать скрытое вложение"},BOLD,t.accent,DT_CENTER);
        }else{
            let mut painted=false;
            if !self.protected&&!heavy&&self.app.preferences.get().effective_thumbnails(){
                if let Some(thumb)=v.thumb.as_ref(){painted=self.app.preview(p,thumb,[x,y,w,h-32],6);waiting=!painted;}
            }
            let label=match v.item.kind{crate::reader_media_data::Kind::Photo=>"Фото",crate::reader_media_data::Kind::Video=>"▶ Видео",crate::reader_media_data::Kind::Animation=>"▶ Анимация",crate::reader_media_data::Kind::Audio=>"♫ Аудиозапись",crate::reader_media_data::Kind::Voice=>"▶ Голосовое",crate::reader_media_data::Kind::Document=>"Документ",_=>"Медиа"};
            if heavy{
                p.text(x+8,y+7,w-16,28,&v.item.name,BOLD,t.ink,DT_LEFT);
                p.text(x+8,y+36,w-16,h-40,label,SUB,t.secondary,DT_LEFT);
            }else{
                if !painted{p.text(x+8,y+5,w-16,h-37,label,BOLD,t.secondary,DT_CENTER);}
                p.text(x+6,y+h-32,w-12,30,if self.protected{"Недоступно для загрузки"}else{"Открыть · нативный просмотр ›"},SUB,t.accent,DT_CENTER);
            }
        }
        if !self.protected{
            Self::add_hit(hits,g.rect(x,y,w,h),viewport,Click::Visual(key.0,key.1));
            if !hidden{if let Some(url)=&v.url{
                p.pill(x+w-34,y+6,28,26,6,t.field,t.base);p.text(x+w-34,y+6,28,26,"↗",BOLD,t.accent,DT_CENTER);
                Self::add_hit(hits,g.rect(x+w-34,y+6,28,26),viewport,Click::Link(url.clone()));
            }}
        }
        waiting
    }
    unsafe fn paint_direct(&self,p:&Pen,t:&view::Theme,embed:&data::DirectEmbed,index:usize,[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        let g=p.g;let footer=38;let dest=embed.source.format;
        let pending=self.direct_job.borrow();let job=pending.as_ref().filter(|j|j.block==index);
        p.pill(x,y,w,h,7,t.field,t.base);
        let mut waiting=false;
        if dest.is_some_and(|f|matches!(f.kind(),crate::reader_media_data::Kind::Audio)){
            p.text(x+8,y+5,w-16,25,"♫ Внешнее аудио",BOLD,t.ink,DT_LEFT);
            p.text(x+8,y+29,w-16,16,&embed.source.host,SMALL,t.secondary,DT_LEFT);
        }else{
            let mut painted=false;
            if !self.protected&&self.app.preferences.get().effective_thumbnails(){
                if let Some(thumb)=embed.poster.as_ref(){painted=self.app.preview(p,thumb,[x,y,w,h-footer],6);waiting=!painted;}
            }
            if !painted{p.text(x+8,y+8,w-16,h-footer-38,dest.map(|f|f.name()).unwrap_or("Внешний объект"),BOLD,t.secondary,DT_CENTER);
                p.text(x+8,y+h-footer-32,w-16,26,&embed.source.host,SUB,t.secondary,DT_CENTER);}
        }
        let label=if self.protected{"Внешняя загрузка недоступна для защищённой статьи".into()}
            else if let Some(job)=job{
                let got=job.progress.bytes.load(std::sync::atomic::Ordering::Acquire);let total=job.progress.total.load(std::sync::atomic::Ordering::Acquire);
                if job.progress.decoding.load(std::sync::atomic::Ordering::Acquire){"Декодирование WebP… · отменить".into()}
                else if total>0{format!("Загрузка {}% · отменить",(100*got/total).min(100))}
                else{format!("Загрузка {:.1} МиБ · отменить",got as f64/1048576.)}
            }else if let Some(format)=dest{format!("Открыть · {} · прямой файл ›",format.name())}else{"Проверить прямой медиаисточник ›".into()};
        p.text(x+8,y+h-footer,w-16,footer,&label,SUB,if self.protected{t.secondary}else{t.accent},DT_CENTER);
        if !self.protected{
            Self::add_hit(hits,g.rect(x,y,w,h),viewport,Click::Direct(index));
            if job.is_none(){
                p.pill(x+w-34,y+6,28,26,6,t.field,t.base);p.text(x+w-34,y+6,28,26,"↗",BOLD,t.accent,DT_CENTER);
                Self::add_hit(hits,g.rect(x+w-34,y+6,28,26),viewport,Click::Link(embed.source.url()));
            }
        }
        waiting||job.is_some()
    }
    fn cancel_direct(&self){self.direct_job.borrow_mut().take();}
    unsafe fn request_direct(&self,hwnd:HWND,index:usize){
        if self.protected||!self.valid(){return}
        let same=self.direct_job.borrow().as_ref().is_some_and(|j|j.block==index);
        self.cancel_direct();if same{InvalidateRect(hwnd,null(),0);return}
        if self.pending_map.take().is_some(){self.app.article_map_reset();}
        let Some(Block::DirectEmbed{embed,..})=self.blocks.get(index)else{return};
        let info=embed.source.format.map(|f|format!("Тип: {} (до {} МиБ).",f.mime(),f.limit()/1048576)).unwrap_or_else(||"Тип пока неизвестен. Hadal проверит заголовок ответа; веб-страницы, скрипты, плейлисты и неопределённые файлы не будут загружены. Максимум 512 МиБ.".into());
        let prompt=format!("Источник: https://{}\n{info}\n\nЭто прямая внешняя загрузка, не Telegram. Подтверди, что источник разрешает тебе загрузить и воспроизвести этот файл. Hadal скачает его напрямую с указанного домена, без прокси, cookies, авторизации и переходов на другие адреса, затем откроет в нативном просмотре. Продолжить?",embed.source.host);
        if !modal::guarded_confirm(hwnd,"Instant View · Внешнее медиа",&prompt,"Загрузить",&||self.valid())||!self.valid(){return}
        match direct_fetch::Job::spawn(index,embed.source.clone()){
            Ok(job)=>{self.direct_job.replace(Some(job));},
            Err(e)=>{modal::notice(hwnd,"Instant View",&e);}
        }
        InvalidateRect(hwnd,null(),0);
    }
    unsafe fn direct_result(&self,hwnd:HWND){
        // Take the job before entering another modal message loop. Old work
        // cannot open a viewer after cancellation, account switch or lock.
        let result={let job=self.direct_job.borrow();job.as_ref().map(|j|(j.block,j.result.try_recv()))};
        let Some((index,result))=result else{return};
        if matches!(&result,Err(std::sync::mpsc::TryRecvError::Empty)){return}
        self.cancel_direct();
        if self.protected||!self.valid(){return}
        let Some(Block::DirectEmbed{embed,..})=self.blocks.get(index)else{return};
        match result{
            Ok(Ok(media))=>{
                let caption=embed.masked_caption();let title=format!("{} · Instant View",if media.webp.as_ref().is_some_and(|c|c.animated){"WebP-анимация"}else{media.format.name()});
                let w=if media.width>0{media.width}else{embed.width};let h=if media.height>0{media.height}else{embed.height};
                let valid=||self.valid()&&!self.protected&&IsWindow(hwnd)!=0;
                if let Err(message)=self.app.reader_local_media_view(hwnd,&media.file,media.format.kind(),w,h,&title,&caption,&valid,media.webp.clone()){
                    if valid(){modal::notice(hwnd,"Instant View · Внешнее медиа",&message);}
                }
            }
            Ok(Err(message))=>{modal::notice(hwnd,"Instant View · Внешнее медиа",&message);}
            Err(_)=>{modal::notice(hwnd,"Instant View · Внешнее медиа","Загрузка завершилась без результата.");}
        }
        InvalidateRect(hwnd,null(),0);
    }
    unsafe fn show_visual(&self,hwnd:HWND,index:usize,mut at:usize){
        if self.protected||!self.valid(){return}
        self.cancel_direct();
        let Some(block)=self.blocks.get(index)else{return};
        let visuals:Vec<&data::Visual>=match block{Block::Media{visual,..}=>vec![visual],Block::Album{items,..}=>items.iter().collect(),_=>return};
        loop{
            if !self.valid(){return}let Some(v)=visuals.get(at)else{return};
            if v.spoiler&&!self.photos.borrow().contains(&(index,at)){
                // First click reveals the placeholder, the next explicitly
                // opens the file. Traversing an album has its own confirmation.
                self.photos.borrow_mut().insert((index,at));InvalidateRect(hwnd,null(),0);return
            }
            let title=format!("{} · Instant View",v.item.name);let caption=v.masked_caption();
            let valid=||self.valid();
            let action=self.app.reader_media_view(hwnd,v.item.clone(),&title,&caption,false,at>0,at+1<visuals.len(),&valid,&||{});
            match action{crate::native_reader_media::ResultAction::Prev if at>0=>at-=1,crate::native_reader_media::ResultAction::Next if at+1<visuals.len()=>at+=1,_=>break}
            if let Block::Album{slideshow,..}=block{self.slides.borrow_mut().insert(index,if *slideshow{at}else{at/4*4});}
            if visuals[at].spoiler&&!self.photos.borrow().contains(&(index,at)){
                if !modal::guarded_confirm(hwnd,"Hadal · Instant View","Следующее вложение скрыто спойлером. Показать его?","Показать",&||self.valid()){break}
                self.photos.borrow_mut().insert((index,at));
            }
        }
        InvalidateRect(hwnd,null(),0);
    }
    unsafe fn request_map(&self,hwnd:HWND,index:usize){
        if self.protected||!self.valid(){return}
        self.cancel_direct();
        if let Some((_,idx))=self.pending_map.take(){self.app.article_map_reset();if idx==index{InvalidateRect(hwnd,null(),0);return}}
        let Some(Block::Map{point,..})=self.blocks.get(index)else{return};
        let Some(profile)=self.app.profile().map(|p|p.id)else{return};
        let token=NEXT_REQUEST.fetch_add(1,Ordering::Relaxed);
        let point=*point;
        self.app.article_map.replace(Some(MapRequest{token,owner:hwnd,profile,point,result:None}));
        self.pending_map.set(Some((token,index)));
        if !self.app.send(json!({"@type":"getMapThumbnailFile","location":{"@type":"location","latitude":point.lat,"longitude":point.lon,"horizontal_accuracy":0.0},"zoom":point.zoom,
            "width":point.width,"height":point.height,"scale":1,"chat_id":self.chat,"@extra":{"op":"article_map","token":token}})){
            self.app.article_map_reset();self.pending_map.set(None);modal::notice(hwnd,"Instant View","Не удалось запросить карту.");
        }
        InvalidateRect(hwnd,null(),0);
    }
    unsafe fn map_result(&self,hwnd:HWND){
        let Some((token,_))=self.pending_map.get()else{return};
        let result={let mut state=self.app.article_map.borrow_mut();if state.as_ref().is_some_and(|p|p.token==token&&p.owner==hwnd&&p.result.is_some()){state.take().and_then(|p|p.result)}else{None}};
        let Some(result)=result else{return};self.pending_map.set(None);
        match result{Ok(item) if self.valid()&&!self.protected=>{let valid=||self.valid();self.app.reader_media_view(hwnd,item,"Карта Telegram","",false,false,false,&valid,&||{});},Err(e)=>{modal::notice(hwnd,"Instant View",&e);},_=>{}}
        InvalidateRect(hwnd,null(),0);
    }
    fn valid(&self)->bool {
        if self.app.locked.get()||self.app.resume.borrow().dev_archive.policy.denied(self.chat)||self.app.transfer_revision(self.chat,self.message)!=self.revision{return false}
        let m=self.app.model.borrow();
        self.app.profile().as_ref().map(|p|&p.id)==Some(&self.profile)&&!m.stream&&m.current_id()==Some(self.chat)
            &&m.row(self.message).is_some_and(|r|!r.data.restricted&&r.data.article.as_ref().is_some_and(|p|p.url==self.url)
                &&(self.protected||(!r.data.protected&&!m.selected().is_some_and(|c|c.private))))
    }
    unsafe fn draw(&self,hwnd:HWND,dc:HDC) {
        if !self.valid(){EndDialog(hwnd,0);return}
        let g=Self::geo(hwnd);
        self.layout(hwnd,dc,g);
        let fonts=self.fonts.borrow();let Some(f)=fonts.as_ref() else {return;};
        let t=view::theme();
        let p=Pen{dc,g,fonts:f,underlay:None};
        p.fill(0,0,g.w,g.h,t.base);
        let saved=SaveDC(dc);
        if saved==0{return}
        let viewport=g.rect(0,HEADLINE,g.w,Self::visible_height(g));
        IntersectClipRect(dc,viewport.left,viewport.top,viewport.right,viewport.bottom);
        let rows=self.rows.borrow();
        let mut waiting=false;let mut hits=vec![];
        let top=self.offset.get();let bottom=top+Self::visible_height(g);
        let first=rows.partition_point(|r|r.top+r.h<=top);
        for (i,row) in rows.iter().enumerate().skip(first).take_while(|(_,r)|r.top<bottom) {
            if row.h==0{continue}
            let b=&self.blocks[i];let depth=b.depth();
            let x=BODY_PAD+depth*16;let y=HEADLINE+row.top-top;let w=Self::text_room(g,depth);let h=row.h;
            match (b,&row.measure) {
                (Block::Media{visual,..},_)=>{
                    waiting|=self.paint_visual(&p,&t,visual,(i,0),[x,y,w,h],viewport,&mut hits);
                }
                (Block::DirectEmbed{embed,..},_)=>{
                    waiting|=self.paint_direct(&p,&t,embed,i,[x,y,w,h],viewport,&mut hits);
                }
                (Block::Album{items,slideshow,..},_)=>{
                    if items.is_empty(){continue}
                    let step=if *slideshow{1}else{4};
                    let start=self.slides.borrow().get(&i).copied().unwrap_or(0).min(items.len().saturating_sub(1));
                    let caption_h=if let Measured::AlbumCaption(c)=&row.measure{Self::logical_height(g,c)+12}else{0};let area=h-48-caption_h;
                    if *slideshow{
                        waiting|=self.paint_visual(&p,&t,&items[start],(i,start),[x,y,w,area],viewport,&mut hits);
                    }else{
                        let tile_w=(w-8)/2;let tile_h=if items.len()>2{(area-8)/2}else{area};
                        for (j,visual) in items.iter().enumerate().skip(start).take(4){
                            let k=j-start;let r=[x+(k%2)as i32*(tile_w+8),y+(k/2)as i32*(tile_h+8),tile_w,tile_h];
                            waiting|=self.paint_visual(&p,&t,visual,(i,j),r,viewport,&mut hits);
                        }
                    }
                    let footer=y+area+6;
                    p.pill(x,footer,w,36,6,t.field,t.base);
                    p.text(x+4,footer,38,36,"‹",BOLD,if start>0{t.accent}else{t.secondary},DT_CENTER);
                    p.text(x+w-42,footer,38,36,"›",BOLD,if start+step<items.len(){t.accent}else{t.secondary},DT_CENTER);
                    let label=if *slideshow{format!("{} / {}",start+1,items.len())}else{format!("{}–{} из {} вложений",start+1,(start+step).min(items.len()),items.len())};
                    p.text(x+44,footer,w-88,36,&label,SUB,t.ink,DT_CENTER);
                    if start>0{Self::add_hit(&mut hits,g.rect(x,footer,44,36),viewport,Click::AlbumPage(i,-(step as i32)));}
                    if start+step<items.len(){Self::add_hit(&mut hits,g.rect(x+w-44,footer,44,36),viewport,Click::AlbumPage(i,step as i32));}
                    if let Measured::AlbumCaption(c)=&row.measure{waiting|=self.paint_rich(&p,c,g.rect(x+8,y+area+50,w-16,(caption_h-4).max(1)),viewport,t.ink,t.base,(i,start),&mut hits);}
                }
                (Block::Map{point,..},_)=>{
                    p.pill(x,y,w,h,8,t.field,t.base);
                    let label=if self.pending_map.get().is_some_and(|(_,idx)|idx==i){"Загрузка карты… · отменить"}else if self.protected{"Карта защищена"}else{"Открыть карту Telegram ›"};
                    p.text(x+8,y+8,w-16,h/2,label,BOLD,t.accent,DT_CENTER);
                    p.text(x+8,y+h/2,w-16,h/2-8,&format!("{:.5}, {:.5} · масштаб {}",point.lat,point.lon,point.zoom),SUB,t.secondary,DT_CENTER);
                    if !self.protected{Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Map(i));}
                }
                (Block::Date{timestamp,..},_)=>{
                    let label=live::day(*timestamp).map(|(yy,m,d)|format!("{d:02}.{m:02}.{yy} · {}",live::time(*timestamp))).unwrap_or_default();
                    p.text(x,y,w,h,&label,SUB,t.secondary,DT_LEFT);
                }
                (Block::Text{kind:Kind::Divider,..},_)=>p.fill(x,y+h/2,w,1,t.line),
                (Block::Text{kind,..},Measured::Text(l))=>{
                    if *kind==Kind::Quote{p.fill(x-9,y,2,h,t.accent);}
                    let background=if *kind==Kind::Code{p.fill(x-4,y-2,w+8,h+4,t.field);t.field}else{t.base};
                    let font=match kind{Kind::Title=>TITLE,Kind::Heading=>BOLD,Kind::Detail=>SUB,_=>BODY};
                    SelectObject(dc,f.0[font]);
                    waiting|=self.paint_rich(&p,l,g.rect(x,y,w,h),viewport,if *kind==Kind::Detail{t.secondary}else{t.ink},background,(i,usize::MAX),&mut hits);
                }
                (Block::Link{label,url,..},_)=>{
                    let words:Vec<u16>=label.encode_utf16().collect();
                    SelectObject(dc,f.0[BOLD]);SetTextColor(dc,rgb(t.accent));
                    DrawTextW(dc,words.as_ptr(),words.len() as i32,&mut g.rect(x,y,w,h),DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL);
                    Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Link(url.clone()));
                }
                (Block::Details{..},Measured::Text(l))=>{
                    p.pill(x,y,w,h,7,t.field,t.base);
                    p.text(x+6,y,24,h,if self.open.borrow().contains(&i){"▾"}else{"▸"},BOLD,t.accent,DT_CENTER);
                    Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Details(i));
                    waiting|=self.paint_rich(&p,l,g.rect(x+32,y+7,w-36,h-10),viewport,t.ink,t.field,(i,usize::MAX),&mut hits);
                }
                (Block::Table{table,..},Measured::Table(grid))=>{
                    waiting|=self.paint_grid(&p,&t,grid,table,i,[x,y,w,h],viewport,&mut hits);
                }
                _=>{}
            }
        }
        RestoreDC(dc,saved);
        self.targets.replace(hits);
        p.fill(0,0,g.w,HEADLINE,t.base);
        p.text(24,5,g.w-48,26,"Instant View",TITLE,t.ink,0);
        p.text(24,31,g.w-48,20,self.url,SMALL,t.secondary,0);
        p.fill(0,HEADLINE-1,g.w,1,t.line);
        p.fill(0,g.h-FOOT,g.w,FOOT,t.base);
        p.fill(0,g.h-FOOT,g.w,1,t.line);
        p.pill(18,g.h-42,114,32,8,t.field,t.base);
        p.text(18,g.h-42,114,32,if self.returns.borrow().is_empty(){"‹ Назад"}else{"‹ К ссылке"},BOLD,t.ink,DT_CENTER);
        p.pill(g.w-176,g.h-42,158,32,8,t.field,t.base);
        p.text(g.w-176,g.h-42,158,32,"Оригинал ↗",BOLD,t.ink,DT_CENTER);
        self.waiting.set(waiting);
    }
    unsafe fn pan(&self,hwnd:HWND,index:usize,delta:i32){
        let g=Self::geo(hwnd);let rows=self.rows.borrow();
        let Some(Row{measure:Measured::Table(grid),..})=rows.get(index)else{return};
        let max=(grid.width-Self::text_room(g,self.blocks[index].depth())).max(0);
        let mut pans=self.pans.borrow_mut();let v=pans.entry(index).or_default();*v=(*v).saturating_add(delta).clamp(0,max);
        self.targets.borrow_mut().clear();InvalidateRect(hwnd,null(),0);
    }
    unsafe fn pan_at(&self,hwnd:HWND,y:i32,delta:i32)->bool{
        let g=Self::geo(hwnd);if y<HEADLINE||y>=g.h-FOOT{return false}
        let y=y-HEADLINE+self.offset.get();let index=self.rows.borrow().iter().position(|r|r.h>0&&(r.top..r.top+r.h).contains(&y)&&matches!(&r.measure,Measured::Table(_)));
        if let Some(i)=index{self.pan(hwnd,i,delta);true}else{false}
    }
    unsafe fn anchor(&self,hwnd:HWND,key:&str){
        if key==data::ANCHOR_PREFIX{if self.returns.borrow().len()>=64{self.returns.borrow_mut().remove(0);}self.returns.borrow_mut().push(self.offset.get());self.scroll_to(hwnd,0);return}
        let Some(index)=self.blocks.iter().position(|b|b.matches_anchor(key))else{return};
        if let Block::Album{items,slideshow:true,..}=&self.blocks[index]{if let Some(at)=items.iter().position(|v|v.caption.anchors.iter().any(|s|s==key)){self.slides.borrow_mut().insert(index,at);}}
        if self.returns.borrow().len()>=64{self.returns.borrow_mut().remove(0);}self.returns.borrow_mut().push(self.offset.get());
        let mut open=self.open.borrow_mut();
        for (i,b) in self.blocks.iter().enumerate().take(index){if matches!(b,Block::Details{end,..} if *end>index){open.insert(i);}}
        drop(open);self.jump.set(Some(index));self.invalidate_layout(hwnd);
    }
    unsafe fn click(&self,hwnd:HWND,px:i32,py:i32) {
        if !self.valid(){EndDialog(hwnd,0);return}
        let g=Self::geo(hwnd);let (x,y)=(g.hit_unit(px),g.hit_unit(py));
        if y>=g.h-FOOT {
            if x<140 {let previous=self.returns.borrow_mut().pop();if let Some(previous)=previous{self.scroll_to(hwnd,previous);}else{EndDialog(hwnd,0);}}
            else if x>=g.w-180 {self.result.replace(Some(self.url.into()));EndDialog(hwnd,0);}
            return;
        }
        if y<HEADLINE {return;}
        let (x,y)=(px,py);
        let action=self.targets.borrow().iter().rev().find(|h|x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom).map(|h|h.action.clone());
        match action{
            Some(Click::Link(url)) if url.starts_with(data::ANCHOR_PREFIX)=>self.anchor(hwnd,&url),
            Some(Click::Link(url)) if safe_url(&url)=>{self.result.replace(Some(url));EndDialog(hwnd,0);}
            Some(Click::Reveal(key,span)) if !self.protected=>{
                self.disclosed.borrow_mut().entry(key).or_default().insert(span);self.invalidate_layout(hwnd);
            }
            Some(Click::Details(i))=>{let mut open=self.open.borrow_mut();if !open.remove(&i){open.insert(i);}drop(open);self.invalidate_layout(hwnd);}
            Some(Click::Visual(i,j))=>self.show_visual(hwnd,i,j),
            Some(Click::Direct(i))=>self.request_direct(hwnd,i),
            Some(Click::AlbumPage(i,delta))=>{
                if let Some(Block::Album{items,..})=self.blocks.get(i){let mut slides=self.slides.borrow_mut();let current=slides.entry(i).or_default();*current=(*current as i32+delta).clamp(0,items.len().saturating_sub(1)as i32)as usize;drop(slides);self.invalidate_layout(hwnd);}
            }
            Some(Click::Map(i))=>self.request_map(hwnd,i),
            Some(Click::Pan(i,delta))=>self.pan(hwnd,i,delta),
            _=>{}
        }
    }
}
unsafe extern "system" fn reader_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize {
    if msg==WM_INITDIALOG {
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);
        SetWindowTextW(hwnd,w!("Hadal · Instant View"));
        let reader=&*(lp as *const Reader);
        let mut anchor:RECT=zeroed();GetWindowRect(reader.app.hwnd,&mut anchor);
        let dpi=GetDpiForWindow(reader.app.hwnd).max(96) as i32;
        let w=scale(720,dpi).min((anchor.right-anchor.left).max(scale(440,dpi)));
        let h=scale(740,dpi).min((anchor.bottom-anchor.top).max(scale(360,dpi)));
        let r=crate::gdi::owner_popup(reader.app.hwnd,w,h);
        SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER);
        crate::visual_system::dialog_theme(hwnd);SetTimer(hwnd,READER_TIMER,900,None);SetFocus(hwnd);return 0;
    }
    let raw=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Reader;
    if raw.is_null(){return 0;}
    let r=&*raw;
    match msg {
        WM_PAINT=>{
            let mut ps:PAINTSTRUCT=zeroed();
            let dc=BeginPaint(hwnd,&mut ps);
            paint_buffered(dc,ps.rcPaint,|dc|r.draw(hwnd,dc));
            EndPaint(hwnd,&ps);
        }
        WM_GETMINMAXINFO=>{
            let m=&mut *(lp as *mut MINMAXINFO);
            let dpi=GetDpiForWindow(hwnd).max(96) as i32;
            m.ptMinTrackSize.x=scale(360,dpi);
            m.ptMinTrackSize.y=scale(320,dpi);
        }
        WM_SIZE|WM_DPICHANGED=>{
            if msg==WM_DPICHANGED{let area=*(lp as *const RECT);SetWindowPos(hwnd,null_mut(),area.left,area.top,area.right-area.left,area.bottom-area.top,SWP_NOZORDER|SWP_NOACTIVATE);}
            r.size.set((0,0));InvalidateRect(hwnd,null(),0);
        }
        WM_MOUSEWHEEL|WM_MOUSEHWHEEL=>{
            let delta=((wp>>16) as i16 as i32)*2/3;
            let g=Reader::geo(hwnd);let mut p=POINT{x:lp as i16 as i32,y:(lp>>16) as i16 as i32};
            ScreenToClient(hwnd,&mut p);
            if msg==WM_MOUSEHWHEEL||wp&4!=0{
                r.pan_at(hwnd,g.unit(p.y),if msg==WM_MOUSEHWHEEL{delta}else{-delta});
            }else{r.scroll_to(hwnd,r.offset.get()-delta);}
        },
        WM_VSCROLL=>{
            let step=match (wp & 0xffff) as i32 {
                SB_LINEUP=>-36,SB_LINEDOWN=>36,
                SB_PAGEUP=>-Reader::visible_height(Reader::geo(hwnd)),
                SB_PAGEDOWN=>Reader::visible_height(Reader::geo(hwnd)),
                SB_TOP=>-r.total.get(),SB_BOTTOM=>r.total.get(),
                SB_THUMBTRACK|SB_THUMBPOSITION=>{
                    let mut info:SCROLLINFO=zeroed();info.cbSize=std::mem::size_of::<SCROLLINFO>() as u32;
                    info.fMask=SIF_TRACKPOS;GetScrollInfo(hwnd,SB_VERT,&mut info);
                    info.nTrackPos-r.offset.get()
                },_=>0
            };
            r.scroll_to(hwnd,r.offset.get()+step);
        }
        WM_KEYDOWN=>{
            let delta=match wp as u16 {
                VK_ESCAPE=>{EndDialog(hwnd,0);return 1;}
                VK_BACK=>{let offset=r.returns.borrow_mut().pop();if let Some(offset)=offset{r.scroll_to(hwnd,offset);}return 1;},
                VK_UP=>-36,VK_DOWN=>36,VK_PRIOR=>-Reader::visible_height(Reader::geo(hwnd)),
                VK_NEXT=>Reader::visible_height(Reader::geo(hwnd)),VK_HOME=>-r.total.get(),VK_END=>r.total.get(),_=>0
            };
            if delta!=0 {r.scroll_to(hwnd,r.offset.get()+delta);}
        }
        WM_LBUTTONUP=>{r.click(hwnd,lp as i16 as i32,(lp>>16) as i16 as i32);}
        WM_TIMER if wp==READER_TIMER=>{
            // No paint polling when idle, but close immediately on lock, chat
            // switch or changed access even when there are no pending images.
            if !r.valid(){r.cancel_direct();EndDialog(hwnd,0);}else{r.map_result(hwnd);r.direct_result(hwnd);if r.waiting.get(){InvalidateRect(hwnd,null(),0);}}
        }
        WM_COMMAND if (wp&0xffff)==IDCANCEL as usize=>{EndDialog(hwnd,0);}
        WM_CLOSE=>{EndDialog(hwnd,0);}
        WM_DESTROY=>{r.cancel_direct();KillTimer(hwnd,READER_TIMER);if r.pending_map.take().is_some(){r.app.article_map_reset();}}
        WM_ERASEBKGND=>return 1,
        _=>return 0
    }
    1
}


#[cfg(test)]
#[test]
fn plain_page_cache_version_scope_and_ttl(){
    let blocks=Page::parse(&json!({"@type":"webPageInstantView","blocks":[{"@type":"pageBlockParagraph","text":{"@type":"richTextPlain","text":"Synthetic public text"}}]}));
    let mut entry=PageCache::new("p",1,2,3,"https://example.test/a",4,&blocks).expect("plain paragraph cache");
    assert!(entry.matches("p",1,2,3,"https://example.test/a",4));
    assert!(!entry.matches("p",1,2,3,"https://example.test/a",5));
    assert!(!entry.matches("other",1,2,3,"https://example.test/a",4));
    assert!(!entry.matches("p",1,2,99,"https://example.test/a",4));
    entry.created=std::time::Instant::now()-CACHE_TTL;
    assert!(!entry.matches("p",1,2,3,"https://example.test/a",4));
}

#[cfg(test)]
#[test]
fn complex_page_cache_uses_reloadable_ids_and_bounds_allocations(){
    let f=|id|json!({"@type":"file","id":id,"size":12345,"local":{"is_downloading_completed":true,"path":"C:/synthetic/stale.jpg","can_be_downloaded":true}});
    let blocks=Page::parse(&json!({"@type":"webPageInstantView","is_full":true,"blocks":[
        {"@type":"pageBlockTable","cells":[[{"text":{"@type":"richTextBold","text":{"@type":"richTextPlain","text":"Table heading"}},"is_header":true}]]},
        {"@type":"pageBlockPhoto","photo":{"sizes":[{"width":400,"height":300,"type":"m","photo":f(7)}]},"caption":{"text":{"@type":"richTextPlain","text":"Synthetic"}}}
    ]}));
    let cache=PageCache::new("profile",1,2,3,"https://example.test/a",5,&blocks).expect("native complex cache");
    assert!(cache.blocks.iter().any(|b|matches!(b,Block::Table{..})));
    let item=cache.blocks.iter().find_map(|b|if let Block::Media{visual,..}=b{Some(visual)}else{None}).unwrap();
    assert_eq!(item.item.file.id,7);assert!(item.item.file.path.is_empty());assert_eq!(item.item.file.downloaded,0);assert!(item.item.can_download);
    assert!(item.thumb.as_ref().unwrap().path.is_empty());
    let giant=Page::parse(&json!({"@type":"webPageInstantView","blocks":(0..32).map(|_|json!({"@type":"pageBlockParagraph","text":{"@type":"richTextPlain","text":"🧭".repeat(4096)}})).collect::<Vec<_>>()}));
    assert!(PageCache::new("profile",1,2,3,"https://example.test/a",5,&giant).is_none());
}
