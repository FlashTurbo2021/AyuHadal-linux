//! Shared logical geometry for the native folder rail, search and chat rows.
use crate::{gdi::Geo,model::Model};
pub const RAIL:i32=72;
pub const SEARCH_Y:i32=10;
pub const SEARCH_H:i32=40;
pub const FILTER_Y:i32=53;
pub const FILTER_H:i32=28;
pub const ARCHIVE_Y:i32=84;
pub const ARCHIVE_H:i32=58;
const FIRST:i32=56;
const STEP:i32=59;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum RailAction{Settings,Folder(i32),More,Account,Update}
#[derive(Clone,Debug)]
pub struct RailItem{pub action:RailAction,pub title:String,pub rect:[i32;4],pub selected:bool}
pub fn account(g:Geo)->[i32;4]{[6,g.h-80,RAIL-12,74]}
pub fn update(g:Geo)->[i32;4]{[6,g.h-122,RAIL-12,36]}
pub fn settings()->[i32;4]{[6,5,RAIL-12,46]}
pub fn search_clear(g:Geo)->[i32;4]{[g.side-55,SEARCH_Y,45,SEARCH_H]}
pub fn filter_all()->[i32;4]{[RAIL+10,FILTER_Y,48,FILTER_H]}
pub fn filter_unread(g:Geo)->[i32;4]{[RAIL+62,FILTER_Y,(g.side-RAIL-72).max(1),FILTER_H]}
pub fn archive(g:Geo)->[i32;4]{[RAIL+6,ARCHIVE_Y,g.side-RAIL-12,ARCHIVE_H]}
pub fn topic_back()->[i32;4]{[RAIL+8,FILTER_Y,44,40]}
pub fn topic_refresh(g:Geo)->[i32;4]{[g.side-50,FILTER_Y,42,40]}
pub fn chat_rect(g:Geo,y:i32,height:i32)->[i32;4]{[RAIL,y,g.side-RAIL,height]}
pub fn items(g:Geo,m:&Model,has_update:bool)->Vec<RailItem>{
    let mut out=vec![RailItem{action:RailAction::Settings,title:"Настройки".into(),rect:settings(),selected:false}];
    if !m.ready&&!m.demo{if has_update{out.push(RailItem{action:RailAction::Update,title:"Обновить".into(),rect:update(g),selected:false});}return out}
    let mut choices=if m.ready&&!m.bot&&!m.demo{m.folders.choices()}else{vec![(0,"Все чаты".into())]};
    choices.retain(|(id,_)|*id>=0);
    let account_top=if has_update{update(g)[1]}else{account(g)[1]};
    let capacity=((account_top-FIRST-8)/STEP).max(1)as usize;
    let has_more=m.ready&&!m.bot&&!m.demo;
    let slots=capacity.saturating_sub(usize::from(has_more)).max(1);
    if choices.len()>slots{
        let selected=choices.iter().position(|(id,_)|*id==m.folders.active);
        if let Some(i)=selected.filter(|i|*i>=slots){choices.swap(slots-1,i);}
        choices.truncate(slots);
    }
    for (i,(id,name)) in choices.into_iter().enumerate(){out.push(RailItem{action:RailAction::Folder(id),title:if m.stream&&id!=0{"Папка".into()}else{name},rect:[4,FIRST+i as i32*STEP,RAIL-8,STEP-3],selected:m.folders.active==id});}
    if has_more{let n=out.len()-1;let r=[4,FIRST+n as i32*STEP,RAIL-8,STEP-3];if r[1]+r[3]<=account_top{out.push(RailItem{action:RailAction::More,title:"Папки".into(),rect:r,selected:false});}}
    if has_update{out.push(RailItem{action:RailAction::Update,title:"Обновить".into(),rect:update(g),selected:false});}
    if m.ready&&!m.demo{out.push(RailItem{action:RailAction::Account,title:if m.stream{"Стрим".into()}else if m.profile.is_empty(){"Аккаунт".into()}else{m.profile.clone()},rect:account(g),selected:false});}
    out
}
pub fn hit(g:Geo,m:&Model,update_available:bool,x:i32,y:i32)->Option<RailAction>{
    if x>=RAIL{return None}
    items(g,m,update_available).into_iter().find(|i|crate::composer_geometry::contains(i.rect,x,y)).map(|i|i.action)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn rail_rects_are_disjoint_at_small_and_wide(){
        for (w,h) in [(710,465),(1100,725),(1920,1080)]{let g=Geo::from_pixels(w,h,96);let mut m=Model::new();m.ready=true;m.demo=false;m.folders.update(&serde_json::json!({"chat_folders":(1..=24).map(|id|serde_json::json!({"id":id,"name":{"text":{"text":format!("Папка {id}")}}})).collect::<Vec<_>>()}));m.folders.active=24;
            for has_update in [true,false]{let r=items(g,&m,has_update);assert!(r.iter().any(|i|i.action==RailAction::Folder(24)&&i.selected));assert!(r.iter().any(|i|i.action==RailAction::Account));assert!(r.iter().any(|i|i.action==RailAction::More));for (i,a) in r.iter().enumerate(){let [x,y,w,h]=a.rect;assert!(x>=0&&y>=0&&x+w<=RAIL&&y+h<=g.h);for b in r.iter().skip(i+1){assert!(y+h<=b.rect[1]||b.rect[1]+b.rect[3]<=y);}assert_eq!(hit(g,&m,has_update,x+w/2,y+h/2),Some(a.action));}}
        }
    }
}
