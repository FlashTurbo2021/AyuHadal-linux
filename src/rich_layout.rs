//! Cached DirectWrite layout for history text: one geometry for wrapping,
//! rendering, spoilers and links. GDI fallback never receives hidden text.
use crate::{gdi::{self, Pen}, links::Link};
use serde_json::Value;
use std::{cell::RefCell, ops::Range};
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
    static FACTORY: Option<IDWriteFactory> = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok() };
    static RENDERER: RefCell<Option<Surface>> = const { RefCell::new(None) };
}
#[derive(Clone, Debug)]
enum Action {
    Url(String,bool),
    User(i64),
    Hashtag(String),
    Disclosure(Disclosure),
    Emoji(i64),
    Art(crate::emoji_art::Asset),
    Quote,
    Date(crate::date_data::DateEntity,Option<String>,bool),
}
#[derive(Clone, Debug)]
struct Region { bounds:[f32;4], action:Action }
pub struct Layout {
    native: Option<IDWriteTextLayout>,
    words:Vec<u16>,
    regions:Vec<Region>,
    effects:Vec<Range<usize>>,
    concealed_effects:Vec<Range<usize>>,
    pub width:i32,
    pub height:i32,
}
impl Layout {
    pub unsafe fn new(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,restricted:bool,protected:bool)->Self {
        Self::new_sized(dc,text,fmt,width,dpi,revealed,restricted,protected,16.0,true)
    }
    /// Article/table reader shares the exact native entity geometry but can
    /// opt out of enlarged single-emoji messages and choose heading sizes.
    pub unsafe fn new_sized(dc:HDC,text:&str,fmt:&Value,width:i32,dpi:i32,revealed:&std::collections::BTreeSet<Disclosure>,restricted:bool,protected:bool,logical_size:f32,enlarge_single:bool)->Self {
        let display=display_with_dates(text,fmt,revealed,restricted,crate::date_ui::formatted);
        let mut words=display.words;
        let es=display.entities;
        let hidden=display.concealed;
        let mut out=Self{native:None,words:Vec::new(),regions:Vec::new(),effects:Vec::new(),concealed_effects:Vec::new(),width:0,height:0};
        let visible=String::from_utf16_lossy(&words);
        let result=FACTORY.with(|factory| -> windows::core::Result<()> {
            let Some(factory)=factory else {return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80004005u32 as i32)))};
            let size=logical_size.clamp(10.0,42.0)*dpi as f32/96.0;
            let tf=factory.CreateTextFormat(w!("Segoe UI"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU"))?;
            let layout=factory.CreateTextLayout(&words,&tf,width.max(1) as f32,200000.0)?;
            // Emergency wrapping is essential for a URL or a single token
            // wider than the viewport; native hit-test uses the same layout.
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            if let (Ok(f2),Ok(l2))=(factory.cast::<IDWriteFactory2>(),layout.cast::<IDWriteTextLayout2>()) {
                if let Ok(fallback)=f2.GetSystemFontFallback(){let _=l2.SetFontFallback(&fallback);}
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
                        && !action_ranges.iter().any(|(h,a)|matches!(a,Action::Emoji(_))&&overlaps(h,&range)) {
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
            let mut metrics=DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            out.width=(metrics.widthIncludingTrailingWhitespace.ceil() as i32+1).min(width);
            out.height=metrics.height.ceil() as i32;
            out.native=Some(layout);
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
        let drawn=if dirty {self.native.as_ref().is_some_and(|layout|draw_native(p.dc,&rect,&clip,layout,&self.effects,&self.concealed_effects,color,bg))} else {self.native.is_some()};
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
unsafe fn hit_range(layout:&IDWriteTextLayout,r:&Range<usize>)->Vec<DWRITE_HIT_TEST_METRICS> {
    let mut count=0;
    let _=layout.HitTestTextRange(r.start as u32,(r.end-r.start) as u32,0.,0.,None,&mut count);
    if count==0||count>8300{return Vec::new()}
    let mut hits=vec![DWRITE_HIT_TEST_METRICS::default();count as usize];
    if layout.HitTestTextRange(r.start as u32,(r.end-r.start) as u32,0.,0.,Some(&mut hits),&mut count).is_err(){return Vec::new()}
    hits.truncate(count as usize);hits
}
fn colorf(c:u32)->D2D1_COLOR_F{
    let c=crate::visual_system::resolve(c);
    D2D1_COLOR_F{r:((c>>16)&255)as f32/255.,g:((c>>8)&255)as f32/255.,b:(c&255)as f32/255.,a:1.}
}
struct Surface {
    target:d2::ID2D1DCRenderTarget,
    dc:HDC,
    bitmap:HBITMAP,
    original:HGDIOBJ,
    size:[i32;2],
}
impl Drop for Surface {
    fn drop(&mut self){unsafe{
        if !self.original.is_null(){SelectObject(self.dc,self.original);}
        if !self.bitmap.is_null(){DeleteObject(self.bitmap);}
        if !self.dc.is_null(){DeleteDC(self.dc);}
    }}
}
impl Surface {
    unsafe fn new(dc:HDC)->Option<Self>{
        let factory:d2::ID2D1Factory=d2::D2D1CreateFactory(d2::D2D1_FACTORY_TYPE_SINGLE_THREADED,None).ok()?;
        let props=d2::D2D1_RENDER_TARGET_PROPERTIES{r#type:d2::D2D1_RENDER_TARGET_TYPE_DEFAULT,pixelFormat:D2D1_PIXEL_FORMAT{format:DXGI_FORMAT_B8G8R8A8_UNORM,alphaMode:D2D1_ALPHA_MODE_IGNORE},dpiX:96.,dpiY:96.,usage:d2::D2D1_RENDER_TARGET_USAGE_NONE,minLevel:d2::D2D1_FEATURE_LEVEL_DEFAULT};
        let target=factory.CreateDCRenderTarget(&props).ok()?;
        let mem=CreateCompatibleDC(dc);
        if mem.is_null(){return None}
        Some(Self{target,dc:mem,bitmap:std::ptr::null_mut(),original:std::ptr::null_mut(),size:[0,0]})
    }
    unsafe fn fit(&mut self,dc:HDC,w:i32,h:i32)->bool{
        if self.size[0]>=w&&self.size[1]>=h{return true}
        let size=[w.max(self.size[0]),h.max(self.size[1])];
        let bmp=CreateCompatibleBitmap(dc,size[0],size[1]);
        if bmp.is_null(){return false}
        let old=SelectObject(self.dc,bmp);
        if old.is_null(){DeleteObject(bmp);return false}
        if self.original.is_null(){self.original=old;}else{DeleteObject(old);}
        self.bitmap=bmp;self.size=size;true
    }
}
unsafe fn draw_native(dc:HDC,rect:&RECT,clip:&RECT,layout:&IDWriteTextLayout,effects:&[Range<usize>],concealed:&[Range<usize>],color:u32,bg:u32)->bool{
    RENDERER.with(|slot|{
        let mut target=slot.borrow_mut();
        if target.is_none(){*target=Surface::new(dc);}
        let Some(surface)=target.as_mut() else{return false};
        let (w,h)=(clip.right-clip.left,clip.bottom-clip.top);
        if w<=0||h<=0|| !surface.fit(dc,w,h){return false}
        let rt=&surface.target;
        let r=Rect{left:0,top:0,right:w,bottom:h};
        if rt.BindDC(NativeDc(surface.dc),&r).is_err(){return false}
        let (Ok(brush),Ok(link_brush),Ok(hidden_brush))=(rt.CreateSolidColorBrush(&colorf(color),None),rt.CreateSolidColorBrush(&colorf(0x83c5ff),None),rt.CreateSolidColorBrush(&colorf(bg),None))else{return false};
        for r in effects{ let _=layout.SetDrawingEffect(&link_brush,tr(r)); }
        for r in concealed{ let _=layout.SetDrawingEffect(&hidden_brush,tr(r)); }
        rt.BeginDraw();
        rt.Clear(Some(&colorf(bg)));
        rt.DrawTextLayout(D2D_POINT_2F{x:(rect.left-clip.left)as f32,y:(rect.top-clip.top)as f32},layout,&brush,(if crate::visual_system::high_contrast(){d2::D2D1_DRAW_TEXT_OPTIONS_NONE}else{d2::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT})|d2::D2D1_DRAW_TEXT_OPTIONS_CLIP);
        let ok=rt.EndDraw(None,None).is_ok();
        for r in effects.iter().chain(concealed){ let _=layout.SetDrawingEffect(None,tr(r)); }
        if ok{
            BitBlt(dc,clip.left,clip.top,w,h,surface.dc,0,0,SRCCOPY)!=0
        }else{*target=None;false}
    })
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
    let result=FACTORY.with(|factory| -> Option<_>{
        let factory=factory.as_ref()?;
        let w=(rect.right-rect.left).max(1);let h=(rect.bottom-rect.top).max(1);
        let size=(side as f32*dpi as f32/96.0).min(h as f32*0.8);
        let format=factory.CreateTextFormat(w!("Segoe UI Emoji"),None,DWRITE_FONT_WEIGHT_NORMAL,DWRITE_FONT_STYLE_NORMAL,DWRITE_FONT_STRETCH_NORMAL,size,w!("ru-RU")).ok()?;
        let words:Vec<_>=emoji.encode_utf16().collect();
        let layout=factory.CreateTextLayout(&words,&format,w as f32,h as f32).ok()?;
        layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
        layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER).ok()?;
        Some(layout)
    });
    result.is_some_and(|layout|draw_native(dc,&rect,&rect,&layout,&[],&[],color,bg))
}

#[cfg(test)]
mod visual_tests{
    use super::*;
    #[test]
    fn native_long_wrapped_links_and_bidi_regions_match_layout(){
        unsafe{
            let screen=GetDC(std::ptr::null_mut());
            assert!(!screen.is_null());
            let dc=CreateCompatibleDC(screen);
            assert!(!dc.is_null());
            let text=format!("{}\n{}\n{}\n{}",
                "Русский English 😀 العربية 👩‍💻 ".repeat(12),
                "x".repeat(190),
                "long overflow test\n".repeat(50),
                "return code");
            let fmt=serde_json::json!({"text":text,"entities":[{"offset":0,"length":text.encode_utf16().count(),"type":{"@type":"textEntityTypeTextUrl","url":"https://example.org/"}}]});
            for dpi in [96,120,144,192]{
                let font=gdi::Fonts::new(dpi);
                let previous_font=SelectObject(dc,font.0[gdi::BODY]);
                let width=gdi::scale(220,dpi);
                let layout=Layout::new(dc,&text,&fmt,width,dpi,&Default::default(),false,false);
                assert!(layout.native.is_some(),"DirectWrite layout must work");
                assert!(layout.height>gdi::scale(50*16,dpi));
                assert!(layout.width<=width);
                let links:Vec<_>=layout.regions.iter().filter(|r|matches!(r.action,Action::Url(..))).collect();
                assert!(links.len()>50);
                assert!(links.iter().all(|r|r.bounds[1]>=0.&&r.bounds[1]+r.bounds[3]<=layout.height as f32+2.));
                let h=gdi::scale(160,dpi);
                let bmp=CreateCompatibleBitmap(screen,width+12,h+12);
                assert!(!bmp.is_null());
                let previous=SelectObject(dc,bmp);
                let pen=Pen{dc,g:gdi::Geo::from_pixels(width+12,h+12,dpi),fonts:&font,underlay:None};
                let rect=RECT{left:0,top:0,right:width+3,bottom:layout.height};
                let viewport=RECT{left:0,top:0,right:width,bottom:h};
                let mut painted=vec![];let mut spoilers=vec![];let mut covers=vec![];let mut dates=vec![];
                let _=layout.draw(&pen,rect,viewport,0xf5f5f5,0x202020,&mut painted,&mut spoilers,&mut covers,&mut dates,0,0);
                assert!(!painted.is_empty()&&painted.len()<links.len());
                assert!(painted.iter().all(|l|l.rect.top>=0&&l.rect.bottom<=h&&l.rect.left>=0&&l.rect.right<=width));
                SelectObject(dc,previous);DeleteObject(bmp);SelectObject(dc,previous_font);
            }
            DeleteDC(dc);ReleaseDC(std::ptr::null_mut(),screen);
        }
    }
}
