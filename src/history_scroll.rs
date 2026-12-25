//! Native history scrollbar and explicit navigation chrome. It uses the same
//! loaded visual range/anchor metrics produced by history painting; no fake
//! global message count and no browser UI.
use super::*;
use crate::nav_data::{AnchorRow,Range,PageIntent};
pub(crate) const LAYOUT_READY:u32=WM_APP+199;
const TRACK_W:i32=12;
const THUMB_MIN:i32=26;
const JUMP_W:i32=46;
#[derive(Clone,Copy,Debug,Default)]struct Scope{idx:usize,topic:i32,w:i32,h:i32}
#[derive(Clone,PartialEq,Eq)]struct DeferredScope{profile:String,account:i64,idx:usize,chat:Option<i64>,topic:i32,scope:String}
impl DeferredScope{fn new(m:&Model)->Option<Self>{let c=m.selected()?;Some(Self{profile:m.profile.clone(),account:m.me,idx:m.active,chat:m.current_id(),topic:c.forum.active,scope:format!("{:?}",c.forum.scope)})}}
struct Deferred{scope:DeferredScope,initial:i32,previous:i32,requested:i32,edge:bool,posted:bool,notified:bool}
#[derive(Default)]pub struct State{deferred:Option<Deferred>,scope:Option<Scope>,range:Range,anchors:std::rc::Rc<Vec<AnchorRow>>,origin:i32,track:[i32;4],jump:Option<[i32;4]>,drag:Option<i32>,hover:bool}
fn contains([x,y,w,h]:[i32;4],px:i32,py:i32)->bool{w>0&&h>0&&(x..x+w).contains(&px)&&(y..y+h).contains(&py)}
impl State{
    pub fn publish(&mut self,m:&Model,g:Geo,range:Range,origin:i32,anchors:std::rc::Rc<Vec<AnchorRow>>){let topic=m.selected().map_or(0,|c|c.forum.active);let next=Scope{idx:m.active,topic,w:g.w,h:g.h};if self.scope.is_none_or(|v|v.idx!=next.idx||v.topic!=next.topic){self.drag=None;}self.scope=Some(next);self.range=range;self.origin=origin;self.anchors=anchors;self.track=[g.w-17,range.top+6,TRACK_W,(range.height()-12).max(0)];self.jump=range.show_latest().then_some([g.w-70,range.bottom-53,JUMP_W,40]).filter(|r|r[1]>=range.top+4&&r[0]>g.side+10);}
    fn valid(&self,m:&Model,g:Geo)->bool{self.scope.is_some_and(|s|s.idx==m.active&&s.topic==m.selected().map_or(0,|c|c.forum.active)&&s.w==g.w&&s.h==g.h)}
    fn track_range(&self)->Range{Range::new(self.track[1],self.track[1]+self.track[3],self.range.max,self.range.offset,self.range.older,self.range.newer)}
    pub fn clear(&mut self){*self=Self::default();}
    pub fn clear_partial(&mut self){let deferred=self.deferred.take();self.clear();self.deferred=deferred;}
    /// A geometry-compatible scrollbar is still stale if an anchored page
    /// replacement has discarded every row it describes. Check identities,
    /// not min/max: Telegram IDs can be noncontiguous and albums are grouped.
    pub fn overlaps_live_rows(&self,chat:&Chat)->bool{
        self.anchors.iter().any(|a|chat.recent.iter().any(|row|row.data.id==a.id&&!row.data.local_deleted))
    }
    pub fn retain_partial(&mut self,m:&Model,g:Geo,top:i32,bottom:i32,offset:i32,older:bool,newer:bool){
        if !self.valid(m,g)||self.range.top!=top||self.range.bottom!=bottom{self.clear_partial();return}
        // Previous full measurement can provide a track while incremental
        // geometry builds, but never retain stale navigation flags or offset.
        self.range.offset=offset.clamp(0,self.range.max);self.range.older=older;self.range.newer=newer;
        self.jump=(newer||offset>12).then_some([g.w-70,bottom-53,JUMP_W,40]).filter(|r|r[1]>=top+4&&r[0]>g.side+10);
    }
    pub fn cancel_deferred(&mut self){self.deferred=None;}
    pub fn deferred_for(&self,m:&Model)->bool{let scope=DeferredScope::new(m);self.deferred.as_ref().is_some_and(|d|Some(&d.scope)==scope.as_ref())}
    fn defer(&mut self,m:&Model,previous:i32,requested:i32,edge:bool){let Some(scope)=DeferredScope::new(m)else{return};let initial=self.deferred.as_ref().filter(|d|d.scope==scope).map_or(previous,|d|d.initial);self.deferred=Some(Deferred{scope,initial,previous,requested,edge,posted:false,notified:false});}
    pub fn deferred_ready(&mut self,m:&Model,offset:i32)->bool{let scope=DeferredScope::new(m);if self.deferred.as_ref().is_some_and(|d|Some(&d.scope)!=scope.as_ref()){self.deferred=None;}let Some(d)=self.deferred.as_mut()else{return false};if !d.notified&&d.initial!=offset{ui_bench::scroll_changed();d.notified=true;}if d.posted{return false}d.posted=true;true}
    pub fn deferred_post_failed(&mut self){if let Some(d)=&mut self.deferred{d.posted=false;}}
    pub fn has_track(&self)->bool{self.range.max>0||self.range.older||self.range.newer}
    #[cfg(test)]pub fn test_deferred(&self)->bool{self.deferred.is_some()}
    pub fn show_jump(&self)->bool{self.jump.is_some()}
    pub fn anchor(&self,offset:i32)->Option<(i64,i32)>{crate::nav_data::anchor_at(&self.anchors,self.origin,self.range.top,self.range.bottom,offset.clamp(0,self.range.max))}
}
impl App{
    pub fn nav_scroll_anchor(&self)->Option<(i64,i32)>{let s=self.nav.scroll.borrow();let m=self.model.try_borrow().ok()?;if !s.valid(&m,self.geo.get()){return None}s.anchor(self.scroll.get())}
    pub fn nav_preserve_anchor(&self){if self.scroll.get()<=0{return}let anchor=self.nav_scroll_anchor();if let Ok(m)=self.model.try_borrow(){if let Some(c)=m.selected(){if c.anchor.get().is_none(){c.anchor.set(anchor.or(c.visible.get()));}}}}
    fn history_scroll_ready(&self)->bool{!self.locked.get()&&!self.busy.get()&&!self.panel.open()&&!self.contact_is_open()&&!self.picker_open()&&self.ui.try_borrow().is_ok_and(|u|u.zoom.is_none()&&u.forward.is_empty())}
    pub fn history_nav_hit(&self,x:i32,y:i32)->bool{if !self.history_scroll_ready(){return false}let m=self.model.borrow();let s=self.nav.scroll.borrow();s.valid(&m,self.geo.get())&&((s.range.max>0||s.range.older||s.range.newer)&&contains(s.track,x,y)||s.jump.is_some_and(|r|contains(r,x,y)))||self.history_header_hit(&m,x,y)}
    pub fn history_jump_visible(&self)->bool{self.nav.scroll.borrow().show_jump()}
    #[cfg(test)] pub fn history_test_track(&self)->Option<[i32;4]>{let s=self.nav.scroll.borrow();(s.range.max>0).then_some(s.track)}
    pub fn history_jump_rect(&self)->Option<[i32;4]>{let m=self.model.try_borrow().ok()?;let s=self.nav.scroll.borrow();if s.valid(&m,self.geo.get()){s.jump}else{None}}
    pub unsafe fn history_scroll_draw(&self,p:&Pen,t:&view::Theme){let s=self.nav.scroll.borrow();let [x,y,w,h]=s.track;if h>0&&(s.range.max>0||s.range.older||s.range.newer){let track=s.track_range();let(min,th)=track.thumb(THUMB_MIN);let track_color=if s.hover||s.drag.is_some(){t.field}else{crate::spoiler_data::mix(t.wall,t.field,160)};p.pill(x+3,y,w-5,h,4,track_color,t.wall);let thumb=if s.drag.is_some(){t.accent}else if s.hover{t.secondary}else{crate::spoiler_data::mix(t.wall,t.secondary,135)};if th>0&&s.range.max>0{p.pill(x+2,min,w-3,th,4,thumb,track_color);}if s.range.older{p.fill(x+1,y-3,w-1,2,t.secondary);}if s.range.newer{p.fill(x+1,y+h+1,w-1,2,t.secondary);}}
        if let Some([x,y,w,h])=s.jump{p.pill(x,y,w,h,19,t.field,t.wall);p.text(x,y,w,h-6,"↓",NAME,t.ink,DT_CENTER);if s.range.newer{p.fill(x+w/2-2,y+h-8,4,3,t.accent);} }
    }
    unsafe fn scroll_redraw(&self){let r=self.history_region(&self.model.borrow());InvalidateRect(self.hwnd,&r,0);}
    fn apply_scroll_page(&self,range:Range,previous:i32,requested:i32,edge:bool,projected:Option<i64>){
        match crate::nav_data::scroll_intent(range,previous,requested,edge){Some(PageIntent::Edge(forward))=>self.load_history_edge(forward),Some(PageIntent::Projected(forward))=>self.load_history_projected(forward,projected),None=>{}}
        if range.offset==0&&!range.newer&&requested<=previous{self.nav.suppress_read.set(false);self.viewed();}
    }
    pub unsafe fn history_scroll_finish_pending(&self){
        if self.ui.borrow().history.pending(){self.nav.scroll.borrow_mut().deferred_post_failed();return}
        let ready=self.history_scroll_ready();let m=self.model.borrow();let scope=DeferredScope::new(&m);let mut s=self.nav.scroll.borrow_mut();let Some(d)=s.deferred.take()else{return};
        if !ready||Some(&d.scope)!=scope.as_ref()||!s.valid(&m,self.geo.get()){return}
        let range=s.range;let projected=s.anchor(range.offset).map(|a|a.0);drop(s);drop(m);self.apply_scroll_page(range,d.previous,d.requested,d.edge,projected);
    }
    pub unsafe fn history_scroll_to(&self,offset:i32,edge:bool){
        let g=self.geo.get();let m=self.model.borrow();let valid=self.nav.scroll.borrow().valid(&m,g);let old=self.scroll.get();
        if self.ui.borrow().history.pending()||!valid{if let Some(c)=m.selected(){c.anchor.set(None);}self.nav.scroll.borrow_mut().defer(&m,old,offset,edge);drop(m);self.ui.borrow_mut().history.cancel_pending_anchor();self.scroll.set(offset.clamp(0,2_000_000));self.scroll_redraw();return}
        drop(m);let mut s=self.nav.scroll.borrow_mut();s.cancel_deferred();let next=offset.clamp(0,s.range.max);self.scroll.set(next);s.range.offset=next;let range=s.range;let projected=s.anchor(next).map(|a|a.0);drop(s);
        if next!=old{ui_bench::scroll_changed();self.scroll_redraw();}self.apply_scroll_page(range,old,offset,edge,projected);
    }
    pub unsafe fn history_scroll_delta(&self,delta:i32){if self.model.borrow().selected().is_none(){return}let old=self.scroll.get();self.history_scroll_to(old.saturating_add(delta),true);}
    pub unsafe fn history_page_step(&self,up:bool){let m=self.model.borrow();let d=if self.nav.scroll.borrow().valid(&m,self.geo.get()){self.nav.scroll.borrow().range.page()}else{((self.composer_bands(&m).sender_top-HEAD-self.pinned_height(&m)-self.chat_tabs_height(&m)-self.reading_filter_height(&m))*85/100).max(40)};drop(m);self.history_scroll_delta(if up{d}else{-d});}
    pub unsafe fn history_scroll_press(&self,x:i32,y:i32)->bool{
        if !self.history_scroll_ready(){return false}let m=self.model.borrow();if self.history_header_hit(&m,x,y){drop(m);self.history_jump_menu();return true}let g=self.geo.get();let mut s=self.nav.scroll.borrow_mut();if !s.valid(&m,g){return false}
        if s.jump.is_some_and(|r|contains(r,x,y)){drop(s);drop(m);self.history_latest(true);return true}
        if !contains(s.track,x,y)||!(s.range.max>0||s.range.older||s.range.newer){return false}
        let range=s.track_range();let (top,h)=range.thumb(THUMB_MIN);if (top..top+h).contains(&y)&&range.max>0{
            s.drag=Some(y-top);drop(s);drop(m);
            // A hidden/offscreen window must never steal the desktop's
            // mouse capture. Synthetic test messages can still exercise
            // the exact logical pointer state and geometry. Visible input
            // requires actual capture; abandon the drag if Windows denies it.
            if IsWindowVisible(self.hwnd)!=0{SetCapture(self.hwnd);if GetCapture()!=self.hwnd{self.nav.scroll.borrow_mut().drag=None;}}
            self.scroll_redraw();return true
        }
        let offset=if range.max==0&&y<(range.top+range.bottom)/2{range.offset.saturating_add(1)}else if range.max==0{range.offset.saturating_sub(1)}else{range.track(y,THUMB_MIN)};drop(s);drop(m);self.history_scroll_to(offset,true);true
    }
    pub unsafe fn history_scroll_move(&self,x:i32,y:i32)->bool{let mut s=self.nav.scroll.borrow_mut();if let Some(grab)=s.drag{let range=s.track_range();let offset=range.drag(y,grab.min(range.thumb(THUMB_MIN).1.saturating_sub(1)),THUMB_MIN);let offset=if y<=range.top{range.max.saturating_add(1)}else if y>=range.bottom{ -1}else{offset};drop(s);self.history_scroll_to(offset,true);return true}let hot=contains(s.track,x,y);if s.hover!=hot{s.hover=hot;drop(s);self.scroll_redraw();}false}
    pub unsafe fn history_scroll_release(&self)->bool{let drag=self.nav.scroll.borrow_mut().drag.take().is_some();if drag{if GetCapture()==self.hwnd{ReleaseCapture();}self.scroll_redraw();}drag}
    #[cfg(test)] pub fn history_scroll_dragging(&self)->bool{self.nav.scroll.borrow().drag.is_some()}
    #[cfg(test)] pub fn history_test_thumb(&self)->(i32,i32){self.nav.scroll.borrow().track_range().thumb(THUMB_MIN)}
    pub fn history_retry_rect(&self,m:&Model)->Option<[i32;4]>{let c=m.selected()?;if c.retry.is_none()||c.loading{return None}let g=self.geo.get();let top=HEAD+self.pinned_height(m)+self.chat_tabs_height(m)+self.reading_filter_height(m);Some(crate::composer_geometry::retry_rect(g.w,g.side,top))}
    pub fn history_header_available(&self,m:&Model)->bool{let Some(c)=m.selected()else{return false};let g=self.geo.get();g.w-g.side>=365&&(self.nav_seek_active()||self.nav_can_back()||self.nav_can_forward()||crate::navigation::unread_boundary(c).is_some_and(|(_,n)|n>0)||c.newer||self.scroll.get()>12||self.history_leave_position(m).is_some())}
    pub fn history_header_rect(&self)->[i32;4]{let m=self.model.borrow();[self.header_action_x(&m,75),18,34,38]}
    pub fn history_header_hit(&self,m:&Model,x:i32,y:i32)->bool{self.history_header_available(m)&&contains(self.history_header_rect(),x,y)}
    pub unsafe fn history_header_draw(&self,p:&Pen,m:&Model,t:&view::Theme){if !self.history_header_available(m){return}let [x,y,w,h]=self.history_header_rect();p.pill(x,y,w,h,10,t.field,t.base);p.text(x,y,w,h,if self.nav_seek_active(){"…"}else if self.nav_can_back(){"↶"}else if self.nav_can_forward(){"↷"}else{"↕"},BOLD,t.ink,DT_CENTER);}
}
