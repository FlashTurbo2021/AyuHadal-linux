//! Draw the same Telegram sprite atlas over native RichEdit glyph cells.
//! RichEdit owns the actual Unicode, selection, caret, IME and clipboard;
//! no object substitutions or change to the text/TDLib UTF-16 offsets.
use super::*;
thread_local!{static COMPOSING:Cell<bool>=const{Cell::new(false)};}
pub fn composing(on:bool){COMPOSING.with(|v|v.set(on));}
pub fn is_composing()->bool{COMPOSING.with(|v|v.get())}
unsafe fn position(hwnd:HWND,index:usize)->Option<POINT>{
    let mut p=POINT{x:i32::MIN,y:i32::MIN};
    SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_POSFROMCHAR,(&mut p as *mut POINT) as usize,index as isize);
    (p.x!=i32::MIN&&p.y!=i32::MIN).then_some(p)
}
pub unsafe fn draw(hwnd:HWND,dc:HDC,a:&App){
    if crate::visual_system::high_contrast()||dc.is_null()||!rich::is_rich_editor(hwnd)||a.locked.get()||COMPOSING.with(Cell::get){return}
    let snapshot=crate::editor_snapshot::read(hwnd);if snapshot.text.is_empty()||snapshot.bidi{return}
    let mut selected=(0u32,0u32);SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut selected.0 as *mut u32)as usize,(&mut selected.1 as *mut u32)as isize);
    let selection=(selected.0.min(selected.1)as usize,selected.0.max(selected.1)as usize);
    let mut clip:RECT=zeroed();SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETRECT,0,(&mut clip as *mut RECT)as isize);
    if clip.right<=clip.left||clip.bottom<=clip.top{return}
    let saved=SaveDC(dc);if saved==0{return}IntersectClipRect(dc,clip.left,clip.top,clip.right,clip.bottom);
    let font=SendMessageW(hwnd,WM_GETFONT,0,0)as HFONT;if !font.is_null(){SelectObject(dc,font);}
    let mut metrics:TEXTMETRICW=zeroed();GetTextMetricsW(dc,&mut metrics);
    let normal=metrics.tmHeight.max(a.geo.get().s(20)).max(12);let theme=view::theme();
    let first=SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE,0,0).max(0) as usize;
    let line_start=SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_LINEINDEX,first.saturating_sub(1),0).max(0)as usize;
    let end_line=first.saturating_add(((clip.bottom-clip.top)/normal.max(1)).max(1)as usize+4);
    let line_end=SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_LINEINDEX,end_line,0);let line_end=if line_end<0{snapshot.units}else{line_end as usize};
    let sprites=snapshot.sprites_in(line_start,line_end);
    let Some(&(sprite_start,_,_))=sprites.first()else{RestoreDC(dc,saved);return};
    let sprite_end=sprites.last().unwrap().1;
    let spoiler=if let Ok(ui)=a.ui.try_borrow(){let f=if ui.edit.is_some(){&ui.editing}else{&ui.format};f["entities"].as_array().into_iter().flatten().filter(|v|v["type"]["@type"]=="textEntityTypeSpoiler").map(|v|{let s=live::number(&v["offset"]).max(0)as usize;(s,s.saturating_add(live::number(&v["length"]).max(0)as usize))}).filter(|&(s,e)|s<sprite_end&&e>sprite_start).collect::<Vec<_>>()}else{vec![]};
    for &(start,end,asset) in sprites.iter(){
        // Leave native highlighting and IME feedback intact. On the next
        // ordinary paint the sprite returns; clipboard always retains Unicode.
        if selection.0!=selection.1&&start<selection.1&&end>selection.0{continue}
        let Some(p)=position(hwnd,start)else{continue};if p.y>=clip.bottom||p.y+normal<=clip.top||p.x<clip.left-2||p.x>=clip.right{continue}
        let q=position(hwnd,end);let width=match q{Some(q)if q.y==p.y&&q.x>p.x=>q.x-p.x,_=>continue};
        if width<5||width>normal*3{continue}
        let bg=if spoiler.iter().any(|&(s,e)|start<e&&end>s){0x555555}else{theme.base};
        let rect=RECT{left:p.x,top:p.y,right:(p.x+width).min(clip.right),bottom:(p.y+normal).min(clip.bottom)};
        let _=emoji_art::draw(dc,rect,asset,width.min(normal),Some(bg));
    }
    RestoreDC(dc,saved);
}
