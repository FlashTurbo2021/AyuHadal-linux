//! Native history scrollbar and explicit navigation chrome. It uses the same
//! loaded visual range/anchor metrics produced by history painting; no fake
//! global message count and no browser UI.
use super::*;
use crate::nav_data::{AnchorRow,Range};
const TRACK_W:i32=12;
const THUMB_MIN:i32=26;
const JUMP_W:i32=46;
#[derive(Clone,Copy,Debug,Default)]struct Scope{idx:usize,topic:i32,w:i32,h:i32}
#[derive(Default)]pub struct State{scope:Option<Scope>,range:Range,anchors:Vec<AnchorRow>,origin:i32,track:[i32;4],jump:Option<[i32;4]>,drag:Option<i32>,hover:bool}
fn contains([x,y,w,h]:[i32;4],px:i32,py:i32)->bool{w>0&&h>0&&(x..x+w).contains(&px)&&(y..y+h).contains(&py)}
impl State{
    pub fn publish(&mut self,m:&Model,g:Geo,range:Range,origin:i32,anchors:Vec<AnchorRow>){let topic=m.selected().map_or(0,|c|c.forum.active);let next=Scope{idx:m.active,topic,w:g.w,h:g.h};if self.scope.is_none_or(|v|v.idx!=next.idx||v.topic!=next.topic){self.drag=None;}self.scope=Some(next);self.range=range;self.origin=origin;self.anchors=anchors;self.track=[g.w-17,range.top+6,TRACK_W,(range.height()-12).max(0)];self.jump=range.show_latest().then_some([g.w-70,range.bottom-53,JUMP_W,40]).filter(|r|r[1]>=range.top+4&&r[0]>g.side+10);}
    fn valid(&self,m:&Model,g:Geo)->bool{self.scope.is_some_and(|s|s.idx==m.active&&s.topic==m.selected().map_or(0,|c|c.forum.active)&&s.w==g.w&&s.h==g.h)}
    fn track_range(&self)->Range{Range::new(self.track[1],self.track[1]+self.track[3],self.range.max,self.range.offset,self.range.older,self.range.newer)}
    pub fn clear(&mut self){*self=Self::default();}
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
    pub unsafe fn history_scroll_draw(&self,p:&Pen,t:&view::Theme){let s=self.nav.scroll.borrow();let [x,y,w,h]=s.track;if h>0&&(s.range.max>0||s.range.older||s.range.newer){let track=s.track_range();let(min,th)=track.thumb(THUMB_MIN);let track_color=if s.hover||s.drag.is_some(){t.field}else{crate::spoiler_data::mix(t.wall,t.field,160)};p.pill(x+3,y,w-5,h,4,track_color,t.wall);let thumb=if s.drag.is_some(){t.accent}else if s.hover{t.secondary}else{crate::spoiler_data::mix(t.wall,t.secondary,135)};if th>0{p.pill(x+2,min,w-3,th,4,thumb,track_color);}if s.range.older{p.fill(x+1,y-3,w-1,2,t.secondary);}if s.range.newer{p.fill(x+1,y+h+1,w-1,2,t.secondary);}}
        if let Some([x,y,w,h])=s.jump{p.pill(x,y,w,h,19,t.field,t.wall);p.text(x,y,w,h-6,"↓",NAME,t.ink,DT_CENTER);if s.range.newer{p.fill(x+w/2-2,y+h-8,4,3,t.accent);} }
    }
    unsafe fn scroll_redraw(&self){let g=self.geo.get();InvalidateRect(self.hwnd,&g.rect(g.side,HEAD,g.w-g.side,(g.h-HEAD-BOTTOM-g.extra).max(1)),0);}
    pub unsafe fn history_scroll_to(&self,offset:i32,edge:bool){let g=self.geo.get();let m=self.model.borrow();let valid=self.nav.scroll.borrow().valid(&m,g);drop(m);let mut s=self.nav.scroll.borrow_mut();let max=if valid{s.range.max}else{2_000_000};let old=self.scroll.get();let next=offset.clamp(0,max);self.scroll.set(next);if valid{s.range.offset=next;}let (older,newer)=(s.range.older,s.range.newer);drop(s);if next!=old{self.scroll_redraw();}
        if valid&&edge&&((next==max&&offset>=old&&older)||(next==0&&offset<=old&&newer)){self.load_history_edge(next==0&&offset<=old&&newer);}else if next>old{self.load_older();}else if next<old{self.load_newer();}
        if next==0&&!newer&&offset<=old{self.nav.suppress_read.set(false);self.viewed();}
    }
    pub unsafe fn history_scroll_delta(&self,delta:i32){if self.model.borrow().selected().is_none(){return}let old=self.scroll.get();self.history_scroll_to(old.saturating_add(delta),true);}
    pub unsafe fn history_page_step(&self,up:bool){let d=self.nav.scroll.borrow().range.page();self.history_scroll_delta(if up{d}else{-d});}
    pub unsafe fn history_scroll_press(&self,x:i32,y:i32)->bool{
        if !self.history_scroll_ready(){return false}let m=self.model.borrow();if self.history_header_hit(&m,x,y){drop(m);self.history_jump_menu();return true}let g=self.geo.get();let mut s=self.nav.scroll.borrow_mut();if !s.valid(&m,g){return false}
        if s.jump.is_some_and(|r|contains(r,x,y)){drop(s);drop(m);self.history_latest(true);return true}
        if !contains(s.track,x,y)||!(s.range.max>0||s.range.older||s.range.newer){return false}
        let range=s.track_range();let (top,h)=range.thumb(THUMB_MIN);if (top..top+h).contains(&y)&&range.max>0{s.drag=Some(y-top);drop(s);drop(m);SetCapture(self.hwnd);self.scroll_redraw();return true}
        let offset=if range.max==0&&y<(range.top+range.bottom)/2{range.offset.saturating_add(1)}else if range.max==0{range.offset.saturating_sub(1)}else{range.track(y,THUMB_MIN)};drop(s);drop(m);self.history_scroll_to(offset,true);true
    }
    pub unsafe fn history_scroll_move(&self,x:i32,y:i32)->bool{let mut s=self.nav.scroll.borrow_mut();if let Some(grab)=s.drag{let range=s.track_range();let offset=range.drag(y,grab.min(range.thumb(THUMB_MIN).1.saturating_sub(1)),THUMB_MIN);let offset=if y<=range.top{range.max.saturating_add(1)}else if y>=range.bottom{ -1}else{offset};drop(s);self.history_scroll_to(offset,true);return true}let hot=contains(s.track,x,y);if s.hover!=hot{s.hover=hot;drop(s);self.scroll_redraw();}false}
    pub unsafe fn history_scroll_release(&self)->bool{let drag=self.nav.scroll.borrow_mut().drag.take().is_some();if drag{if GetCapture()==self.hwnd{ReleaseCapture();}self.scroll_redraw();}drag}
    #[cfg(test)] pub fn history_scroll_dragging(&self)->bool{self.nav.scroll.borrow().drag.is_some()}
    #[cfg(test)] pub fn history_test_thumb(&self)->(i32,i32){self.nav.scroll.borrow().track_range().thumb(THUMB_MIN)}
    pub fn history_header_available(&self,m:&Model)->bool{let Some(c)=m.selected()else{return false};let g=self.geo.get();g.w-g.side>=365&&(self.nav_seek_active()||crate::navigation::unread_boundary(c).is_some_and(|(_,n)|n>0)||c.newer||self.scroll.get()>12||self.history_leave_position(m).is_some())}
    pub fn history_header_rect(&self)->[i32;4]{let g=self.geo.get();[g.w-193,18,34,38]}
    pub fn history_header_hit(&self,m:&Model,x:i32,y:i32)->bool{self.history_header_available(m)&&contains(self.history_header_rect(),x,y)}
    pub unsafe fn history_header_draw(&self,p:&Pen,m:&Model,t:&view::Theme){if !self.history_header_available(m){return}let [x,y,w,h]=self.history_header_rect();p.pill(x,y,w,h,10,t.field,t.base);p.text(x,y,w,h,if self.nav_seek_active(){"…"}else{"↕"},BOLD,t.ink,DT_CENTER);}
}
