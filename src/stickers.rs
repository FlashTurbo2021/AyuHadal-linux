//! Small native picker. TDLib owns sticker files; preview decode is bounded and
//! asynchronous via the same viewport-only thumbnail cache as chat media.
use super::*;
use crate::gdi::*;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Controls::{EM_GETSEL,EM_REPLACESEL};

const MAX_STICKERS: usize = 1024;
const MAX_EMOJI_CACHE: usize = 256;
const MAX_PENDING: usize = 24;
const CATALOG: &str = include_str!("../assets/emoji-catalog.tsv");

pub use crate::sticker_data::Sticker;
use crate::sticker_data::{number,send_request};
use crate::picker_layout::{self as layout, Grid, Band};
use crate::media::File;
#[path="picker_cache.rs"]mod requests;

pub const PICKER_SEARCH:usize=105;
pub const PICKER_SEARCH_TIMER:usize=crate::timer_ids::PICKER_SEARCH;
thread_local!{static PREVIEW_GEN:Cell<Option<u64>>=const{Cell::new(None)};}
pub(crate) fn preview_generation()->Option<u64>{PREVIEW_GEN.with(Cell::get)}
struct PickerPaint(Option<u64>);
impl PickerPaint{fn begin(gen:u64)->Self{Self(PREVIEW_GEN.with(|slot|slot.replace(Some(gen))))}}
impl Drop for PickerPaint{fn drop(&mut self){PREVIEW_GEN.with(|slot|slot.set(self.0));}}

const CATEGORIES:&[u8]=include_bytes!("../assets/emoji-categories.bin");
const CATEGORY_NAMES:[&str;9]=["Смайлы и эмоции","Люди и жесты","Животные и природа","Еда и напитки","Путешествия и места","Спорт и занятия","Предметы","Символы","Флаги"];
const CATEGORY_ICONS:[&str;9]=["😀","👋","🐻","🍔","🚀","⚽","💡","❤️","🏳️"];

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab { #[default] Emoji, Sticker, Gif }
impl Tab {
    fn index(self)->usize{match self{Self::Emoji=>0,Self::Sticker=>1,Self::Gif=>2}}
    fn sticker_type(self) -> &'static str {
        if self == Tab::Emoji { "stickerTypeCustomEmoji" } else { "stickerTypeRegular" }
    }
}

#[derive(Clone, Debug)]
struct Pack { id: i64, title: String, cover:Option<Sticker>, samples:Vec<Sticker>,installed:bool,archived:bool }
impl Pack{fn parse(x:&Value)->Option<Self>{let id=number(&x["id"]);if id==0{return None}let samples:Vec<_>=x["covers"].as_array().into_iter().flatten().filter_map(Sticker::parse).take(8).collect();Some(Self{id,title:x["title"].as_str().unwrap_or("Набор").chars().take(80).collect(),cover:samples.first().cloned(),samples,installed:x["is_installed"]==true,archived:x["is_archived"]==true})}}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Source { #[default] Recent, Favorite, Pack(i64), Search, Trending, Archived }
impl Source{fn catalog(self)->bool{matches!(self,Self::Trending|Self::Archived)}fn name(self)->&'static str{match self{Self::Trending=>"trending",Self::Archived=>"archived",_=>"other"}}}
fn picker_view_key(tab:Tab,source:Source)->Value{let t=match tab{Tab::Emoji=>"emoji",Tab::Sticker=>"sticker",Tab::Gif=>"gif"};let (s,id)=match source{Source::Recent=>("recent",0),Source::Favorite=>("favorite",0),Source::Pack(id)=>("pack",id),Source::Trending=>("trending",0),Source::Archived=>("archived",0),Source::Search=>("search",0)};json!([t,s,id.to_string()])}
fn picker_view_parse(v:&Value)->Option<(Tab,Source)>{
    let t=match v[0].as_str()?{"emoji"=>Tab::Emoji,"sticker"=>Tab::Sticker,"gif"=>Tab::Gif,_=>return None};
    let s=match v[1].as_str()?{"recent"=>Source::Recent,"favorite" if t==Tab::Sticker=>Source::Favorite,"pack" if t!=Tab::Gif=>{let id=number(&v[2]);if id==0{return None}Source::Pack(id)},"trending" if t!=Tab::Gif=>Source::Trending,"archived" if t!=Tab::Gif=>Source::Archived,_=>return None};Some((t,s))
}
#[derive(Clone)]
enum CellItem { Emoji(String), Sticker(Sticker), Pack(Pack), Gif(Gif),More }
#[derive(Clone,Debug)]
struct Gif {file:File, remote:String, thumb:Option<File>, width:i32, height:i32, duration:i32, inline:Option<(i64,String)>}
impl Gif {
    fn parse(value:&Value, inline:Option<(i64,String)>)->Option<Self>{
        Some(Self {file:File::parse(&value["animation"])?,remote:value["animation"]["remote"]["id"].as_str().filter(|s|s.len()<=4096).unwrap_or_default().into(),
            thumb:File::parse(&value["thumbnail"]["file"]),
            width:number(&value["width"]).clamp(0,4096) as i32,
            height:number(&value["height"]).clamp(0,4096) as i32,
            duration:number(&value["duration"]).clamp(0,900) as i32,inline})
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Section {Recent, Category(usize), UnicodeSearch, Items, Packs, PackPreview(usize), Gifs}
#[derive(Clone)]
struct SectionInfo {kind:Section, title:String, band:Band}
fn has_tone(emoji:&str)->bool {emoji.chars().any(|c|('\u{1f3fb}'..='\u{1f3ff}').contains(&c))}
fn base_tone(emoji:&str)->String{emoji.chars().filter(|c|!('\u{1f3fb}'..='\u{1f3ff}').contains(c)&&*c!='\u{fe0f}').collect()}

// The asset is immutable for the life of this binary. Keep strings borrowed
// from it, and normalize only entries that actually contain uppercase chars.
struct CatalogEntry { emoji: &'static str, tags: std::borrow::Cow<'static, str> }
struct CatalogIndex {
    entries: Vec<CatalogEntry>,
    groups: Vec<Vec<String>>,
    exact: std::collections::HashSet<&'static str>,
}
fn catalog_index() -> &'static CatalogIndex {
    static INDEX: std::sync::OnceLock<CatalogIndex> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        let mut data = CatalogIndex { entries:Vec::new(),groups:(0..9).map(|_|Vec::new()).collect(),exact:Default::default() };
        for (i,line) in CATALOG.lines().enumerate() {
            let Some((emoji,tags))=line.split_once('\t') else{continue};
            let normalized=tags.to_lowercase();
            let lower=if normalized==tags {std::borrow::Cow::Borrowed(tags)} else {std::borrow::Cow::Owned(normalized)};
            data.entries.push(CatalogEntry{emoji,tags:lower});
            data.exact.insert(emoji);
            if !has_tone(emoji) {
                if let Some(group)=CATEGORIES.get(i).and_then(|&n|data.groups.get_mut(n as usize)){group.push(emoji.into());}
            }
        }
        data
    })
}

#[derive(Clone,PartialEq,Eq)]struct StickerStamp{generation:u64,file:i64,custom:i64,set:i64,remote:String,rect:[i32;4]}
impl StickerStamp{fn new(generation:u64,s:&Sticker,rect:[i32;4])->Self{Self{generation,file:s.file.id,custom:s.custom,set:s.set,remote:s.remote.clone(),rect}}fn matches(&self,generation:u64,s:&Sticker,x:i32,y:i32)->bool{self.generation==generation&&self.file==s.file.id&&self.custom==s.custom&&self.set==s.set&&self.remote==s.remote&&crate::composer_geometry::contains(self.rect,x,y)}}
#[derive(Default)]
pub struct State {
    open: bool,
    pack_view:bool,
    tab: Tab,
    source: Source,
    query: String,
    scroll:i32,
    expanded:bool,
    last_source:Option<(Tab,Source)>,
    positions:VecDeque<(Tab,Source,i32)>,
    query_positions:VecDeque<(Tab,String,i32)>,
    tab_history:[Option<(Source,String)>;3],
    restore_scroll:Option<i32>,
    input:HWND,
    suppress_search:bool,
    hover:Option<(i32,i32)>,
    dragging:bool,
    recent_list:Vec<String>,
    groups:Vec<Vec<String>>,
    gifs:Vec<Gif>,
    gif_bot:i64,
    generation: u64,
    waiting: bool,
    message: String,
    pack_title: String,
    installed: Option<bool>,
    archived:bool,
    catalog_cursor:i64,
    catalog_more:bool,
    search_offset:usize,gif_offset:String,gif_seen:std::collections::BTreeSet<String>,search_more:bool,search_chat:Option<i64>,
    catalog_return:Option<Source>,
    packs: Vec<Pack>,
    items: Vec<Sticker>,
    filtered: Vec<String>,
    unicode_words:Vec<String>,
    unicode_matches:Vec<usize>,
    // Ordinary Unicode recents persist per profile; file IDs and custom emoji
    // metadata belong to the active TDLib session.
    recents: HashMap<String, VecDeque<String>>,
    cache: HashMap<i64, Sticker>,
    fifo: VecDeque<i64>,
    pending: HashMap<i64, Instant>,
    rejected: VecDeque<(i64, Instant)>,
    premium: bool,
    ready_stickers:Vec<StickerStamp>,
    requested_sticker:Option<(u64,i64,i64,i64)>,
    request_cache:requests::Cache,
    refresh_pending:bool,
    preview_key:Option<(u64,i32,i32,i32)>,
    preview_epoch:u64,
}

impl State {
    pub fn reset_session(&mut self) {
        let recent = std::mem::take(&mut self.recents);
        *self = Self::default();
        self.recents = recent;
    }
    fn cache(&mut self, sticker: Sticker) {
        if sticker.custom == 0 { return }
        let id = sticker.custom;
        self.pending.remove(&id);
        self.rejected.retain(|(n, _)| *n != id);
        self.fifo.retain(|n| *n != id);
        self.fifo.push_back(id);
        self.cache.insert(id, sticker);
        while self.fifo.len() > MAX_EMOJI_CACHE {
            if let Some(old) = self.fifo.pop_front() { self.cache.remove(&old); }
        }
    }
    fn reject(&mut self, id: i64) {
        self.pending.remove(&id);
        self.rejected.retain(|(n, _)| *n != id);
        self.rejected.push_back((id, Instant::now()));
        while self.rejected.len() > MAX_EMOJI_CACHE { self.rejected.pop_front(); }
    }
    fn search_unicode(&mut self, recent: &str) {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let mut out = Vec::new();
        self.recent_list=self.recents.get(recent).map(|r|r.iter().cloned().collect()).unwrap_or_default();
        let catalog=catalog_index();
        if words.is_empty() {
            self.unicode_words.clear();
            self.unicode_matches.clear();
            self.groups.clone_from(&catalog.groups);
            out.extend(self.recent_list.iter().cloned());
            out.extend(catalog.entries.iter().filter(|entry|!self.recent_list.iter().any(|e|e==entry.emoji)).map(|entry|entry.emoji.to_owned()));
        } else {
            // Search the compact catalog; the current input is synchronous,
            // while remote responses still use the existing generation guard.
            self.groups.clear();
            self.groups.resize_with(9,Vec::new);
            let matches=|i:usize|{
                let e=&catalog.entries[i];
                words.iter().all(|word|e.tags.contains(word)||e.emoji.contains(word))
            };
            // A new query can reuse the previous candidates only if it
            // logically implies every previous substring predicate.
            let narrowed=!self.unicode_words.is_empty()&&self.unicode_words.iter().all(|old|words.iter().any(|new|new.contains(old.as_str())));
            if narrowed{self.unicode_matches.retain(|&i|matches(i));}
            else{self.unicode_matches=(0..catalog.entries.len()).filter(|&i|matches(i)).collect();}
            self.unicode_words=words.iter().map(|w|(*w).to_owned()).collect();
            out.extend(self.unicode_matches.iter().map(|&i|catalog.entries[i].emoji.to_owned()));
        }
        self.filtered = out;
        self.scroll = 0;
    }
    fn sections(&self,p:Panel)->(Vec<SectionInfo>,i32) {
        let emoji=p.emoji_grid();
        let sticker=p.sticker_grid();
        let gif=p.gif_grid();
        let mut data:Vec<(Section,String,usize,Grid)>=Vec::new();
        let mut add=|kind,title:String,n,grid|{if n!=0{data.push((kind,title,n,grid))}};
        match self.tab {
            _ if self.source.catalog()=>{
                let title=if self.source==Source::Trending{"Популярные наборы"}else{"Архивированные наборы"};
                add(Section::Packs,title.into(),self.packs.len()+usize::from(self.catalog_more),sticker);
            }
            Tab::Emoji if self.source==Source::Pack(0) => {}, // invalid set never displayed
            Tab::Emoji if matches!(self.source,Source::Pack(_))=>{
                add(Section::Items,self.pack_title.clone(),self.items.len()+usize::from(self.source==Source::Search&&self.search_more),emoji);
            }
            Tab::Emoji=>{
                if self.query.is_empty(){
                    add(Section::Recent,"Недавние".into(),self.recent_list.len(),emoji);
                    for (i,list) in self.groups.iter().enumerate(){add(Section::Category(i),CATEGORY_NAMES[i].into(),list.len(),emoji);}
                    for (i,pack) in self.packs.iter().enumerate(){
                        add(Section::PackPreview(i),pack.title.clone(),pack.samples.len()+1,emoji);
                    }
                } else {
                    add(Section::UnicodeSearch,"Эмодзи".into(),self.filtered.len(),emoji);
                    add(Section::Items,"Пользовательские эмодзи".into(),self.items.len()+usize::from(self.source==Source::Search&&self.search_more),emoji);
                }
            }
            Tab::Sticker=>{
                let title=match self.source {Source::Recent=>"Недавние",Source::Favorite=>"Избранные",Source::Search=>"Результаты",Source::Pack(_)=>&self.pack_title,Source::Trending|Source::Archived=>"Наборы"};
                add(Section::Items,title.into(),self.items.len()+usize::from(self.source==Source::Search&&self.search_more),sticker);
                if matches!(self.source,Source::Recent|Source::Favorite){add(Section::Packs,"Мои наборы стикеров".into(),self.packs.len(),sticker);}
            }
            Tab::Gif=>add(Section::Gifs,if self.query.is_empty(){"Сохранённые GIF"}else{"Найденные GIF"}.into(),self.gifs.len()+usize::from(self.source==Source::Search&&self.search_more),gif),
        }
        let counts:Vec<_>=data.iter().map(|(_,_,n,g)|(*n,*g)).collect();
        let (bands,total)=layout::bands(&counts);
        (data.into_iter().zip(bands).map(|((kind,title,_,_),band)|SectionInfo{kind,title,band}).collect(),total)
    }
    fn cell(&self,kind:Section,index:usize)->Option<CellItem>{
        match kind {
            Section::Recent=>self.recent_list.get(index).cloned().map(CellItem::Emoji),
            Section::Category(i)=>self.groups.get(i)?.get(index).cloned().map(CellItem::Emoji),
            Section::UnicodeSearch=>self.filtered.get(index).cloned().map(CellItem::Emoji),
            Section::Items=>self.items.get(index).cloned().map(CellItem::Sticker).or_else(||(self.source==Source::Search&&self.search_more&&index==self.items.len()).then_some(CellItem::More)),
            Section::Packs=>self.packs.get(index).cloned().map(CellItem::Pack).or_else(||(self.source.catalog()&&self.catalog_more&&index==self.packs.len()).then_some(CellItem::More)),
            Section::PackPreview(i)=>{
                let pack=self.packs.get(i)?;
                if let Some(st)=pack.samples.get(index){Some(CellItem::Sticker(st.clone()))}
                else if index==pack.samples.len(){let mut p=pack.clone();p.cover=None;Some(CellItem::Pack(p))}
                else{None}
            }
            Section::Gifs=>self.gifs.get(index).cloned().map(CellItem::Gif).or_else(||(self.source==Source::Search&&self.search_more&&index==self.gifs.len()).then_some(CellItem::More)),
        }
    }
    fn remember_position(&mut self){
        if !self.pack_view{self.tab_history[self.tab.index()]=Some((self.source,self.query.clone()));self.last_source=Some((self.tab,if self.source==Source::Search{Source::Recent}else{self.source}));}
        if !self.query.is_empty()||self.source==Source::Search{if !self.query.is_empty(){self.query_positions.retain(|(t,q,_)|*t!=self.tab||*q!=self.query);self.query_positions.push_front((self.tab,self.query.clone(),self.scroll));self.query_positions.truncate(16);}return}
        self.positions.retain(|(t,s,_)|*t!=self.tab||*s!=self.source);self.positions.push_front((self.tab,self.source,self.scroll));self.positions.truncate(128);
        if !self.pack_view{self.last_source=Some((self.tab,self.source));}
    }
    pub(crate) fn picker_view_packet(&self)->Value{
        let mut positions=self.positions.clone();let last=if self.open&&!self.pack_view&&self.source!=Source::Search&&self.query.is_empty(){
            positions.retain(|(t,s,_)|*t!=self.tab||*s!=self.source);
            positions.push_front((self.tab,self.source,self.restore_scroll.unwrap_or(self.scroll)));Some((self.tab,self.source))
        }else{self.last_source};
        json!({"version":1,"expanded":self.expanded,"last":last.map(|(t,s)|picker_view_key(t,s)),"positions":positions.iter().take(128).map(|(t,s,p)|json!([picker_view_key(*t,*s),p.clamp(&0,&2_000_000)])).collect::<Vec<_>>()})
    }
    pub(crate) fn restore_picker_view(&mut self,v:&Value){
        if v["version"]!=1{return}self.expanded=v["expanded"]==true;self.last_source=picker_view_parse(&v["last"]);
        self.positions.clear();for row in v["positions"].as_array().into_iter().flatten().take(128){
            let Some((tab,source))=picker_view_parse(&row[0])else{continue};let Some(scroll)=row[1].as_i64().filter(|n|(0..=2_000_000).contains(n))else{continue};
            if !self.positions.iter().any(|(t,s,_)|*t==tab&&*s==source){self.positions.push_back((tab,source,scroll as i32));}
        }
    }
    fn saved_position(&self,source:Source)->Option<i32>{if source==Source::Search||!self.query.is_empty(){return self.query_positions.iter().find(|(t,q,_)|*t==self.tab&&*q==self.query).map(|(_,_,p)|*p)}self.positions.iter().find(|(t,s,_)|*t==self.tab&&*s==source).map(|(_,_,p)|*p)}
    fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.waiting = true;
        self.message.clear();
        self.scroll = 0;
        self.items.clear();
        self.gifs.clear();self.search_offset=0;self.gif_offset.clear();self.gif_seen.clear();self.search_more=false;self.search_chat=None;
        self.generation
    }
    pub fn saved_recents(&self, profile:&str)->Vec<String>{
        self.recents.get(profile).map(|items|items.iter().cloned().collect()).unwrap_or_default()
    }
    pub fn restore_recents(&mut self, profile:String, value:&Value){
        if let Some(items)=value.as_array(){
            for emoji in items.iter().take(36).rev().filter_map(Value::as_str){
                if !emoji.is_empty() && emoji.encode_utf16().count()<=64 &&
                   catalog_index().exact.contains(emoji) {
                    self.recent(profile.clone(),emoji.to_owned());
                }
            }
        }
    }
    fn recent(&mut self, profile: String, emoji: String) {
        if self.recents.len() >= 32 && !self.recents.contains_key(&profile) { self.recents.clear() }
        let row = self.recents.entry(profile).or_default();
        row.retain(|e| e != &emoji);
        row.push_front(emoji);
        row.truncate(36);
    }
}

#[derive(Clone, Copy)]
struct Panel { x:i32,y:i32,w:i32,h:i32 }
impl Panel {
    fn new(g: Geo, expanded:bool) -> Self {
        let (left,right)=g.axis();let avail=(right-left-20).max(240);
        let w=if expanded{avail.min(560)}else{avail.min(348)};
        let bottom=g.h-BOTTOM-g.extra-7;
        let avail_h=(bottom-HEAD-4).max(120);
        let h=if expanded{avail_h.min(800)}else{avail_h.min(478)};
        Self{x:(right-w-12).max(g.side),y:bottom-h,w,h}
    }
    fn footer(self)->i32 {self.h-layout::BAR}
    fn view(self)->i32 {(self.footer()-layout::HEADER).max(1)}
    fn hit(self,x:i32,y:i32)->bool {(self.x..self.x+self.w).contains(&x)&&(self.y..self.y+self.h).contains(&y)}
    fn width(self)->i32 {self.w-22}
    fn emoji_grid(self)->Grid {Grid{columns:(self.width()/36).max(1) as usize,width:self.width(),cell_h:36}}
    fn sticker_grid(self)->Grid {Grid{columns:(self.width()/78).max(1) as usize,width:self.width(),cell_h:80}}
    fn gif_grid(self)->Grid {Grid{columns:(self.width()/104).max(1) as usize,width:self.width(),cell_h:102}}
    fn content_rect(self)->[i32;4]{[self.x+8,self.y+layout::HEADER,self.width(),self.view()]}
    fn item_rect(self,band:Band,index:usize,scroll:i32)->[i32;4] {
        let [x,y,w,h]=band.cell(index);
        [self.x+8+x,self.y+layout::HEADER+y-scroll,w,h]
    }
    fn hit_cell(self,s:&State,x:i32,y:i32)->Option<(Section,usize)>{
        let px=x-self.x-8;let py=y-self.y-layout::HEADER;
        if px<0||px>=self.width()||py<0||py>=self.view(){return None}
        let (sections,total)=s.sections(self);
        let pos=py+s.scroll.min(layout::scroll_limit(total,self.view()));
        sections.iter().find_map(|section|section.band.hit(px,pos).map(|i|(section.kind,i)))
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Strip { Jump(Section),Recent,Favorite,Pack(i64),Manage,Menu,GifQuery(&'static str),Trending,Archived,BackCatalog }

unsafe fn emoji_font(p: &Pen, rect: [i32;4], emoji: &str, font: HFONT, color:u32) {
    if emoji.is_empty() { return }
    let old = SelectObject(p.dc,font);
    SetTextColor(p.dc,rgb(color));
    let buf:Vec<_>=emoji.encode_utf16().collect();
    let [x,y,w,h]=rect;
    DrawTextW(p.dc,buf.as_ptr(),buf.len() as i32,&mut p.g.rect(x,y,w,h),
        DT_CENTER|DT_VCENTER|DT_SINGLELINE|DT_NOPREFIX);
    if !old.is_null() { SelectObject(p.dc,old); }
}

impl App {
    fn picker_profile(&self) -> String { self.profile().map(|p|format!("{}:{}",p.id,self.model.borrow().me)).unwrap_or_default() }
    pub fn reaction_custom_known(&self,id:i64)->bool{self.stickers.borrow().cache.contains_key(&id)}
    pub fn cache_reaction_customs(&self,v:&Value){
        let mut state=self.stickers.borrow_mut();
        for sticker in v["stickers"].as_array().into_iter().flatten().filter_map(Sticker::parse).take(100){
            if sticker.custom!=0{state.cache(sticker);}
        }
    }
    pub fn premium_reactions(&self)->bool{self.stickers.borrow().premium}
    fn picker_allowed(&self)->bool{self.show_editor()||self.ui.borrow().bot_social.reaction_target.is_some()||self.pack_view_open()}
    pub fn pack_view_open(&self)->bool{self.stickers.borrow().pack_view&&!self.locked.get()}
    pub fn picker_open(&self)->bool { self.stickers.borrow().open }
    pub fn picker_input(&self)->HWND { self.stickers.borrow().input }
    pub unsafe fn picker_close(&self) {
        if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.bot_social.reaction_target=None;}
        let input={
            let mut s=self.stickers.borrow_mut();
            if !s.open && s.input.is_null(){return}
            if !s.waiting&&s.restore_scroll.is_none(){s.remember_position();}else if !s.pack_view&&s.source!=Source::Search{s.last_source=Some((s.tab,s.source));}s.open=false;s.pack_view=false;s.hover=None;s.dragging=false;s.preview_key=None;s.generation=s.generation.wrapping_add(1);
            std::mem::replace(&mut s.input,null_mut())
        };
        KillTimer(self.hwnd,PICKER_SEARCH_TIMER);self.settings_tip_hide();self.cancel_picker_previews(None);
        if GetCapture()==self.hwnd{ReleaseCapture();}
        if !input.is_null(){
            let focused=GetFocus()==input;
            DestroyWindow(input);
            if focused && IsWindowVisible(self.editor)!=0{SetFocus(self.editor);}
        }
        self.redraw();
    }
    unsafe fn picker_create_input(&self) {
        if self.picker_input().is_null(){
            let input=edit(self.hwnd,PICKER_SEARCH,w!("Поиск"),100);
            if !input.is_null(){
                self.stickers.borrow_mut().input=input;
                SendMessageW(input,WM_SETFONT,self.fonts.borrow().0[SUB] as usize,1);
            }
        }
        self.picker_layout_search();
    }
    pub unsafe fn picker_layout_search(&self) {
        if !self.picker_open(){return}
        let input=self.picker_input();
        if input.is_null(){return}
        if !self.picker_allowed(){self.picker_close();return}
        let g=self.geo.get();let p=Panel::new(g,self.stickers.borrow().expanded);
        // Keep the search edit independent of the painted grid; normal native text selection and IME.
        let r=g.rect(p.x+32,p.y+45,p.w-68,24);
        MoveWindow(input,r.left,r.top,r.right-r.left,r.bottom-r.top,1);
    }
    pub unsafe fn picker_update_font(&self){
        let input=self.picker_input();if !input.is_null(){SendMessageW(input,WM_SETFONT,self.fonts.borrow().0[SUB] as usize,1);}
    }
    unsafe fn picker_clear_field(&self){
        KillTimer(self.hwnd,PICKER_SEARCH_TIMER);
        let input=self.picker_input();
        if !input.is_null(){
            self.stickers.borrow_mut().suppress_search=true;
            SetWindowTextW(input,w!(""));
            self.stickers.borrow_mut().suppress_search=false;
        }
    }
    pub unsafe fn picker_toggle(&self) {
        if self.busy.get() || !self.picker_allowed() { return }
        if self.picker_open() { self.picker_close(); return }
        let last={let mut s=self.stickers.borrow_mut();s.open=true;s.pack_view=false;s.last_source.map(|(t,source)|{let (source,query)=s.tab_history[t.index()].clone().unwrap_or((source,String::new()));(t,source,query)})};
        self.picker_create_input();
        if self.ui.borrow().bot_social.reaction_target.is_some(){self.picker_activate(Tab::Emoji,Source::Recent,String::new(),false);}else if let Some((tab,source,query))=last{
            self.picker_activate(tab,source,query,false);
        }else{self.picker_activate(Tab::Emoji,Source::Recent,String::new(),false);}
    }
    pub fn picker_premium(&self, user: &Value) {
        self.stickers.borrow_mut().premium = user["is_premium"] == true;
    }
    fn picker_send(&self,v:Value) {
        let is_packs=v["@extra"]["op"]=="picker_packs";
        let plan={self.stickers.borrow_mut().request_cache.plan(v,Instant::now())};
        let replayed=plan.replay.is_some();if let Some(response)=plan.replay{unsafe{self.picker_event(&response);}}
        if plan.pending{let mut s=self.stickers.borrow_mut();let pack_only=is_packs&&!(s.tab==Tab::Emoji&&s.source==Source::Recent);if !pack_only{s.waiting=true;}}
        if let Some(req)=plan.send{
            if !self.send(req.clone()){
                let mut s=self.stickers.borrow_mut();s.request_cache.fail(&req);s.waiting=false;s.message=if replayed{"Нет сети · показаны сохранённые результаты"}else{"Telegram недоступен"}.into();
            }
        }else if plan.rejected{let mut s=self.stickers.borrow_mut();s.waiting=false;s.message="Очередь поиска занята · попробуй ещё раз".into();}else if plan.suppressed{let mut s=self.stickers.borrow_mut();s.waiting=false;s.message="Показаны сохранённые результаты".into();}
    }
    pub unsafe fn open_sticker_pack(&self, id:i64, custom:bool) {
        if self.locked.get() || self.model.borrow().stream || id==0 {return}
        {let mut s=self.stickers.borrow_mut();s.open=true;s.pack_view=true;s.tab=if custom{Tab::Emoji}else{Tab::Sticker};s.query.clear();s.packs.clear();s.catalog_return=None;}
        self.picker_create_input();self.picker_clear_field();
        self.picker_load(Source::Pack(id));self.redraw();
    }
    fn picker_pack_list(&self, tab:Tab, generation:u64) {
        if tab==Tab::Gif{return}
        self.picker_send(json!({"@type":"getInstalledStickerSets","sticker_type":{"@type":tab.sticker_type()},
            "@extra":{"op":"picker_packs","generation":generation}}));
    }
    fn picker_load(&self, source:Source) {
        let (generation, tab, query,gif_bot) = {
            let mut s=self.stickers.borrow_mut();
            let restore=s.saved_position(source);
            s.source=source;s.restore_scroll=restore;s.refresh_pending=false;
            s.pack_title.clear();
            s.installed=None;s.archived=false;
            if source.catalog(){s.packs.clear();s.catalog_cursor=0;s.catalog_more=true;}
            let n=s.begin();s.search_chat=self.model.borrow().current_id();
            (n,s.tab,s.query.clone(),s.gif_bot)
        };
        if tab==Tab::Gif{
            let chat=self.model.borrow().current_id();
            if query.is_empty(){
                self.picker_send(json!({"@type":"getSavedAnimations","@extra":{"op":"picker_gifs","generation":generation}}));
            }else if let Some(chat)=chat{
                if gif_bot>0{self.picker_gif_query(generation,gif_bot,chat,&query,"");}
                else{
                    self.picker_send(json!({"@type":"searchPublicChat","username":"gif",
                        "@extra":{"op":"picker_gif_bot","generation":generation}}));
                }
            }else{self.stickers.borrow_mut().waiting=false;}
            self.picker_restore_cached_pages();return
        }
        if source.catalog(){self.picker_catalog_request(source,tab,generation,0);self.picker_restore_cached_pages();return}
        if tab==Tab::Emoji && source==Source::Recent {
            self.picker_pack_list(tab,generation);
            return
        }
        let emoji_query=catalog_index().exact.contains(query.as_str());
        let request=match source {
            Source::Recent=>json!({"@type":"getRecentStickers","is_attached":false}),
            Source::Favorite=>json!({"@type":"getFavoriteStickers"}),
            Source::Pack(id)=>json!({"@type":"getStickerSet","set_id":id.to_string()}),
            Source::Trending|Source::Archived=>return,
            Source::Search=>json!({"@type":"searchStickers","sticker_type":{"@type":tab.sticker_type()},
                "emojis":if emoji_query{query.as_str()}else{""},"query":if emoji_query{""}else{query.as_str()},"input_language_codes":["ru","en"],"offset":0,"limit":100}),
        };
        let mut req=request;
        req["@extra"]=json!({"op":"picker_items","generation":generation});
        self.picker_send(req);
        if source!=Source::Search&&!self.stickers.borrow().catalog_return.is_some(){self.picker_pack_list(tab,generation);}
        self.picker_restore_cached_pages();
    }
    pub(crate) unsafe fn picker_cache_tick(&self){
        let expired={let mut s=self.stickers.borrow_mut();let generation=s.generation;let expired=s.request_cache.expire_active(generation,Instant::now());if expired&&s.open{s.waiting=false;s.message="Telegram не ответил · повтори запрос".into();true}else{false}};
        if expired{self.redraw();}
    }
    fn picker_restore_cached_pages(&self){
        for _ in 0..16{
            let next={let s=self.stickers.borrow();let p=Panel::new(self.geo.get(),s.expanded);let (_,total)=s.sections(p);
                if s.waiting||s.restore_scroll.is_none_or(|saved|saved<=layout::scroll_limit(total,p.view())){return}
                let gen=s.generation;let req=if s.source.catalog()&&s.catalog_more{
                    let mut r=if s.source==Source::Trending{json!({"@type":"getTrendingStickerSets","sticker_type":{"@type":s.tab.sticker_type()},"offset":s.catalog_cursor.clamp(0,i32::MAX as i64),"limit":30})}else{json!({"@type":"getArchivedStickerSets","sticker_type":{"@type":s.tab.sticker_type()},"offset_sticker_set_id":s.catalog_cursor.to_string(),"limit":30})};r["@extra"]=json!({"op":"picker_catalog","source":s.source.name(),"generation":gen,"cursor":s.catalog_cursor.to_string()});r
                }else if s.source==Source::Search&&s.search_more{
                    if s.tab==Tab::Gif{let Some(chat)=s.search_chat else{return};json!({"@type":"getInlineQueryResults","bot_user_id":s.gif_bot,"chat_id":chat,"user_location":null,"query":s.query,"offset":s.gif_offset,"@extra":{"op":"picker_gifs","generation":gen,"cursor":s.gif_offset,"chat":chat}})}
                    else{let emoji_query=catalog_index().exact.contains(s.query.as_str());json!({"@type":"searchStickers","sticker_type":{"@type":s.tab.sticker_type()},"emojis":if emoji_query{s.query.as_str()}else{""},"query":if emoji_query{""}else{s.query.as_str()},"input_language_codes":["ru","en"],"offset":s.search_offset,"limit":100,"@extra":{"op":"picker_items","generation":gen,"cursor":s.search_offset}})}
                }else{return};s.request_cache.fresh_replay(&req,Instant::now())};
            let Some(response)=next else{return};unsafe{self.picker_event(&response);}
        }
    }
    fn picker_catalog_request(&self,source:Source,tab:Tab,generation:u64,cursor:i64){
        if !source.catalog()||tab==Tab::Gif{return}
        let mut request=if source==Source::Trending{
            json!({"@type":"getTrendingStickerSets","sticker_type":{"@type":tab.sticker_type()},"offset":cursor.clamp(0,i32::MAX as i64),"limit":30})
        }else{
            json!({"@type":"getArchivedStickerSets","sticker_type":{"@type":tab.sticker_type()},"offset_sticker_set_id":cursor.to_string(),"limit":30})
        };
        request["@extra"]=json!({"op":"picker_catalog","source":source.name(),"generation":generation,"cursor":cursor.to_string()});
        self.picker_send(request);
    }
    unsafe fn picker_more(&self){
        let (source,tab,generation,cursor,query,gif_cursor,bot,chat)={let mut s=self.stickers.borrow_mut();if s.waiting||!(s.source.catalog()&&s.catalog_more||s.source==Source::Search&&s.search_more){return}if s.source==Source::Search&&s.search_chat!=self.model.borrow().current_id(){return}s.waiting=true;s.message.clear();(s.source,s.tab,s.generation,s.catalog_cursor,s.query.clone(),s.gif_offset.clone(),s.gif_bot,s.search_chat)};
        if source.catalog(){self.picker_catalog_request(source,tab,generation,cursor);}else if tab==Tab::Gif{if let Some(chat)=chat{self.picker_gif_query(generation,bot,chat,&query,&gif_cursor);}}else{let offset=self.stickers.borrow().search_offset;let emoji_query=catalog_index().exact.contains(query.as_str());self.picker_send(json!({"@type":"searchStickers","sticker_type":{"@type":tab.sticker_type()},"emojis":if emoji_query{query.as_str()}else{""},"query":if emoji_query{""}else{query.as_str()},"input_language_codes":["ru","en"],"offset":offset,"limit":100,"@extra":{"op":"picker_items","generation":generation,"cursor":offset}}));}self.redraw()
    }
    fn picker_gif_query(&self,generation:u64,bot:i64,chat:i64,query:&str,offset:&str){
        self.picker_send(json!({"@type":"getInlineQueryResults","bot_user_id":bot,"chat_id":chat,
            "user_location":null,"query":query,"offset":offset,
            "@extra":{"op":"picker_gifs","generation":generation,"cursor":offset,"chat":chat}}));
    }
    pub unsafe fn picker_event(&self, v:&Value)->bool {
        if v["@extra"]["_picker_cache_token"].is_number(){let mapped={self.stickers.borrow_mut().request_cache.complete(v,Instant::now())};if let Some(mapped)=mapped{self.picker_event(&mapped);}return true}
        let op=v["@extra"]["op"].as_str().unwrap_or("");
        if op == "custom_emoji" {
            let mut s=self.stickers.borrow_mut();
            let id=number(&v["@extra"]["id"]);
            let mut added=false;
            for item in v["stickers"].as_array().into_iter().flatten().filter_map(Sticker::parse).take(16) {
                if item.custom == id { s.cache(item); added=true; }
            }
            if !added { s.reject(id); SetTimer(self.hwnd,transfers::RETRY_TIMER,2000,None); }
            drop(s); self.redraw(); return true;
        }
        if op=="picker_catalog_viewed"{return true}
        if op=="picker_catalog"{
            let mut s=self.stickers.borrow_mut();
            let refresh=v["@extra"]["_picker_refresh"]==true&&number(&v["@extra"]["cursor"])==0;
            if !s.open||!s.source.catalog()||v["@extra"]["generation"].as_u64()!=Some(s.generation)
                ||v["@extra"]["source"].as_str()!=Some(s.source.name())||!refresh&&number(&v["@extra"]["cursor"])!=s.catalog_cursor{return true}
            s.waiting=false;
            if v["@type"]=="error"{
                s.message="Не удалось загрузить наборы · повтори запрос".into();s.catalog_more=true;
                drop(s);self.redraw();return true
            }
            let expected=if s.source==Source::Trending{"trendingStickerSets"}else{"stickerSets"};
            if v["@type"]!=expected{ s.message="Telegram вернул неожиданный список".into();s.catalog_more=true;drop(s);self.redraw();return true }
            if refresh{s.catalog_cursor=0;s.packs.clear();}
            let raw=v["sets"].as_array().map(Vec::as_slice).unwrap_or_default();
            let old=s.packs.len();let last=raw.last().map(|x|number(&x["id"])).unwrap_or_default();
            for pack in raw.iter().filter_map(Pack::parse){if s.packs.len()>=1024{break}if !s.packs.iter().any(|p|p.id==pack.id){s.packs.push(pack);}}
            let total=number(&v["total_count"]);
            let (cursor,more)=crate::sticker_data::catalog_next(s.source==Source::Trending,s.catalog_cursor,last,raw.len(),s.packs.len()-old,s.packs.len(),total);
            s.catalog_cursor=cursor;s.catalog_more=more;
            if s.packs.is_empty(){s.message=if s.source==Source::Archived{"В архиве нет наборов".into()}else{"Нет популярных наборов".into()};}
            drop(s);self.redraw();return true
        }
        if matches!(op,"picker_manage"|"picker_favorite"|"picker_gif_favorite") {
            if v["@type"]!="error"{let mut s=self.stickers.borrow_mut();s.request_cache.invalidate(match op{"picker_manage"=>&["getStickerSet","getInstalledStickerSets","getArchivedStickerSets","getTrendingStickerSets"],"picker_favorite"=>&["getFavoriteStickers"],_=>&["getSavedAnimations"]});}
            if op=="picker_manage" {
                let ex=&v["@extra"];
                let fresh={let s=self.stickers.borrow();s.open&&s.source==Source::Pack(number(&ex["set"]))&&ex["generation"].as_u64()==Some(s.generation)};
                if !fresh{return true}
            }
            if v["@type"] == "error" {
                self.stickers.borrow_mut().message = v["message"].as_str().unwrap_or("Telegram не разрешил действие").chars().take(100).collect();
            } else if self.picker_open() {
                let source=self.stickers.borrow().source; self.picker_load(source);
            }
            self.redraw(); return true;
        }
        if matches!(v["@type"].as_str(),Some("updateInstalledStickerSets"|"updateRecentStickers"|"updateFavoriteStickers"|"updateSavedAnimations")) {
            let mut s=self.stickers.borrow_mut();
            let (methods,affected):(&[&str],bool)=match v["@type"].as_str().unwrap_or_default(){
                "updateInstalledStickerSets"=>(&["getInstalledStickerSets","getStickerSet","getArchivedStickerSets","getTrendingStickerSets"],s.tab!=Tab::Gif&&s.source!=Source::Search),
                "updateRecentStickers"=>(&["getRecentStickers"],s.tab==Tab::Sticker&&s.source==Source::Recent),
                "updateFavoriteStickers"=>(&["getFavoriteStickers"],s.tab==Tab::Sticker&&s.source==Source::Favorite),
                _=>(&["getSavedAnimations"],s.tab==Tab::Gif&&s.query.is_empty()),
            };
            s.request_cache.invalidate(methods);
            if affected&&s.open{s.refresh_pending=true;SetTimer(self.hwnd,PICKER_SEARCH_TIMER,350,None);}
            return true;
        }
        if !matches!(op,"picker_packs"|"picker_items"|"picker_find_pack"|"picker_gif_bot"|"picker_gifs") { return false }
        let mut s=self.stickers.borrow_mut();
        if !s.open || v["@extra"]["generation"].as_u64() != Some(s.generation) { return true }
        if v["@type"]=="error" {
            if op!="picker_packs" || (s.tab==Tab::Emoji && s.source==Source::Recent) {
                s.waiting=false;s.message=v["message"].as_str().unwrap_or("Telegram не разрешил запрос").chars().take(120).collect();
            }
        } else if op=="picker_gif_bot"{
            let bot=number(&v["type"]["user_id"]);
            if v["type"]["@type"]!="chatTypePrivate"||bot<=0{
                s.waiting=false;s.message="GIF-поиск недоступен".into();
            }else if let Some(chat)=self.model.borrow().current_id(){
                s.gif_bot=bot;let generation=s.generation;let query=s.query.clone();
                drop(s);self.picker_gif_query(generation,bot,chat,&query,"");return true
            }
        } else if op=="picker_gifs"{
            s.waiting=false;
            let id=number(&v["inline_query_id"]);
            if v["@type"]=="inlineQueryResults"{
                if v["@extra"]["_picker_refresh"]==true&&v["@extra"]["cursor"]==""{s.gifs.clear();s.gif_offset.clear();s.gif_seen.clear();}
                if s.search_chat!=self.model.borrow().current_id()||v["@extra"]["cursor"].as_str()!=Some(&s.gif_offset){return true}
                for item in v["results"].as_array().into_iter().flatten().filter(|x|x["@type"]=="inlineQueryResultAnimation").filter_map(|x|Gif::parse(&x["animation"],Some((id,x["id"].as_str()?.to_owned())))){if s.gifs.len()>=1024{break}if !s.gifs.iter().any(|g|g.file.id==item.file.id){s.gifs.push(item);}}
                let next=v["next_offset"].as_str().filter(|n|!n.is_empty()&&n.len()<=4096&&*n!=s.gif_offset).map(str::to_owned);s.search_more=next.as_ref().is_some_and(|n|!s.gif_seen.contains(n))&&s.gifs.len()<1024;if s.gifs.len()>=1024{s.message="Предел локальной выдачи: уточни запрос".into();}if let Some(next)=next{s.gif_seen.insert(next.clone());s.gif_offset=next;}
            }else{s.gifs=v["animations"].as_array().into_iter().flatten().filter_map(|x|Gif::parse(x,None)).take(512).collect();s.search_more=false;}
            if s.gifs.is_empty(){s.message="GIF не найдены".into();}
        } else if op=="picker_packs" {
            s.packs=v["sets"].as_array().into_iter().flatten().take(256).filter_map(|x| {
                Pack::parse(x)
            }).collect();
            if s.tab==Tab::Emoji && s.source==Source::Recent {s.waiting=false;}
        } else {
            s.waiting=false;
            if v["@type"]=="stickerSet" {
                if op=="picker_find_pack" {
                    match v["sticker_type"]["@type"].as_str(){
                        Some("stickerTypeCustomEmoji")=>s.tab=Tab::Emoji,
                        Some("stickerTypeRegular")=>s.tab=Tab::Sticker,
                        _=>{s.message="Этот тип набора недоступен".into();drop(s);self.redraw();return true}
                    }
                }
                s.pack_title=v["title"].as_str().unwrap_or("Набор").chars().take(80).collect();
                s.installed=v["is_installed"].as_bool();s.archived=v["is_archived"]==true;
                let id=number(&v["id"]); if id!=0{s.source=Source::Pack(id);}
            }
            let items:Vec<_>=v["stickers"].as_array().into_iter().flatten().filter_map(Sticker::parse)
                .filter(|item| (item.custom!=0)==(s.tab==Tab::Emoji))
                .take(MAX_STICKERS).collect();
            for st in &items { if st.custom!=0 {s.cache(st.clone())} }
            if s.source==Source::Search{let expected=v["@extra"]["cursor"].as_u64().unwrap_or(0)as usize;if v["@extra"]["_picker_refresh"]==true&&expected==0{s.search_offset=0;s.items.clear();}if expected!=s.search_offset||s.search_chat!=self.model.borrow().current_id(){return true}let raw=v["stickers"].as_array().map_or(0,Vec::len);let old=s.items.len();for item in items{if s.items.len()>=MAX_STICKERS{break}if !s.items.iter().any(|i|i.file.id==item.file.id){s.items.push(item);}}s.search_offset=s.search_offset.saturating_add(raw);s.search_more=raw>0&&s.items.len()>old&&s.items.len()<MAX_STICKERS;if s.items.len()>=MAX_STICKERS{s.message="Предел локальной выдачи: уточни запрос".into();}}else{s.items=items;}
            if s.items.is_empty() {s.message="Ничего не найдено".into();}
        }
        drop(s); self.redraw(); true
    }
    /// Visible semantic run only. Does not wait for TDLib or open media on UI thread.
    pub fn reaction_label(&self,key:&str)->String {
        if key==crate::social::PAID_KEY{return "⭐".into();}
        let Some(id)=crate::social::custom_id(key) else{return key.into()};
        self.stickers.borrow().cache.get(&id).map(|s|s.emoji.clone())
            .filter(|s|!s.is_empty()).unwrap_or_else(||"…".into())
    }
    pub fn custom_retry_pending(&self)->bool {let s=self.stickers.borrow();!s.pending.is_empty()||!s.rejected.is_empty()}
    pub fn custom_retry_due(&self)->bool {let mut s=self.stickers.borrow_mut();let now=Instant::now();let n=s.pending.len()+s.rejected.len();s.pending.retain(|_,at|now.duration_since(*at)<Duration::from_secs(30));s.rejected.retain(|(_,at)|now.duration_since(*at)<Duration::from_secs(12));n!=s.pending.len()+s.rejected.len()}
    pub unsafe fn custom_emoji_preview(&self,p:&Pen,id:i64,rect:[i32;4],bg:u32)->bool { self.custom_preview_impl(p,id,rect,bg,false) }
    pub unsafe fn popup_reaction_preview(&self,p:&Pen,key:&str,rect:[i32;4],bg:u32)->bool{let [x,y,w,h]=rect;if let Some(id)=crate::social::custom_id(key){self.custom_preview_impl(p,id,rect,bg,true)}else{crate::emoji_art::lookup(key).is_some_and(|asset|crate::emoji_art::draw(p.dc,p.g.rect(x,y,w,h),asset,p.g.s(w.min(h)),Some(bg)))}}
    unsafe fn custom_preview_impl(&self,p:&Pen,id:i64,rect:[i32;4],bg:u32,explicit:bool)->bool {
        if self.locked.get()||id==0 || !explicit&&!self.preferences.get().effective_thumbnails() {return false}
        let [x,y,w,h]=rect;
        if RectVisible(p.dc,&p.g.rect(x,y,w,h))==0 {return false}
        let mut s=self.stickers.borrow_mut();
        if let Some(item)=s.cache.get(&id).cloned() {
            drop(s);
            return crate::emoji_tint::scope(item.needs_repainting.then_some(view::theme().ink),||{
            if item.tgs && (if explicit{self.popup_tgs(p,&item.file,rect,Some(bg),false)}else{self.tgs_preview(p,&item.file,rect,Some(bg),true)}){return true}
            if item.webm && (if explicit{self.popup_tgs(p,&item.file,rect,Some(bg),true)}else{self.webm_preview(p,&item.file,rect,Some(bg),true)}){return true}
            if let Some(f)=item.preview() {
                if if explicit{self.popup_emoji_preview(p,f,rect,bg)}else{self.emoji_preview(p,f,rect,bg)} { return true }
                if item.webp && self.decode_failed(f) {
                    if let Some(t)=&item.thumb {return if explicit{self.popup_emoji_preview(p,t,rect,bg)}else{self.emoji_preview(p,t,rect,bg)}}
                }
            }
            false});
        }
        let now=Instant::now();
        s.pending.retain(|_,t|now.duration_since(*t)<Duration::from_secs(30));
        s.rejected.retain(|(_,t)|now.duration_since(*t)<Duration::from_secs(12));
        if s.pending.len()>=MAX_PENDING || s.pending.contains_key(&id) || s.rejected.iter().any(|(n,_)|*n==id) {return false}
        if self.send(json!({"@type":"getCustomEmojiStickers","custom_emoji_ids":[id.to_string()],
            "@extra":{"op":"custom_emoji","id":id.to_string()}})) {s.pending.insert(id,now);}else{s.reject(id);}
        SetTimer(self.hwnd,transfers::RETRY_TIMER,2000,None);
        false
    }
    unsafe fn sticker_preview(&self,p:&Pen,st:&Sticker,rect:[i32;4])->bool {self.sticker_preview_mode(p,st,rect,false)}
    unsafe fn sticker_preview_mode(&self,p:&Pen,st:&Sticker,rect:[i32;4],explicit:bool)->bool {
        if !explicit&&!self.preferences.get().effective_thumbnails() {return false}
        crate::emoji_tint::scope(st.needs_repainting.then_some(view::theme().ink),||{
        if st.tgs && (if explicit{self.popup_tgs(p,&st.file,rect,None,false)}else{self.tgs_preview(p,&st.file,rect,None,true)}){return true}
        if st.webm && (if explicit{self.popup_tgs(p,&st.file,rect,None,true)}else{self.webm_preview(p,&st.file,rect,None,true)}){return true}
        if let Some(f)=st.preview() {
            let paint=|file:&File|if explicit{self.explicit_sticker_preview(p,file,rect)}else{self.sticker_image_preview(p,file,rect,0)};
            if paint(f) {return true}
            if st.webp && self.decode_failed(f) {
                if let Some(thumb)=&st.thumb {return paint(thumb)}
            }
        }
        false})
    }
    pub unsafe fn draw_sticker_fallback(&self,p:&Pen,rect:[i32;4],label:&str,bg:u32) {
        let [x,y,w,h]=rect;if w<4||h<4{return}let t=view::theme();let side=(w.min(h)-8).clamp(10,48);let cx=x+(w-side)/2;let cy=y+(h-side)/2-if h>=72{8}else{0};
        p.pill(cx,cy,side,side,(side/4).max(3),t.field,bg);
        p.text(cx,cy,side,side,if label=="Повторить"{"↻"}else{"…"},if side>25{TITLE}else{SUB},t.secondary,DT_CENTER);
        if w>=65&&h>=72{p.text(x+2,cy+side+2,w-4,17,label,SMALL,t.secondary,DT_CENTER);}
    }
    fn sticker_label(&self,st:&Sticker)->&'static str{if self.sticker_problem(&st.file)||st.thumb.as_ref().is_some_and(|f|self.sticker_problem(f)){"Повторить"}else if !self.preferences.get().effective_thumbnails(){"Загрузить"}else{"Загрузка…"}}
    unsafe fn request_picker_sticker(&self,st:&Sticker){
        if !self.picker_allowed(){return}let mut s=self.stickers.borrow_mut();let generation=s.generation;
        s.requested_sticker=Some((generation,st.file.id,st.custom,st.set));s.ready_stickers.retain(|r|r.generation==generation);drop(s);
        self.retry_sticker_preview(&st.file);if let Some(f)=&st.thumb{self.retry_sticker_preview(f);}self.redraw();
    }
    pub unsafe fn draw_picker(&self,p:&Pen) {
        if !self.picker_open() || !self.picker_allowed() {return}
        let g=p.g;let panel=Panel::new(g,self.stickers.borrow().expanded);
        if windows_sys::Win32::Graphics::Gdi::RectVisible(p.dc,&g.rect(panel.x,panel.y,panel.w,panel.h))==0{return}
        let t=view::theme();
        // Copy only visible cells. Never clone the catalog or enqueue off-screen image downloads.
        let (tab,source,query,busy,message,installed,scroll,total,sections,cells,hover,packs,expanded,generation,prior,requested)={
            let mut s=self.stickers.borrow_mut();
            let (sections,total)=s.sections(panel);
            if let Some(saved)=s.restore_scroll{let max=layout::scroll_limit(total,panel.view());if !s.waiting&&saved<=max{s.scroll=saved;s.restore_scroll=None;}else if !s.waiting&&max>0{s.scroll=saved.min(max);}}
            s.scroll=s.scroll.clamp(0,layout::scroll_limit(total,panel.view()));
            let hot=s.hover.and_then(|(x,y)|panel.hit_cell(&s,x,y));
            let mut cells=Vec::new();
            for section in &sections{
                if section.band.top+section.band.height()<=s.scroll || section.band.top>=s.scroll+panel.view(){continue}
                for i in section.band.visible(s.scroll,panel.view()){
                    if let Some(item)=s.cell(section.kind,i){
                        cells.push((panel.item_rect(section.band,i,s.scroll),item,hot==Some((section.kind,i))));
                    }
                }
            }
            (s.tab,s.source,s.query.clone(),s.waiting,s.message.clone(),s.installed,s.scroll,total,sections,cells,s.hover,s.packs.iter().take(18).cloned().collect::<Vec<_>>(),s.expanded,s.generation,s.ready_stickers.clone(),s.requested_sticker)
        };
        let (epoch,cancel_old)={let mut s=self.stickers.borrow_mut();let key=(generation,scroll,panel.w,panel.h);let changed=s.preview_key!=Some(key);if changed{s.preview_key=Some(key);s.preview_epoch=s.preview_epoch.wrapping_add(1).max(1);}(s.preview_epoch,changed)};
        let picker_paint=PickerPaint::begin(epoch);
        let mut ready=Vec::new();
        let Panel{x,y,w,h}=panel;
        let pen=Pen{underlay:None,..*p};let p=&pen;
        p.pill(x,y,w,h,13,t.line,t.base);
        p.pill(x+1,y+1,w-2,h-2,12,t.field,t.line);
        let tw=(w-48)/3;
        for (i,(kind,label)) in [(Tab::Emoji,"Эмодзи"),(Tab::Sticker,"Стикеры"),(Tab::Gif,"GIF")].into_iter().enumerate(){
            let left=x+6+i as i32*tw;
            p.text(left,y+4,tw,33,label,BOLD,if kind==tab{t.ink}else{t.secondary},DT_CENTER);
            if kind==tab{p.pill(left+12,y+36,tw-24,3,1,t.ink,t.field);}
        }
        let expand_glyph=if expanded{"\u{e73f}"}else{"\u{e740}"};
        p.text(x+w-36,y+4,30,32,expand_glyph,ICON,t.secondary,DT_CENTER);
        p.pill(x+8,y+42,w-16,30,8,t.line,t.field);
        p.pill(x+9,y+43,w-18,28,7,t.field,t.line);
        // Dark native EDIT itself uses theme.field; matching inset keeps the field visually flat.
        p.text(x+10,y+42,22,30,"\u{e721}",ICON,t.secondary,DT_CENTER);
        if !query.is_empty(){p.text(x+w-35,y+42,25,30,"×",TITLE,t.secondary,DT_CENTER);}
        let font=CreateFontW(-g.s(25),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,
            CLEARTYPE_QUALITY as u32,0,w!("Segoe UI Emoji"));
        let draw_emoji=|rect:[i32;4],text:&str,bg:u32|{
            let [cx,cy,cw,ch]=rect;
            let inset=if cw>46 || ch>46{(cw.min(ch)-36).max(0)/2}else{2};
            let r=[cx+inset,cy+inset,cw-2*inset,ch-2*inset];
            let [rx,ry,rw,rh]=r;
            if !crate::rich_layout::draw_emoji(p.dc,g.rect(rx,ry,rw,rh),text,g.dpi,t.ink,bg)&&!font.is_null(){emoji_font(p,r,text,font,t.ink);}
        };
        let active_title=sections.iter().rev().find(|section|section.band.top<=scroll).or_else(||sections.first()).map(|r|r.title.as_str()).unwrap_or(if busy{"Загрузка…"}else{"Наборы"});
        let heading=if !cells.is_empty()&&busy{format!("{active_title} · обновляю…")}else if !cells.is_empty()&&!message.is_empty(){format!("{active_title} · кэш")}else{active_title.into()};
        p.text(x+12,y+76,w-110,26,&heading,BOLD,t.ink,DT_LEFT);
        if tab!=Tab::Gif{p.text(x+w-94,y+76,81,26,"Наборы ›",SUB,t.accent,DT_RIGHT);}
        p.fill(x+8,y+layout::HEADER-1,w-16,1,t.line);
        let saved=SaveDC(p.dc);
        let [vx,vy,vw,vh]=panel.content_rect();
        let clip=g.rect(vx,vy,vw,vh);
        IntersectClipRect(p.dc,clip.left,clip.top,clip.right,clip.bottom);
        for section in &sections {
            let at=y+layout::HEADER+section.band.top-scroll;
            if at+layout::TITLE>vy && at<vy+vh{
                let title=if section.title.is_empty(){"Набор"}else{&section.title};
                p.text(vx+4,at,vw-8,layout::TITLE,title,BOLD,t.secondary,DT_LEFT);
            }
        }
        for (rect,item,hot) in &cells{
            let [cx,cy,cw,ch]=*rect;
            let bg=if *hot {p.pill(cx+1,cy+1,cw-2,ch-2,6,t.picked,t.field);t.picked}else{t.field};
            match item{
                CellItem::Emoji(text)=>draw_emoji(*rect,text,bg),
                CellItem::Sticker(st)=>{
                    let pad=if tab==Tab::Emoji{2}else{5};
                    let stamp=StickerStamp::new(generation,st,*rect);
                    if RectVisible(p.dc,&g.rect(cx,cy,cw,ch))==0 {if prior.contains(&stamp){ready.push(stamp);}continue}
                    let explicit=requested==Some((generation,st.file.id,st.custom,st.set));
                    if self.sticker_preview_mode(p,st,[cx+pad,cy+pad,cw-2*pad,ch-2*pad],explicit){ready.push(stamp);}
                    else{self.draw_sticker_fallback(p,*rect,self.sticker_label(st),bg);}
                }
                CellItem::Pack(pack)=>{
                    let pad=if tab==Tab::Emoji&&!source.catalog(){3}else{7};
                    let art_h=if source.catalog(){(ch-23).max(20)}else{ch};
                    if !pack.cover.as_ref().is_some_and(|st|self.sticker_preview(p,st,[cx+pad,cy+pad,cw-2*pad,art_h-2*pad])){
                        p.text(cx,cy,cw,art_h,if tab==Tab::Emoji{"\u{e76c}"}else{"\u{e8b7}"},ICON,t.secondary,DT_CENTER);
                    }
                    if source.catalog(){
                        p.text(cx+3,cy+ch-23,cw-6,21,&pack.title,SMALL,t.ink,DT_CENTER);
                        if pack.installed||pack.archived{
                            p.pill(cx+4,cy+3,19,18,5,t.base,bg);
                            p.text(cx+4,cy+3,19,18,if pack.installed{"✓"}else{"▣"},SMALL,t.ink,DT_CENTER);
                        }
                    }
                }
                CellItem::More=>{
                    p.pill(cx+4,cy+5,cw-8,ch-10,8,t.base,bg);
                    let label=if busy{"…"}else if !message.is_empty(){"Повторить"}else{"Ещё"};
                    p.text(cx+3,cy,cw-6,ch,label,BOLD,t.accent,DT_CENTER);
                }
                CellItem::Gif(gif)=>{
                    p.pill(cx+2,cy+2,cw-4,ch-4,5,t.base,bg);
                    if !gif.thumb.as_ref().is_some_and(|f|self.preview(p,f,[cx+3,cy+3,cw-6,ch-6],4)){
                        p.text(cx,cy,cw,ch,"GIF",BOLD,t.secondary,DT_CENTER);
                    }
                    p.pill(cx+7,cy+7,30,16,4,t.base,bg);
                    p.text(cx+8,cy+7,28,16,"GIF",SMALL,t.ink,DT_CENTER);
                }
            }
        }
        if cells.is_empty() {
            let label=if busy{"Загрузка…"}else if !message.is_empty(){&message}else if tab==Tab::Gif{"Введи запрос или выбери сохранённый GIF"}else{"Здесь пока пусто"};
            p.text(vx+2,vy+vh/2-20,vw-4,32,label,SUB,t.secondary,DT_CENTER);
        }
        if saved!=0{RestoreDC(p.dc,saved);}
        let limit=layout::scroll_limit(total,panel.view());
        if limit>0 {
            let thumb=(vh as i64*vh as i64/total.max(1) as i64).clamp(24.min(vh) as i64,vh as i64) as i32;
            let top=vy+((vh-thumb) as i64*scroll as i64/limit as i64) as i32;
            p.pill(x+w-7,top,3,thumb,2,t.secondary,t.field);
        }
        let bar_y=y+panel.footer();
        p.fill(x+8,bar_y,w-16,1,t.line);
        let strip=self.picker_strip(panel,tab,source,&packs,installed);
        let active=sections.iter().rev().find(|s|s.band.top<=scroll+layout::TITLE).map(|s|s.kind);
        for (rect,choice,label) in &strip{
            let [bx,by,bw,bh]=*rect;
            let selected=match choice{
                Strip::Jump(section)=>active==Some(*section),
                Strip::Recent=>source==Source::Recent,
                Strip::Favorite=>source==Source::Favorite,
                Strip::Trending=>source==Source::Trending,
                Strip::Archived=>source==Source::Archived,
                Strip::Pack(id)=>source==Source::Pack(*id),
                _=>false,
            };
            let hot=hover.is_some_and(|(x,y)|(bx..bx+bw).contains(&x)&&(by..by+bh).contains(&y));
            if selected||hot{p.pill(bx+1,by+2,bw-2,bh-4,6,t.picked,t.field);}
            let bg=if selected||hot{t.picked}else{t.field};
            match choice{
                Strip::Jump(Section::Category(_))|Strip::GifQuery(_)|Strip::Trending=>draw_emoji(*rect,label,bg),
                Strip::Pack(id)=>{
                    if !packs.iter().find(|p|p.id==*id).and_then(|p|p.cover.as_ref()).is_some_and(|st|self.sticker_preview(p,st,[bx+4,by+5,bw-8,bh-10])){
                        p.text(bx,by,bw,bh,"\u{e8b7}",ICON,t.secondary,DT_CENTER);
                    }
                }
                _=>p.text(bx,by,bw,bh,label,if matches!(choice,Strip::Manage){SUB}else{ICON},t.ink,DT_CENTER),
            }
        }
        if !font.is_null(){DeleteObject(font);}
        let mut s=self.stickers.borrow_mut();let current=s.generation==generation;if current{s.ready_stickers=ready;}drop(s);drop(picker_paint);
        if current&&cancel_old{self.cancel_picker_previews(Some(epoch));}
    }
    unsafe fn picker_tab(&self,tab:Tab){
        let (source,query)={let s=self.stickers.borrow();if s.tab==tab&&!s.pack_view{return}s.tab_history[tab.index()].clone().unwrap_or((Source::Recent,String::new()))};
        if self.ui.borrow().bot_social.reaction_target.is_some(){self.picker_activate(Tab::Emoji,Source::Recent,String::new(),false);}
        else{self.picker_activate(tab,source,query,true);}
    }
    unsafe fn picker_activate(&self,tab:Tab,source:Source,query:String,remember:bool) {
        if self.ui.borrow().bot_social.reaction_target.is_some() && tab!=Tab::Emoji{return;}

        let profile=self.picker_profile();
        self.picker_clear_field();
        {
            let mut s=self.stickers.borrow_mut();
            if remember&&s.open&&!s.pack_view{
                if !s.waiting&&s.restore_scroll.is_none(){s.remember_position();}else{let tab=s.tab;let source=s.source;let q=s.query.clone();s.tab_history[tab.index()]=Some((source,q));}
            }
            s.tab=tab;s.query=query.clone();s.source=source;s.catalog_return=None;s.generation=s.generation.wrapping_add(1);
            s.packs.clear();s.items.clear();s.gifs.clear();s.waiting=false;s.message.clear();s.installed=None;s.pack_title.clear();s.scroll=0;
            if tab==Tab::Emoji{s.search_unicode(&profile);}
        }
        if !query.is_empty()&&!self.picker_input().is_null(){self.stickers.borrow_mut().suppress_search=true;SetWindowTextW(self.picker_input(),accounts::wide(&query).as_ptr());self.stickers.borrow_mut().suppress_search=false;}
        self.picker_load(source);self.redraw();
    }
    pub unsafe fn picker_search_changed(&self) {
        let input=self.picker_input();
        if input.is_null() || self.stickers.borrow().suppress_search{return}
        let q=get_text(input).trim().to_owned();
        let profile=self.picker_profile();
        {
            let mut s=self.stickers.borrow_mut();
            if !s.open||s.query==q{return}
            s.remember_position();s.restore_scroll=None;
            s.query=q;s.refresh_pending=false;s.catalog_return=None;s.source=if s.query.is_empty(){Source::Recent}else{Source::Search};
            s.generation=s.generation.wrapping_add(1);s.scroll=0;s.waiting=false;s.message.clear();s.items.clear();s.gifs.clear();s.search_more=false;s.search_offset=0;s.gif_offset.clear();s.gif_seen.clear();s.installed=None;
            if s.tab==Tab::Emoji{s.search_unicode(&profile);}
        }
        SetTimer(self.hwnd,PICKER_SEARCH_TIMER,350,None);
        self.redraw();
    }
    pub unsafe fn picker_search_commit(&self) {
        KillTimer(self.hwnd,PICKER_SEARCH_TIMER);
        if !self.picker_open(){return}
        let source={let mut s=self.stickers.borrow_mut();if s.refresh_pending{s.refresh_pending=false;if !s.waiting{s.remember_position();}s.source}else if s.query.is_empty(){Source::Recent}else{Source::Search}};
        self.picker_load(source);self.redraw();
    }
    unsafe fn picker_sources(&self, x:i32,y:i32) {
        let (tab,packs,source,generation)={
            let s=self.stickers.borrow();(s.tab,s.packs.clone(),s.source,s.generation)
        };
        let profile=self.picker_profile();
        let mut choices=vec![(3,"Найти набор по короткому имени".into())];if !packs.is_empty(){choices.push((7,if source.catalog(){"Поиск в текущем каталоге…"}else{"Поиск среди моих наборов…"}.into()));}
        if tab==Tab::Sticker {choices.extend([(1,"Недавние".into()),(2,"Избранные".into())]);}
        if tab==Tab::Emoji{choices.push((4,"Все эмодзи".into()));}
        if tab!=Tab::Gif{choices.extend([(5,"Популярные наборы".into()),(6,"Архивированные наборы".into())]);}
        choices.extend(packs.iter().enumerate().map(|(i,p)|(5000+i,p.title.clone())));
        self.busy.set(true);
        let g=self.geo.get();let choice=popup::show(self.hwnd,&choices,g.s(x),g.s(y));
        self.busy.set(self.locked.get());
        if !self.picker_open()||self.locked.get()||self.picker_profile()!=profile||self.stickers.borrow().generation!=generation{return}
        match choice {
            1=>self.picker_select(Source::Recent),2=>self.picker_select(Source::Favorite),4=>self.picker_select(Source::Recent),
            5=>self.picker_select(Source::Trending),6=>self.picker_select(Source::Archived),
            3=>{
                self.busy.set(true);
                let name=modal::prompt(self.hwnd,"Набор стикеров","Короткое имя набора (без t.me/addstickers/)",false,128);
                self.busy.set(self.locked.get());
                if !self.picker_open()||self.locked.get()||self.picker_profile()!=profile||self.stickers.borrow().generation!=generation{return}
                if let Some(name)=name.filter(|s|!s.trim().is_empty()) {
                    let n=self.stickers.borrow_mut().begin();
                    self.picker_send(json!({"@type":"searchStickerSet","name":name.trim(),"ignore_cache":false,"@extra":{"op":"picker_find_pack","generation":n}}));
                }
            }
            7=>{let profile=self.picker_profile();let generation=self.stickers.borrow().generation;self.busy.set(true);
                let q=modal::prompt(self.hwnd,"Поиск набора","Часть названия установленного набора",false,100);self.busy.set(self.locked.get());
                if !self.picker_open()||self.locked.get()||self.picker_profile()!=profile||self.stickers.borrow().generation!=generation{return}let Some(q)=q else{return};
                let q=q.trim().to_lowercase();let rows=packs.iter().enumerate().filter(|(_,p)|p.title.to_lowercase().contains(&q)).map(|(i,p)|(5000+i,p.title.clone())).collect::<Vec<_>>();
                if rows.is_empty(){self.alert("Наборов с таким названием нет.");return}
                self.busy.set(true);let n=popup::show(self.hwnd,&rows,g.s(x),g.s(y));self.busy.set(self.locked.get());
                if self.picker_open()&&!self.locked.get()&&self.picker_profile()==profile&&self.stickers.borrow().generation==generation{if let Some(pack)=n.checked_sub(5000).and_then(|i|packs.get(i)){self.picker_select(Source::Pack(pack.id));}}
            }
            n if n>=5000=>if let Some(pack)=packs.get(n-5000){ self.picker_select(Source::Pack(pack.id)) },
            _=>{}
        }
        self.redraw();
    }
    unsafe fn picker_select(&self,source:Source){
        self.picker_clear_field();
        let viewed={let mut s=self.stickers.borrow_mut();let previous=s.source;if !s.waiting&&s.restore_scroll.is_none(){s.remember_position();}s.query.clear();
            if let Source::Pack(id)=source {
                if previous.catalog(){s.catalog_return=Some(previous);}
                if previous==Source::Trending{Some(id)}else{None}
            }else{s.catalog_return=None;None}
        };
        if let Some(id)=viewed{self.send(json!({"@type":"viewTrendingStickerSets","sticker_set_ids":[id.to_string()],"@extra":{"op":"picker_catalog_viewed"}}));}
        if self.stickers.borrow().tab==Tab::Emoji && source==Source::Recent{
            let profile=self.picker_profile();self.stickers.borrow_mut().search_unicode(&profile);
        }
        self.picker_load(source);
    }
    unsafe fn picker_manage(&self,x:i32,y:i32) {
        let (source,installed,archived,generation,title)={let s=self.stickers.borrow();(s.source,s.installed,s.archived,s.generation,s.pack_title.clone())};
        if let (Source::Pack(id),Some(installed))=(source,installed) {
            let profile=self.profile();
            if profile.is_none()||self.locked.get()||{let m=self.model.borrow();m.stream||m.bot||!m.ready}{return}
            let (action,install,archive)=if installed{
                let g=self.geo.get();self.busy.set(true);
                let n=popup::show(self.hwnd,&[(1,"Архивировать набор".into()),(2,"Удалить набор".into())],g.s(x),g.s(y));self.busy.set(self.locked.get());
                match n{1=>("Архивировать набор",false,true),2=>("Удалить набор",false,false),_=>return}
            }else{(if archived{"Восстановить набор"}else{"Установить набор"},true,false)};
            if self.approve(action,&format!("{title}\nИзменить набор только в этом аккаунте Telegram?"),action)&&self.profile()==profile&&{
                let s=self.stickers.borrow();s.open&&s.source==Source::Pack(id)&&s.generation==generation
            }{
                self.picker_send(json!({"@type":"changeStickerSet","set_id":id.to_string(),"is_installed":install,"is_archived":archive,
                    "@extra":{"op":"picker_manage","generation":generation,"set":id.to_string()}}));
            }
        } else {self.picker_sources(x,y);}
    }
    fn picker_strip(&self,panel:Panel,tab:Tab,source:Source,packs:&[Pack],installed:Option<bool>)->Vec<([i32;4],Strip,String)>{
        let mut buttons:Vec<(Strip,String)>=Vec::new();
        if tab==Tab::Emoji && source==Source::Recent {
            buttons.push((Strip::Jump(Section::Recent),"\u{e823}".into()));
            for (i,icon) in CATEGORY_ICONS.iter().enumerate(){buttons.push((Strip::Jump(Section::Category(i)),(*icon).into()));}
            if !packs.is_empty(){buttons.push((Strip::Jump(Section::PackPreview(0)),"\u{e899}".into()));}
            buttons.push((Strip::Trending,"🔥".into()));
            buttons.push((Strip::Archived,"▣".into()));
            buttons.push((Strip::Menu,"\u{e712}".into()));
        }else if tab==Tab::Gif{
            buttons.push((Strip::Recent,"\u{e735}".into()));
            buttons.push((Strip::GifQuery("реакция"),"😀".into()));
            buttons.push((Strip::GifQuery("смех"),"😂".into()));
            buttons.push((Strip::GifQuery("кот"),"🐱".into()));
        }else{
            buttons.push((Strip::Recent,if tab==Tab::Emoji{"\u{e72b}"}else{"\u{e823}"}.into()));
            if tab==Tab::Sticker{buttons.push((Strip::Favorite,"\u{e735}".into()));}
            buttons.push((Strip::Trending,"🔥".into()));buttons.push((Strip::Archived,"▣".into()));
            let cap=((panel.w-16)/36).max(6) as usize;
            let back=self.stickers.try_borrow().ok().is_some_and(|s|s.catalog_return.is_some());
            if !source.catalog()&&!back{buttons.extend(packs.iter().take(cap.saturating_sub(6)).map(|pack|(Strip::Pack(pack.id),pack.title.clone())));}
            if matches!(source,Source::Pack(_)){if back{buttons.push((Strip::BackCatalog,"←".into()));}buttons.push((Strip::Manage,if installed==Some(true){"⋯"}else{"+"}.into()));}
            buttons.push((Strip::Menu,"\u{e712}".into()));
        }
        let n=buttons.len().max(1) as i32;
        let bw=((panel.w-16)/n).max(1).min(42);
        let start=panel.x+8+(panel.w-16-bw*n)/2;
        buttons.into_iter().enumerate().map(|(i,(choice,label))|([start+i as i32*bw,panel.y+panel.footer()+2,bw,layout::BAR-4],choice,label)).collect()
    }
    pub unsafe fn picker_click(&self,x:i32,y:i32)->bool {
        let g=self.geo.get();
        // Emoji button lies next to the send button; editor geometry excludes it.
        if self.show_editor() && crate::composer_geometry::contains(g.composer().emoji,x,y) && (g.h-48..g.h-4).contains(&y) {
            self.picker_toggle(); return true
        }
        if !self.picker_open(){return false}
        if !self.picker_allowed(){ self.picker_close();return false }
        let panel=Panel::new(g,self.stickers.borrow().expanded);
        if !panel.hit(x,y) {self.picker_close(); return false}
        let dy=y-panel.y;let dx=x-panel.x;
        if dy<40{
            if dx>=panel.w-38{
                let mut s=self.stickers.borrow_mut();let (old,_)=s.sections(panel);let anchor=old.iter().rev().find(|r|r.band.top<=s.scroll).map(|r|(r.kind,((s.scroll-r.band.top-layout::TITLE).max(0)/r.band.grid.cell_h)as usize*r.band.grid.columns));
                s.expanded=!s.expanded;s.hover=None;s.restore_scroll=None;let new=Panel::new(g,s.expanded);
                if let Some((kind,index))=anchor{let (sections,total)=s.sections(new);if let Some(r)=sections.iter().find(|r|r.kind==kind){s.scroll=(r.band.top+layout::TITLE+(index/r.band.grid.columns)as i32*r.band.grid.cell_h).min(layout::scroll_limit(total,new.view()));}}
                drop(s);self.picker_layout_search();
            }else{
                let i=((dx-6).max(0)/((panel.w-48)/3).max(1)).min(2);
                self.picker_tab([Tab::Emoji,Tab::Sticker,Tab::Gif][i as usize]);
            }
        }else if dy<74{
            let input=self.picker_input();
            if !input.is_null(){
                if dx>=panel.w-34{SetWindowTextW(input,w!(""));}else{SetFocus(input);}
            }
        }else if dy<layout::HEADER{
            if self.stickers.borrow().tab!=Tab::Gif{self.picker_sources(x,y);}
        }else if dy>=panel.footer(){
            let choice={
                let s=self.stickers.borrow();
                self.picker_strip(panel,s.tab,s.source,&s.packs,s.installed).into_iter().find(|([bx,by,bw,bh],_,_)|( *bx..*bx+*bw).contains(&x)&&(*by..*by+*bh).contains(&y)).map(|(_,c,_)|c)
            };
            match choice{
                Some(Strip::Jump(kind))=>{
                    let mut s=self.stickers.borrow_mut();
                    let (sections,total)=s.sections(panel);
                    if let Some(section)=sections.iter().find(|section|section.kind==kind){
                        s.restore_scroll=None;s.scroll=section.band.top.min(layout::scroll_limit(total,panel.view()));
                    }
                }
                Some(Strip::Recent)=>self.picker_select(Source::Recent),
                Some(Strip::Favorite)=>self.picker_select(Source::Favorite),
                Some(Strip::Trending)=>self.picker_select(Source::Trending),
                Some(Strip::Archived)=>self.picker_select(Source::Archived),
                Some(Strip::BackCatalog)=>{let back=self.stickers.borrow().catalog_return;if let Some(back)=back{self.picker_select(back);}},
                Some(Strip::Pack(id))=>self.picker_select(Source::Pack(id)),
                Some(Strip::Manage)=>self.picker_manage(x,y),
                Some(Strip::Menu)=>self.picker_sources(x,y),
                Some(Strip::GifQuery(query))=>{
                    let input=self.picker_input();if !input.is_null(){SetWindowTextW(input,accounts::wide(query).as_ptr());self.picker_search_commit();}
                }
                None=>{}
            }
        }else if dx>=panel.w-11{
            self.picker_scrollbar(panel,y);
            let mut s=self.stickers.borrow_mut();
            s.dragging=true;
            drop(s);SetCapture(self.hwnd);
        }else{
            let (item,sticker_ready)={let s=self.stickers.borrow();let item=panel.hit_cell(&s,x,y).and_then(|(kind,i)|s.cell(kind,i));let ready=match &item{Some(CellItem::Sticker(st))=>s.ready_stickers.iter().any(|r|r.matches(s.generation,st,x,y)),_=>true};(item,ready)};
            match item{
                Some(CellItem::Emoji(e))=>self.insert_emoji(&e,None),
                Some(CellItem::Sticker(st)) if !sticker_ready=>self.request_picker_sticker(&st),
                Some(CellItem::Sticker(_)) if !self.show_editor()=>{},
                Some(CellItem::Sticker(st)) if st.custom!=0=>{
                    if !self.stickers.borrow().premium {self.alert("Для отправки пользовательского эмодзи требуется Telegram Premium.");}
                    else if !st.emoji.is_empty(){self.insert_emoji(&st.emoji,Some(st.custom));}
                }
                Some(CellItem::Sticker(st))=>self.send_sticker(&st),
                Some(CellItem::Pack(pack))=>self.picker_select(Source::Pack(pack.id)),
                Some(CellItem::Gif(gif))=>self.send_gif(&gif),
                Some(CellItem::More)=>self.picker_more(),
                None=>{}
            }
        }
        self.redraw(); true
    }
    unsafe fn picker_redraw(&self,panel:Panel){
        let g=self.geo.get();let rect=g.rect(panel.x,panel.y,panel.w,panel.h);
        InvalidateRect(self.hwnd,&rect,0);
    }
    unsafe fn picker_scrollbar(&self,panel:Panel,y:i32){
        let mut s=self.stickers.borrow_mut();
        let (_,total)=s.sections(panel);
        let limit=layout::scroll_limit(total,panel.view());
        let vh=panel.view();
        let thumb=(vh as i64*vh as i64/total.max(1) as i64).clamp(24.min(vh) as i64,vh as i64) as i32;
        let rel=(y-panel.y-layout::HEADER-thumb/2).clamp(0,(vh-thumb).max(0));
        s.restore_scroll=None;s.scroll=((rel as i64*limit as i64)/(vh-thumb).max(1) as i64) as i32;
        s.hover=None;
        drop(s);self.picker_redraw(panel);
    }
    pub unsafe fn picker_end_drag(&self){
        let drag=std::mem::replace(&mut self.stickers.borrow_mut().dragging,false);
        if drag&&GetCapture()==self.hwnd{ReleaseCapture();}
    }
    pub(crate) fn bench_picker_offset(&self)->i32{self.stickers.borrow().scroll}
    pub unsafe fn picker_wheel(&self,x:i32,y:i32,delta:i32)->bool {
        if !self.picker_open(){return false}
        let panel=Panel::new(self.geo.get(),self.stickers.borrow().expanded);
        if !panel.hit(x,y){return false}
        let mut s=self.stickers.borrow_mut();let (_,total)=s.sections(panel);
        // Wheel delta is proportional, including high-resolution trackpads. No page snapping.
        let old=s.scroll;
        s.restore_scroll=None;s.scroll=(s.scroll-delta*3/4).clamp(0,layout::scroll_limit(total,panel.view()));
        s.hover=Some((x,y));
        let changed=s.scroll!=old;
        drop(s);if changed{self.picker_redraw(panel);}true
    }
    pub unsafe fn picker_pointer(&self,x:i32,y:i32)->bool{
        if !self.picker_open(){return false}
        let panel=Panel::new(self.geo.get(),self.stickers.borrow().expanded);
        if self.stickers.borrow().dragging{self.picker_scrollbar(panel,y);return true}
        let mut s=self.stickers.borrow_mut();
        let hit=panel.hit(x,y);
        let next=if hit{Some((x,y))}else{None};
        let prev_cell=s.hover.and_then(|(px,py)|panel.hit_cell(&s,px,py));
        let next_cell=next.and_then(|(px,py)|panel.hit_cell(&s,px,py));
        let strip=self.picker_strip(panel,s.tab,s.source,&s.packs,s.installed);
        let bar_hit=|pt:Option<(i32,i32)>|pt.and_then(|(x,y)|strip.iter().find(|([bx,by,bw,bh],_,_)|(*bx..*bx+*bw).contains(&x)&&(*by..*by+*bh).contains(&y)).map(|(_,choice,_)|*choice));
        let changed=prev_cell!=next_cell||bar_hit(s.hover)!=bar_hit(next);
        let tooltip=bar_hit(next).and_then(|choice|match choice{Strip::Pack(id)=>s.packs.iter().find(|p|p.id==id).map(|p|p.title.clone()),Strip::Recent=>Some("Недавние".into()),Strip::Favorite=>Some("Избранные".into()),Strip::Menu=>Some("Все наборы и поиск".into()),Strip::Jump(Section::PackPreview(_))=>Some("Мои наборы".into()),Strip::Jump(Section::Category(i))=>CATEGORY_NAMES.get(i).map(|s|(*s).into()),Strip::Trending=>Some("Популярные наборы".into()),Strip::Archived=>Some("Архивированные наборы".into()),_=>None});
        s.hover=next;
        drop(s);
        if let Some(label)=tooltip{self.picker_tip_at(&label,x,y);}else{self.settings_tip_hide();}
        if changed{self.picker_redraw(panel);}
        hit
    }
    pub fn picker_contains(&self,x:i32,y:i32)->bool{
        self.picker_open()&&Panel::new(self.geo.get(),self.stickers.borrow().expanded).hit(x,y)
    }
    pub unsafe fn picker_context(&self,x:i32,y:i32)->bool {
        if !self.picker_open(){return false}
        let panel=Panel::new(self.geo.get(),self.stickers.borrow().expanded);
        if !panel.hit(x,y){return false}
        let (tab,item,src)={
            let s=self.stickers.borrow();
            (s.tab,panel.hit_cell(&s,x,y).and_then(|(k,i)|s.cell(k,i)),s.source)
        };
        match (tab,item){
            (Tab::Emoji,Some(CellItem::Emoji(emoji)))=>{
                let base=base_tone(&emoji);
                let variants:Vec<_>=catalog_index().entries.iter().map(|e|e.emoji).filter(|e|base_tone(e)==base).take(32).collect();
                if variants.len()>1{
                    let ids:Vec<_>=variants.iter().enumerate().map(|(i,e)|(if variants.len()<=6{100+i}else{5000+i},(*e).to_owned())).collect();
                    self.busy.set(true);let g=self.geo.get();let choice=popup::show(self.hwnd,&ids,g.s(x),g.s(y));self.busy.set(false);
                    if self.picker_open(){if let Some((_,emoji))=ids.iter().find(|(id,_)|*id==choice){self.insert_emoji(emoji,None);}}
                }
            }
            (Tab::Sticker,Some(CellItem::Sticker(st)))=>{
                let mut choices=vec![(1,if src==Source::Favorite{"Убрать из избранных"}else{"В избранные"}.into())];
                if st.set!=0{choices.push((2,"Открыть набор".into()));}
                self.busy.set(true);let g=self.geo.get();let choice=popup::show(self.hwnd,&choices,g.s(x),g.s(y));self.busy.set(false);
                if self.picker_open(){
                    if choice==1{
                        self.picker_send(json!({"@type":if src==Source::Favorite{"removeFavoriteSticker"}else{"addFavoriteSticker"},
                        "sticker":{"@type":"inputFileId","id":st.file.id},"@extra":{"op":"picker_favorite"}}));
                    }else if choice==2{self.picker_select(Source::Pack(st.set));}
                }
            }
            (Tab::Gif,Some(CellItem::Gif(gif)))=>{
                let saved=gif.inline.is_none();
                let choices=[(1,if saved{"Убрать из сохранённых GIF"}else{"Сохранить GIF"}.into())];
                self.busy.set(true);let g=self.geo.get();let choice=popup::show(self.hwnd,&choices,g.s(x),g.s(y));self.busy.set(false);
                if self.picker_open()&&choice==1{
                    self.picker_send(json!({"@type":if saved{"removeSavedAnimation"}else{"addSavedAnimation"},
                        "animation":{"@type":"inputFileId","id":gif.file.id},"@extra":{"op":"picker_gif_favorite"}}));
                }
            }
            _=>{}
        }
        true
    }
    unsafe fn insert_emoji(&self,emoji:&str,custom:Option<i64>) {
        if self.reaction_target_choice(emoji,custom){return}
        if !self.show_editor() || self.ui.borrow().edit.as_ref().is_some_and(|e|e.sending) {return}
        let mut a=0u32;let mut b=0u32;
        SendMessageW(self.editor,EM_GETSEL,(&mut a as *mut u32) as usize,(&mut b as *mut u32) as isize);
        let mut buf=vec![0u16;(GetWindowTextLengthW(self.editor).max(0)as usize).min(crate::text_data::EDITOR_LIMIT).saturating_mul(2)+1];let len=GetWindowTextW(self.editor,buf.as_mut_ptr(),buf.len() as i32).max(0) as usize;
        let native_rich=crate::rich::is_rich_editor(self.editor);
        let before=get_text(self.editor);
        let length=before.encode_utf16().count();
        let offset=|n:u32|if native_rich{(n as usize).min(length)}else{buf[..(n as usize).min(len)].iter().filter(|&&c|c!=13).count().min(length)};
        let (mut start,mut end)=(offset(a),offset(b));
        // A collapsed caret inside a grapheme moves to its end; a selected
        // partial grapheme is replaced in full, preserving UTF-16 boundaries.
        use unicode_segmentation::UnicodeSegmentation;
        let mut at=0;
        for g in before.graphemes(true) {
            let next=at+g.encode_utf16().count();
            if start==end && start>at && start<next {start=next;end=next;}
            else { if start>at&&start<next {start=at;} if end>at&&end<next{end=next;} }
            at=next;
        }
        let native=|offset:usize|if native_rich{offset}else{let mut n=0;let mut pos=0;while pos<len && n<offset {if buf[pos]!=13 {n+=1;}pos+=1;}pos};
        SendMessageW(self.editor,EM_SETSEL,native(start),native(end) as isize);
        if before.encode_utf16().count().saturating_sub(end.saturating_sub(start))+emoji.encode_utf16().count()>crate::text_data::EDITOR_LIMIT {self.alert("Сообщение слишком длинное.");return}
        SetFocus(self.editor);
        let wide=accounts::wide(emoji);
        SendMessageW(self.editor,EM_REPLACESEL,1,wide.as_ptr() as isize);
        let after=get_text(self.editor);
        let n=emoji.encode_utf16().count();
        let actual:Vec<_>=after.encode_utf16().skip(start).take(n).collect();
        if actual==emoji.encode_utf16().collect::<Vec<_>>() {
            if let Some(id)=custom {
                let mut ui=self.ui.borrow_mut();
                let fmt=if ui.edit.is_some(){&mut ui.editing}else{&mut ui.format};
                *fmt=crate::rich::adjust(fmt,&after);
                if let Some(list)=fmt["entities"].as_array_mut(){
                    list.retain(|v| {
                        if v["type"]["@type"]!="textEntityTypeCustomEmoji" {return true}
                        let a=number(&v["offset"]);let b=a.saturating_add(number(&v["length"]));
                        a>=(start+n) as i64 || b<=start as i64
                    });
                    list.push(json!({"@type":"textEntity","offset":start,"length":n,
                        "type":{"@type":"textEntityTypeCustomEmoji","custom_emoji_id":id.to_string()}}));
                    list.sort_by_key(|v|number(&v["offset"]));
                }
            } else {
                let profile=self.picker_profile(); self.stickers.borrow_mut().recent(profile,emoji.into());
            }
        }
        self.apply_editor_format();
        self.refresh_ui();
    }
    pub(crate) unsafe fn restore_remote_send(&self,v:&Value)->bool{
        let profile=self.profile();let me=self.model.borrow().me;let chat=number(&v["chat"]);let reply=crate::text_data::num(&v["reply"]);let target=&v["format"]["_hadal_send_route"]["target"];
        if self.locked.get()||self.model.borrow().current_id()!=Some(chat)||!self.model.borrow().can_write()||self.current_topic_target()!=*target{self.alert("Открой исходную тему отправки.");return false}
        if let Some(id)=reply{if !self.require_recovered_reply(chat,id,target,&v["format"]["reply_quote"]){return false}}
        let payload=&v["format"]["_hadal_remote"];
        if payload["kind"]=="inline"{
            let bot=number(&payload["bot"]);let Some(name)=payload["name"].as_str()else{return false};let Some(query)=payload["query"].as_str()else{return false};
            if bot<=0||name.is_empty()||!name.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'){return false}
            if !self.approve("Повторить поиск inline-бота?","Старый результат мог устареть. Будет восстановлен запрос; выбери результат вручную.","Восстановить запрос")||self.locked.get()||self.profile()!=profile||self.model.borrow().me!=me||self.model.borrow().current_id()!=Some(chat)||self.current_topic_target()!=*target{return false}
            let mut ui=self.ui.borrow_mut();ui.format=v["format"].clone();ui.format["_hadal_remote"]=Value::Null;ui.format["_hadal_inline_expected_bot"]=json!(bot);ui.reply=reply;ui.recovered_mode=crate::text_data::SendMode::restore(&v["mode"]);drop(ui);
            self.update_input(&accounts::wide(&format!("@{name} {query}")));self.refresh_ui();return true
        }
        let mut content=payload["content"].clone();let field=match payload["kind"].as_str(){Some("sticker") if content["@type"]=="inputMessageSticker"=>"sticker",Some("animation") if content["@type"]=="inputMessageAnimation"=>"animation",_=>return false};
        if !self.model.borrow().can_sticker(){self.alert("Отправка медиа теперь запрещена.");return false}
        let id=number(&content[field][field]["id"]);if id<=0{return false}
        if let Some(remote)=payload["remote"].as_str().filter(|x|!x.is_empty()&&x.len()<=4096){content[field][field]=json!({"@type":"inputFileRemote","id":remote});}
        let mode = if let Some(mode) = crate::text_data::SendMode::restore(&v["mode"]) {
            let Some(choice) = self.choose_recovered_mode(mode) else { return false };
            choice
        } else {
            if !self.approve("Повторить отправку медиа?", "Отправить ранее выбранное медиа в исходную тему?", "Отправить") { return false }
            crate::text_data::SendMode::Normal
        };
        if self.locked.get()||self.profile()!=profile||self.model.borrow().me!=me||self.model.borrow().current_id()!=Some(chat)||self.current_topic_target()!=*target||!self.model.borrow().can_sticker()||reply.is_some_and(|id|!self.recovered_reply_valid(chat,id,target,&v["format"]["reply_quote"])){return false}
        let seq=match self.book.borrow_mut().allocate(chat,None,""){Ok(n)=>n,Err(_)=>return false};
        {let mut b=self.book.borrow_mut();b.format(seq,v["format"].clone());b.destination(seq,chat,self.current_topic(),target);if let Some(id)=reply{b.reply(seq,id);}}
        let mut req=json!({"@type":"sendMessage","chat_id":chat,"topic_id":target,"input_message_content":content,"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},"@extra":{"op":"send","chat":chat,"seq":seq,"sticker":true}});
        if let Some(id)=reply{req["reply_to"]=crate::actions::reply(id);if v["format"]["reply_quote"]["quote"].is_object(){req["reply_to"]["quote"]=v["format"]["reply_quote"]["quote"].clone();}}
        if !mode.valid_at(crate::date_ui::now()) { self.book.borrow_mut().cancel(seq); return false }
        mode.apply(&mut req);
        self.book.borrow_mut().record_mode(&req["@extra"], mode);
        if !self.send(req){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен. Запись сохранена.");return false}true
    }
    unsafe fn send_gif(&self,gif:&Gif){
        let (chat,allowed)={let m=self.model.borrow();(m.current_id(),m.can_sticker())};
        let Some(chat)=chat.filter(|_|allowed) else {self.alert("Отправка GIF в этом чате недоступна.");return};
        let (reply,blocked)={let ui=self.ui.borrow();(ui.reply,ui.edit.is_some()||!ui.uploads.is_empty()||!ui.forward.is_empty())};
        if blocked {self.alert("Заверши текущую отправку или редактирование.");return}
        if !self.validate_reply_quote(){return}
        let target=match self.composition_target(chat,reply){Ok(t)=>t,Err(e)=>{self.alert(&e);return}};
        let mut book=self.book.borrow_mut();
        let seq=match book.allocate(chat,None,""){Ok(n)=>n,Err(e)=>{drop(book);self.alert(&e);return}};
        book.set_topic(seq,self.current_topic());drop(book);
        let options=json!({"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0});
        let mut request=if let Some((query,result))=&gif.inline{
            json!({"@type":"sendInlineQueryResultMessage","chat_id":chat,"query_id":query.to_string(),"result_id":result,"hide_via_bot":false,"options":options})
        }else{
            json!({"@type":"sendMessage","chat_id":chat,"options":options,
                "input_message_content":{"@type":"inputMessageAnimation","animation":{"@type":"inputAnimation",
                    "animation":{"@type":"inputFileId","id":gif.file.id},"thumbnail":null,
                    "added_sticker_file_ids":[],"duration":gif.duration,"width":gif.width,"height":gif.height},
                    "caption":{"@type":"formattedText","text":"","entities":[]},"show_caption_above_media":false,"has_spoiler":false}})
        };
        request["@extra"]=json!({"op":"send","seq":seq,"chat":chat,"sticker":true});
        self.bind_topic(&mut request);
        if let Some(id)=reply{self.bind_reply(&mut request,id);}
        request["topic_id"]=target.clone();
        let payload=if let Some((query,result))=&gif.inline{let s=self.stickers.borrow();json!({"kind":"inline","bot":s.gif_bot,"name":"gif","query":s.query,"query_id":query,"result":result})}else{json!({"kind":"animation","content":request["input_message_content"],"remote":gif.remote})};
        {let mut book=self.book.borrow_mut();let mut fmt=self.ui.borrow().format.clone();fmt["_hadal_remote"]=payload;book.format(seq,fmt);book.destination(seq,chat,self.current_topic(),&target);if let Some(id)=reply{book.reply(seq,id);}}
        self.apply_send_mode(&mut request);
        if !self.send_mode_valid()||!self.send(request){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен.");return}
        self.ui.borrow_mut().reply=None;
        self.picker_close();self.refresh_ui();
    }
    unsafe fn send_sticker(&self,st:&Sticker) {
        let (chat,allowed)={let m=self.model.borrow();(m.current_id(),m.can_sticker())};
        if !allowed || chat.is_none() || st.custom!=0 || st.file.id<=0 {self.alert("Отправка стикеров в этом чате недоступна.");return}
        let chat=chat.unwrap();
        let (reply,blocked)={let ui=self.ui.borrow();(ui.reply,ui.edit.is_some()||!ui.uploads.is_empty()||!ui.forward.is_empty())};
        if blocked {self.alert("Заверши текущую отправку или редактирование.");return}
        if !self.validate_reply_quote(){return}
        let target=match self.composition_target(chat,reply){Ok(t)=>t,Err(e)=>{self.alert(&e);return}};
        let mut book=self.book.borrow_mut();
        let seq=match book.allocate(chat,None,""){Ok(n)=>n,Err(e)=>{drop(book);self.alert(&e);return}};
        book.set_topic(seq,self.current_topic());drop(book);
        let mut req=send_request(chat,st,seq);
        self.bind_topic(&mut req);
        if let Some(id)=reply{self.bind_reply(&mut req,id);}
        req["topic_id"]=target.clone();
        {let mut book=self.book.borrow_mut();let mut fmt=self.ui.borrow().format.clone();fmt["_hadal_remote"]=json!({"kind":"sticker","content":req["input_message_content"],"remote":st.remote});book.format(seq,fmt);book.destination(seq,chat,self.current_topic(),&target);if let Some(id)=reply{book.reply(seq,id);}}
        self.apply_send_mode(&mut req);
        if !self.send_mode_valid()||!self.send(req){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен.");return}
        self.ui.borrow_mut().reply=None;
        self.picker_close();self.refresh_ui();
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn custom_cache_is_bounded_and_preserves_full_width_ids(){
        let mut s=State::default();
        for n in 1..=MAX_EMOJI_CACHE+3 {
            let item=Sticker::parse(&json!({"full_type":{"@type":"stickerFullTypeCustomEmoji","custom_emoji_id":(i64::MAX-n as i64).to_string()},
                "sticker":{"id":n as i64},"format":{"@type":"stickerFormatWebm"}})).unwrap();
            assert!(item.webm);
            s.cache(item);
        }
        assert_eq!(s.cache.len(),MAX_EMOJI_CACHE);
        assert!(!s.cache.contains_key(&(i64::MAX-1)));
    }
    #[test] fn dense_layout_category_order_and_pack_preview(){
        assert_eq!(CATEGORIES.len(),CATALOG.lines().count());
        let mut s=State::default();s.search_unicode("demo");
        assert_eq!(s.groups.len(),9);
        assert!(s.groups[0].contains(&"😀".into()) && s.groups[2].contains(&"🐙".into()));
        assert!(!s.groups.iter().flatten().any(|e|has_tone(e)));
        let g=Geo::from_pixels(1440,900,96);
        let panel=Panel::new(g,false);let expanded=Panel::new(g,true);
        assert_eq!(panel.emoji_grid().columns,9);
        assert!(expanded.emoji_grid().columns>=12 && expanded.h>panel.h);
        let (sections,total)=s.sections(panel);
        assert_eq!(sections[0].kind,Section::Category(0));assert!(total>panel.view()*5);
        let min=Panel::new(Geo::from_pixels(710,465,96),true);
        assert!(min.x>=0 && min.y>=HEAD && min.footer()>layout::HEADER);
    }
    #[test] fn searches_unicode_russian_english_and_keeps_recent_separate(){
        let mut s=State::default();s.query="осьминог".into();s.search_unicode("a");assert!(s.filtered.contains(&"🐙".into()));
        s.query="octopus".into();s.search_unicode("b");assert!(s.filtered.contains(&"🐙".into()));
        s.query="thumbs up".into();s.search_unicode("b");assert!(s.filtered.contains(&"👍🏽".into()));
        s.recent("a".into(),"🐙".into());s.query.clear();s.search_unicode("a");assert_eq!(s.filtered.first().unwrap(),"🐙");
        s.search_unicode("b");assert_ne!(s.filtered.first().unwrap(),"🐙");
    }
}

impl App{
    pub(crate) fn accessible_picker(&self)->Vec<(String,String,[i32;4])>{
        let s=self.stickers.borrow();if !s.open{return vec![]}
        let p=Panel::new(self.geo.get(),s.expanded);let mut out=Vec::new();
        let mut add=|key:String,name:String,r:[i32;4]|out.push((format!("picker:{}:{key}",s.generation),name,r));
        let tw=(p.w-48)/3;
        for (i,label) in ["Эмодзи","Стикеры","GIF"].iter().enumerate(){add(format!("tab:{i}"),(*label).into(),[p.x+6+i as i32*tw,p.y+4,tw,33]);}
        add("expand".into(),if s.expanded{"Свернуть панель"}else{"Развернуть панель"}.into(),[p.x+p.w-36,p.y+4,30,32]);
        if !s.query.is_empty(){add("clear".into(),"Очистить поиск".into(),[p.x+p.w-34,p.y+42,25,30]);}
        let (sections,_)=s.sections(p);
        if s.tab!=Tab::Gif{add("packs".into(),"Перейти к набору или найти набор".into(),[p.x+8,p.y+74,p.w-16,layout::HEADER-74]);}
        let [vx,vy,vw,vh]=p.content_rect();
        for section in &sections{
            for i in section.band.visible(s.scroll,p.view()){
                if let Some(item)=s.cell(section.kind,i){
                    let name=match item {
                        CellItem::Emoji(text)=>format!("Эмодзи {text}"),
                        CellItem::Sticker(st)=>{let rect=p.item_rect(section.band,i,s.scroll);if s.ready_stickers.iter().any(|r|r.matches(s.generation,&st,rect[0]+rect[2]/2,rect[1]+rect[3]/2)){format!("Стикер {}",st.emoji)}else{format!("Стикер: {}. Нажми для предпросмотра",self.sticker_label(&st))}},
                        CellItem::Pack(pack)=>format!("Набор {}",pack.title),
                        CellItem::Gif(gif)=>format!("GIF, {} секунд",gif.duration),
                        CellItem::More=>"Загрузить ещё".into()
                    };
                    let [x,y,w,h]=p.item_rect(section.band,i,s.scroll);
                    let l=x.max(vx);let t=y.max(vy);let r=(x+w).min(vx+vw);let b=(y+h).min(vy+vh);
                    if l<r&&t<b{add(format!("cell:{:?}:{i}",section.kind),name,[l,t,r-l,b-t]);}
                }
            }
        }
        for (i,(rect,choice,label)) in self.picker_strip(p,s.tab,s.source,&s.packs,s.installed).into_iter().enumerate(){
            let name=match choice{
                Strip::Jump(Section::Recent)|Strip::Recent=>"Недавние".into(),
                Strip::Jump(Section::Category(i))=>CATEGORY_NAMES.get(i).copied().unwrap_or("Категория").into(),
                Strip::Jump(_)=>"Перейти к набору".into(),
                Strip::Favorite=>"Избранное".into(),Strip::Pack(_)=>label,
                Strip::Manage=>"Управление набором".into(),Strip::Menu=>"Источники".into(),
                Strip::GifQuery(q)=>format!("Поиск GIF: {q}"),Strip::Trending=>"Популярные наборы".into(),
                Strip::Archived=>"Архив наборов".into(),Strip::BackCatalog=>"Назад к каталогу".into()
            };add(format!("strip:{i}"),name,rect);
        }
        let g=self.geo.get();let emoji=g.composer().emoji;
        if !s.pack_view{add("close".into(),"Закрыть панель эмодзи".into(),emoji);}
        out
    }
}

#[cfg(test)]
#[test]
fn catalog_index_matches_reference_across_queries() {
    let index=catalog_index();
    let mut state=State::default();
    for q in ["o","oc","octopus","OCTOPUS","thumbs up","thumb","\u{443}\u{43b}\u{44b}\u{431}\u{43a}\u{430}","\u{1f419}","\u{1f44d}\u{1f3fd}","not-found","  "] {
        state.query=q.into();
        state.search_unicode("no-recents");
        let lower=q.to_lowercase();
        let words:Vec<_>=lower.split_whitespace().collect();
        let expected:Vec<String>=CATALOG.lines().filter_map(|l|l.split_once('\t')).filter(|(emoji,tags)|words.iter().all(|w|tags.to_lowercase().contains(w)||emoji.contains(w))).map(|(e,_)|e.into()).collect();
        assert_eq!(state.filtered,expected);
        assert!(std::ptr::eq(index,catalog_index()));
    }
}

#[cfg(test)]mod preview_stamp_tests{use super::*;#[test]fn no_blind_sticker_send_after_scroll_or_generation(){let st=Sticker::parse(&json!({"set_id":20,"emoji":"😀","format":{"@type":"stickerFormatWebp"},"sticker":{"id":33,"remote":{"id":"a"},"local":{"path":"","is_downloading_completed":false}}})).unwrap();let key=StickerStamp::new(1,&st,[20,30,40,40]);assert!(key.matches(1,&st,30,40));assert!(!key.matches(2,&st,30,40));assert!(!key.matches(1,&st,60,40));let mut changed=st.clone();changed.remote="b".into();assert!(!key.matches(1,&changed,30,40));}}

#[test]fn picker_view_rejects_bad_scope_and_caps_offsets(){let mut state=State::default();state.restore_picker_view(&json!({"version":1,"expanded":true,"last":["sticker","pack","23"],"positions":[[["sticker","pack","23"],200],[["gif","pack","23"],42],[["sticker","search","0"],1],[["emoji","recent","0"],-1]]}));assert!(state.expanded);assert!(state.last_source==Some((Tab::Sticker,Source::Pack(23))));assert_eq!(state.positions.len(),1);assert_eq!(state.positions[0].2,200);let v=state.picker_view_packet();let mut b=State::default();b.restore_picker_view(&v);assert!(b.last_source==state.last_source);assert_eq!(b.positions.len(),1);}
