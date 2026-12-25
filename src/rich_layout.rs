//! Cached DirectWrite layout for history text: one geometry for wrapping,
//! rendering, spoilers and links. GDI fallback never receives hidden text.
use crate::{gdi::{self, Pen}, links::Link};
use serde_json::Value;
use std::{cell::RefCell, ops::Range,collections::VecDeque,sync::atomic::{AtomicU64,Ordering}};
use unicode_segmentation::UnicodeSegmentation;
use windows::{
    core::{w, Interface},
    Win32::{
        Foundation::RECT as Rect,
        Graphics::{
            Direct2D::{self as d2, Common::*},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as NativeDc,
        },
    },
};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

pub use crate::rich_semantics::{fingerprint,has_spoiler,masked};
use crate::rich_semantics::{display_with_dates,overlaps,Disclosure};
fn safe_http(url: &str) -> bool {
    crate::links::safe_http(url)||crate::bot_social_data::safe_telegram_link(url)
}
fn emoji(s:&str)->bool {
    s.chars().any(|c|matches!(c as u32,0x1f000..=0x1faff|0x2600..=0x27ff|0xfe0f|0x20e3|0x00a9|0x00ae|0x203c|0x2049|0x2122|0x2139))
}
fn tr(range:&Range<usize>)->DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition:range.start as u32,length:(range.end-range.start) as u32 }
}
thread_local! {
    static FACTORY:RefCell<Option<IDWriteFactory>>=const{RefCell::new(None)};
    static RENDERER: RefCell<Option<Surface>> = const { RefCell::new(None) };
    static TEXT_RASTERS:RefCell<TextRasters>=RefCell::new(TextRasters::default());
    #[cfg(test)]static VISUAL_TEST_TRACE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}
#[cfg(test)]fn trace(stage:&str){let _=VISUAL_TEST_TRACE.try_with(|enabled|if enabled.get(){eprintln!("[native rich layout] {stage}");});}
#[cfg(not(test))]#[inline(always)]fn trace(_: &str){}
fn with_factory<T>(f:impl FnOnce(Option<&IDWriteFactory>)->T)->T{
    FACTORY.with(|slot|{let mut factory=slot.borrow_mut();if factory.is_none(){trace("DWriteCreateFactory begin");*factory=unsafe{DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()};trace("DWriteCreateFactory end");}f(factory.as_ref())})
}
/// Explicit UI-thread graphics lifetime, declared after the COM apartment
/// and before App/layout objects so native interfaces release in reverse
/// order while COM is still initialized (not in thread-local destructors).
pub(crate) struct ThreadGraphics;
impl Drop for ThreadGraphics{fn drop(&mut self){release_thread_graphics();}}
pub(crate) fn release_raster_surface(){
    trace("thread renderer take begin");let _=RENDERER.try_with(|slot|if let Ok(mut value)=slot.try_borrow_mut(){let renderer=value.take();drop(value);drop(renderer);});trace("thread renderer take end");
    trace("thread text raster release begin");release_text_rasters();trace("thread text raster release end");
}
pub(crate) fn release_thread_graphics(){
    release_raster_surface();
    trace("thread DWrite factory take begin");let _=FACTORY.try_with(|slot|if let Ok(mut value)=slot.try_borrow_mut(){let factory=value.take();drop(value);drop(factory);});trace("thread DWrite factory take end");
}

#[derive(Clone, Debug)]
enum Action {
    Url(String,bool),
    User(i64),
    Hashtag(String),
    Disclosure(Disclosure),
    Emoji(i64),
    ArticleIcon(i64,i32,i32),
    Art(crate::emoji_art::Asset),
    Quote,
    Date(crate::date_data::DateEntity,Option<String>,bool),
}
#[derive(Clone, Debug)]
struct Region { bounds:[f32;4], action:Action }
static LAYOUT_SERIAL:AtomicU64=AtomicU64::new(1);
pub struct Layout {
    serial:u64,cacheable:bool,
    native: Option<IDWriteTextLayout>,
    words:Vec<u16>,
    regions:Vec<Region>,
    effects:Vec<Range<usize>>,
    concealed_effects:Vec<Range<usize>>,
    pub width:i32,
    pub height:i32,
}
impl Layout {
    pub fn disable_raster_cache(&mut self){self.cacheable=false;}
    pub unsafe fn new(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,restricted:bool,protected:bool)->Self {
        Self::new_sized(dc,text,fmt,width,dpi,revealed,restricted,protected,16.0,true)
    }
    /// Article/table reader shares the exact native entity geometry but can
    /// opt out of enlarged single-emoji messages and choose heading sizes.
    pub unsafe fn new_sized(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,restricted:bool,protected:bool,logical_size:f32,enlarge_single:bool)->Self {
        Self::new_with_article_icons(dc,text,fmt,width,dpi,revealed,restricted,protected,logical_size,enlarge_single,false)
    }
    pub unsafe fn new_article(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,protected:bool,logical_size:f32)->Self{
        Self::new_with_article_icons(dc,text,fmt,width,dpi,revealed,protected,protected,logical_size,false,true)
    }
    unsafe fn new_with_article_icons(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,restricted:bool,protected:bool,logical_size:f32,enlarge_single:bool,article_icons:bool)->Self{
        trace("display_with_dates begin");let display=display_with_dates(text,fmt,revealed,restricted,crate::date_ui::formatted);trace("display_with_dates end");
        let mut words=display.words;
        let es=display.entities;
        let hidden=display.concealed;
        let mut out=Self{serial:LAYOUT_SERIAL.fetch_add(1,Ordering::Relaxed),cacheable:!restricted&&!protected&&!has_spoiler(fmt),native:None,words:Vec::new(),regions:Vec::new(),effects:Vec::new(),concealed_effects:Vec::new(),width:0,height:0};
        let visible=String::from_utf16_lossy(&words);
        let result=with_factory(|factory| -> windows::core::Result<()> {
            let Some(factory)=factory else {return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80004005u32 as i32)))};
            let size=logical_size.clamp(10.0,42.0)*dpi as f32/96.0*crate::visual_system::text_scale() as f32/100.0;
            trace("CreateTextFormat begin");let tf=factory.CreateTextFormat(w!("Segoe UI"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU"))?;trace("CreateTextFormat end");
            trace("CreateTextLayout begin");let layout=factory.CreateTextLayout(&words,&tf,width.max(1) as f32,200000.0)?;trace("CreateTextLayout end");
            // Emergency wrapping is essential for a URL or a single token
            // wider than the viewport; native hit-test uses the same layout.
            trace("SetWordWrapping begin");layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;trace("SetWordWrapping end");
            if let (Ok(f2),Ok(l2))=(factory.cast::<IDWriteFactory2>(),layout.cast::<IDWriteTextLayout2>()) {
                trace("GetSystemFontFallback begin");if let Ok(fallback)=f2.GetSystemFontFallback(){trace("GetSystemFontFallback end");let _=l2.SetFontFallback(&fallback);trace("SetFontFallback end");}
            }
            let mut action_ranges=Vec::<(Range<usize>,Action)>::new();
            for entity in es {
                let r=tr(&entity.range);
                // No clickable/externally fetched objects under a spoiler.
                let masked=hidden.iter().any(|(h,_)|overlaps(h,&entity.range));
                let kind=entity.kind.as_str();
                match kind {
                    "textEntityTypeBold"=>{layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD,r)?;},
                    "textEntityTypeItalic"=>{layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC,r)?;},
                    "textEntityTypeUnderline"=>{layout.SetUnderline(true,r)?;},
                    "textEntityTypeStrikethrough"=>{layout.SetStrikethrough(true,r)?;},
                    "textEntityTypeCode"|"textEntityTypePre"|"textEntityTypePreCode"=>{layout.SetFontFamilyName(w!("Consolas"),r)?;},
                    "textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote"=> {
                        layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC,r)?;
                        action_ranges.push((entity.range,Action::Quote));
                    },
                    "textEntityTypeTextUrl" if !masked=>{
                        if let Some(url)=entity.url.filter(|s|safe_http(s)) {
                            action_ranges.push((entity.range,Action::Url(url,true)));
                        }
                    },
                    "textEntityTypeMention" if !masked=>{
                        let s=String::from_utf16_lossy(&words[entity.range.clone()]);
                        if let Some(name)=s.strip_prefix('@').filter(|n|!n.is_empty() && n.chars().all(|c|c.is_ascii_alphanumeric()||c=='_')) {
                            action_ranges.push((entity.range,Action::Url(format!("https://t.me/{name}"),false)));
                        }
                    },
                    "textEntityTypeDateTime" if !masked && !restricted=>{
                        if let Some(date)=entity.date {
                            let shown=if date.style==crate::date_data::Style::Relative{
                                Some(String::from_utf16_lossy(&words[entity.range.clone()]))
                            }else{None};
                            action_ranges.push((entity.range,Action::Date(date,shown,!protected)));
                        }
                    },
                    "textEntityTypeMentionName" if !masked && !restricted=>{
                        if let Some(user)=entity.user.filter(|id|*id>0){action_ranges.push((entity.range,Action::User(user)));}
                    },
                    "textEntityTypeHashtag" if !masked && !restricted=>{
                        let s=String::from_utf16_lossy(&words[entity.range.clone()]);
                        if s.starts_with('#')&&s.len()>1&&s.encode_utf16().count()<=128&&!s.chars().any(|c|c.is_control()||c.is_whitespace()){
                            action_ranges.push((entity.range,Action::Hashtag(s)));
                        }
                    },
                    "hadalArticleInlineIcon" if article_icons&&!masked&&!restricted&&!protected=>{
                        if let Some((id,w,h))=entity.article_icon{
                            let scale=dpi as f32/96.;
                            layout.SetFontSize((h as f32*scale).max(size),r)?;
                            // Reserve the actual displayed width. DirectWrite's
                            // final hit metrics, not guessed text offsets, drive overlay.
                            if let Ok(l1)=layout.cast::<IDWriteTextLayout1>(){let _=l1.SetCharacterSpacing(0.,0.,w as f32*scale,r);}
                            action_ranges.push((entity.range,Action::ArticleIcon(id,w,h)));
                        }
                    },
                    "textEntityTypeCustomEmoji" if !masked && !restricted && !protected=>{
                        if let Some(id)=entity.custom{action_ranges.push((entity.range,Action::Emoji(id)));}
                    },
                    _=>{}
                }
            }
            // URLs detected on the masked text; explicit text URLs win.
            for (r,url) in crate::links::http_ranges(&visible) {
                if !hidden.iter().any(|(h,_)|overlaps(h,&r)) && !action_ranges.iter().any(|(q,a)|matches!(a,Action::Url(..)|Action::User(_)|Action::Hashtag(_)|Action::Date(..))&&overlaps(q,&r)){
                    action_ranges.push((r,Action::Url(url,false)));
                }
            }
            for (h,key) in &hidden { action_ranges.push((h.clone(),Action::Disclosure(*key))); }
            let single=enlarge_single&&visible.graphemes(true).count()==1 && emoji(&visible);
            let bidi=visible.chars().any(|c|matches!(c as u32,0x0590..=0x08ff|0x200e..=0x200f|0x202a..=0x202e|0x2066..=0x2069|0xfb1d..=0xfdff|0xfe70..=0xfeff));
            let mut at=0;
            for cluster in visible.graphemes(true){
                let end=at+cluster.encode_utf16().count();
                if emoji(cluster) {
                    let r=tr(&(at..end));
                    layout.SetFontFamilyName(w!("Segoe UI Emoji"),r)?;
                    if single {layout.SetFontSize(size*2.0,r)?;}
                    let range=at..end;
                    // Respect masked spoilers and prefer the actual Telegram
                    // custom emoji over a matching ordinary fallback cluster.
                    if !hidden.iter().any(|(h,_)|overlaps(h,&range))
                        && !action_ranges.iter().any(|(h,a)|matches!(a,Action::Emoji(_)|Action::ArticleIcon(..))&&overlaps(h,&range)) {
                        if !bidi{if let Some(asset)=crate::emoji_art::lookup(cluster){
                            action_ranges.push((range,Action::Art(asset)));
                        }}
                    }
                }
                at=end;
            }
            for (range,action) in action_ranges {
                if range.is_empty(){continue}
                if matches!(action,Action::Url(..)|Action::User(_)|Action::Hashtag(_)|Action::Date(..)) {
                    layout.SetUnderline(true,tr(&range))?;
                    out.effects.push(range.clone());
                }
                if matches!(action,Action::Disclosure((_,_,false))){
                    out.concealed_effects.push(range.clone());
                }
                for met in hit_range(&layout,&range) {
                    if met.width>0.0 && met.height>0.0 {
                        out.regions.push(Region{bounds:[met.left,met.top,met.width,met.height],action:action.clone()});
                    }
                }
            }
            trace("GetMetrics begin");let mut metrics=DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;trace("GetMetrics end");
            out.width=(metrics.widthIncludingTrailingWhitespace.ceil() as i32+1).min(width);
            out.height=metrics.height.ceil() as i32;
            trace("layout metrics and hit regions complete");out.native=Some(layout);
            Ok(())
        });
        if result.is_err() && !words.is_empty() {
            out.regions.clear();
            out.effects.clear();
            out.concealed_effects=hidden.iter().filter(|(_,key)|!key.2).map(|(r,_)|r.clone()).collect();
            let mut r=RECT{left:0,top:0,right:width,bottom:0};
            DrawTextW(dc,words.as_mut_ptr(),words.len() as i32,&mut r,DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL|DT_CALCRECT);
            out.width=r.right.min(width);out.height=r.bottom;
            // Keep explicit reveal available even if DWrite initialization failed.
            if let Some((_,key))=hidden.first() {
                out.regions.push(Region{bounds:[0.0,0.0,out.width as f32,out.height as f32],action:Action::Disclosure(*key)});
            }
        }
        out.words=words;
        out
    }
    /// Exact DirectWrite regions for typed article-only images. Reject
    /// partially visible spans and preserve the image aspect/size.
    pub unsafe fn article_icons(&self,p:&Pen,rect:RECT,viewport:RECT)->Vec<(i64,[i32;4],[i32;4])>{
        if self.native.is_none(){return Vec::new()}
        let mut out=Vec::new();
        for region in &self.regions{
            let Action::ArticleIcon(id,w,h)=region.action else{continue};
            let [x,y,rw,rh]=region.bounds;let left=rect.left+x.floor()as i32;let top=rect.top+y.floor()as i32;
            let slot=RECT{left,top,right:rect.left+(x+rw).ceil()as i32,bottom:rect.top+(y+rh).ceil()as i32};
            if slot.left<viewport.left||slot.top<viewport.top||slot.right>viewport.right.min(rect.right)||slot.bottom>viewport.bottom.min(rect.bottom){continue}
            let sw=slot.right-slot.left;let sh=slot.bottom-slot.top;
            let iw=p.g.s(w).min(sw).max(1);let ih=p.g.s(h).min(sh).max(1);
            out.push((id,[p.g.unit(left),p.g.unit(top),p.g.unit(sw).max(1),p.g.unit(sh).max(1)],[p.g.unit(left+(sw-iw)/2),p.g.unit(top+(sh-ih)/2),p.g.unit(iw).max(1),p.g.unit(ih).max(1)]));
        }
        out
    }
    pub unsafe fn draw(&self,p:&Pen,rect:RECT,viewport:RECT,color:u32,bg:u32,links:&mut Vec<Link>,spoilers:&mut Vec<(RECT,Disclosure)>,covers:&mut Vec<crate::spoiler::Cover>,dates:&mut Vec<crate::date_ui::Hit>,seed:u64,phase:u32)->Vec<(i64,[i32;4])>{
        if self.words.is_empty(){return Vec::new()}
        let mut visible=viewport;
        visible.left=visible.left.max(rect.left);visible.top=visible.top.max(rect.top);
        visible.right=visible.right.min(rect.left+self.width+3).min(rect.right);
        visible.bottom=visible.bottom.min(rect.top+self.height+2).min(rect.bottom);
        if visible.right<=visible.left || visible.bottom<=visible.top{return Vec::new()}
        let mut clip:RECT=std::mem::zeroed();
        let painted=GetClipBox(p.dc,&mut clip)>0;
        clip.left=clip.left.max(visible.left);clip.top=clip.top.max(visible.top);
        clip.right=clip.right.min(visible.right);clip.bottom=clip.bottom.min(visible.bottom);
        let dirty=painted&&clip.right>clip.left&&clip.bottom>clip.top;
        let drawn=if dirty {self.native.as_ref().is_some_and(|layout|{let full=RECT{left:rect.left,top:rect.top,right:(rect.left+self.width+3).min(rect.right),bottom:(rect.top+self.height+2).min(rect.bottom)};let cached=self.cacheable&&draw_cached(self.serial,p.dc,&full,&clip,layout,&self.effects,&self.concealed_effects,color,bg);cached||draw_native(p.dc,&rect,&clip,layout,&self.effects,&self.concealed_effects,color,bg)})}else{self.native.is_some()};
        let fallback_cover=!drawn&&!self.concealed_effects.is_empty();
        if dirty&&fallback_cover {
            let cover=crate::spoiler::Cover{rect:visible,origin:[rect.left,rect.top],seed,bg,ink:color,dpi:p.g.dpi};
            crate::spoiler::paint(p.dc,&cover,phase);
            covers.push(cover);
        }else if dirty&&!drawn {
            SetTextColor(p.dc,gdi::rgb(color));
            let mut r=rect;
            DrawTextW(p.dc,self.words.as_ptr(),self.words.len() as i32,&mut r,DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL);
        }
        let clip=visible;
        let mut customs=Vec::new();
        for r in &self.regions {
            if !drawn && !matches!(r.action,Action::Disclosure(_)){continue}
            let [x,y,w,h]=r.bounds;
            let left=rect.left+x.floor() as i32;let top=rect.top+y.floor() as i32;
            let b=RECT{left:left.max(clip.left),top:top.max(clip.top),right:(rect.left+(x+w).ceil() as i32).min(clip.right),bottom:(rect.top+(y+h).ceil() as i32).min(clip.bottom)};
            if b.right<=b.left || b.bottom<=b.top{continue}
            match &r.action {
                Action::Disclosure(key)=>{
                    spoilers.push((b,*key));
                    if !key.2 && !fallback_cover{
                        let cover=crate::spoiler::Cover{rect:b,origin:[left,top],seed:seed^(key.0 as u64).rotate_left(11)^key.1 as u64^u64::from(x.to_bits())^u64::from(y.to_bits()).rotate_left(17),bg,ink:color,dpi:p.g.dpi};
                        crate::spoiler::paint(p.dc,&cover,phase);
                        covers.push(cover);
                    }
                },
                Action::Date(date,label,copyable)=>dates.push(crate::date_ui::Hit{rect:b,date:*date,label:label.clone(),copyable:*copyable}),
                Action::Url(url,hidden)=>links.push(Link{rect:b,url:url.clone(),kind:crate::links::Kind::Url{hidden:*hidden}}),
                Action::User(user)=>links.push(Link{rect:b,url:String::new(),kind:crate::links::Kind::User(*user)}),
                Action::Hashtag(tag)=>links.push(Link{rect:b,url:tag.clone(),kind:crate::links::Kind::Hashtag}),
                Action::ArticleIcon(..)=>{},
                Action::Emoji(id)=> {
                    // Native sticker overlay can draw only a wholly visible glyph.
                    if !crate::visual_system::high_contrast()&&b.left==left&&b.top==top&&b.right==rect.left+(x+w).ceil() as i32&&b.bottom==rect.top+(y+h).ceil() as i32{
                        customs.push((*id,[p.g.unit(b.left),p.g.unit(b.top),p.g.unit(b.right-b.left),p.g.unit(b.bottom-b.top)]));
                    }
                },
                Action::Art(asset)=>{
                    if dirty&&!crate::visual_system::high_contrast() {
                        let glyph=RECT{left,top,right:rect.left+(x+w).ceil() as i32,bottom:rect.top+(y+h).ceil() as i32};
                        let saved=SaveDC(p.dc);
                        if saved!=0 {
                            IntersectClipRect(p.dc,visible.left,visible.top,visible.right,visible.bottom);
                            let _=crate::emoji_art::draw(p.dc,glyph,*asset,(w.min(h)).round() as i32,Some(bg));
                            RestoreDC(p.dc,saved);
                        }
                    }
                },
                Action::Quote=>{
                    let bar=RECT{left:(b.left-4).max(0),top:b.top,right:(b.left-2).max(0),bottom:b.bottom};
                    SetDCBrushColor(p.dc,gdi::rgb(0x83aacc));FillRect(p.dc,&bar,GetStockObject(DC_BRUSH));
                },
            }
        }
        customs
    }
}
impl Drop for Layout{fn drop(&mut self){let id=self.serial;let _=TEXT_RASTERS.try_with(|slot|if let Ok(mut cache)=slot.try_borrow_mut(){cache.remove(id)});}}
#[derive(Clone,Copy,PartialEq,Eq)]struct RasterKey{serial:u64,width:i32,height:i32,ink:u32,bg:u32,link:u32,contrast:bool}
struct Raster{key:RasterKey,bmp:HBITMAP,bytes:usize}
impl Drop for Raster{fn drop(&mut self){unsafe{DeleteObject(self.bmp);}}}
#[derive(Default)]struct TextRasters{dc:HDC,device:[i32;3],rows:VecDeque<Raster>,bytes:usize}
impl Drop for TextRasters{fn drop(&mut self){unsafe{self.clear()}}}
impl TextRasters{
 fn remove(&mut self,id:u64){while let Some(i)=self.rows.iter().position(|r|r.key.serial==id){if let Some(r)=self.rows.remove(i){self.bytes=self.bytes.saturating_sub(r.bytes);}}}
 unsafe fn clear(&mut self){self.rows.clear();self.bytes=0;if !self.dc.is_null(){DeleteDC(self.dc);self.dc=std::ptr::null_mut();}self.device=[0;3];}
 unsafe fn compatible(&mut self,target:HDC)->bool{let device=[GetDeviceCaps(target,TECHNOLOGY as i32),GetDeviceCaps(target,BITSPIXEL as i32),GetDeviceCaps(target,PLANES as i32)];if self.device!=device{self.clear();}if self.dc.is_null(){self.dc=CreateCompatibleDC(target);self.device=device;}!self.dc.is_null()}
 unsafe fn copy(&self,target:HDC,bmp:HBITMAP,full:&RECT,clip:&RECT)->bool{let old=SelectObject(self.dc,bmp);if old.is_null()||old as isize == -1{return false}let ok=BitBlt(target,clip.left,clip.top,clip.right-clip.left,clip.bottom-clip.top,self.dc,clip.left-full.left,clip.top-full.top,SRCCOPY)!=0;SelectObject(self.dc,old);ok}
}
#[cfg(test)]
pub(crate) fn retained_test_gdi_objects()->(u32,u32,u32) {
    let (bitmaps,dc)=TEXT_RASTERS.with(|slot| {
        let c=slot.borrow();
        assert!(c.rows.len()<=48 && c.bytes<=16*1024*1024);
        (c.rows.len() as u32,u32::from(!c.dc.is_null()))
    });
    let surface=RENDERER.with(|slot|slot.borrow().as_ref().map_or(0,|s|u32::from(!s.dc.is_null())+u32::from(!s.bitmap.is_null())));
    (bitmaps,dc,surface)
}
pub(crate) fn release_text_rasters(){let _=TEXT_RASTERS.try_with(|slot|if let Ok(mut cache)=slot.try_borrow_mut(){unsafe{cache.clear()}});}
unsafe fn draw_cached(id:u64,dc:HDC,full:&RECT,clip:&RECT,layout:&IDWriteTextLayout,effects:&[Range<usize>],concealed:&[Range<usize>],color:u32,bg:u32)->bool{
 let (w,h)=(full.right-full.left,full.bottom-full.top);if w<1||h<1||w>1600||h>1024{return false}let bytes=(w as usize).saturating_mul(h as usize).saturating_mul(4);if bytes>1_048_576{return false}
 let key=RasterKey{serial:id,width:w,height:h,ink:crate::visual_system::resolve(color),bg:crate::visual_system::resolve(bg),link:crate::visual_system::resolve(0x83c5ff),contrast:crate::visual_system::high_contrast()};
 trace("raster cache lookup begin");TEXT_RASTERS.with(|slot|{let Ok(mut cache)=slot.try_borrow_mut()else{return false};trace("raster compatible DC begin");if !cache.compatible(dc){return false}trace("raster compatible DC end");
 if let Some(i)=cache.rows.iter().position(|r|r.key==key){trace("raster hit copy begin");let r=cache.rows.remove(i).unwrap();let ok=cache.copy(dc,r.bmp,full,clip);trace("raster hit copy end");if ok{crate::ui_bench::rich_raster(true);cache.rows.push_front(r);return true}cache.bytes=cache.bytes.saturating_sub(r.bytes);return false}
 crate::ui_bench::rich_raster(false);trace("raster miss CreateCompatibleBitmap begin");let bmp=CreateCompatibleBitmap(dc,w,h);trace("raster miss CreateCompatibleBitmap end");if bmp.is_null(){return false}let raster=Raster{key,bmp,bytes};trace("raster miss SelectObject begin");let old=SelectObject(cache.dc,bmp);trace("raster miss SelectObject end");if old.is_null()||old as isize == -1{return false}
 let region=RECT{left:0,top:0,right:w,bottom:h};trace("raster miss draw_native begin");let ok=draw_native(cache.dc,&region,&region,layout,effects,concealed,color,bg);trace("raster miss draw_native end");SelectObject(cache.dc,old);trace("raster miss restore old bitmap end");
 if !ok||!cache.copy(dc,bmp,full,clip){return false}cache.bytes+=bytes;cache.rows.push_front(raster);while cache.bytes>16*1024*1024||cache.rows.len()>48{if let Some(r)=cache.rows.pop_back(){cache.bytes-=r.bytes;}else{break}}true})
}
unsafe fn hit_range(layout:&IDWriteTextLayout,r:&Range<usize>)->Vec<DWRITE_HIT_TEST_METRICS> {
    let mut count=0;
    trace("HitTestTextRange count begin");let _=layout.HitTestTextRange(r.start as u32,(r.end-r.start) as u32,0.,0.,None,&mut count);trace("HitTestTextRange count end");
    if count==0||count>8300{return Vec::new()}
    let mut hits=vec![DWRITE_HIT_TEST_METRICS::default();count as usize];
    trace("HitTestTextRange output begin");if layout.HitTestTextRange(r.start as u32,(r.end-r.start) as u32,0.,0.,Some(&mut hits),&mut count).is_err(){return Vec::new()}trace("HitTestTextRange output end");
    hits.truncate(count as usize);hits
}
fn colorf(c:u32)->D2D1_COLOR_F{
    let c=crate::visual_system::resolve(c);
    D2D1_COLOR_F{r:((c>>16)&255)as f32/255.,g:((c>>8)&255)as f32/255.,b:(c&255)as f32/255.,a:1.}
}
struct Surface {
    target:Option<d2::ID2D1DCRenderTarget>,
    dc:HDC,
    bitmap:HBITMAP,
    original:HGDIOBJ,
    size:[i32;2],
}
impl Drop for Surface {
    fn drop(&mut self){unsafe{
        trace("D2D release begin");self.target.take();trace("D2D release end");
        if !self.original.is_null(){trace("surface restore bitmap begin");SelectObject(self.dc,self.original);trace("surface restore bitmap end");}
        if !self.bitmap.is_null(){trace("surface DeleteObject begin");DeleteObject(self.bitmap);trace("surface DeleteObject end");}
        if !self.dc.is_null(){trace("surface DeleteDC begin");DeleteDC(self.dc);trace("surface DeleteDC end");}
    }}
}
impl Surface {
    unsafe fn new(dc:HDC)->Option<Self>{
        trace("D2D1CreateFactory begin");let factory:d2::ID2D1Factory=d2::D2D1CreateFactory(d2::D2D1_FACTORY_TYPE_SINGLE_THREADED,None).ok()?;trace("D2D1CreateFactory end");
        let props=d2::D2D1_RENDER_TARGET_PROPERTIES{r#type:d2::D2D1_RENDER_TARGET_TYPE_DEFAULT,pixelFormat:D2D1_PIXEL_FORMAT{format:DXGI_FORMAT_B8G8R8A8_UNORM,alphaMode:D2D1_ALPHA_MODE_IGNORE},dpiX:96.,dpiY:96.,usage:d2::D2D1_RENDER_TARGET_USAGE_NONE,minLevel:d2::D2D1_FEATURE_LEVEL_DEFAULT};
        trace("CreateDCRenderTarget begin");let target=factory.CreateDCRenderTarget(&props).ok()?;trace("CreateDCRenderTarget end");
        trace("surface CreateCompatibleDC begin");let mem=CreateCompatibleDC(dc);trace("surface CreateCompatibleDC end");
        if mem.is_null(){return None}
        Some(Self{target:Some(target),dc:mem,bitmap:std::ptr::null_mut(),original:std::ptr::null_mut(),size:[0,0]})
    }
    unsafe fn fit(&mut self,dc:HDC,w:i32,h:i32)->bool{
        if self.size[0]>=w&&self.size[1]>=h{return true}
        let size=[w.max(self.size[0]),h.max(self.size[1])];
        trace("surface CreateCompatibleBitmap begin");let bmp=CreateCompatibleBitmap(dc,size[0],size[1]);trace("surface CreateCompatibleBitmap end");
        if bmp.is_null(){return false}
        trace("surface SelectObject begin");let old=SelectObject(self.dc,bmp);trace("surface SelectObject end");
        if old.is_null()||old as isize == -1{DeleteObject(bmp);return false}
        if self.original.is_null(){self.original=old;}else{DeleteObject(old);}
        self.bitmap=bmp;self.size=size;true
    }
}
unsafe fn draw_native(dc:HDC,rect:&RECT,clip:&RECT,layout:&IDWriteTextLayout,effects:&[Range<usize>],concealed:&[Range<usize>],color:u32,bg:u32)->bool{
    RENDERER.with(|slot|{
        let mut target=slot.borrow_mut();let(w,h)=(clip.right-clip.left,clip.bottom-clip.top);if w<=0||h<=0{return false}
        // A D2D DC target holds a binding to the HDC. Do not replace its
        // selected bitmap while it is bound. Recreate on capacity growth.
        if target.as_ref().is_none_or(|s|s.size[0]<w||s.size[1]<h){trace("surface growth old release begin");let old=target.take();drop(old);trace("surface growth old release end");let Some(mut surface)=Surface::new(dc)else{return false};let round=|n:i32|n.saturating_add(63)/64*64;if !surface.fit(dc,round(w),round(h)){return false}*target=Some(surface);}
        let Some(surface)=target.as_mut()else{return false};let Some(rt)=surface.target.as_ref()else{return false};
        let r=Rect{left:0,top:0,right:w,bottom:h};
        trace("BindDC begin");if rt.BindDC(NativeDc(surface.dc),&r).is_err(){return false}trace("BindDC end");
        trace("Create brushes begin");let (Ok(brush),Ok(link_brush),Ok(hidden_brush))=(rt.CreateSolidColorBrush(&colorf(color),None),rt.CreateSolidColorBrush(&colorf(0x83c5ff),None),rt.CreateSolidColorBrush(&colorf(bg),None))else{return false};trace("Create brushes end");
        trace("SetDrawingEffect begin");for r in effects{ let _=layout.SetDrawingEffect(&link_brush,tr(r)); }
        for r in concealed{ let _=layout.SetDrawingEffect(&hidden_brush,tr(r)); }
        trace("SetDrawingEffect end");trace("BeginDraw begin");rt.BeginDraw();trace("BeginDraw end");
        trace("Clear begin");rt.Clear(Some(&colorf(bg)));trace("Clear end");
        trace("DrawTextLayout begin");rt.DrawTextLayout(D2D_POINT_2F{x:(rect.left-clip.left)as f32,y:(rect.top-clip.top)as f32},layout,&brush,(if crate::visual_system::high_contrast(){d2::D2D1_DRAW_TEXT_OPTIONS_NONE}else{d2::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT})|d2::D2D1_DRAW_TEXT_OPTIONS_CLIP);
        trace("DrawTextLayout end");trace("EndDraw begin");let ok=rt.EndDraw(None,None).is_ok();trace("EndDraw end");
        trace("clear drawing effects begin");for r in effects.iter().chain(concealed){ let _=layout.SetDrawingEffect(None,tr(r)); }
        trace("clear drawing effects end");if ok{trace("surface BitBlt begin");let copied=BitBlt(dc,clip.left,clip.top,w,h,surface.dc,0,0,SRCCOPY)!=0;trace("surface BitBlt end");copied
        }else{*target=None;false}
    })
}

/// A deliberately separate plain-text surface for OBS safe scene. Only the
/// already-authorized Projected.text reaches this interface. There are no
/// entities, inferred URLs, sprites, media, hit targets, or shared rasters.
pub(crate) struct SceneFormat{format:IDWriteTextFormat,fallback:Option<IDWriteFontFallback>}
pub(crate) struct SceneTextLayout{native:IDWriteTextLayout,pub(crate) height:i32}
#[derive(Default)]pub(crate) struct SceneRenderer{surface:Option<Surface>}
impl SceneFormat{
    pub(crate) unsafe fn new(dpi:i32)->Option<Self>{
        with_factory(|factory|{
            let f=factory?;
            let size=16.0*dpi.max(96) as f32/96.0*crate::visual_system::text_scale() as f32/100.0;
            let format=f.CreateTextFormat(w!("Segoe UI"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU")).ok()?;
            let fallback=f.cast::<IDWriteFactory2>().ok().and_then(|f|f.GetSystemFontFallback().ok());
            Some(Self{format,fallback})
        })
    }
    pub(crate) unsafe fn layout(&self,text:&str,width:i32)->Option<SceneTextLayout>{
        // DWrite owns its private layout copy, released with the row. The
        // transient UTF-16 input is explicitly wiped even on failure.
        let mut words:Vec<u16>=text.encode_utf16().collect();
        let result=with_factory(|factory|{
            let layout=factory?.CreateTextLayout(&words,&self.format,width.max(1) as f32,200000.0).ok()?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).ok()?;
            if let (Some(fallback),Ok(l2))=(&self.fallback,layout.cast::<IDWriteTextLayout2>()){let _=l2.SetFontFallback(fallback);}
            let mut metrics=DWRITE_TEXT_METRICS::default();layout.GetMetrics(&mut metrics).ok()?;
            if !metrics.height.is_finite()||metrics.height<0.0{return None}
            Some(SceneTextLayout{native:layout,height:metrics.height.ceil() as i32})
        });
        for c in &mut words{std::ptr::write_volatile(c,0);}
        result
    }
}
impl SceneRenderer{
    pub(crate) fn release(&mut self){self.surface.take();}
    pub(crate) unsafe fn draw(&mut self,dc:HDC,layout:&SceneTextLayout,rect:RECT,viewport:RECT,ink:u32,bg:u32)->bool{
        let mut clip:RECT=std::mem::zeroed();
        if GetClipBox(dc,&mut clip)<=0{return true}
        clip.left=clip.left.max(viewport.left).max(rect.left);
        clip.top=clip.top.max(viewport.top).max(rect.top);
        clip.right=clip.right.min(viewport.right).min(rect.right);
        clip.bottom=clip.bottom.min(viewport.bottom).min(rect.bottom).min(rect.top.saturating_add(layout.height));
        let (width,height)=(clip.right-clip.left,clip.bottom-clip.top);
        if width<=0||height<=0{return true}
        if width>4096||height>4096||i64::from(width)*i64::from(height)>8_388_608{return false}
        if self.surface.as_ref().is_none_or(|s|s.size[0]<width||s.size[1]<height){
            self.release();
            let Some(mut surface)=Surface::new(dc)else{return false};
            let round=|n:i32|n.saturating_add(63)/64*64;
            if !surface.fit(dc,round(width),round(height)){return false}
            self.surface=Some(surface);
        }
        let Some(surface)=self.surface.as_mut()else{return false};
        let Some(rt)=surface.target.as_ref()else{return false};
        let target=Rect{left:0,top:0,right:width,bottom:height};
        if rt.BindDC(NativeDc(surface.dc),&target).is_err(){self.release();return false}
        let Ok(brush)=rt.CreateSolidColorBrush(&colorf(ink),None)else{self.release();return false};
        rt.BeginDraw();rt.Clear(Some(&colorf(bg)));
        let flags=if crate::visual_system::high_contrast(){d2::D2D1_DRAW_TEXT_OPTIONS_NONE}else{d2::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT};
        rt.DrawTextLayout(D2D_POINT_2F{x:(rect.left-clip.left)as f32,y:(rect.top-clip.top)as f32},&layout.native,&brush,flags|d2::D2D1_DRAW_TEXT_OPTIONS_CLIP);
        let copied=rt.EndDraw(None,None).is_ok()&&BitBlt(dc,clip.left,clip.top,width,height,surface.dc,0,0,SRCCOPY)!=0;
        drop(brush);
        // Never retain projected pixels between paints, even in this private
        // surface. A failed wipe destroys the entire scratch surface.
        let wiped=PatBlt(surface.dc,0,0,surface.size[0],surface.size[1],BLACKNESS)!=0;
        if !copied||!wiped{self.release();}
        copied
    }
}
#[cfg(test)]
pub(crate) unsafe fn scene_reference_height(text:&str,width:i32,dpi:i32)->Option<i32>{
    // Independent one-off native reference: no SceneFormat, SceneLayout,
    // cache, position list or renderer state participates.
    let f:IDWriteFactory=DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
    let size=16.0*dpi.max(96) as f32/96.0*crate::visual_system::text_scale() as f32/100.0;
    let format=f.CreateTextFormat(w!("Segoe UI"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU")).ok()?;
    let words:Vec<u16>=text.encode_utf16().collect();
    let layout=f.CreateTextLayout(&words,&format,width.max(1) as f32,200000.0).ok()?;
    layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).ok()?;
    if let (Ok(f2),Ok(l2))=(f.cast::<IDWriteFactory2>(),layout.cast::<IDWriteTextLayout2>()){
        if let Ok(fallback)=f2.GetSystemFontFallback(){let _=l2.SetFontFallback(&fallback);}
    }
    let mut m=DWRITE_TEXT_METRICS::default();layout.GetMetrics(&mut m).ok()?;
    Some(m.height.ceil() as i32)
}

/// Compact colored emoji used by popup/picker controls.
pub unsafe fn draw_emoji(dc:HDC,rect:RECT,emoji:&str,dpi:i32,color:u32,bg:u32)->bool{
    draw_emoji_sized(dc,rect,emoji,dpi,color,bg,24)
}
pub unsafe fn draw_emoji_sized(dc:HDC,rect:RECT,emoji:&str,dpi:i32,color:u32,bg:u32,side:i32)->bool{
    let side=side.clamp(12,180);
    if emoji.is_empty()||emoji.encode_utf16().count()>64{return false}
    if let Some(asset)=crate::emoji_art::lookup(emoji){
        let size=gdi::scale(side,dpi).min(((rect.bottom-rect.top) as f32 *0.8) as i32);
        if crate::emoji_art::draw(dc,rect,asset,size,None){return true}
    }
    let result=with_factory(|factory| -> Option<_>{
        let factory=factory?;
        let w=(rect.right-rect.left).max(1);let h=(rect.bottom-rect.top).max(1);
        let mut size=(side as f32*dpi as f32/96.0).min(h as f32*0.8);
        let words:Vec<_>=emoji.encode_utf16().collect();let mut fitted=None;
        while size>=6.0{
            let format=factory.CreateTextFormat(w!("Segoe UI Emoji"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU")).ok()?;
            let layout=factory.CreateTextLayout(&words,&format,w as f32,h as f32).ok()?;layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;let mut metrics=DWRITE_TEXT_METRICS::default();layout.GetMetrics(&mut metrics).ok()?;
            if metrics.widthIncludingTrailingWhitespace<=w as f32&&metrics.height<=h as f32{layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER).ok()?;fitted=Some(layout);break}
            size*=0.85;
        }
        let layout=fitted?;
        Some(layout)
    });
    result.is_some_and(|layout|draw_native(dc,&rect,&rect,&layout,&[],&[],color,bg))
}

#[cfg(test)]
mod visual_tests{
    use super::*;
    #[test]
    fn cached_native_text_pixels_match_direct_clipped_raster(){
        VISUAL_TEST_TRACE.with(|v|v.set(true));trace("cached fixture entered");
        unsafe{
            trace("cached COM initialize begin");let apartment=crate::accessibility::Apartment::new();trace("cached COM initialize end");let graphics=ThreadGraphics;
            trace("cached GetDC begin");let screen=GetDC(std::ptr::null_mut());trace("cached GetDC end");assert!(!screen.is_null());trace("cached CreateCompatibleDC begin");let dc=CreateCompatibleDC(screen);trace("cached CreateCompatibleDC end");
            let mut bi:BITMAPINFO=std::mem::zeroed();bi.bmiHeader.biSize=size_of::<BITMAPINFOHEADER>()as u32;bi.bmiHeader.biWidth=400;bi.bmiHeader.biHeight=-140;bi.bmiHeader.biPlanes=1;bi.bmiHeader.biBitCount=32;
            let mut bits=std::ptr::null_mut();trace("cached CreateDIBSection begin");let bmp=CreateDIBSection(screen,&bi,DIB_RGB_COLORS,&mut bits,std::ptr::null_mut(),0);trace("cached CreateDIBSection end");assert!(!bmp.is_null()&&!bits.is_null());let old=SelectObject(dc,bmp);assert!(!old.is_null());
            let text="Русский English العربية 123 https://example.org/ — перенос строки";
            let fmt=serde_json::json!({"text":text,"entities":[{"offset":0,"length":7,"type":{"@type":"textEntityTypeBold"}}]});
            eprintln!("cached raster: layout");let layout=Layout::new(dc,text,&fmt,300,96,&Default::default(),false,false);let native=layout.native.as_ref().unwrap();
            let full=RECT{left:19,top:11,right:19+layout.width+3,bottom:11+layout.height+2};let clip=RECT{left:full.left+8,top:full.top+2,right:full.right-3,bottom:full.bottom-1};assert!(clip.right>clip.left&&clip.bottom>clip.top&&full.bottom<140);
            let capture=||{trace("cached GdiFlush begin");GdiFlush();trace("cached GdiFlush end / direct DIB read begin");let pixels=std::slice::from_raw_parts(bits.cast::<u32>(),400*140);(clip.top..clip.bottom).flat_map(|y|(clip.left..clip.right).map(move |x|(y*400+x)as usize)).map(|i|pixels[i]&0x00ff_ffff).collect::<Vec<_>>()};
            eprintln!("cached raster: direct");assert!(draw_native(dc,&full,&clip,native,&layout.effects,&layout.concealed_effects,0xf5f5f5,0x202020));let direct=capture();trace("cached direct comparison pixels captured");
            eprintln!("cached raster: miss");assert!(draw_cached(layout.serial,dc,&full,&clip,native,&layout.effects,&layout.concealed_effects,0xf5f5f5,0x202020));let first=capture();trace("cached miss comparison pixels captured");
            let differences=direct.iter().zip(&first).filter(|(a,b)|a!=b).count();assert_eq!(differences,0,"full cached surface must equal direct clipped pixels; first mismatch {:?}",direct.iter().zip(&first).position(|(a,b)|a!=b));
            eprintln!("cached raster: hit");assert!(draw_cached(layout.serial,dc,&full,&clip,native,&layout.effects,&layout.concealed_effects,0xf5f5f5,0x202020));let warm=capture();trace("cached hit comparison pixels captured");assert_eq!(warm.iter().zip(&first).filter(|(a,b)|a!=b).count(),0);
            trace("cached fixture exact assertions complete; drop Layout begin");drop(layout);trace("cached fixture drop Layout end");drop(graphics);trace("cached fixture graphics released");SelectObject(dc,old);trace("cached fixture selected original");DeleteObject(bmp);trace("cached fixture bitmap deleted");DeleteDC(dc);trace("cached fixture DC deleted");ReleaseDC(std::ptr::null_mut(),screen);trace("cached fixture screen released");drop(apartment);trace("cached fixture COM released");
        }
    }
    #[test]
    fn native_long_wrapped_links_and_bidi_regions_match_layout(){
        VISUAL_TEST_TRACE.with(|v|v.set(true));trace("long fixture entered");
        unsafe{
            trace("long COM initialize begin");let apartment=crate::accessibility::Apartment::new();trace("long COM initialize end");let graphics=ThreadGraphics;
            trace("long GetDC begin");let screen=GetDC(std::ptr::null_mut());trace("long GetDC end");
            assert!(!screen.is_null());
            trace("long CreateCompatibleDC begin");let dc=CreateCompatibleDC(screen);trace("long CreateCompatibleDC end");
            assert!(!dc.is_null());
            let text=format!("{}\n{}\n{}\n{}",
                "Русский English 😀 العربية 👩‍💻 ".repeat(12),
                "x".repeat(190),
                "long overflow test\n".repeat(50),
                "return code");
            let fmt=serde_json::json!({"text":text,"entities":[{"offset":0,"length":text.encode_utf16().count(),"type":{"@type":"textEntityTypeTextUrl","url":"https://example.org/"}}]});
            for dpi in [96,120,144,192]{
                eprintln!("[native rich layout] long dpi={dpi}");trace("Fonts::new begin");let font=gdi::Fonts::new(dpi);trace("Fonts::new end");
                let previous_font=SelectObject(dc,font.0[gdi::BODY]);
                let width=gdi::scale(220,dpi);
                trace("long Layout::new begin");let layout=Layout::new(dc,&text,&fmt,width,dpi,&Default::default(),false,false);trace("long Layout::new end");
                assert!(layout.native.is_some(),"DirectWrite layout must work");
                assert!(layout.height>gdi::scale(50*16,dpi));
                assert!(layout.width<=width);
                let links:Vec<_>=layout.regions.iter().filter(|r|matches!(r.action,Action::Url(..))).collect();
                assert!(links.len()>50);
                assert!(links.iter().all(|r|r.bounds[1]>=0.&&r.bounds[1]+r.bounds[3]<=layout.height as f32+2.));
                let h=gdi::scale(160,dpi);
                trace("long CreateCompatibleBitmap begin");let bmp=CreateCompatibleBitmap(screen,width+12,h+12);trace("long CreateCompatibleBitmap end");
                assert!(!bmp.is_null());
                let previous=SelectObject(dc,bmp);
                let pen=Pen{dc,g:gdi::Geo::from_pixels(width+12,h+12,dpi),fonts:&font,underlay:None};
                let rect=RECT{left:0,top:0,right:width+3,bottom:layout.height};
                let viewport=RECT{left:0,top:0,right:width,bottom:h};
                let mut painted=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];
                trace("long layout.draw begin");let _=layout.draw(&pen,rect,viewport,0xf5f5f5,0x202020,&mut painted,&mut spoilers,&mut covers,&mut dates,0,0);trace("long layout.draw end");
                assert!(!painted.is_empty()&&painted.len()<links.len());
                assert!(painted.iter().all(|l|l.rect.top>=0&&l.rect.bottom<=h&&l.rect.left>=0&&l.rect.right<=width));
                trace("long per-DPI cleanup begin");drop(links);drop(layout);trace("long Layout released");SelectObject(dc,previous);DeleteObject(bmp);SelectObject(dc,previous_font);trace("long per-DPI cleanup end");
            }
            drop(graphics);trace("long fixture graphics released");DeleteDC(dc);trace("long cleanup DC end");ReleaseDC(std::ptr::null_mut(),screen);trace("long fixture screen released");drop(apartment);trace("long fixture COM released");
        }
    }
}
