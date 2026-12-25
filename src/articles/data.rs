//! Bounded, pure TDLib preview and article parsing.
use crate::media::File;
use serde_json::{json, Value};
#[path="direct_data.rs"] pub(super) mod direct_data;
const MAX_BLOCKS: usize = 512;
const MAX_TEXT: usize = 262_144;
const MAX_DEPTH: usize = 20;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
    pub thumb: Option<File>,
    pub above: bool,
    pub instant: bool,
    pub instant_version:i64,
}

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn limited(s: &str, max: usize) -> String {
    s.chars().take(max).filter(|c| *c != '\0').collect()
}

pub(super) fn safe_url(s: &str) -> bool {
    (s.starts_with("https://") || s.starts_with("http://"))
        && s.len() <= 8192
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && s.split_once("://").is_some_and(|(_, rest)| {
            let host=rest.split(['/', '?', '#']).next().unwrap_or("");
            !host.is_empty()&&!host.contains('@')&&!rest.contains('\\')
                && !rest.chars().any(|c|matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}'))
        }) && !s.starts_with("https://hadal.invalid/iv-anchor/")
}

fn thumbnail(photo: &Value) -> Option<File> {
    photo["sizes"].as_array()?.iter().filter_map(|s| {
        let f = File::parse(&s["photo"])?;
        let w = s["width"].as_i64().unwrap_or(0);
        let h = s["height"].as_i64().unwrap_or(0);
        (f.size > 0 && f.size <= 2 * 1024 * 1024 && w > 0 && h > 0)
            .then_some((f, w, h))
    }).min_by_key(|(_,w,h)| ((*w).max(*h).saturating_sub(400)).unsigned_abs())
    .map(|(f,_,_)| f)
}

impl Preview {
    pub fn parse(content: &Value) -> Option<Self> {
        if content["@type"] != "messageText" || content["link_preview_options"]["is_disabled"] == true {
            return None;
        }
        // Never leak a hidden URL through a preview card. A message edit can
        // change its entities and will re-run this check.
        if content["text"]["entities"].as_array().is_some_and(|items|
            items.iter().any(|e| e["type"]["@type"] == "textEntityTypeSpoiler")) {
            return None;
        }
        let v = &content["link_preview"];
        let url = field(v, "url");
        if !safe_url(url) { return None; }
        let photo = &v["type"]["photo"];
        let mut description = field(&v["description"], "text");
        if v["description"]["entities"].as_array().is_some_and(|items|
            items.iter().any(|e| e["type"]["@type"] == "textEntityTypeSpoiler")) {
            description = "Скрытое описание";
        }
        let site = field(v, "site_name");
        let title = field(v, "title");
        Some(Self {
            url: url.into(),
            site: limited(if site.is_empty() { field(v, "display_url") } else { site }, 160),
            title: limited(if title.is_empty() { url } else { title }, 300),
            description: limited(description, 600),
            thumb: thumbnail(photo)
                .or_else(|| thumbnail(&v["type"]["cover"]))
                .or_else(|| thumbnail(&v["type"]["thumbnail"]))
                .or_else(|| File::parse(&v["type"]["video"]["thumbnail"]["file"])
                    .filter(|f| f.size > 0 && f.size <= 2*1024*1024)),
            above: v["show_above_text"] == true,
            instant: v["instant_view_version"].as_i64().unwrap_or(0) > 0,
            instant_version:v["instant_view_version"].as_i64().unwrap_or(0),
        })
    }

}
pub fn preview_options(fmt: &Value, default_disabled: bool) -> Value {
    let v = &fmt["preview"];
    if v.is_object() {
        let mut out = v.clone();
        out["@type"] = json!("linkPreviewOptions");
        return out;
    }
    json!({"@type":"linkPreviewOptions","is_disabled":default_disabled})
}

// Instant View is a typed tree (not HTML). Keep inline UTF-16 entity offsets
// so the native history renderer can shape mixed-script rich text correctly.
const MAX_RICH:usize=8192;
const MAX_CELLS:usize=512;
const MAX_COLS:usize=24;
const MAX_ROWS:usize=128;
pub(super) const ANCHOR_PREFIX:&str="https://hadal.invalid/iv-anchor/";
pub(super) fn anchor_key(name:&str)->Option<String>{
    if name.is_empty()||name.len()>160||name.chars().any(|c|c.is_control()){return None}
    let mut s=ANCHOR_PREFIX.to_owned();
    for b in name.bytes(){use std::fmt::Write;let _=write!(s,"{b:02x}");}
    Some(s)
}
fn anchor_url(url:&str)->bool{url.starts_with(ANCHOR_PREFIX)}
#[derive(Clone, Default)]
pub(super) struct Rich{
    pub text:String,
    pub entities:Vec<Value>,
    pub anchors:Vec<String>,
    pub icons:Vec<(i64,File)>,
    units:usize,
    nodes:usize,
    truncated:bool,
}
impl std::fmt::Debug for Rich{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.debug_struct("Rich").field("units",&self.units).field("entities",&self.entities.len()).finish()
    }
}
impl Rich{
    fn plain(s:&str)->Self{let mut r=Self::default();r.push(s,MAX_RICH);r}
    fn parse(v:&Value,limit:usize)->Self{let mut r=Self::default();r.walk(v,0,limit.min(MAX_RICH));r}
    fn push(&mut self,s:&str,limit:usize){
        for c in s.chars(){
            if self.units+c.len_utf16()>limit{self.truncated=true;break}
            if c=='\0'{continue}
            // Keep line breaks/tab, sanitize other control/bidi override chars.
            if (c.is_control()&&!matches!(c,'\n'|'\r'|'\t'))||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){continue}
            self.text.push(c);self.units+=c.len_utf16();
        }
    }
    fn entity(&mut self,start:usize,kind:Value){
        if self.units>start&&(self.entities.len()<1024||kind["@type"]=="textEntityTypeSpoiler"){
            self.entities.push(json!({"@type":"textEntity","offset":start,"length":self.units-start,"type":kind}));
        }
    }
    fn walk(&mut self,v:&Value,level:usize,limit:usize){
        if level>MAX_DEPTH||self.units>=limit||self.entities.len()>=1024||self.nodes>=4096{self.truncated=true;return}
        self.nodes+=1;
        let start=self.units;
        let ty=field(v,"@type");
        let entity=match ty{
            "richTextPlain"=>{self.push(field(v,"text"),limit);return}
            "richTexts"=>{if v["texts"].as_array().is_some_and(|x|x.len()>512){self.truncated=true;}for c in v["texts"].as_array().into_iter().flatten().take(512){self.walk(c,level+1,limit)}return}
            "richTextCustomEmoji"=>{
                let alt=field(v,"alternative_text");self.push(if alt.is_empty(){"◈"}else{alt},limit);
                let id=v["custom_emoji_id"].as_i64().or_else(||v["custom_emoji_id"].as_str()?.parse().ok()).unwrap_or_default();
                if id>0{self.entity(start,json!({"@type":"textEntityTypeCustomEmoji","custom_emoji_id":id.to_string()}));}return
            }
            "richTextIcon"=>{
                let doc=&v["document"];let mime=field(doc,"mime_type");
                let width=v["width"].as_i64().unwrap_or(0);let height=v["height"].as_i64().unwrap_or(0);
                let file=File::parse(&doc["document"]).filter(|f|f.size>0&&f.size<=2*1024*1024);
                if let Some(file)=file.filter(|_|matches!(mime,"image/jpeg"|"image/png"|"image/webp"|"image/gif"|"image/bmp")&&width>0&&height>0&&width<=4096&&height<=4096&&self.icons.len()<128){
                    let id=self.icons.len()as i64+1;let scale=(64.0/(width.max(height)as f64)).min(1.);
                    let w=(width as f64*scale).round().max(4.)as i32;let h=(height as f64*scale).round().max(4.)as i32;
                    self.push("□",limit);if self.units>start{self.icons.push((id,file));self.entity(start,json!({"@type":"hadalArticleInlineIcon","id":id,"width":w,"height":h}));}
                }else{self.push("[изображение недоступно]",limit);}
                return
            }
            "richTextMathematicalExpression"=>{self.push(field(v,"expression"),limit);self.entity(start,json!({"@type":"textEntityTypeCode"}));return}
            "richTextAnchor"|"richTextReference"=>{
                if self.anchors.len()<128{if let Some(key)=anchor_key(field(v,"name")){self.anchors.push(key);}}else{self.truncated=true;}
                self.walk(&v["text"],level+1,limit);return
            }
            "richTextBold"=>Some(json!({"@type":"textEntityTypeBold"})),
            "richTextItalic"=>Some(json!({"@type":"textEntityTypeItalic"})),
            "richTextUnderline"=>Some(json!({"@type":"textEntityTypeUnderline"})),
            "richTextStrikethrough"=>Some(json!({"@type":"textEntityTypeStrikethrough"})),
            "richTextFixed"|"richTextCode"=>Some(json!({"@type":"textEntityTypeCode"})),
            "richTextSpoiler"=>Some(json!({"@type":"textEntityTypeSpoiler"})),
            "richTextMarked"=>Some(json!({"@type":"textEntityTypeBold"})),
            "richTextUrl"=>{
                let url=field(v,"url");
                if safe_url(url)&&!anchor_url(url){Some(json!({"@type":"textEntityTypeTextUrl","url":url}))}else{None}
            },
            "richTextAnchorLink"|"richTextReferenceLink"=>{
                (if ty=="richTextAnchorLink"&&v["anchor_name"]==""{Some(ANCHOR_PREFIX.into())}else{anchor_key(field(v,if ty=="richTextReferenceLink"{"reference_name"}else{"anchor_name"}))}).map(|url|json!({"@type":"textEntityTypeTextUrl","url":url}))
            }
            _=>None,
        };
        if let Some(text)=v.as_str(){self.push(text,limit)}
        else if v["text"].is_object(){self.walk(&v["text"],level+1,limit)}
        else if v["text"].is_string(){self.push(field(v,"text"),limit)}
        if self.units==start&&matches!(ty,"richTextUrl"|"richTextAnchorLink"|"richTextReferenceLink"){
            self.push(if ty=="richTextAnchorLink"{"Перейти"}else if safe_url(field(v,"url")){field(v,"url")}else{"Ссылка"},limit);
        }
        if let Some(entity)=entity{self.entity(start,entity)}
    }
    pub fn format(&self,kind:Kind)->Value{
        let mut entities=self.entities.clone();
        let style=match kind{Kind::Title|Kind::Heading=>Some("textEntityTypeBold"),Kind::Code=>Some("textEntityTypeCode"),Kind::Quote=>Some("textEntityTypeItalic"),_=>None};
        if let Some(style)=style{if self.units>0{entities.insert(0,json!({"@type":"textEntity","offset":0,"length":self.units,"type":{"@type":style}}));}}
        json!({"text":self.text,"entities":entities})
    }
}
#[derive(Clone,Debug)]
pub(super) struct TableCell{
    pub rich:Rich,pub row:usize,pub col:usize,pub span_x:usize,pub span_y:usize,
    pub header:bool,pub align:String,pub valign:String,
}
#[derive(Clone,Debug)]
pub(super) struct Table{pub cells:Vec<TableCell>,pub rows:usize,pub cols:usize,pub striped:bool,pub border:bool,truncated:bool}
impl Table{
    fn parse(v:&Value,budget:&mut usize,cell_budget:&mut usize)->Self{
        let mut t=Self{cells:vec![],rows:0,cols:0,striped:v["is_striped"]==true,border:v["is_bordered"]==true,truncated:v["cells"].as_array().is_some_and(|a|a.len()>MAX_ROWS)};
        let mut occupied=[0u32;MAX_ROWS];
        for (row,r) in v["cells"].as_array().into_iter().flatten().take(MAX_ROWS).enumerate(){
            if r.as_array().is_some_and(|a|a.len()>MAX_COLS){t.truncated=true;}
            for c in r.as_array().into_iter().flatten().take(MAX_COLS){
                if t.cells.len()>=MAX_CELLS||*budget==0||*cell_budget==0{t.truncated=true;return t}
                let Some(col)=(0..MAX_COLS).find(|&col|occupied[row]&(1<<col)==0)else{t.truncated=true;break};
                let mut span_x=c["colspan"].as_i64().unwrap_or(1).clamp(1,(MAX_COLS-col)as i64)as usize;
                let span_y=c["rowspan"].as_i64().unwrap_or(1).clamp(1,(MAX_ROWS-row)as i64)as usize;
                while span_x>1&&(row..row+span_y).any(|r|occupied[r]&(((1u32<<span_x)-1)<<col)!=0){span_x-=1}
                if (row..row+span_y).any(|r|occupied[r]&(((1u32<<span_x)-1)<<col)!=0){continue}
                for r in row..row+span_y{occupied[r]|=((1u32<<span_x)-1)<<col;}
                let rich=Rich::parse(&c["text"],(*budget).min(2048));*budget=budget.saturating_sub(rich.units);t.truncated|=rich.truncated;
                *cell_budget-=1;
                t.cells.push(TableCell{rich,row,col,span_x,span_y,header:c["is_header"]==true,
                    align:limited(field(&c["align"],"@type"),80),valign:limited(field(&c["valign"],"@type"),80)});
                t.rows=t.rows.max(row+span_y);t.cols=t.cols.max(col+span_x);
            }
        }
        t
    }
}
#[derive(Clone,Debug)]
pub(super) struct Visual{pub item:crate::reader_media_data::Item,pub thumb:Option<File>,pub spoiler:bool,pub caption:Rich,pub url:Option<String>}
impl Visual{
    fn parse(v:&Value,budget:usize)->Option<Self>{
        let item=crate::reader_media_data::article(v)?;
        let data=match field(v,"@type"){"pageBlockVideo"=>&v["video"],"pageBlockAnimation"=>&v["animation"],"pageBlockAudio"=>&v["audio"],_=>&Value::Null};
        let thumb=if item.kind==crate::reader_media_data::Kind::Photo{thumbnail(&v["photo"])}else{
            let raw=if field(v,"@type")=="pageBlockAudio"{&data["album_cover_thumbnail"]["file"]}else{&data["thumbnail"]["file"]};
            File::parse(raw).filter(|f|f.size>0&&f.size<=2*1024*1024)
        };
        let url=field(v,"url");Some(Self{item,thumb,spoiler:v["has_spoiler"]==true,caption:Rich::parse(&v["caption"]["text"],budget.min(2048)),
            url:safe_url(url).then(||url.to_owned())})
    }
    pub fn masked_caption(&self)->String{crate::rich_semantics::masked(&self.caption.text,&self.caption.format(Kind::Body))}
}
/// A server-specified *direct* media URL. The HTML member is deliberately
/// ignored: it cannot supply a URL or turn this object into an executable page.
#[derive(Clone,Debug)]
pub(super) struct DirectEmbed{pub source:direct_data::Source,pub poster:Option<File>,pub width:i32,pub height:i32,pub caption:Rich}
impl DirectEmbed{
    fn parse(v:&Value,budget:usize)->Option<Self>{
        let source=direct_data::Source::parse(field(v,"url"))?;
        let dim=|key|v[key].as_i64().unwrap_or_default().clamp(0,8192)as i32;
        Some(Self{source,poster:thumbnail(&v["poster_photo"]),width:dim("width"),height:dim("height"),caption:Rich::parse(&v["caption"]["text"],budget.min(2048))})
    }
    pub fn masked_caption(&self)->String{crate::rich_semantics::masked(&self.caption.text,&self.caption.format(Kind::Body))}
}
#[derive(Clone,Copy,Debug)]
pub(super) struct MapPoint{pub lat:f64,pub lon:f64,pub zoom:i32,pub width:i32,pub height:i32}
impl MapPoint{
    fn parse(v:&Value)->Option<Self>{
        let loc=&v["location"];let lat=loc["latitude"].as_f64()?;let lon=loc["longitude"].as_f64()?;
        if !lat.is_finite()||!lon.is_finite()||!(-90.0..=90.).contains(&lat)||!(-180.0..=180.).contains(&lon){return None}
        Some(Self{lat,lon,zoom:v["zoom"].as_i64().unwrap_or(15).clamp(13,20)as i32,
            width:v["width"].as_i64().unwrap_or(640).clamp(16,1024)as i32,height:v["height"].as_i64().unwrap_or(400).clamp(16,1024)as i32})
    }
}
#[derive(Clone, Debug)]
pub(super) enum Block {
    Text { content: Rich, kind: Kind, depth: i32 },
    Media { visual:Visual, depth:i32 },
    DirectEmbed { embed:DirectEmbed, depth:i32 },
    Album { items:Vec<Visual>,slideshow:bool,depth:i32 },
    Map { point:MapPoint,depth:i32 },
    Date { timestamp:i64,depth:i32 },
    Link { label: String, url: String, depth: i32 },
    Table { table:Table,depth:i32 },
    Details { content:Rich,depth:i32,end:usize,open:bool },
    Anchor { key:String },
}
impl Block{
    pub(super) fn cache_bytes(&self)->Option<usize>{
        // Count allocated nested metadata conservatively, in addition to
        // Block and Vec slots. No cached native file/path or direct response.
        fn value_bytes(v:&Value)->usize{match v{
            Value::String(s)=>s.capacity(),
            Value::Array(a)=>a.capacity().saturating_mul(std::mem::size_of::<Value>()).saturating_add(a.iter().map(value_bytes).sum::<usize>()),
            Value::Object(o)=>o.iter().map(|(k,v)|std::mem::size_of::<Value>()+96+k.capacity()+value_bytes(v)).sum(),
            _=>0,
        }}
        fn file_ok(f:&File)->bool{f.id>0&&f._temp.is_none()&&f.path.len()<=8192}
        fn rich_bytes(r:&Rich)->Option<usize>{
            if r.icons.iter().any(|(_,f)|!file_ok(f)){return None}
            Some(r.text.capacity().saturating_add(r.anchors.capacity()*std::mem::size_of::<String>())
                .saturating_add(r.anchors.iter().map(|s|s.capacity()).sum::<usize>())
                .saturating_add(r.entities.capacity()*std::mem::size_of::<Value>()).saturating_add(r.entities.iter().map(value_bytes).sum::<usize>())
                .saturating_add(r.icons.capacity()*std::mem::size_of::<(i64,File)>()))
        }
        // Only a reloadable TDLib reference is cached. An item known to be
        // available solely by its local path must get a fresh server reply.
        fn visual_bytes(v:&Visual)->Option<usize>{
            if !v.item.can_download||!file_ok(&v.item.file)||v.thumb.as_ref().is_some_and(|f|!file_ok(f)){return None}
            Some(v.item.name.capacity().saturating_add(v.url.as_ref().map_or(0,|s|s.capacity())).saturating_add(rich_bytes(&v.caption)?))
        }
        match self{
            Self::Text{content,..}|Self::Details{content,..}=>rich_bytes(content),
            Self::Link{label,url,..}=>Some(label.capacity().saturating_add(url.capacity())),
            Self::Anchor{key}=>Some(key.capacity()),
            Self::Date{..}|Self::Map{..}=>Some(0),
            Self::Table{table,..}=>{
                let mut n=table.cells.capacity()*std::mem::size_of::<TableCell>();
                for c in &table.cells{n=n.saturating_add(c.align.capacity()).saturating_add(c.valign.capacity()).saturating_add(rich_bytes(&c.rich)?);}
                Some(n)
            }
            Self::Media{visual,..}=>visual_bytes(visual),
            Self::Album{items,..}=>{let mut n=items.capacity()*std::mem::size_of::<Visual>();for v in items{n=n.saturating_add(visual_bytes(v)?);}Some(n)}
            // External direct embeds can be signed/expiring even without
            // an obvious query token. Never cache their source information.
            Self::DirectEmbed{..}=>None,
        }
    }
    pub(super) fn remove_file_state(&mut self){
        fn reset(f:&mut File){crate::config::wipe(&mut f.path);f.path.clear();f.active=false;f.downloaded=0;f.uploading=false;f.uploaded=0;f._temp=None;}
        fn rich(r:&mut Rich){for(_,f)in &mut r.icons{reset(f);}}
        fn visual(v:&mut Visual){reset(&mut v.item.file);if let Some(f)=&mut v.thumb{reset(f)}rich(&mut v.caption);}
        match self{
            Self::Text{content,..}|Self::Details{content,..}=>rich(content),
            Self::Media{visual:v,..}=>visual(v),
            Self::Album{items,..}=>for v in items{visual(v)},
            Self::Table{table,..}=>for c in &mut table.cells{rich(&mut c.rich)},
            _=>{},
        }
    }
    pub(super) fn wipe_cache_text(&mut self){
        fn wipe(s:&mut String){crate::config::wipe(s);s.clear();}
        fn rich(r:&mut Rich){wipe(&mut r.text);for a in &mut r.anchors{wipe(a)}for e in &mut r.entities{crate::config::clear_value(e);}for (_,f) in &mut r.icons{wipe(&mut f.path);}}
        fn visual(v:&mut Visual){wipe(&mut v.item.name);wipe(&mut v.item.file.path);if let Some(url)=&mut v.url{wipe(url)}if let Some(thumb)=&mut v.thumb{wipe(&mut thumb.path);}rich(&mut v.caption);}
        match self{
            Self::Text{content,..}|Self::Details{content,..}=>rich(content),
            Self::Link{label,url,..}=>{wipe(label);wipe(url)},
            Self::Anchor{key}=>wipe(key),
            Self::Media{visual:v,..}=>visual(v),
            Self::Album{items,..}=>for v in items{visual(v)},
            Self::Table{table,..}=>for c in &mut table.cells{rich(&mut c.rich);wipe(&mut c.align);wipe(&mut c.valign);},
            Self::DirectEmbed{embed,..}=>{wipe(&mut embed.source.host);wipe(&mut embed.source.request);rich(&mut embed.caption);},
            _=>{},
        }
    }
    pub fn depth(&self)->i32{match self{Self::Text{depth,..}|Self::Media{depth,..}|Self::DirectEmbed{depth,..}|Self::Album{depth,..}|Self::Map{depth,..}|Self::Date{depth,..}|Self::Link{depth,..}|Self::Table{depth,..}|Self::Details{depth,..}=>*depth,Self::Anchor{..}=>0}}
    pub fn matches_anchor(&self,key:&str)->bool{
        match self{
            Self::Anchor{key:k}=>k==key,
            Self::Text{content,..}|Self::Details{content,..}=>content.anchors.iter().any(|s|s==key),
            Self::Table{table,..}=>table.cells.iter().any(|c|c.rich.anchors.iter().any(|s|s==key)),
            Self::Media{visual,..}=>visual.caption.anchors.iter().any(|s|s==key),
            Self::DirectEmbed{embed,..}=>embed.caption.anchors.iter().any(|s|s==key),
            Self::Album{items,..}=>items.iter().any(|v|v.caption.anchors.iter().any(|s|s==key)),
            _=>false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind { Title, Heading, Body, Quote, Code, Detail, Divider }
pub(super) struct Page { blocks: Vec<Block>, chars: usize, nodes:usize, cell_budget:usize,truncated:bool }
impl Default for Page{fn default()->Self{Self{blocks:Vec::new(),chars:0,nodes:0,cell_budget:1024,truncated:false}}}
impl Page {
    pub(super) fn parse(v: &Value) -> Vec<Block> {
        if v["@type"] != "webPageInstantView" { return Vec::new(); }
        let mut p = Self::default();
        p.list(&v["blocks"], 0, 0);
        if p.truncated||v["is_full"]==false {
            let notice=if p.truncated{"Статья показана частично: достигнут безопасный лимит нативного просмотра. Полный текст — в оригинале."}else{"Telegram вернул только часть статьи. Полный текст — в оригинале."};
            p.blocks.insert(0,Block::Text{content:Rich::plain(notice),kind:Kind::Heading,depth:0});
            for b in &mut p.blocks{if let Block::Details{end,..}=b{*end+=1;}}
        }
        p.blocks
    }
    fn push_rich(&mut self,content:Rich,kind:Kind,depth:i32){
        self.truncated|=content.truncated;self.chars+=content.units;
        if !content.text.trim().is_empty()||kind==Kind::Divider||!content.anchors.is_empty(){self.blocks.push(Block::Text{content,kind,depth});}
    }
    fn text(&mut self, s: &str, kind: Kind, depth: i32) {
        if self.blocks.len() >= MAX_BLOCKS || self.chars >= MAX_TEXT { self.truncated=true;return; }
        let mut rich=Rich::default();rich.push(s,(MAX_TEXT-self.chars).min(MAX_RICH));self.push_rich(rich,kind,depth);
    }
    fn link(&mut self, label: String, url: String, depth: i32) {
        let size=label.chars().count()+url.chars().count();
        if self.blocks.len()>=MAX_BLOCKS || self.chars.saturating_add(size)>MAX_TEXT || anchor_url(&url){ self.truncated=true;return; }
        self.chars+=size;
        self.blocks.push(Block::Link{label,url,depth});
    }
    fn rich(&mut self, v: &Value, kind: Kind, depth: i32) {
        if self.blocks.len()>=MAX_BLOCKS||self.chars>=MAX_TEXT{self.truncated=true;return}
        let rich=Rich::parse(v,MAX_TEXT-self.chars);self.push_rich(rich,kind,depth);
    }
    fn list(&mut self,v: &Value,level: usize,depth: i32) {
        if level > MAX_DEPTH { self.truncated=true;return; }
        if v.as_array().is_some_and(|a|a.len()>MAX_BLOCKS){self.truncated=true;}
        for item in v.as_array().into_iter().flatten().take(MAX_BLOCKS) {
            if self.blocks.len() >= MAX_BLOCKS || self.chars >= MAX_TEXT { self.truncated=true;break; }
            self.block(item,level+1,depth.min(4));
        }
    }
    fn children(v:&Value)->&Value{&v["blocks"]}
    fn block(&mut self,v:&Value,level:usize,depth:i32) {
        if level > MAX_DEPTH||self.blocks.len()>=MAX_BLOCKS||self.chars>=MAX_TEXT||self.nodes>=4096{self.truncated=true;return}
        self.nodes+=1;
        match field(v,"@type") {
            "pageBlockTitle" => self.rich(&v["title"],Kind::Title,depth),
            "pageBlockSubtitle" => self.rich(&v["subtitle"],Kind::Heading,depth),
            "pageBlockHeader" => self.rich(&v["header"],Kind::Heading,depth),
            "pageBlockSubheader" => self.rich(&v["subheader"],Kind::Heading,depth),
            "pageBlockSectionHeading" => self.rich(&v["text"],Kind::Heading,depth),
            "pageBlockAuthorDate" => {
                self.rich(&v["author"],Kind::Detail,depth);
                if let Some(timestamp)=v["publish_date"].as_i64().filter(|t|*t>0){if self.blocks.len()<MAX_BLOCKS{self.blocks.push(Block::Date{timestamp,depth});}}
            },
            "pageBlockKicker" => self.rich(&v["kicker"],Kind::Detail,depth),
            "pageBlockFooter" => self.rich(&v["footer"],Kind::Detail,depth),
            "pageBlockParagraph" => self.rich(&v["text"],Kind::Body,depth),
            "pageBlockPreformatted" => {
                self.text(field(v,"language"),Kind::Detail,depth);
                self.rich(&v["text"],Kind::Code,depth);
            }
            "pageBlockDivider" => self.text("",Kind::Divider,depth),
            "pageBlockBlockQuote" | "pageBlockExpandableBlockQuote" | "pageBlockPullQuote" => {
                self.rich(&v["text"],Kind::Quote,depth+1);
                self.list(Self::children(v),level,depth+1);
                self.rich(&v["credit"],Kind::Detail,depth+1);
            }
            "pageBlockList" => {
                if v["items"].as_array().is_some_and(|a|a.len()>MAX_BLOCKS){self.truncated=true;}
                for item in v["items"].as_array().into_iter().flatten().take(MAX_BLOCKS) {
                    let label=if item["has_checkbox"]==true{if item["is_checked"]==true{"✓"}else{"○"}}else if field(item,"label").is_empty(){"•"}else{field(item,"label")};
                    self.text(label,Kind::Detail,depth);
                    self.list(Self::children(item),level,depth+1);
                }
            }
            "pageBlockTable" => {
                self.rich(&v["caption"],Kind::Heading,depth);
                let mut budget=MAX_TEXT-self.chars;let table=Table::parse(v,&mut budget,&mut self.cell_budget);
                self.chars=MAX_TEXT-budget;self.truncated|=table.truncated;
                if self.blocks.len()<MAX_BLOCKS&&table.cols>0{self.blocks.push(Block::Table{table,depth});}
                else{self.text("Таблица не помещается в безопасный лимит просмотра.",Kind::Detail,depth);}
            }
            "pageBlockPhoto" | "pageBlockVideo" | "pageBlockAudio" | "pageBlockVoiceNote" | "pageBlockAnimation" | "pageBlockDocument" => {
                if let Some(visual)=Visual::parse(v,MAX_TEXT-self.chars){
                    self.truncated|=visual.caption.truncated;self.chars+=visual.caption.units;
                    let url=visual.url.clone();
                    self.blocks.push(Block::Media{visual,depth});
                    if let Some(url)=url{self.link("Ссылка изображения ↗".into(),url,depth);}
                }else{self.text(if v["has_spoiler"]==true{"Скрытое медиа недоступно"}else{"Telegram не дал доступный медиафайл"},Kind::Detail,depth);}
                self.rich(&v["caption"]["text"],Kind::Detail,depth);
                self.rich(&v["caption"]["credit"],Kind::Detail,depth);
            }
            "pageBlockCover" => self.block(&v["cover"],level+1,depth),
            "pageBlockCollage" | "pageBlockSlideshow" => {
                // Keep all bounded typed media in a real album instead of
                // flattening the slide sequence. Non-media blocks remain native.
                let mut album=Vec::new();let slideshow=field(v,"@type")=="pageBlockSlideshow";
                if Self::children(v).as_array().is_some_and(|a|a.len()>128){self.truncated=true;}
                for item in Self::children(v).as_array().into_iter().flatten().take(128){
                    if self.blocks.len()>=MAX_BLOCKS||self.chars>=MAX_TEXT{self.truncated=true;break}
                    if let Some(visual)=Visual::parse(item,MAX_TEXT-self.chars){self.truncated|=visual.caption.truncated;self.chars+=visual.caption.units;album.push(visual);}
                    else{if !album.is_empty(){self.blocks.push(Block::Album{items:std::mem::take(&mut album),slideshow,depth});}self.block(item,level+1,depth);}
                }
                if !album.is_empty()&&self.blocks.len()<MAX_BLOCKS{self.blocks.push(Block::Album{items:album,slideshow,depth});}
                self.rich(&v["caption"]["text"],Kind::Detail,depth);self.rich(&v["caption"]["credit"],Kind::Detail,depth);
            }
            "pageBlockEmbeddedPost"=>{
                self.text(field(v,"author"),Kind::Heading,depth);
                if let Some(timestamp)=v["date"].as_i64().filter(|t|*t>0){if self.blocks.len()<MAX_BLOCKS{self.blocks.push(Block::Date{timestamp,depth});}}
                self.list(Self::children(v),level,depth);self.rich(&v["caption"]["text"],Kind::Detail,depth);
                let url=field(v,"url");if safe_url(url){self.link("Открыть исходный пост ›".into(),url.into(),depth);}
            }
            "pageBlockChatLink"=>{
                let username=field(v,"username");
                if !username.is_empty()&&username.len()<=64&&username.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'_'){
                    let url=format!("https://t.me/{username}");
                    let title=limited(field(v,"title"),200);
                    self.link(format!("{} · @{username} ›",if title.is_empty(){"Чат Telegram"}else{&title}),url,depth);
                }else{self.text("Чат Telegram недоступен",Kind::Detail,depth);}
            }
            "pageBlockMap"=>{
                if let Some(point)=MapPoint::parse(v){self.blocks.push(Block::Map{point,depth});}
                else{self.text("Карта недоступна: некорректные координаты",Kind::Detail,depth);}
                self.rich(&v["caption"]["text"],Kind::Detail,depth);
            }
            "pageBlockMathematicalExpression"=>self.text(field(v,"expression"),Kind::Code,depth),
            "pageBlockButtonRow"=>{
                if v["buttons"].as_array().is_some_and(|a|a.len()>20){self.truncated=true;}
                for b in v["buttons"].as_array().into_iter().flatten().take(20){
                    let url=field(&b["type"],"url");
                    if b["type"]["@type"]=="inlineKeyboardButtonTypeUrl"&&safe_url(url){
                        let rich=Rich::parse(&b["text"],512);let label=crate::rich_semantics::masked(&rich.text,&rich.format(Kind::Body));
                        self.link(if label.is_empty(){"Открыть ссылку".into()}else{label},url.into(),depth);
                    }else{self.text("Интерактивная кнопка требует исходную страницу",Kind::Detail,depth);}
                }
            }
            "pageBlockDetails" => {
                let rich=Rich::parse(&v["header"],MAX_TEXT-self.chars);
                self.truncated|=rich.truncated;self.chars+=rich.units;
                let index=self.blocks.len();
                let content=if rich.text.is_empty(){Rich::plain("Подробнее")}else{rich};
                self.blocks.push(Block::Details{content,depth,end:index+1,open:v["is_open"]==true});
                self.list(Self::children(v),level,depth+1);
                let next=self.blocks.len();
                if let Block::Details{end,..}=&mut self.blocks[index]{*end=next;}
            }
            "pageBlockRelatedArticles" => {
                self.rich(&v["header"],Kind::Heading,depth);
                if v["articles"].as_array().is_some_and(|a|a.len()>40){self.truncated=true;}
                for item in v["articles"].as_array().into_iter().flatten().take(40) {
                    let url=field(item,"url");
                    if safe_url(url) {
                        self.link(limited(field(item,"title"),300),url.into(),depth);
                    }
                }
            }
            "pageBlockAnchor" => {if let Some(key)=anchor_key(field(v,"name")){self.blocks.push(Block::Anchor{key});}},
            "pageBlockEmbedded" => {
                // The exact URL can name a directly downloadable media file.
                // No query is made while parsing; the in-app user must confirm
                // the host and their permission to view this file.
                if let Some(embed)=DirectEmbed::parse(v,MAX_TEXT-self.chars){
                    let budget=embed.source.host.len().saturating_add(embed.source.request.len());
                    if self.chars.saturating_add(budget).saturating_add(embed.caption.units)<=MAX_TEXT{
                        self.truncated|=embed.caption.truncated;self.chars+=budget+embed.caption.units;
                        self.blocks.push(Block::DirectEmbed{embed,depth});
                    }else{self.truncated=true;}
                }else {
                    // Arbitrary provider HTML/JS pages have no native file
                    // route. Typed Telegram poster remains available, and an
                    // explicit labelled link is not disguised as playback.
                    let photo=json!({"@type":"pageBlockPhoto","photo":v["poster_photo"]});
                    if let Some(visual)=Visual::parse(&photo,MAX_TEXT-self.chars){self.blocks.push(Block::Media{visual,depth});}
                    let url=field(v,"url");if safe_url(url){self.link("Внешний веб-объект · открыть оригинал ↗".into(),url.into(),depth);}
                    else{self.text("Внешний веб-объект: прямой нативный медиаисточник отсутствует",Kind::Detail,depth);}
                }
                self.rich(&v["caption"]["text"],Kind::Detail,depth);
                self.rich(&v["caption"]["credit"],Kind::Detail,depth);
            }
            _ => self.text("Этот блок доступен в исходной статье.",Kind::Detail,depth),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_are_bounded_and_do_not_leak_spoilers() {
        let mut msg=json!({"@type":"messageText","text":{"text":"https://example.test"},"link_preview":{
            "url":"https://example.test","site_name":"Example","title":"Article",
            "description":{"text":"Summary"},"instant_view_version":2,"show_above_text":true}});
        let p=Preview::parse(&msg).unwrap();
        assert_eq!(p.title,"Article");assert!(p.instant&&p.above);
        msg["text"]["entities"]=json!([{"type":{"@type":"textEntityTypeSpoiler"}}]);
        assert!(Preview::parse(&msg).is_none());
        assert!(!safe_url("javascript:alert(1)"));
        assert!(!safe_url("https://a\n.example"));
    }
    #[test]
    fn page_reader_handles_structural_blocks_and_no_html() {
        let rich=|s:&str|json!({"@type":"richTextPlain","text":s});
        let v=json!({"@type":"webPageInstantView","is_full":true,"blocks":[
            {"@type":"pageBlockTitle","title":rich("Title")},
            {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[rich("line"),{"@type":"richTextUrl","url":"https://example.test","text":rich(" Read")},{"@type":"richTextSpoiler","text":rich("SECRET")}]}},
            {"@type":"pageBlockList","items":[{"label":"1.","blocks":[{"@type":"pageBlockParagraph","text":rich("Item")}]}]},
            {"@type":"pageBlockTable","cells":[[{"text":rich("A")},{"text":rich("B")}]]},
            {"@type":"pageBlockEmbedded","html":"<script>SECRET</script>"},
            {"@type":"pageBlockPhoto","has_spoiler":true}
        ]});
        let rows=Page::parse(&v);
        let dump=format!("{rows:?}");
        assert!(rows.iter().any(|b|matches!(b,Block::Text{content,..} if content.text=="Title")));
        assert!(rows.iter().any(|b|matches!(b,Block::Text{content,..} if content.text=="Item")));
        assert!(rows.iter().any(|b|matches!(b,Block::Table{table,..} if table.cols==2&&table.cells[0].rich.text=="A")));
        assert!(rows.iter().any(|b|matches!(b,Block::Text{content,..} if content.entities.iter().any(|e|e["type"]["url"]=="https://example.test"))));
        assert!(!dump.contains("SECRET"));
        assert!(Page::parse(&json!({"@type":"error","code":404})).is_empty());
    }
    #[test]
    fn native_details_anchors_rich_entities_and_spanning_table(){
        let plain=|s:&str|json!({"@type":"richTextPlain","text":s});
        let v=json!({"@type":"webPageInstantView","blocks":[
            {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[plain("😀"),{"@type":"richTextBold","text":plain("ж")},{"@type":"richTextAnchorLink","anchor_name":"target","text":plain("перейти")},{"@type":"richTextSpoiler","text":{"@type":"richTextUrl","url":"https://safe.test","text":plain("тайна")}}]}},
            {"@type":"pageBlockDetails","header":plain("Нажать"),"is_open":false,"blocks":[{"@type":"pageBlockAnchor","name":"target"},{"@type":"pageBlockParagraph","text":plain("Body")}]},
            {"@type":"pageBlockTable","cells":[[{"text":plain("merged"),"rowspan":2,"colspan":2},{"text":plain("C")}],[{"text":plain("D")}]]}
        ]});
        let rows=Page::parse(&v);
        let Block::Text{content,..}=&rows[0]else{panic!()};
        let e=&content.entities[0];
        assert_eq!(e["offset"],2);assert_eq!(e["length"],1);assert_eq!(e["type"]["@type"],"textEntityTypeBold");
        assert!(content.entities.iter().any(|e|e["type"]["@type"]=="textEntityTypeSpoiler"));
        let key=anchor_key("target").unwrap();assert!(content.entities.iter().any(|e|e["type"]["url"]==key));
        assert!(matches!(rows[1],Block::Details{open:false,end:4,..}));assert!(rows[2].matches_anchor(&key));
        let Block::Table{table,..}=&rows[4]else{panic!()};
        assert_eq!((table.rows,table.cols),(2,3));assert_eq!((table.cells[2].row,table.cells[2].col),(1,2));
        assert!(!safe_url(&key));assert!(!safe_url("https://x@y"));
    }
    #[test]
    fn wire_reference_links_and_native_inline_content(){
        let plain=|text:&str|json!({"@type":"richTextPlain","text":text});
        let icon=json!({"@type":"richTextIcon","document":{"mime_type":"image/png","document":{"@type":"file","id":93,"size":1024,"local":{"can_be_downloaded":true}}},"width":32,"height":16});
        let v=json!({"@type":"webPageInstantView","view_count":4,"version":2,"is_full":true,"is_rtl":false,"blocks":[
            {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[
                {"@type":"richTextReferenceLink","reference_name":"one","url":"https://example.test/article#one","text":plain("1")},
                {"@type":"richTextReferenceLink","reference_name":"two","url":"https://example.test/article#two","text":plain("2")},
                icon,{"@type":"richTextMathematicalExpression","expression":"x² + y²"}
            ]}},
            {"@type":"pageBlockDetails","header":plain("Примечания"),"is_open":false,"blocks":[
                {"@type":"pageBlockParagraph","text":{"@type":"richTextReference","name":"one","text":plain("First")}},
                {"@type":"pageBlockParagraph","text":{"@type":"richTextReference","name":"two","text":plain("Second")}}
            ]}
        ]});
        let blocks=Page::parse(&v);let Block::Text{content,..}=&blocks[0]else{panic!()};
        assert_eq!(content.icons.len(),1);assert_eq!(content.icons[0].1.id,93);assert!(content.text.contains("x² + y²"));
        assert!(content.entities.iter().any(|e|e["type"]["@type"]=="hadalArticleInlineIcon"&&e["type"]["width"]==32&&e["type"]["height"]==16));
        for (i,name) in ["one","two"].iter().enumerate(){let key=anchor_key(name).unwrap();assert_eq!(content.entities[i]["type"]["url"],key);assert!(blocks[2+i].matches_anchor(&key));assert!(!blocks[3-i].matches_anchor(&key));}
    }
    #[test]
    fn full_server_article_reports_local_bounds_and_keeps_details_indices(){
        let p=|text:&str|json!({"@type":"richTextPlain","text":text});
        let big="x".repeat(MAX_RICH+1);
        let v=json!({"@type":"webPageInstantView","is_full":true,"blocks":[
            {"@type":"pageBlockDetails","header":p("More"),"is_open":false,"blocks":[{"@type":"pageBlockParagraph","text":p(&big)}]},
            {"@type":"pageBlockParagraph","text":p("After")}
        ]});
        let blocks=Page::parse(&v);
        assert!(matches!(&blocks[0],Block::Text{content,..} if content.text.contains("безопасный лимит")));
        assert!(matches!(&blocks[1],Block::Details{end:3,..}));assert!(matches!(&blocks[3],Block::Text{content,..} if content.text=="After"));
        let rows=(0..MAX_ROWS+1).map(|_|json!([{"text":p("a")}])).collect::<Vec<_>>();
        let table=Page::parse(&json!({"@type":"webPageInstantView","is_full":true,"blocks":[{"@type":"pageBlockTable","cells":rows}]}));
        assert!(matches!(&table[0],Block::Text{content,..} if content.text.contains("безопасный лимит")));
        let photo=json!({"@type":"pageBlockPhoto","photo":{"sizes":[{"photo":{"@type":"file","id":1,"size":100,"local":{"can_be_downloaded":true}},"width":100,"height":100}]}});
        let album=Page::parse(&json!({"@type":"webPageInstantView","is_full":true,"blocks":[{"@type":"pageBlockSlideshow","blocks":vec![photo;129]}]}));
        assert!(matches!(&album[0],Block::Text{content,..} if content.text.contains("безопасный лимит")));
        assert!(matches!(&album[1],Block::Album{items,..} if items.len()==128));
    }
    #[test]
    fn native_article_spoiler_only_reveals_for_explicit_disclosure(){
        let source=json!({"@type":"richTexts","texts":[{"@type":"richTextPlain","text":"😀 "},
            {"@type":"richTextSpoiler","text":{"@type":"richTextBold","text":{"@type":"richTextPlain","text":"SECRET"}}}]});
        let rich=Rich::parse(&source,8192);
        let fmt=rich.format(Kind::Body);
        let mut revealed=std::collections::BTreeSet::new();
        let hidden=crate::rich_semantics::display(&rich.text,&fmt,&revealed,false);
        assert!(!String::from_utf16_lossy(&hidden.words).contains("SECRET"));
        assert_eq!(hidden.concealed.len(),1);
        revealed.insert(hidden.concealed[0].1);
        let visible=crate::rich_semantics::display(&rich.text,&fmt,&revealed,false);
        assert_eq!(String::from_utf16_lossy(&visible.words),"😀 SECRET");
        let protected=crate::rich_semantics::display(&rich.text,&fmt,&revealed,true);
        assert!(!String::from_utf16_lossy(&protected.words).contains("SECRET"));
    }
    #[test]
    fn capped_nested_rich_still_masks_outer_spoiler(){
        let leaves=(0..512).map(|_|json!({"@type":"richTextBold","text":{"@type":"richTextItalic","text":{"@type":"richTextPlain","text":"x"}}})).collect::<Vec<_>>();
        let source=json!({"@type":"richTextSpoiler","text":{"@type":"richTexts","texts":leaves}});
        let rich=Rich::parse(&source,8192);
        let fmt=rich.format(Kind::Body);
        assert!(fmt["entities"].as_array().unwrap().iter().any(|e|e["type"]["@type"]=="textEntityTypeSpoiler"&&e["length"]==rich.units));
    }
    #[test]
    fn typed_native_media_map_chat_link_and_album_do_not_parse_html(){
        let f=|id|json!({"@type":"file","id":id,"size":100,"local":{"can_be_downloaded":true}});
        let photo=|id|json!({"@type":"pageBlockPhoto","photo":{"sizes":[{"photo":f(id),"width":300,"height":400}] }});
        let v=json!({"@type":"webPageInstantView","blocks":[
            {"@type":"pageBlockVideo","video":{"video":f(1),"width":640,"height":480},"has_spoiler":true},
            {"@type":"pageBlockAudio","audio":{"audio":f(2)}},
            {"@type":"pageBlockSlideshow","blocks":[photo(3),photo(4)]},
            {"@type":"pageBlockMap","location":{"latitude":55.7,"longitude":37.6},"zoom":15,"width":640,"height":400},
            {"@type":"pageBlockChatLink","title":"Channel","username":"test_name"},
            {"@type":"pageBlockEmbedded","html":"<script>SECRET</script>","url":"javascript:bad"}
        ]});
        let rows=Page::parse(&v);
        assert!(rows.iter().any(|b|matches!(b,Block::Media{visual,..} if visual.item.file.id==1&&visual.spoiler)));
        assert!(rows.iter().any(|b|matches!(b,Block::Album{items,slideshow:true,..} if items.len()==2)));
        assert!(rows.iter().any(|b|matches!(b,Block::Map{point,..} if point.zoom==15)));
        assert!(rows.iter().any(|b|matches!(b,Block::Link{url,..} if url=="https://t.me/test_name")));
        assert!(!format!("{rows:?}").contains("SECRET"));
    }
    #[test]
    fn embedded_direct_media_is_typed_but_script_never_supplies_a_source(){
        let plain=|text:&str|json!({"@type":"richTextPlain","text":text});
        let f=json!({"@type":"file","id":7,"size":100,"local":{"can_be_downloaded":true}});
        let page=json!({"@type":"webPageInstantView","blocks":[
            {"@type":"pageBlockEmbedded","url":"https://media.example.org/clip.mp4", "html":"<script>SECRET</script>","width":640,"height":360,"poster_photo":{"sizes":[{"photo":f,"width":320,"height":180}]},"caption":{"text":plain("Clip"),"credit":plain("Author")}},
            {"@type":"pageBlockEmbedded","html":"<video src='https://media.example.org/clip.mp4'>SECRET</video>"},
            {"@type":"pageBlockEmbedded","url":"https://provider.example.org/player.html?id=clip.mp4"},
            {"@type":"pageBlockEmbedded","url":"https://media.example.org/manifest.m3u8"},
            {"@type":"pageBlockEmbedded","url":"https://media.example.org/direct/opaque?token=example"}
        ]});
        let rows=Page::parse(&page);
        let embeds:Vec<_>=rows.iter().filter_map(|b|if let Block::DirectEmbed{embed,..}=b{Some(embed)}else{None}).collect();
        assert_eq!(embeds.len(),2);assert!(embeds[1].source.format.is_none());
        let embed=embeds[0];assert_eq!(embed.source.format,Some(direct_data::Format::Mp4));
        assert_eq!((embed.width,embed.height),(640,360));assert_eq!(embed.poster.as_ref().unwrap().id,7);
        assert_eq!(embed.masked_caption(),"Clip");
        assert!(rows.iter().any(|b|matches!(b,Block::Text{content,..} if content.text=="Author")));
        assert!(!format!("{rows:?}").contains("SECRET"));
        assert_eq!(rows.iter().filter(|b|matches!(b,Block::Link{..})).count(),2);
    }
    #[test]
    fn preview_switch_does_not_remove_server_options() {
        let fmt=json!({"preview":{"is_disabled":true,"url":"https://x.test","force_small_media":true}});
        let opts=preview_options(&fmt,false);
        assert!(opts["is_disabled"]==true && opts["force_small_media"]==true);
        assert_eq!(preview_options(&Value::Null,false)["is_disabled"],false);
    }
}
