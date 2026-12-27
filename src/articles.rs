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
#[path="articles/post_body.rs"] pub(crate) mod post_body;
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
    pub(crate) fn rich_title(&self) -> &str {
        let title = self.title.trim();
        if title.is_empty() { "Статья" } else { title }
    }

    fn rich_summary(&self) -> &str {
        let summary = self.description.trim();
        if summary == self.rich_title() { "" } else { summary }
    }

    const TITLE_TOP: i32 = 2;
    const SUMMARY_GAP: i32 = 3;
    const READ_GAP: i32 = 6;
    pub(crate) const READ_HEIGHT: i32 = 30; // Shares its centre with the history timestamp.
    pub(crate) fn read_width() -> i32 {
        44 + (52 * i32::from(crate::visual_system::text_scale()) + 99) / 100
    }

    pub(crate) fn read_colors(t: &view::Theme, bg: u32) -> (u32, u32) {
        use crate::visual_system::{fixed_rgb, high_contrast, resolve};
        if high_contrast() { return (t.accent, t.on_accent) }
        let fill = crate::spoiler_data::mix(resolve(bg), resolve(t.accent), 36);
        (fixed_rgb(fill), t.accent)
    }

    // Two mirrored, bowed pages with a common spine. Rasterise at native DPI
    // so the action never depends on a particular version of an icon font.
    #[inline(never)]
    unsafe fn open_book(p: &Pen, rect: RECT, fill: u32, ink: u32) {
        use crate::visual_system::resolve;
        if RectVisible(p.dc, &rect) == 0 { return }
        let side = (rect.right - rect.left).max(1) | 1;
        let top = rect.top + (rect.bottom - rect.top - side + 1) / 2;
        let n = side.min(63) as usize;
        let scale = n as f32 / 17.0;
        let (paper, stroke) = (resolve(fill), resolve(ink));
        let mut tile = [0u32; 63 * 63];
        for i in 0..=n / 2 {
            let x = (n / 2 - i) as f32 / scale;
            let u = x - 4.3;
            let mid = 0.12 * u * u - 1.08;
            let slope = 0.24 * u;
            let normal = (1.0 + slope * slope).sqrt().recip();
            let dx = (x - 3.5).abs() - 3.5;
            for j in 0..n {
                let y = (j as f32 - (n / 2) as f32) / scale;
                let dy = ((y - mid).abs() - 5.05) * normal;
                let d = if dx > 0.0 && dy > 0.0 {
                    (dx * dx + dy * dy).sqrt()
                } else {
                    dx.max(dy).abs()
                };
                let cover = (0.5 + scale * (0.7 - d)).clamp(0.0, 1.0);
                let pixel = crate::spoiler_data::mix(paper, stroke, (255.0 * cover + 0.5) as u32);
                tile[j * n + i] = pixel;
                tile[j * n + n - 1 - i] = pixel;
            }
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = n as i32;
        info.bmiHeader.biHeight = -(n as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        StretchDIBits(p.dc, rect.left, top, side, side, 0, 0, n as i32, n as i32,
            tile.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
    }

    // Measure exactly once on a cold history row. The same bounded text,
    // face and wrapping rules are used at paint time, without parsing the
    // document, loading media or allocating a second copy of the message.
    unsafe fn card_lines(
        p: &Pen, text: &str, font: usize, [x, y, w, h]: [i32; 4], color: Option<u32>,
    ) -> i32 {
        if text.is_empty() || w <= 0 { return 0 }
        let mut words = [0u16; 512];
        let mut len = 0;
        for ch in text.chars() {
            if len + ch.len_utf16() > words.len() { break }
            let ch = if ch.is_control() { ' ' } else { ch };
            len += ch.encode_utf16(&mut words[len..]).len();
        }
        let old = SelectObject(p.dc, p.fonts.0[font]);
        let flags = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
        let mut area = p.g.rect(x, y, w, h);
        let height = if let Some(ink) = color {
            SetTextColor(p.dc, rgb(ink));
            DrawTextW(p.dc, words.as_ptr(), len as i32, &mut area, flags | DT_END_ELLIPSIS);
            h
        } else {
            let mut metrics: TEXTMETRICW = std::mem::zeroed();
            let line = if GetTextMetricsW(p.dc, &mut metrics) != 0 {
                metrics.tmHeight.max(1)
            } else {
                p.g.s(18).max(1)
            };
            // Rounding the two edges independently can lose a pixel at fractional DPI.
            area.right = area.left + (w * p.g.dpi / 96).max(1);
            DrawTextW(p.dc, words.as_ptr(), len as i32, &mut area, flags | DT_CALCRECT);
            let pixels = (area.bottom - area.top).clamp(line, 2 * line);
            (pixels * 96 + p.g.dpi - 1) / p.g.dpi
        };
        SelectObject(p.dc, old);
        height
    }

    /// Total and title heights, in logical pixels, for the current text scale.
    pub(crate) unsafe fn rich_card_size(&self, p: &Pen, width: i32) -> (u8, u8) {
        let area = [0, 0, width, 0];
        let title = Self::card_lines(p, self.rich_title(), NAME, area, None);
        let summary = Self::card_lines(p, self.rich_summary(), SUB, area, None);
        let body = if summary > 0 { Self::SUMMARY_GAP + summary } else { 0 };
        let h = Self::TITLE_TOP + title + body + Self::READ_GAP + Self::READ_HEIGHT;
        (h.min(255) as u8, title.min(255) as u8)
    }

    pub(crate) unsafe fn paint_rich_card(
        &self, p: &Pen, t: &view::Theme, [x, y, w, h]: [i32; 4], bg: u32,
        title_height: u8, interactive: bool,
    ) {
        if RectVisible(p.dc, &p.g.rect(x, y, w, h)) == 0 { return }
        let th = i32::from(title_height);
        let button_y = y + h - Self::READ_HEIGHT;
        let title_y = y + Self::TITLE_TOP;
        Self::card_lines(p, self.rich_title(), NAME, [x, title_y, w, th], Some(t.ink));
        let top = title_y + th + Self::SUMMARY_GAP;
        let summary_h = button_y - Self::READ_GAP - top;
        if summary_h > 0 {
            Self::card_lines(p, self.rich_summary(), SUB, [x, top, w, summary_h], Some(t.soft));
        }
        Self::read_button(p,t,[x,button_y,w,Self::READ_HEIGHT],bg,interactive);
    }

    unsafe fn read_button(p:&Pen,t:&view::Theme,[x,button_y,w,height]:[i32;4],bg:u32,interactive:bool) {
        if interactive {
            let width = w.min(Self::read_width());
            let (fill, ink) = Self::read_colors(t, bg);
            let book = if crate::visual_system::text_scale() > 110 { 19 } else { 17 };
            p.pill(x, button_y + 1, width, height - 2, (height - 2) / 2, fill, bg);
            let (left, right) = if width >= Self::read_width() - 4 {
                Self::open_book(p, p.g.rect(x + 12, button_y, book, height), fill, ink);
                (book + 18, 11)
            } else {
                (4, 4)
            };
            p.text(x + left, button_y, width - left - right, height, "Читать", BOLD, ink, DT_CENTER);
        } else {
            p.text(x, button_y, w, height, "Статья", BOLD, t.secondary, DT_LEFT);
        }
    }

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
    pub(crate) unsafe fn show_markdown_page(&self,page:&Value,session:&crate::article_media::Session,fmt:&Value)->Result<(),String> {
        let (draft,photos)=session.preview(self,ReaderMode::Preview.owner(self.hwnd),fmt)?;
        let blocks=Page::parse_draft(page,draft);
        if blocks.is_empty(){return Err("В статье нет блоков для просмотра.".into())}
        let mut reader=Reader::new(self,blocks,"",true,0,0);
        reader.local_photos=photos;
        reader.open_reader();
        Ok(())
    }

    pub(crate) unsafe fn display_rich_message(&self,page:&Value,chat:i64,id:i64,protected:bool,revision:u64,profile:&str) {
        let blocks=Page::parse(page);
        if blocks.is_empty(){self.alert("В статье нет доступных блоков.");return}
        self.busy.set(true);
        let action=Reader::run(self,blocks,"",protected,chat,id);
        self.busy.set(self.locked.get());
        if let Some(link)=action {self.article_external(&link,chat,id,revision,profile);}
    }

    pub unsafe fn toggle_link_preview(&self) {
        if self.article_mode(){self.open_markdown_editor();return}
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
        if preview.rich.is_some(){self.open_rich_message(id,false);return true;}
        self.ui.borrow_mut().rich_pending=None;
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
        if ex["op"]=="rich_article"{self.rich_article_event(v);return true;}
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

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum ReaderMode { Instant, Message, Preview }
impl ReaderMode {
    fn source(url:&str,chat:i64,message:i64)->Self{
        if !url.is_empty(){Self::Instant}else if chat==0&&message==0{Self::Preview}else{Self::Message}
    }
    fn label(self)->&'static str{
        match self{Self::Instant=>"Instant View",Self::Message=>"Статья Telegram",Self::Preview=>"Предпросмотр статьи"}
    }
    fn link(self,url:&str)->bool{
        if let Some(key)=url.strip_prefix(data::ANCHOR_PREFIX){
            return key.len()<=320&&key.len()%2==0&&key.bytes().all(|c|c.is_ascii_hexdigit())
        }
        self!=Self::Preview&&data::article_link(url)
    }
    fn original(self,url:&str)->bool{self==Self::Instant&&safe_url(url)}
    unsafe fn owner(self,main:HWND)->HWND{
        if self==Self::Preview&&IsWindowEnabled(main)==0{
            let active=GetActiveWindow();
            if !active.is_null()&&active!=main&&IsWindow(active)!=0&&IsWindowEnabled(active)!=0
                &&GetAncestor(active,GA_ROOTOWNER)==main{return active}
        }
        main
    }
}

// Every inset is shared by measurement, paint and hit testing. Markers stay
// outside the DirectWrite run so they do not move UTF-16 spoiler boundaries.
#[derive(Clone,Copy)]
struct TextFrame{gutter:i32,inset:i32,top:i32,bottom:i32}
impl TextFrame{
    fn new(kind:Kind,width:i32,marker:i32,language:bool)->Self{
        let gutter=if marker>0{(marker+10).clamp(22,(width/3).clamp(22,116))}else{0};
        let (inset,top,bottom)=match kind{
            Kind::Code if language=>(16,35,13),
            Kind::Code|Kind::Formula=>(16,13,13),
            Kind::Quote=>(18,10,7),
            Kind::Actions=>(12,9,9),
            Kind::Title|Kind::Section(1)=>(0,0,1),
            Kind::Heading|Kind::Section(_)=>(0,4,1),
            _=>(0,0,1),
        };
        Self{gutter,inset,top,bottom}
    }
    fn width(self,w:i32)->i32{(w-self.gutter-2*self.inset).max(12)}
}
enum Measured { Empty, Text(Layout,TextFrame), Details(Layout), Table(Grid), Album{area:i32,captions:Vec<(usize,Layout)>} }
struct Row{top:i32,h:i32,measure:Measured}
struct GridCell{layout:Layout,rect:[i32;4],text_x:i32,text_y:i32}
struct Grid{cells:Vec<GridCell>,width:i32,height:i32,columns:Vec<i32>,pad:i32}
impl Grid {
    fn measured(g:Geo,table:&data::Table,columns:Vec<i32>,pad:i32,vertical:i32,
        mut layout:impl FnMut(usize,&data::TableCell,Kind,i32,f32)->Layout) -> Self {
        let mut heights=vec![20+2*vertical;table.rows];
        let mut cells=Vec::with_capacity(table.cells.len());
        for (i,c) in table.cells.iter().enumerate(){
            let start=columns[c.col];
            let w=columns[c.col+c.span_x]-start;
            let kind=if c.header{Kind::Section(6)}else{Kind::Detail};
            let size=if table.compact{14.}else{15.};
            let l=layout(i,c,kind,w-2*pad,size);
            let h=Reader::logical_height(g,&l)+2*vertical;
            if c.span_y==1{heights[c.row]=heights[c.row].max(h);}
            cells.push(GridCell{layout:l,rect:[start,0,w,h],text_x:pad,text_y:vertical});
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
            let text_w=(cell.layout.width*96+g.dpi-1)/g.dpi;
            let text_h=Reader::logical_height(g,&cell.layout);
            cell.text_x=match c.align.as_str(){
                "pageBlockHorizontalAlignmentCenter"=>(cell.rect[2]-text_w)/2,
                "pageBlockHorizontalAlignmentRight"=>cell.rect[2]-text_w-pad,
                "pageBlockHorizontalAlignmentLeft"=>pad,
                _ if c.rich.rtl=>cell.rect[2]-text_w-pad,_=>pad,
            }.max(pad);
            cell.text_y=match c.valign.as_str(){
                "pageBlockVerticalAlignmentMiddle"=>(cell.rect[3]-text_h)/2,
                "pageBlockVerticalAlignmentBottom"=>cell.rect[3]-text_h-vertical,
                _=>vertical,
            }.max(vertical);
        }
        Grid{cells,width:columns.last().copied().unwrap_or(0),height:*ys.last().unwrap_or(&0),columns,pad}
    }

    // Natural widths for short labels, with a reading floor for long prose.
    // Spread integer remainders across the grid. A fitting grid must end at
    // the exact viewport edge, including at fractional DPI.
    fn columns(natural:&[i32],width:i32,compact:bool,scale:u16)->Vec<i32>{
        let scaled=|n:i32|(n*i32::from(scale)+50)/100;
        let floor=scaled(if compact{38}else{48});
        let wrap=scaled(if compact{72}else{84});
        let ceiling=scaled(if compact{196}else{244});
        let mut minimum=0;
        let mut preferred=0;
        for &n in natural{
            minimum+=n.clamp(floor,wrap);
            preferred+=n.clamp(floor,ceiling);
        }
        let stretch=(width-preferred).max(0);
        let flexible=(preferred-minimum).max(1);
        let available=(width-minimum).clamp(0,flexible);
        let mut widths=Vec::with_capacity(natural.len()+1);
        let mut base=0;let mut grow=0;
        widths.push(0);
        for (i,&n) in natural.iter().enumerate(){
            let min=n.clamp(floor,wrap);
            base+=min;
            grow+=n.clamp(floor,ceiling)-min;
            let extra=i64::from(grow)*i64::from(available)/i64::from(flexible);
            widths.push(base+extra as i32+stretch*(i+1)as i32/natural.len()as i32);
        }
        widths
    }
}
fn article_date(timestamp:i64)->String {
    live::day(timestamp).map(|(yy,m,d)|format!("{d:02}.{m:02}.{yy} · {}",live::time(timestamp))).unwrap_or_default()
}

fn reader_tint(base:u32,overlay:u32,percent:u32)->u32{
    use crate::visual_system::{fixed_rgb,high_contrast,resolve};
    if high_contrast(){return base}
    let (a,b)=(resolve(base),resolve(overlay));
    let mix=|n:u32|((((a>>n)&255)*(100-percent)+((b>>n)&255)*percent+50)/100)<<n;
    fixed_rgb(mix(16)|mix(8)|mix(0))
}
unsafe fn hairline(dc:HDC,r:RECT,color:u32){
    if r.right<=r.left||r.bottom<=r.top{return}
    SetDCBrushColor(dc,rgb(color));
    FillRect(dc,&RECT{top:r.bottom-1,..r},GetStockObject(DC_BRUSH));
}
#[derive(Clone)]
enum Click { Back, Top, Link(String), Reveal(RichKey,Disclosure), Details(usize), Visual(usize,usize), Direct(usize), AlbumPage(usize,i32), Map(usize), Pan(usize,i32) }
#[derive(Clone)]
struct Target{r:RECT,action:Click}

struct Reader<'a> {
    app: &'a App,
    local_photos:crate::article_media::Locks,
    local_pixels:RefCell<crate::pictures::Cache>,
    mode:ReaderMode,
    owner:HWND,
    blocks: Vec<Block>,
    url: &'a str,
    protected: bool,
    profile: Option<String>,
    model_profile:String,
    me:i64,
    chat:i64,
    message:i64,
    revision:u64,
    returns:RefCell<Vec<i32>>,
    rows: RefCell<Vec<Row>>,
    offset: Cell<i32>,
    total: Cell<i32>,
    size: Cell<(i32,i32,u16)>,
    dirty:Cell<bool>,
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
    focus:Cell<Option<usize>>,
    jump:Cell<Option<RichKey>>,
}
const HEADLINE: i32 = 56;
const TABLE_PAN_HEIGHT:i32=40;
const READER_TIMER: usize = crate::timer_ids::ARTICLE;
impl Drop for Reader<'_>{
    fn drop(&mut self){
        if self.protected{
            for block in &mut self.blocks{block.wipe_cache_text();}
        }
    }
}
impl<'a> Reader<'a> {
    unsafe fn new(app:&'a App,blocks:Vec<Block>,url:&'a str,protected:bool,chat:i64,message:i64)->Self {
        let open=blocks.iter().enumerate().filter_map(|(i,b)|matches!(b,Block::Details{open:true,..}).then_some(i)).collect();
        let mode=ReaderMode::source(url,chat,message);
        let owner=mode.owner(app.hwnd);
        let protected=protected||mode==ReaderMode::Preview;
        let revision=if mode==ReaderMode::Preview{0}else{app.transfer_revision(chat,message)};
        let (model_profile,me)={let m=app.model.borrow();(m.profile.clone(),m.me)};
        Self {app,local_photos:Default::default(),local_pixels:Default::default(),mode,owner,blocks,url,protected,profile:app.profile().map(|p|p.id),model_profile,me,chat,message,revision,
            returns:Default::default(),rows:RefCell::new(Vec::new()),offset:Cell::new(0),total:Cell::new(0),
            size:Cell::new((0,0,0)),dirty:Cell::new(true),fonts:RefCell::new(None),result:RefCell::new(None),waiting:Cell::new(false),
            open:RefCell::new(open),disclosed:Default::default(),photos:Default::default(),slides:Default::default(),pending_map:Cell::new(None),
            direct_job:Default::default(),pans:Default::default(),targets:Default::default(),focus:Cell::new(None),jump:Cell::new(None)}
    }
    unsafe fn run(app: &'a App, blocks: Vec<Block>, url: &'a str, protected: bool,chat:i64,message:i64) -> Option<String> {
        Self::new(app,blocks,url,protected,chat,message).open_reader()
    }
    unsafe fn open_reader(self)->Option<String>{
        let reader=self;
        let app=reader.app;
        let (mode,owner)=(reader.mode,reader.owner);
        if !reader.valid(){return None}
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_VSCROLL;
        let template = [style, 0, 0, 0, 0, 0];
        let enabled=IsWindowEnabled(owner)!=0;
        DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,
            Some(reader_proc), (&reader as *const Reader) as isize);
        if enabled&&!app.locked.get()&&IsWindow(owner)!=0&&IsWindowEnabled(owner)==0{EnableWindow(owner,1);}
        reader.result.take().filter(|url|mode!=ReaderMode::Preview&&data::article_link(url)&&reader.valid())
    }
    unsafe fn geo(hwnd: HWND) -> Geo {
        let r=client(hwnd);
        Geo{side:0,..Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(hwnd).max(96) as i32)}
    }
    fn visible_height(g:Geo)->i32 {(g.h-HEADLINE).max(24)}
    fn page_end(rows:&[Row],page:i32)->i32{
        let Some(last)=rows.iter().rfind(|r|r.h>0)else{return 0};
        let end=last.top+last.h+28;
        if end<=page{return end}
        // On the last screen, leave a little extra space below the article
        // instead of a clipped line hanging under the header. Scroll positions
        // inside the article remain continuous and the last block stays whole.
        let start=end-page;
        let first=rows.partition_point(|r|r.top+r.h<=start);
        if let Some(row)=rows.get(first){
            let tail=row.top+row.h-start;
            if row.top<start&&row.top<last.top&&tail<=(page/8).min(40){return end+tail}
        }
        end
    }
    fn margin(g:Geo)->i32 {((g.w-656)/2).max((g.w/18).clamp(18,40))}
    fn text_room(g:Geo,depth:i32)->i32{(g.w-2*Self::margin(g)-depth*16).max(80)}
    fn depth(b:&Block)->i32{
        // Quote indentation already includes the vertical rule and its inset.
        if matches!(b,Block::Text{kind:Kind::Quote,..}){(b.depth()-1).max(0)}else{b.depth()}
    }
    fn gap(b:&Block)->i32{
        match b{
            Block::Text{content,..} if !content.marker.is_empty()=>5,
            Block::Text{kind:Kind::Title|Kind::Section(1),..}=>10,
            Block::Text{kind:Kind::Heading|Kind::Section(_),..}=>8,
            Block::Text{kind:Kind::Detail|Kind::Divider,..}|Block::Date{..}=>7,
            Block::Text{kind:Kind::Quote,..}=>10,
            Block::Media{..}|Block::Album{..}|Block::Map{..}=>8,
            _=>14,
        }
    }
    fn logical_height(g:Geo,l:&Layout)->i32 {((l.height*96+g.dpi-1)/g.dpi).max(20)}
    fn font(kind:Kind)->usize{match kind{
        Kind::Title|Kind::Section(1|2)=>TITLE,
        Kind::Heading|Kind::Section(_)=>NAME,
        Kind::Detail=>SUB,
        _=>BODY,
    }}
    fn point_size(kind:Kind)->f32{match kind{
        Kind::Title=>30.,Kind::Heading=>20.,
        Kind::Section(1)=>29.,Kind::Section(2)=>22.,Kind::Section(3)=>20.,
        Kind::Section(4)=>18.,Kind::Section(5)=>16.,Kind::Section(_)=>15.,
        Kind::Detail=>14.,Kind::Code|Kind::Actions=>15.,Kind::Body=>17.,_=>16.,
    }}
    unsafe fn rich(&self,dc:HDC,g:Geo,rich:&data::Rich,kind:Kind,width:i32,key:RichKey)->Layout{
        self.rich_sized(dc,g,rich,kind,width,key,Self::point_size(kind))
    }
    unsafe fn rich_sized(&self,dc:HDC,g:Geo,rich:&data::Rich,kind:Kind,width:i32,key:RichKey,size:f32)->Layout{
        let disclosed=self.disclosed.borrow();let empty=BTreeSet::new();
        if let Some(f)=self.fonts.borrow().as_ref(){SelectObject(dc,f.0[Self::font(kind)]);}
        let shown=disclosed.get(&key).unwrap_or(&empty);
        let format=rich.format(kind);
        let px=g.s(width.max(12));
        if self.mode==ReaderMode::Preview {
            // The author can reveal spoilers. Keep the draft out of the
            // raster cache and never resolve remote icons while previewing.
            Layout::new_sized(dc,&rich.text,&format,px,g.dpi,shown,false,true,size,false)
        } else {
            Layout::new_article(dc,&rich.text,&format,px,g.dpi,shown,self.protected,size)
        }
    }
    unsafe fn grid(&self,dc:HDC,g:Geo,table:&data::Table,width:i32,index:usize)->Grid{
        let pad=if table.compact{7}else if width<440{9}else{12};
        let vertical=if table.compact{5}else{8};
        let scale=crate::visual_system::text_scale();
        let mut natural=vec![0;table.cols];
        // Only sample single-column cells. There is one DirectWrite layout
        // per cell, shared by display and hit testing, even on a narrow view.
        if let Some(fonts)=self.fonts.borrow().as_ref(){
            let previous=SelectObject(dc,fonts.0[if table.compact{SUB}else{BODY}]);
            let mut sample=[0u16;48];
            for c in table.cells.iter().filter(|c|c.span_x==1&&c.row<24){
                if natural[c.col]>=320{continue}
                let mut n=0;
                for ch in c.rich.text.encode_utf16().take(sample.len()){
                    if ch==10||ch==13{break}
                    sample[n]=ch;n+=1;
                }
                if n==0{continue}
                let mut extent:SIZE=zeroed();
                if GetTextExtentPoint32W(dc,sample.as_ptr(),n as i32,&mut extent)!=0{
                    natural[c.col]=natural[c.col].max(g.unit(extent.cx)+2*pad+4);
                }
            }
            SelectObject(dc,previous);
        }
        let columns=Grid::columns(&natural,width,table.compact,scale);
        Grid::measured(g,table,columns,pad,vertical,|i,c,kind,w,size| {
            self.rich_sized(dc,g,&c.rich,kind,w,(index,i),size)
        })
    }
    unsafe fn layout(&self,hwnd: HWND,dc:HDC,g:Geo) {
        let size=(g.w,g.dpi,crate::visual_system::text_scale());
        let previous=self.size.replace(size);
        let full=previous!=size;
        if !self.dirty.replace(false)&&!full{return}
        if (previous.1,previous.2)!=(size.1,size.2){self.fonts.replace(Some(Fonts::new(g.dpi)));}
        let fonts=self.fonts.borrow();let f=fonts.as_ref().unwrap();
        let pen=Pen{dc,g,fonts:f,underlay:None};
        let mut y=if g.w<480{18}else{22};
        let mut rows=self.rows.borrow_mut();
        // A disclosure, a slide change or a new anchor only affects the
        // associated layout and its following offsets, never the whole page.
        let mut old=std::mem::replace(&mut *rows,Vec::with_capacity(self.blocks.len())).into_iter();
        let open=self.open.borrow();let mut hidden_until=0;
        for (i,b) in self.blocks.iter().enumerate() {
            let previous=old.next();
            if i<hidden_until{rows.push(Row{top:y,h:0,measure:Measured::Empty});continue}
            if let Block::Details{end,..}=b{if !open.contains(&i){hidden_until=*end;}}
            if let Some(mut row)=previous.filter(|r|!full&&r.h>0){
                row.top=y;y=y.saturating_add(row.h+Self::gap(b));rows.push(row);continue
            }
            let width=Self::text_room(g,Self::depth(b));
            let (h,measure)=match b {
                Block::Media{visual,..}=>{
                    let item=&visual.item;
                    let local=self.mode==ReaderMode::Preview && self.local_photos.contains_key(&item.file.path);
                    let h=if self.protected && !local||matches!(item.kind,crate::reader_media_data::Kind::Audio|crate::reader_media_data::Kind::Voice|crate::reader_media_data::Kind::Document){72}
                        else if item.width>0&&item.height>0{(i64::from(width)*i64::from(item.height)/i64::from(item.width)).clamp(96,312)as i32+34}
                        else{(width*2/3).clamp(128,300)+34};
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
                    let start=self.slides.borrow().get(&i).copied().unwrap_or(0).min(items.len().saturating_sub(1));
                    let step=if *slideshow{1}else{4};
                    let area=if *slideshow{if self.protected{72}else{(width*2/3).clamp(140,330)}}
                        else{let tile=if self.protected{72}else{(width/3).clamp(96,180)};if items.len()-start>2{2*tile+8}else{tile}};
                    let mut h=area+if items.len()>step{48}else{0};
                    let mut captions=vec![];
                    for (at,item) in items.iter().enumerate().skip(start).take(step){
                        if item.caption.text.trim().is_empty(){continue}
                        let caption=self.rich(dc,g,&item.caption,Kind::Detail,width-if *slideshow{16}else{42},(i,at));
                        h+=Self::logical_height(g,&caption)+8;
                        captions.push((at,caption));
                    }
                    (h,Measured::Album{area,captions})
                }
                Block::Map{point,..}=>(if self.protected{72}else{((width as i64*point.height as i64/point.width.max(1)as i64)as i32).clamp(116,280)},Measured::Empty),
                Block::Date{..}=>(22,Measured::Empty),
                Block::Anchor{..}=>(0,Measured::Empty),
                Block::Text{kind:Kind::Divider,..}=>(12,Measured::Empty),
                Block::Text{content,kind,..}=>{
                    if content.text.is_empty(){(0,Measured::Empty)}else{
                        let marker=match content.marker.as_str(){
                            ""=>0,"•"=>6,"☑"|"☐"=>16,label=>pen.label_width(label,BOLD,24),
                        };
                        let frame=TextFrame::new(*kind,width,marker,!content.language.is_empty());
                        let l=self.rich(dc,g,content,*kind,frame.width(width),(i,usize::MAX));
                        (Self::logical_height(g,&l)+frame.top+frame.bottom,Measured::Text(l,frame))
                    }
                }
                Block::Details{content,..}=>{
                    let l=self.rich(dc,g,content,Kind::Section(5),width-52,(i,usize::MAX));
                    ((Self::logical_height(g,&l)+16).max(44),Measured::Details(l))
                }
                Block::Table{table,..}=>{
                    let grid=self.grid(dc,g,table,width,i);
                    (grid.height+if grid.width>width{TABLE_PAN_HEIGHT}else{0},Measured::Table(grid))
                }
                Block::Link{label,..}=>{
                    let words:Vec<u16>=label.encode_utf16().collect();
                    SelectObject(dc,f.0[BOLD]);let mut r=g.rect(0,0,width,0);
                    DrawTextW(dc,words.as_ptr(),words.len() as i32,&mut r,DT_WORDBREAK|DT_NOPREFIX|DT_CALCRECT|DT_EDITCONTROL);
                    (((r.bottom*96 +g.dpi-1)/g.dpi).max(20)+8,Measured::Empty)
                }
            };
            rows.push(Row{top:y,h,measure});
            if h>0{y=y.saturating_add(h+Self::gap(b));}
        }
        self.total.set(Self::page_end(&rows,Self::visible_height(g)));
        let offset=self.jump.take().and_then(|(i,part)|{
            let row=rows.get(i)?;
            let mut top=row.top;
            match &row.measure{
                Measured::Table(grid)=>if let Some(cell)=grid.cells.get(part){
                    let width=Self::text_room(g,self.blocks[i].depth());
                    self.pans.borrow_mut().insert(i,cell.rect[0].min((grid.width-width).max(0)));
                    top+=cell.rect[1];
                },
                Measured::Album{area,captions} if part!=usize::MAX=>{
                    if let Some(at)=captions.iter().position(|(idx,_)|*idx==part){
                        top+=*area;
                        for (_,l) in &captions[..at]{top+=Self::logical_height(g,l)+8;}
                    }
                }
                _=>{}
            }
            Some(top)
        }).unwrap_or(self.offset.get());
        drop(rows);self.scroll_to(hwnd,offset);
    }
    unsafe fn scroll_to(&self,hwnd:HWND,offset:i32) {
        let g=Self::geo(hwnd);
        let page=Self::visible_height(g);
        self.offset.set(offset.clamp(0,(self.total.get()-page).max(0)));
        self.clear_hits();
        let info=SCROLLINFO{cbSize:std::mem::size_of::<SCROLLINFO>() as u32,
            fMask:SIF_RANGE|SIF_PAGE|SIF_POS,nMin:0,nMax:(self.total.get()-1).max(0),
            nPage:page as u32,nPos:self.offset.get(),nTrackPos:0};
        windows_sys::Win32::UI::Controls::SetScrollInfo(hwnd,SB_VERT,&info,1);
        InvalidateRect(hwnd,null(),0);
    }
    fn clear_hits(&self){self.focus.set(None);self.targets.borrow_mut().clear();}
    fn invalidate_layout(&self,hwnd:HWND,changed:Option<usize>){
        if let Some(i)=changed{if let Some(row)=self.rows.borrow_mut().get_mut(i){row.h=0;}}
        self.dirty.set(true);self.clear_hits();unsafe{InvalidateRect(hwnd,null(),0);}
    }
    fn clipped(mut r:RECT,clip:RECT)->Option<RECT>{
        r.left=r.left.max(clip.left);r.top=r.top.max(clip.top);r.right=r.right.min(clip.right);r.bottom=r.bottom.min(clip.bottom);
        (r.right>r.left&&r.bottom>r.top).then_some(r)
    }
    fn add_hit(hits:&mut Vec<Target>,r:RECT,clip:RECT,action:Click){
        if let Some(r)=Self::clipped(r,clip){hits.push(Target{r,action});}
    }
    unsafe fn paint_rich(&self,p:&Pen,layout:&Layout,r:RECT,viewport:RECT,ink:u32,bg:u32,key:RichKey,hits:&mut Vec<Target>)->bool{
        let Some(viewport)=Self::clipped(r,viewport)else{return false};
        let mut links=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];
        let customs=layout.draw(p,r,viewport,ink,bg,&mut links,&mut spoilers,&mut covers,&mut dates,key.0 as u64^key.1 as u64,0);
        let rich=match self.blocks.get(key.0){
            Some(Block::Text{content,..}|Block::Details{content,..})=>Some(content),
            Some(Block::Table{table,..})=>table.cells.get(key.1).map(|c|&c.rich),
            Some(Block::Album{items,..})=>items.get(key.1).map(|v|&v.caption),
            _=>None,
        };
        for link in links{
            let explicit=matches!(link.kind,crate::links::Kind::Url{hidden:true});
            if !explicit&&(rich.is_some_and(|r|r.buttons)||link.url.starts_with(data::ANCHOR_PREFIX)){continue}
            let url=match link.kind{
                crate::links::Kind::User(id) if id>0=>format!("tg://user?id={id}"),
                crate::links::Kind::Url{..}=>link.url,
                _=>continue,
            };
            if self.mode.link(&url){Self::add_hit(hits,link.rect,viewport,Click::Link(url));}
        }
        if self.mode==ReaderMode::Preview||!self.protected{for (r,key_disclosure) in spoilers{Self::add_hit(hits,r,viewport,Click::Reveal(key,key_disclosure));}}
        let mut waiting=false;
        if !self.protected&&self.app.preferences.get().effective_thumbnails(){
            for (id,rect) in customs{if !self.app.custom_emoji_preview(p,id,rect,bg){waiting=true;}}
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
        let bar=if max>0{TABLE_PAN_HEIGHT}else{0};
        // The navigator occupies a separate row. It scrolls with the table
        // and can never cover column headings or a link underneath it.
        if max>0&&Self::clipped(g.rect(x,y,w,bar),viewport).is_some(){
            let first=grid.columns.partition_point(|&v|v<=pan).max(1);
            let last=grid.columns.partition_point(|&v|v<pan+w).min(table.cols);
            let label=if w<292{format!("{first}–{last} из {}",table.cols)}
                      else{format!("Столбцы {first}–{last} из {}",table.cols)};
            p.text(x+42,y,w-84,bar,&label,SUB,t.secondary,DT_CENTER);
            let step=(w*2/3).max(64);
            for (edge,glyph,delta,enabled) in [(x,"\u{e76b}",-step,pan>0),(x+w-40,"\u{e76c}",step,pan<max)]{
                if enabled{
                    p.pill(edge+4,y+4,32,32,16,t.field,t.base);
                    Self::add_hit(hits,g.rect(edge,y,40,bar),viewport,Click::Pan(index,delta));
                }
                p.text(edge,y,40,bar,glyph,TINY_ICON,if enabled{t.accent}else{t.soft},DT_CENTER);
            }
        }
        let Some(clip)=Self::clipped(g.rect(x,y+bar,w,h-bar),viewport)else{return false};
        let saved=SaveDC(p.dc);if saved==0{return false}
        IntersectClipRect(p.dc,clip.left,clip.top,clip.right,clip.bottom);
        let stripe=reader_tint(t.base,t.field,32);
        let rule=if crate::visual_system::high_contrast(){t.soft}else{reader_tint(t.base,t.line,70)};
        for (j,cell) in grid.cells.iter().enumerate(){
            let [cx,cy,cw,ch]=cell.rect;
            let left=x+cx-pan;let top=y+bar+cy;
            let r=g.rect(left,top,cw,ch);
            let Some(cell_clip)=Self::clipped(r,clip)else{continue};
            let c=&table.cells[j];
            let background=if table.striped&&!c.header&&c.row%2==1{stripe}else{t.base};
            if background!=t.base{p.fill(left,top,cw,ch,background);}
            if table.border||c.header{hairline(p.dc,r,if c.header&&!crate::visual_system::high_contrast(){t.line}else{rule});}
            let rect=g.rect(left+cell.text_x,top+cell.text_y,(cw-cell.text_x-grid.pad).max(12),ch-cell.text_y);
            let ink=if c.header{t.accent}else{t.ink};
            SelectObject(p.dc,p.fonts.0[if c.header{BOLD}else{SUB}]);
            waiting|=self.paint_rich(p,&cell.layout,rect,cell_clip,ink,background,(index,j),hits);
        }
        RestoreDC(p.dc,saved);
        waiting
    }
    unsafe fn paint_visual(&self,p:&Pen,t:&view::Theme,v:&data::Visual,key:(usize,usize),[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        let g=p.g;let mut waiting=false;
        if Self::clipped(g.rect(x,y,w,h),viewport).is_none(){return false}
        p.pill(x,y,w,h,14,t.field,t.base);
        let hidden=v.spoiler&&!self.photos.borrow().contains(&key);
        let heavy=matches!(v.item.kind,crate::reader_media_data::Kind::Audio|crate::reader_media_data::Kind::Voice|crate::reader_media_data::Kind::Document);
        if hidden{
            p.text(x+6,y+5,w-12,h-10,if self.protected{"Скрытое медиа"}else{"Показать спойлер"},BOLD,if self.protected{t.secondary}else{t.accent},DT_CENTER);
        }else{
            let mut painted=false;
            if self.mode==ReaderMode::Preview && !heavy && v.item.file.id==0 {
                let path=&v.item.file.path;
                if let Some(guard)=self.local_photos.get(path) {
                    let mut pixels=self.local_pixels.borrow_mut();
                    painted=pixels.paint_locked(self.app.hwnd,p.dc,path,g.rect(x,y,w,h-34),
                        crate::pictures::Shape::Image(g.s(12)),guard);
                    waiting=!painted&&!pixels.failed(path);
                }
            }
            if !self.protected&&!heavy&&self.app.preferences.get().effective_thumbnails(){
                if let Some(thumb)=v.thumb.as_ref(){painted=self.app.preview(p,thumb,[x,y,w,h-34],12);waiting=!painted&&!self.app.decode_failed(thumb);}
            }
            let label=match v.item.kind{crate::reader_media_data::Kind::Photo=>"Фото",crate::reader_media_data::Kind::Video=>"▶ Видео",crate::reader_media_data::Kind::Animation=>"▶ Анимация",crate::reader_media_data::Kind::Audio=>"♫ Аудиозапись",crate::reader_media_data::Kind::Voice=>"▶ Голосовое",crate::reader_media_data::Kind::Document=>"Документ",_=>"Медиа"};
            if heavy{
                p.text(x+12,y+7,w-24,28,&v.item.name,BOLD,t.ink,DT_LEFT);
                p.text(x+12,y+35,w-24,h-42,label,SUB,if self.protected{t.secondary}else{t.accent},DT_LEFT);
            }else{
                if !painted{p.text(x+8,y+5,w-16,h-39,label,BOLD,t.secondary,DT_CENTER);}
                let action=if self.mode==ReaderMode::Preview && v.item.file.id==0 {v.item.name.as_str()}
                    else if self.mode==ReaderMode::Preview{"Без загрузки"}else if self.protected{"Защищено"}else{"Открыть"};
                p.text(x+6,y+h-34,w-12,32,action,SUB,if self.protected{t.secondary}else{t.accent},DT_CENTER);
            }
        }
        if !self.protected{
            Self::add_hit(hits,g.rect(x,y,w,h),viewport,Click::Visual(key.0,key.1));
            if !hidden&&self.mode==ReaderMode::Instant{if let Some(url)=&v.url{
                p.pill(x+w-34,y+6,28,26,6,t.field,t.base);p.text(x+w-34,y+6,28,26,"↗",BOLD,t.accent,DT_CENTER);
                Self::add_hit(hits,g.rect(x+w-34,y+6,28,26),viewport,Click::Link(url.clone()));
            }}
        }
        waiting
    }
    unsafe fn paint_direct(&self,p:&Pen,t:&view::Theme,embed:&data::DirectEmbed,index:usize,[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        if self.mode!=ReaderMode::Instant{return false}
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
                if let Some(thumb)=embed.poster.as_ref(){painted=self.app.preview(p,thumb,[x,y,w,h-footer],6);waiting=!painted&&!self.app.decode_failed(thumb);}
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
        if self.mode!=ReaderMode::Instant||self.protected||!self.valid(){return}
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
            let title=format!("{} · {}",v.item.name,self.mode.label());let caption=v.masked_caption();
            let valid=||self.valid();
            let action=self.app.reader_media_view(hwnd,v.item.clone(),&title,&caption,false,at>0,at+1<visuals.len(),&valid,&||{});
            match action{crate::native_reader_media::ResultAction::Prev if at>0=>at-=1,crate::native_reader_media::ResultAction::Next if at+1<visuals.len()=>at+=1,_=>break}
            if visuals[at].spoiler&&!self.photos.borrow().contains(&(index,at)){
                if !modal::guarded_confirm(hwnd,self.mode.label(),"Следующее вложение скрыто спойлером. Показать его?","Показать",&||self.valid()){break}
                self.photos.borrow_mut().insert((index,at));
            }
            if let Block::Album{slideshow,..}=block{self.slides.borrow_mut().insert(index,if *slideshow{at}else{at/4*4});}
        }
        if matches!(block,Block::Album{..}){self.invalidate_layout(hwnd,Some(index));}
        else{InvalidateRect(hwnd,null(),0);}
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
            self.app.article_map_reset();self.pending_map.set(None);modal::notice(hwnd,self.mode.label(),"Не удалось запросить карту.");
        }
        InvalidateRect(hwnd,null(),0);
    }
    unsafe fn map_result(&self,hwnd:HWND){
        let Some((token,_))=self.pending_map.get()else{return};
        let result={let mut state=self.app.article_map.borrow_mut();if state.as_ref().is_some_and(|p|p.token==token&&p.owner==hwnd&&p.result.is_some()){state.take().and_then(|p|p.result)}else{None}};
        let Some(result)=result else{return};self.pending_map.set(None);
        match result{Ok(item) if self.valid()&&!self.protected=>{let valid=||self.valid();self.app.reader_media_view(hwnd,item,"Карта Telegram","",false,false,false,&valid,&||{});},Err(e)=>{modal::notice(hwnd,self.mode.label(),&e);},_=>{}}
        InvalidateRect(hwnd,null(),0);
    }
    fn valid(&self)->bool {
        if self.app.locked.get()||self.app.profile().map(|p|p.id)!=self.profile{return false}
        let Ok(m)=self.app.model.try_borrow()else{return false};
        if m.stream||m.profile!=self.model_profile||m.me!=self.me{return false}
        // A local draft is tied to the editor and account, never to a row
        // that happens to be selected under the modal dialog.
        if self.mode==ReaderMode::Preview{return unsafe{IsWindow(self.owner)!=0}}
        if self.profile.is_none()||m.current_id()!=Some(self.chat)||self.app.transfer_revision(self.chat,self.message)!=self.revision{return false}
        let Ok(resume)=self.app.resume.try_borrow()else{return false};
        let policy=&resume.dev_archive.policy;
        if policy.view_denied(self.chat)||(!self.protected&&policy.denied(self.chat)){return false}
        m.row(self.message).is_some_and(|r|r.data.chat_id==self.chat&&!r.data.restricted&&!r.data.local_deleted
            &&r.data.article.as_ref().is_some_and(|p|match self.mode{
                ReaderMode::Message=>p.rich.is_some(),
                ReaderMode::Instant=>p.rich.is_none()&&p.url==self.url,
                ReaderMode::Preview=>false,
            })&&(self.protected||(!r.data.protected&&!m.selected().is_some_and(|c|c.private))))
    }
    fn progress(offset:i32,extent:i32,span:i32)->i32{
        if offset<=0||extent<=0||span<=0{return 0}
        (i64::from(offset.min(extent))*i64::from(span)/i64::from(extent))as i32
    }
    unsafe fn header(&self,p:&Pen,t:&view::Theme,hits:&mut Vec<Target>){
        let g=p.g;
        let clip=g.rect(0,0,g.w,HEADLINE);
        p.fill(0,0,g.w,HEADLINE,t.rail);
        let edge=if g.w<480{8}else{14};
        let center=(HEADLINE-2)/2;
        let text_x=edge+52;
        let mut right=g.w-edge;
        let returning=!self.returns.borrow().is_empty();
        p.pill(edge+3,center-19,38,38,19,if returning{t.picked}else{t.field},t.rail);
        p.text(edge,center-22,44,44,"\u{e72b}",ICON,if returning{t.accent}else{t.ink},DT_CENTER);
        Self::add_hit(hits,g.rect(edge,center-22,44,44),clip,Click::Back);
        if self.mode.original(self.url){
            let label_width=p.label_width("Оригинал",BOLD,36);
            let named=right-text_x>label_width+206;
            let width=if named{label_width+48}else{44};
            right-=width;
            let inset=if named{0}else{4};
            p.pill(right+inset,center-18,width-2*inset,36,18,t.picked,t.rail);
            if named{p.text(right+14,center-18,label_width+2,36,"Оригинал",BOLD,t.accent,DT_LEFT);}
            let icon_x=if named{right+width-32}else{right+10};
            p.text(icon_x,center-18,24,36,"\u{e8a7}",TINY_ICON,t.accent,DT_CENTER);
            Self::add_hit(hits,g.rect(right,center-22,width,44),clip,Click::Link(self.url.into()));
            right-=8;
        }
        let extent=(self.total.get()-Self::visible_height(g)).max(0);
        let offset=self.offset.get().clamp(0,extent);
        if extent>0&&offset>0{
            let progress=format!("{}%",Self::progress(offset,extent,100));
            let label_width=p.label_width(&progress,SUB,36);
            let numbered=right-text_x>=label_width+200;
            let width=if numbered{label_width+46}else{44};
            right-=width;
            let inset=if numbered{0}else{4};
            p.pill(right+inset,center-18,width-2*inset,36,18,t.field,t.rail);
            if numbered{p.text(right+12,center-18,label_width+2,36,&progress,SUB,t.secondary,DT_LEFT);}
            let icon_x=right+width-(if numbered{32}else{34});
            p.text(icon_x,center-18,24,36,"\u{e74a}",TINY_ICON,t.accent,DT_CENTER);
            Self::add_hit(hits,g.rect(right,center-22,width,44),clip,Click::Top);
        }
        let space=(right-text_x-8).max(0);
        let mut label=self.mode.label();
        if p.label_width(label,NAME,44)>space{
            label=match self.mode{ReaderMode::Preview=>"Предпросмотр",ReaderMode::Message=>"Статья",ReaderMode::Instant=>label};
        }
        if self.mode==ReaderMode::Instant||returning{
            let host=self.url.split_once("://").map_or(self.url,|(_,rest)|rest).split(['/', '?', '#']).next().unwrap_or("");
            p.text(text_x,center-23,space,24,label,BOLD,t.ink,DT_LEFT);
            p.text(text_x,center+1,space,21,if returning{"Назад к ссылке"}else{host},SMALL,t.secondary,DT_LEFT);
        }else{
            p.text(text_x,center-22,space,44,label,if p.label_width(label,NAME,44)>space{BOLD}else{NAME},t.ink,DT_LEFT);
        }
        if extent>0{
            p.fill(0,HEADLINE-2,g.w,2,t.field);
            let filled=Self::progress(offset,extent,g.w);
            if filled>0{p.fill(0,HEADLINE-2,filled,2,t.accent);}
        }else{
            hairline(p.dc,clip,t.field);
        }
    }
    unsafe fn body_text(&self,p:&Pen,t:&view::Theme,content:&data::Rich,kind:Kind,l:&Layout,frame:TextFrame,
            index:usize,[x,y,w,h]:[i32;4],viewport:RECT,hits:&mut Vec<Target>)->bool{
        let g=p.g;
        let label_w=frame.gutter;
        let surface_w=w-label_w;
        let surface_x=if content.rtl{x}else{x+label_w};
        if label_w>0{
            let marker_x=if content.rtl{x+surface_w+6}else{x};
            let line=(Self::point_size(kind)*1.35*crate::visual_system::text_scale()as f32/100.).round()as i32;
            let top=y+frame.top;
            match content.marker.as_str(){
                "•"|"·"|"‣"=>{
                    let dot=if crate::visual_system::text_scale()>115{6}else{5};
                    p.pill(marker_x+(label_w-6-dot)/2,top+(line-dot)/2,dot,dot,dot/2,t.accent,t.base);
                }
                "☑"|"☐"=>p.text(marker_x,top,label_w-6,line,if content.marker=="☑"{"\u{e73a}"}else{"\u{e739}"},TINY_ICON,t.accent,DT_CENTER),
                _=>p.text(marker_x,top,label_w-6,line,&content.marker,BOLD,t.accent,if content.rtl{DT_LEFT}else{DT_RIGHT}),
            }
        }
        let background=match kind{
            Kind::Code|Kind::Formula=>{
                let bg=if kind==Kind::Code&&crate::visual_system::wallpaper_allowed(){t.bubble}else{t.field};
                p.pill(surface_x,y,surface_w,h,16,bg,t.base);
                if !content.language.is_empty(){
                    p.text(surface_x+frame.inset,y+8,surface_w-2*frame.inset,22,&content.language,SMALL,t.accent,DT_LEFT);
                }
                bg
            }
            Kind::Quote=>{
                let rail=if content.rtl{surface_x+surface_w-3}else{surface_x};
                p.pill(rail,y+5,3,h-8,1,t.accent,t.base);
                t.base
            }
            Kind::Actions=>{p.pill(surface_x,y,surface_w,h,16,t.field,t.base);t.field}
            _=>t.base,
        };
        let width=frame.width(w);
        let extra=(width-g.unit(l.width)).max(0);
        let shift=if kind==Kind::Actions{match content.align{-1=>0,1=>extra,_=>extra/2}}
            else if content.rtl&&kind!=Kind::Code{extra}else{0};
        let r=g.rect(surface_x+frame.inset+shift,y+frame.top,width-shift,h-frame.top-frame.bottom);
        SelectObject(p.dc,p.fonts.0[Self::font(kind)]);
        let color=if matches!(kind,Kind::Detail|Kind::Quote){t.secondary}else{t.ink};
        self.paint_rich(p,l,r,viewport,color,background,(index,usize::MAX),hits)
    }
    unsafe fn draw(&self,hwnd:HWND,dc:HDC) {
        if !self.valid(){EndDialog(hwnd,0);return}
        // WM_PAINT, a direct GetDC and WM_PRINTCLIENT must all use the same
        // client coordinates. Preserve the caller's origin and update clip.
        let saved=SaveDC(dc);
        if saved==0{return}
        SetBkMode(dc,TRANSPARENT as i32);
        SetTextAlign(dc,TA_LEFT|TA_TOP|TA_NOUPDATECP);
        SelectObject(dc,GetStockObject(NULL_PEN));
        SelectObject(dc,GetStockObject(DC_BRUSH));
        let mut g=Self::geo(hwnd);
        let changing=self.dirty.get()||self.size.get()!=(g.w,g.dpi,crate::visual_system::text_scale());
        self.layout(hwnd,dc,g);
        // SetScrollInfo may have added or removed the nonclient scrollbar
        // during reflow. Use the resulting client width on this very frame.
        if changing{
            let next=Self::geo(hwnd);
            if next.w!=g.w{g=next;self.layout(hwnd,dc,g);}
        }
        let bounds=client(hwnd);
        IntersectClipRect(dc,0,0,bounds.right,bounds.bottom);
        SetDCBrushColor(dc,rgb(view::theme().base));
        FillRect(dc,&bounds,GetStockObject(DC_BRUSH));
        self.draw_client(dc,g);
        RestoreDC(dc,saved);
    }
    unsafe fn draw_client(&self,dc:HDC,g:Geo){
        let fonts=self.fonts.borrow();let Some(f)=fonts.as_ref() else {return;};
        let t=view::theme();
        let p=Pen{dc,g,fonts:f,underlay:None};
        let mut hits=vec![];
        self.header(&p,&t,&mut hits);
        let saved=SaveDC(dc);
        if saved==0{return}
        let viewport=g.rect(0,HEADLINE,g.w,Self::visible_height(g));
        IntersectClipRect(dc,viewport.left,viewport.top,viewport.right,viewport.bottom);
        let rows=self.rows.borrow();
        let mut waiting=false;
        let top=self.offset.get();let bottom=top+Self::visible_height(g);
        let first=rows.partition_point(|r|r.top+r.h<=top);
        for (i,row) in rows.iter().enumerate().skip(first).take_while(|(_,r)|r.top<bottom) {
            if row.h==0{continue}
            let b=&self.blocks[i];let depth=Self::depth(b);
            let x=Self::margin(g)+depth*16;let y=HEADLINE+row.top-top;let w=Self::text_room(g,depth);let h=row.h;
            match (b,&row.measure) {
                (Block::Media{visual,..},_)=>{
                    waiting|=self.paint_visual(&p,&t,visual,(i,0),[x,y,w,h],viewport,&mut hits);
                }
                (Block::DirectEmbed{embed,..},_)=>{
                    waiting|=self.paint_direct(&p,&t,embed,i,[x,y,w,h],viewport,&mut hits);
                }
                (Block::Album{items,slideshow,..},Measured::Album{area,captions})=>{
                    if items.is_empty(){continue}
                    let step=if *slideshow{1}else{4};
                    let start=self.slides.borrow().get(&i).copied().unwrap_or(0).min(items.len().saturating_sub(1));
                    let area=*area;
                    if *slideshow{
                        waiting|=self.paint_visual(&p,&t,&items[start],(i,start),[x,y,w,area],viewport,&mut hits);
                    }else{
                        let tile_w=if items.len()-start==1{w}else{(w-8)/2};
                        let tile_h=if items.len()-start>2{(area-8)/2}else{area};
                        for (j,visual) in items.iter().enumerate().skip(start).take(4){
                            let k=j-start;
                            let span=if k==2&&items.len()-start==3{w}else{tile_w};
                            let r=[x+(k%2)as i32*(tile_w+8),y+(k/2)as i32*(tile_h+8),span,tile_h];
                            waiting|=self.paint_visual(&p,&t,visual,(i,j),r,viewport,&mut hits);
                        }
                    }
                    let mut line=y+area;
                    if items.len()>step{
                        let footer=line+6;line+=48;
                        p.pill(x,footer,w,36,16,t.field,t.base);
                        p.text(x,footer,44,36,"\u{e76b}",TINY_ICON,if start>0{t.accent}else{t.soft},DT_CENTER);
                        p.text(x+w-44,footer,44,36,"\u{e76c}",TINY_ICON,if start+step<items.len(){t.accent}else{t.soft},DT_CENTER);
                        let label=if *slideshow{format!("{} из {}",start+1,items.len())}else{format!("{}–{} из {}",start+1,(start+step).min(items.len()),items.len())};
                        p.text(x+44,footer,w-88,36,&label,SUB,t.ink,DT_CENTER);
                        if start>0{Self::add_hit(&mut hits,g.rect(x,footer-4,44,44),viewport,Click::AlbumPage(i,-(step as i32)));}
                        if start+step<items.len(){Self::add_hit(&mut hits,g.rect(x+w-44,footer-4,44,44),viewport,Click::AlbumPage(i,step as i32));}
                    }
                    for (at,c) in captions{
                        let caption_h=Self::logical_height(g,c);
                        let gutter=if *slideshow{8}else{34};
                        if !*slideshow{p.text(x,line+6,28,21,&format!("{}.",at+1),SMALL,t.accent,DT_RIGHT);}
                        let width=w-gutter-8;
                        let shift=if items[*at].caption.rtl{(width-g.unit(c.width)).max(0)}else{0};
                        waiting|=self.paint_rich(&p,c,g.rect(x+gutter+shift,line+6,width-shift,caption_h),viewport,t.secondary,t.base,(i,*at),&mut hits);
                        line+=caption_h+8;
                    }
                }
                (Block::Map{point,..},_)=>{
                    p.pill(x,y,w,h,8,t.field,t.base);
                    let label=if self.pending_map.get().is_some_and(|(_,idx)|idx==i){"Загрузка карты… · отменить"}else if self.mode==ReaderMode::Preview{"Место на карте"}else if self.protected{"Карта защищена"}else{"Открыть карту Telegram ›"};
                    p.text(x+8,y+8,w-16,h/2,label,BOLD,if self.protected{t.secondary}else{t.accent},DT_CENTER);
                    p.text(x+8,y+h/2,w-16,h/2-8,&format!("{:.5}, {:.5} · масштаб {}",point.lat,point.lon,point.zoom),SUB,t.secondary,DT_CENTER);
                    if !self.protected{Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Map(i));}
                }
                (Block::Date{timestamp,..},_)=>{
                    let label=article_date(*timestamp);
                    p.text(x,y,w,h,&label,SUB,t.secondary,DT_LEFT);
                }
                (Block::Text{kind:Kind::Divider,..},_)=>{
                    let color=if crate::visual_system::high_contrast(){t.soft}else{t.line};
                    hairline(dc,g.rect(x,y,w,h/2),color);
                }
                (Block::Text{content,kind,..},Measured::Text(l,frame))=>{
                    waiting|=self.body_text(&p,&t,content,*kind,l,*frame,i,[x,y,w,h],viewport,&mut hits);
                }
                (Block::Link{label,url,..},_)=>{
                    let words:Vec<u16>=label.encode_utf16().collect();
                    let enabled=self.mode.link(url);
                    SelectObject(dc,f.0[BOLD]);SetTextColor(dc,rgb(if enabled{t.accent}else{t.secondary}));
                    DrawTextW(dc,words.as_ptr(),words.len() as i32,&mut g.rect(x,y,w,h),DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL);
                    if enabled{Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Link(url.clone()));}
                }
                (Block::Details{content,..},Measured::Details(l))=>{
                    let expanded=self.open.borrow().contains(&i);
                    let background=if expanded{t.picked}else{t.field};
                    p.pill(x,y,w,h,14,background,t.base);
                    let icon=if content.rtl{x+w-38}else{x};
                    p.text(icon,y,38,h,if expanded{"\u{e70e}"}else{"\u{e70d}"},TINY_ICON,t.accent,DT_CENTER);
                    Self::add_hit(&mut hits,g.rect(x,y,w,h),viewport,Click::Details(i));
                    let shift=if content.rtl{(w-52-g.unit(l.width)).max(0)}else{0};
                    let left=if content.rtl{x+14+shift}else{x+38};
                    let line=Self::logical_height(g,l);
                    waiting|=self.paint_rich(&p,l,g.rect(left,y+(h-line)/2,w-52-shift,line),viewport,t.ink,background,(i,usize::MAX),&mut hits);
                }
                (Block::Table{table,..},Measured::Table(grid))=>{
                    waiting|=self.paint_grid(&p,&t,grid,table,i,[x,y,w,h],viewport,&mut hits);
                }
                _=>{}
            }
        }
        RestoreDC(dc,saved);
        if let Some(target)=self.focus.get().and_then(|i|hits.get(i)){
            let mut r=target.r;
            SetDCBrushColor(dc,rgb(t.accent));
            for _ in 0..g.s(2).max(1){
                FrameRect(dc,&r,GetStockObject(DC_BRUSH));
                InflateRect(&mut r,-1,-1);
            }
        }
        self.targets.replace(hits);
        self.waiting.set(waiting);
    }
    unsafe fn pan(&self,hwnd:HWND,index:usize,delta:i32){
        let g=Self::geo(hwnd);let rows=self.rows.borrow();
        let Some(Row{measure:Measured::Table(grid),..})=rows.get(index)else{return};
        let max=(grid.width-Self::text_room(g,self.blocks[index].depth())).max(0);
        let mut pans=self.pans.borrow_mut();let v=pans.entry(index).or_default();*v=(*v).clamp(0,max).saturating_add(delta).clamp(0,max);
        self.clear_hits();InvalidateRect(hwnd,null(),0);
    }
    unsafe fn pan_at(&self,hwnd:HWND,y:i32,delta:i32)->bool{
        let g=Self::geo(hwnd);if y<HEADLINE||y>=g.h{return false}
        let y=y-HEADLINE+self.offset.get();let index=self.rows.borrow().iter().position(|r|r.h>0&&(r.top..r.top+r.h).contains(&y)&&matches!(&r.measure,Measured::Table(_)));
        if let Some(i)=index{self.pan(hwnd,i,delta);true}else{false}
    }
    unsafe fn pan_visible(&self,hwnd:HWND,delta:i32){
        let target={
            let hits=self.targets.borrow();
            let at=self.focus.get().and_then(|i|hits.get(i)).and_then(|h|match &h.action{Click::Pan(i,_)=>Some(*i),_=>None});
            at.or_else(||hits.iter().find_map(|h|match &h.action{Click::Pan(i,d) if d.signum()==delta.signum()=>Some(*i),_=>None}))
        }.or_else(||{
            let g=Self::geo(hwnd);
            let start=self.offset.get();
            let end=start+Self::visible_height(g);
            self.rows.borrow().iter().enumerate().find_map(|(i,row)|{
                if row.top+row.h<=start||row.top>=end{return None}
                let Measured::Table(grid)=&row.measure else{return None};
                (grid.width>Self::text_room(g,self.blocks[i].depth())).then_some(i)
            })
        });
        if let Some(i)=target{self.pan(hwnd,i,delta);}
    }
    unsafe fn anchor(&self,hwnd:HWND,key:&str){
        if key==data::ANCHOR_PREFIX{if self.returns.borrow().len()>=64{self.returns.borrow_mut().remove(0);}self.returns.borrow_mut().push(self.offset.get());self.scroll_to(hwnd,0);return}
        let Some(index)=self.blocks.iter().position(|b|b.matches_anchor(key))else{return};
        let mut part=usize::MAX;
        let mut changed=None;
        match &self.blocks[index]{
            Block::Album{items,slideshow,..}=>if let Some(at)=items.iter().position(|v|v.caption.anchors.iter().any(|s|s==key)){
                self.slides.borrow_mut().insert(index,if *slideshow{at}else{at/4*4});
                part=at;changed=Some(index);
            },
            Block::Table{table,..}=>if let Some(at)=table.cells.iter().position(|c|c.rich.anchors.iter().any(|s|s==key)){part=at;},
            _=>{}
        }
        if self.returns.borrow().len()>=64{self.returns.borrow_mut().remove(0);}self.returns.borrow_mut().push(self.offset.get());
        let mut open=self.open.borrow_mut();
        for (i,b) in self.blocks.iter().enumerate().take(index){if matches!(b,Block::Details{end,..} if *end>index){open.insert(i);}}
        drop(open);self.jump.set(Some((index,part)));self.invalidate_layout(hwnd,changed);
    }
    fn hit(&self,x:i32,y:i32)->Option<usize>{
        self.targets.borrow().iter().rposition(|h|x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom)
    }
    unsafe fn next_focus(&self,hwnd:HWND,reverse:bool){
        let len=self.targets.borrow().len();
        if len==0{return}
        let i=match self.focus.get(){
            Some(i) if reverse=>(i+len-1)%len,
            Some(i)=>(i+1)%len,
            None if reverse=>len-1,None=>0,
        };
        self.focus.set(Some(i));InvalidateRect(hwnd,null(),0);
    }
    unsafe fn activate(&self,hwnd:HWND,target:Option<usize>){
        if !self.valid(){EndDialog(hwnd,0);return}
        let action=target.and_then(|i|self.targets.borrow().get(i).map(|h|h.action.clone()));
        match action{
            Some(Click::Back)=>{
                let previous=self.returns.borrow_mut().pop();
                if let Some(previous)=previous{self.scroll_to(hwnd,previous);}else{EndDialog(hwnd,0);}
            }
            Some(Click::Top)=>self.scroll_to(hwnd,0),
            Some(Click::Link(url)) if url.starts_with(data::ANCHOR_PREFIX)=>self.anchor(hwnd,&url),
            Some(Click::Link(url)) if self.mode.link(&url)=>{self.result.replace(Some(url));EndDialog(hwnd,0);}
            Some(Click::Reveal(key,span)) if self.mode==ReaderMode::Preview||!self.protected=>{
                self.disclosed.borrow_mut().entry(key).or_default().insert(span);self.invalidate_layout(hwnd,Some(key.0));
            }
            Some(Click::Details(i))=>{let mut open=self.open.borrow_mut();if !open.remove(&i){open.insert(i);}drop(open);self.invalidate_layout(hwnd,None);}
            Some(Click::Visual(i,j))=>self.show_visual(hwnd,i,j),
            Some(Click::Direct(i))=>self.request_direct(hwnd,i),
            Some(Click::AlbumPage(i,delta))=>{
                if let Some(Block::Album{items,..})=self.blocks.get(i){let mut slides=self.slides.borrow_mut();let current=slides.entry(i).or_default();*current=(*current as i32+delta).clamp(0,items.len().saturating_sub(1)as i32)as usize;drop(slides);self.invalidate_layout(hwnd,Some(i));}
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
        let reader=&*(lp as *const Reader);
        SetWindowTextW(hwnd,accounts::wide(&format!("Hadal · {}",reader.mode.label())).as_ptr());
        let mut anchor:RECT=zeroed();GetWindowRect(reader.owner,&mut anchor);
        let dpi=GetDpiForWindow(reader.owner).max(96) as i32;
        let w=scale(736,dpi).min((anchor.right-anchor.left).max(scale(440,dpi)));
        let h=scale(740,dpi).min((anchor.bottom-anchor.top).max(scale(360,dpi)));
        let r=crate::gdi::owner_popup(reader.owner,w,h);
        SetWindowPos(hwnd,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER);
        crate::visual_system::dialog_theme(hwnd);SetTimer(hwnd,READER_TIMER,900,None);SetFocus(hwnd);return 0;
    }
    let raw=GetWindowLongPtrW(hwnd,GWLP_USERDATA) as *const Reader;
    if raw.is_null(){return 0;}
    let r=&*raw;
    match msg {
        #[cfg(test)]
        WM_PRINTCLIENT=>r.draw(hwnd,wp as HDC),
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
            let g=Reader::geo(hwnd);
            if r.size.get()==(g.w,g.dpi,crate::visual_system::text_scale()){
                r.total.set(Reader::page_end(&r.rows.borrow(),Reader::visible_height(g)));
                r.scroll_to(hwnd,r.offset.get());
            }
            else{r.clear_hits();InvalidateRect(hwnd,null(),0);}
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
            if step!=0{r.scroll_to(hwnd,r.offset.get().saturating_add(step));}
        }
        WM_GETDLGCODE=>{
            SetWindowLongPtrW(hwnd,DWLP_MSGRESULT as i32,(DLGC_WANTALLKEYS|DLGC_WANTTAB|DLGC_WANTARROWS)as isize);
            return 1
        }
        WM_KEYDOWN=>{
            let delta=match wp as u16 {
                VK_ESCAPE=>{EndDialog(hwnd,0);return 1;}
                VK_BACK=>{let offset=r.returns.borrow_mut().pop();if let Some(offset)=offset{r.scroll_to(hwnd,offset);}return 1;},
                VK_TAB=>{r.next_focus(hwnd,GetKeyState(VK_SHIFT as i32)<0);return 1;}
                VK_RETURN=>{r.activate(hwnd,r.focus.get());return 1;}
                VK_SPACE if r.focus.get().is_some()=>{r.activate(hwnd,r.focus.get());return 1;}
                VK_SPACE=>Reader::visible_height(Reader::geo(hwnd))*if GetKeyState(VK_SHIFT as i32)<0{-1}else{1},
                VK_LEFT|VK_RIGHT=>{r.pan_visible(hwnd,if wp as u16==VK_LEFT{-160}else{160});return 1;}
                VK_UP=>-36,VK_DOWN=>36,VK_PRIOR=>-Reader::visible_height(Reader::geo(hwnd)),
                VK_NEXT=>Reader::visible_height(Reader::geo(hwnd)),VK_HOME=>-r.total.get(),VK_END=>r.total.get(),_=>0
            };
            if delta!=0 {r.scroll_to(hwnd,r.offset.get().saturating_add(delta));}
        }
        WM_SETCURSOR if lp as u16==HTCLIENT as u16=>{
            let mut cursor=POINT{x:0,y:0};
            GetCursorPos(&mut cursor);ScreenToClient(hwnd,&mut cursor);
            let shape=if r.hit(cursor.x,cursor.y).is_some(){IDC_HAND}else{IDC_ARROW};
            SetCursor(LoadCursorW(null_mut(),shape));return 1
        }
        WM_LBUTTONUP=>{
            if r.focus.take().is_some(){InvalidateRect(hwnd,null(),0);}
            r.activate(hwnd,r.hit(lp as i16 as i32,(lp>>16) as i16 as i32));
        }
        WM_TIMER if wp==READER_TIMER=>{
            // No paint polling when idle, but close immediately on lock, chat
            // switch or changed access even when there are no pending images.
            if !r.valid(){r.cancel_direct();EndDialog(hwnd,0);}
            else if r.mode==ReaderMode::Preview && r.waiting.get() && !r.local_photos.is_empty(){
                r.local_pixels.borrow_mut().drain();
                InvalidateRect(hwnd,null(),0);
            }
            else if !r.protected{r.map_result(hwnd);r.direct_result(hwnd);if r.waiting.get(){InvalidateRect(hwnd,null(),0);}}
        }
        WM_COMMAND if (wp&0xffff)==IDOK as usize=>{r.activate(hwnd,r.focus.get());}
        WM_COMMAND if (wp&0xffff)==IDCANCEL as usize=>{EndDialog(hwnd,0);}
        WM_CLOSE=>{EndDialog(hwnd,0);}
        WM_DESTROY=>{r.cancel_direct();KillTimer(hwnd,READER_TIMER);if r.pending_map.take().is_some(){r.app.article_map_reset();}}
        WM_ERASEBKGND=>return 1,
        _=>return 0
    }
    1
}


#[cfg(test)]
#[path="articles/native.rs"]
mod native;

#[cfg(test)]
#[test]
fn rich_message_reader_preview_has_no_external_route(){
    let preview=ReaderMode::source("",0,0);
    let message=ReaderMode::source("",-100,11);
    let article=ReaderMode::source("https://example.test/",-100,11);
    assert_eq!(preview,ReaderMode::Preview);
    assert_eq!(message,ReaderMode::Message);
    assert_eq!(article,ReaderMode::Instant);
    for mode in [preview,message,article]{
        assert!(mode.link(data::ANCHOR_PREFIX));
        assert!(mode.link(&data::anchor_key("Цитата №1").unwrap()));
        assert!(!mode.link(&format!("{}11?redirect=1",data::ANCHOR_PREFIX)));
        assert!(!mode.link("file:///C:/test"));
        assert!(!mode.link("javascript:bad"));
        assert!(!mode.original(""));
    }
    let url="https://example.test/";
    assert!(!preview.link(url)&&!preview.original(url));
    assert!(message.link(url)&&!message.original(url));
    assert!(article.link(url)&&article.original(url));
    let internal="tg://resolve?domain=example_name";
    assert!(message.link(internal)&&!message.original(internal));
    assert!(!preview.link(internal));
    assert!(!message.link("tg://resolve?domain=bad name"));
}

#[cfg(test)]
#[test]
fn rich_message_reader_table_fits_short_columns_and_keeps_wide_tables_scrollable(){
    for scale in [90,100,115,130]{
        for width in [349,353,365,656]{
            for sample in [[120,67,86],[235,190,230],[20,20,20]]{
                let columns=Grid::columns(&sample,width,false,scale);
                assert_eq!(columns.first(),Some(&0));
                assert_eq!(columns.last(),Some(&width));
                assert!(columns.windows(2).all(|pair|pair[0]<pair[1]));
            }
        }
        let wide=Grid::columns(&[192;12],353,false,scale);
        assert!(wide[12]>353);
        assert!(Grid::columns(&[192;12],353,true,scale)[12]<wide[12]);
    }
}

#[cfg(test)]
#[test]
fn rich_message_reader_progress_uses_the_scrollable_extent(){
    assert_eq!(Reader::progress(0,0,320),0);
    assert_eq!(Reader::progress(-1,180,320),0);
    assert_eq!(Reader::progress(90,180,320),160);
    assert_eq!(Reader::progress(180,180,320),320);
    assert_eq!(Reader::progress(i32::MAX,180,100),100);
    assert_eq!(Reader::progress(1_000_000_000,2_000_000_000,1400),700);
    let rows=[Row{top:0,h:48,measure:Measured::Empty},Row{top:60,h:300,measure:Measured::Empty}];
    assert_eq!(Reader::page_end(&rows,364)-364,48);
    assert_eq!(Reader::page_end(&rows,400),388);
}

#[cfg(test)]
#[test]
fn rich_message_reader_compact_text_frames_fit_nested_blocks(){
    let headings=(1..=6).map(|size|Reader::point_size(Kind::Section(size))).collect::<Vec<_>>();
    assert!(headings.windows(2).all(|s|s[0]>s[1]));
    for dpi in [96,120,144,192]{
        for width in [320,480,736,1410]{
            let g=Geo::from_pixels(scale(width,dpi),scale(488,dpi),dpi);
            let room=Reader::text_room(g,4);
            assert!(room+Reader::margin(g)*2+64<=g.w);
            assert!(room<=736);
            for kind in [Kind::Body,Kind::Quote,Kind::Section(1),Kind::Code,Kind::Formula,Kind::Actions]{
                let f=TextFrame::new(kind,room,300,true);
                assert!(f.width(room)>=72);
                assert_eq!(f.width(room)+2*f.inset+f.gutter,room);
            }
        }
    }
    assert!(TextFrame::new(Kind::Code,320,0,true).top>TextFrame::new(Kind::Code,320,0,false).top);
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
