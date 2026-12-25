//! A transient owner-drawn menu. It never takes keyboard focus from the editor.
use crate::gdi::*;
use std::{
    cell::Cell,
    mem::zeroed,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const PAD: i32 = 6;
const ROW: i32 = 36;
const BASE: u32 = 0x232323;
const EDGE: u32 = 0x464646;
const INK: u32 = 0xf2f2f2;
const NONE: usize = usize::MAX;
const QUICK_HINT:i32=28;

fn glyph(id: usize, label: &str) -> &'static str {
    match id {
        1 => "\u{e97a}",
        2 => "\u{e70f}",
        3 => "\u{e8c8}",
        4 => "\u{e71b}",
        5 => "\u{e74d}",
        15 => "\u{e8b7}",
        6 if label.starts_with("Снять") => "\u{e739}",
        6 => "\u{e73a}",
        7 => "\u{e792}",
        8 => "\u{e896}",
        9 => "\u{e711}",
        10 => "\u{e8c8}",
        11 => "\u{e8a7}",
        12 if label.starts_with("Откреп") => "\u{e77a}",
        12 => "\u{e718}",
        13 => "\u{e72a}",
        14 => "\u{e739}",
        201 => "\u{e73e}",
        202 => "\u{e74d}",
        203 => "\u{e8f2}",
        300 => "\u{e7b8}",
        301 => "\u{e7a7}",
        302 => "\u{e8b7}",
        303 => "\u{e70f}",
        304 => "\u{e8bd}",
        305 => "\u{e8a1}",
        1601 => "\u{e97a}", // reply with quote
        1610 => "\u{e72e}", // safe preview (no hidden content)
        4482 => "\u{e8c8}", // copy code
        4671 => "\u{e896}", // export
        8000 | 8100..=8199 => "\u{e710}",
        8200..=8299 => "\u{e738}",
        1000..=1999 => "\u{e8b7}",
        2000..=2999 => "\u{e73e}",
        _ => "",
    }
}

#[derive(Clone)]
enum Kind{Action, EditorAction{enabled:bool,checked:bool}, QuickStyle{glyph:&'static str,checked:bool}, MessageAction{icon:&'static str,danger:bool}, Reaction(String), Separator}
#[derive(Clone)]
struct MenuItem{id:usize,label:String,kind:Kind}
fn actions(items:&[(usize,String)],message:bool)->Vec<MenuItem>{items.iter().map(|(id,label)|MenuItem{id:*id,label:label.clone(),kind:if *id==0{Kind::Separator}else if message{Kind::MessageAction{icon:glyph(*id,label),danger:matches!(*id,5|4382)}}else{Kind::Action}}).collect()}
fn reactions(keys:&[String],label:impl Fn(&str)->String)->Vec<MenuItem>{keys.iter().take(6).enumerate().map(|(i,k)|MenuItem{id:100+i,label:label(k),kind:Kind::Reaction(k.clone())}).collect()}
struct Slot<'a> {
    kind:&'a Kind,
    ready:Cell<bool>,
    id: usize,
    label: &'a str,
    x: i32,
    y: i32,
    w: i32,
    line: bool,
    h: i32,
    text_h: i32,
}

struct Menu<'a> {
    app:Option<&'a crate::App>,
    scope:Option<(Option<String>,Option<i64>,serde_json::Value)>,
    opened:std::time::Instant,
    g: Geo,
    slots: Vec<Slot<'a>>,
    reactions: usize,
    overflow: i32,
    offset: Cell<i32>,
    hot: Cell<usize>,
    closed: Cell<bool>,
    access_choice:Cell<Option<usize>>,
    fonts: Fonts,
}

impl<'a> Menu<'a> {
    unsafe fn new(items: &'a [MenuItem], app:Option<&'a crate::App>,dpi: i32, width: i32, height: i32) -> Self {
        let mut fonts = Fonts::new(dpi);
        let dc = CreateCompatibleDC(null_mut());
        let previous=if dc.is_null(){null_mut()}else{SelectObject(dc,fonts.0[SUB])};
        let measure=|label:&str, limit:Option<i32>| -> (i32,i32) {
            if dc.is_null(){return (label.chars().count() as i32*9, 18)}
            let text:Vec<u16>=label.encode_utf16().collect();
            let mut r=RECT{left:0,top:0,right:limit.map_or(0,|n|scale(n,dpi)),bottom:0};
            DrawTextW(dc,text.as_ptr(),text.len() as i32,&mut r,DT_CALCRECT|DT_NOPREFIX|if limit.is_some(){DT_WORDBREAK|DT_EDITCONTROL}else{DT_SINGLELINE});
            let dip=|p:i32|(p*96+dpi-1)/dpi;
            (dip(r.right-r.left),dip(r.bottom-r.top))
        };
        let w=items.iter().filter(|i|matches!(i.kind,Kind::Action|Kind::MessageAction{..}|Kind::EditorAction{..}|Kind::QuickStyle{..}))
            .map(|i|measure(&i.label,None).0.saturating_add(65))
            .max().unwrap_or(264).max(264).min(width);
        let inner = w - PAD * 2;
        let mut slots = Vec::new();
        let mut y = PAD;
        for item in items.iter().filter(|i|matches!(i.kind,Kind::Reaction(_)|Kind::QuickStyle{..})) {
            slots.push(Slot {ready:Cell::new(!matches!(&item.kind,Kind::Reaction(k) if crate::social::custom_id(k).is_some())),kind:&item.kind,id:item.id,label:&item.label,x:0,y,w:0,line:false,h:ROW,text_h:ROW});
        }
        let reactions = slots.len();
        if reactions > 0 {
            if slots.iter().any(|slot|matches!(slot.kind,Kind::Reaction(_))){
            let face = CreateFontW(
                -scale(21, dpi),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                w!("Segoe UI Emoji"),
            );
            if !face.is_null() {
                DeleteObject(std::mem::replace(&mut fonts.0[TITLE], face));
            }
            }
            let step = (inner / reactions as i32).min(42);
            let start = (w - reactions as i32 * step) / 2;
            for (i, slot) in slots.iter_mut().enumerate() {
                slot.x = start + i as i32 * step;
                slot.w = step;
            }
            y += ROW;
        }
        if slots.first().is_some_and(|s|matches!(s.kind,Kind::QuickStyle{..})){y+=QUICK_HINT;}
        let mut line = reactions != 0;
        for item in items{
            match item.kind{Kind::Reaction(_)|Kind::QuickStyle{..}=>continue,Kind::Separator=>{line=!slots.is_empty();continue},_=>{}}
            if line{y+=9;}
            let left=if matches!(item.kind,Kind::MessageAction{icon,..} if !icon.is_empty())||matches!(item.kind,Kind::EditorAction{..}){49}else{16};
            let text_h=measure(&item.label,Some(w-left-16)).1.max(18);
            let h=ROW.max(text_h+12);
            slots.push(Slot{ready:Cell::new(!matches!(item.kind,Kind::EditorAction{enabled:false,..})),kind:&item.kind,id:item.id,label:&item.label,x:PAD,y,w:inner,line,h,text_h});
            y+=h;line=false;
        }
        if !dc.is_null(){SelectObject(dc,previous);DeleteDC(dc);}
        let full = y + PAD;
        let h = height.min(full);
        Self {
            app,
            scope:app.map(|a|(a.profile().map(|p|p.id),a.model.borrow().current_id(),a.current_topic_target())),
            opened:std::time::Instant::now(),
            g: Geo {
                w,
                h,
                side: 0,
                dpi,
                extra: 0,
                channel_width:0,
            },
            slots,
            reactions,
            overflow: full - h,
            fonts,
            offset: Cell::new(0),
            hot: Cell::new(NONE),
            closed: Cell::new(false),
            access_choice:Cell::new(None),
        }
    }

    fn scope_valid(&self)->bool{self.app.is_none_or(|a|!a.locked.get()&&self.scope.as_ref().is_some_and(|s|*s==(a.profile().map(|p|p.id),a.model.borrow().current_id(),a.current_topic_target())))}
    fn hit(&self, x: i32, y: i32) -> usize {
        if y < self.g.s(PAD) || y >= self.g.s(self.g.h - PAD) {
            return NONE;
        }
        self.slots
            .iter()
            .position(|s| {
                let r = self.g.rect(s.x, s.y - self.offset.get(), s.w, s.h);
                (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
            })
            .unwrap_or(NONE)
    }

    // Reactions behave as a single row for Up/Down. Left/Right moves across it.
    fn next(&self, key: u16) -> usize {
        let n = self.slots.len();
        let r = self.reactions;
        let i = self.hot.get();
        if n == 0 {
            return NONE;
        }
        match key {
            VK_HOME => 0,
            VK_END => n - 1,
            VK_RIGHT if r > 0 => {
                if i < r {
                    (i + 1) % r
                } else {
                    0
                }
            }
            VK_LEFT if r > 0 => {
                if i < r {
                    (i + r - 1) % r
                } else {
                    r - 1
                }
            }
            VK_DOWN if i < r => r % n,
            VK_DOWN | VK_TAB => {
                if i == NONE {
                    0
                } else {
                    (i + 1) % n
                }
            }
            VK_UP if i <= r || i == NONE => {
                if i == r && r > 0 {
                    0
                } else {
                    n - 1
                }
            }
            VK_UP => i - 1,
            _ => i,
        }
    }

    fn focus(&self, index: usize) {
        if let Some(slot) = self.slots.get(index) {
            let top = slot.y - PAD;
            let bottom = slot.y + slot.h + PAD - self.g.h;
            self.offset.set(self.offset.get().max(bottom).min(top).clamp(0,self.overflow));
            self.hot.set(index);
        }
    }

    unsafe fn draw(&self, dc: HDC, area: RECT) {
        let g = self.g;
        paint_buffered(dc, area, |dc| {
            let p = Pen {
                dc,
                g,
                fonts: &self.fonts,
                underlay: None,
            };
            p.fill(0, 0, g.w, g.h, EDGE);
            p.pill(1, 1, g.w - 2, g.h - 2, 11, BASE, EDGE);
            let saved = SaveDC(dc);
            IntersectClipRect(dc, 0, g.s(PAD), g.s(g.w), g.s(g.h - PAD));
            for (i, item) in self.slots.iter().enumerate() {
                let y = item.y - self.offset.get();
                if y + item.h <= PAD || y - 9 >= g.h - PAD {
                    continue;
                }
                if item.line {
                    p.fill(15, y - 5, g.w - 30, 1, 0x3c3c3c);
                }
                let active = self.hot.get() == i;
                if i < self.reactions {
                    if let Kind::QuickStyle{glyph,checked}=item.kind{
                        let d=item.w.min(ROW);
                        if active||*checked {
                            let color=if crate::visual_system::high_contrast(){if active{0x343434}else{0x393939}}else if active{0x666666}else{0x3e3e3e};p.pill(item.x+(item.w-d)/2,y+(ROW-d)/2,d,d,6,color,BASE);
                        }
                        p.text(item.x,y,item.w,ROW,glyph,BOLD,INK,DT_CENTER);
                        continue;
                    }
                    if active {
                        let d = item.w.min(ROW);
                        p.pill(
                            item.x + (item.w - d) / 2,
                            y + (ROW - d) / 2,
                            d,
                            d,
                            d / 2,
                            0x434343,
                            BASE,
                        );
                    }
                    if let Kind::Reaction(key)=item.kind {
                        let bg=if active {0x434343}else{BASE};
                        if let Some(app)=self.app{if self.scope_valid()&&app.popup_reaction_preview(&p,key,[item.x+5,y+3,item.w-10,ROW-6],bg){item.ready.set(true);continue;} }
                    }
                    if !crate::social::custom_id(match item.kind{Kind::Reaction(key)=>key,_=>""}).is_none(){item.ready.set(false);p.text(item.x,y,item.w,ROW,if self.opened.elapsed().as_secs()<30{"…"}else{"!"},TITLE,INK,DT_CENTER);continue;}
                    if !crate::rich_layout::draw_emoji(dc,g.rect(item.x,y-1,item.w,ROW),item.label,g.dpi,INK,if active {0x434343} else {BASE}){
                        p.text(
                            item.x,
                            y - 1,
                            item.w,
                            ROW,
                            item.label,
                            TITLE,
                            INK,
                            DT_CENTER,
                        );
                    }
                    continue;
                }
                let (glyph,danger)=match item.kind{Kind::MessageAction{icon,danger}=>(*icon,*danger),Kind::EditorAction{checked:true,..}=>("\u{e73e}",false),_=>( "",false)};
                if active && item.ready.get() {
                    p.pill(
                        item.x,
                        y,
                        item.w,
                        item.h,
                        8,
                        if danger { 0x482d2d } else { 0x393939 },
                        BASE,
                    );
                }
                let ink = if !item.ready.get(){0x888888}else if danger { 0xff9292 } else { INK };
                let icon = if danger || active { ink } else { 0xcacaca };
                p.text(
                    10,
                    y,
                    34,
                    item.h,
                    glyph,
                    TINY_ICON,
                    icon,
                    DT_CENTER,
                );
                let left=if glyph.is_empty()&&!matches!(item.kind,Kind::EditorAction{..}){16}else{49};
                let mut r=g.rect(left,y+(item.h-item.text_h)/2,g.w-left-16,item.text_h);
                let text:Vec<u16>=item.label.encode_utf16().collect();
                SelectObject(dc,self.fonts.0[SUB]);
                SetTextColor(dc,if !item.ready.get()&&crate::visual_system::high_contrast(){GetSysColor(COLOR_GRAYTEXT)}else{rgb(ink)});SetBkMode(dc,TRANSPARENT as i32);
                DrawTextW(dc,text.as_ptr(),text.len() as i32,&mut r,DT_WORDBREAK|DT_NOPREFIX|DT_EDITCONTROL);
            }
            if self.slots.first().is_some_and(|s|matches!(s.kind,Kind::QuickStyle{..})){
                let label=self.slots.get(self.hot.get()).filter(|s|matches!(s.kind,Kind::QuickStyle{..})).map(|s|s.label).unwrap_or("Быстрое форматирование");
                p.text(PAD+3,PAD+ROW-self.offset.get(),g.w-2*PAD-6,QUICK_HINT,label,SUB,0xcecece,DT_CENTER);
            }
            if self.overflow > 0 {
                let track = g.h - PAD * 2;
                let thumb = (track * track / (track + self.overflow)).max(12);
                let pos = self.offset.get() * (track - thumb) / self.overflow;
                p.fill(g.w - 5, PAD + pos, 2, thumb, 0x777777);
            }
            RestoreDC(dc, saved);
        });
    }

    unsafe fn track(&self, hwnd: HWND) -> usize {
        let mut msg: MSG = zeroed();
        let mut pressed = NONE;
        while !self.closed.get() && GetCapture() == hwnd && self.scope_valid() {
            if let Some(choice)=self.access_choice.take(){if self.scope_valid(){return choice}else{break}}
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => break,
                0 => {
                    PostQuitMessage(msg.wParam as i32);
                    break;
                }
                _ => {}
            }
            if let Some(choice)=self.access_choice.take(){if self.scope_valid(){return choice}else{break}}
            if self.closed.get() || GetCapture() != hwnd {
                DispatchMessageW(&msg);
                break;
            }
            match msg.message {
                WM_KEYDOWN => match msg.wParam as u16 {
                    VK_ESCAPE | VK_APPS => break,
                    VK_RETURN | VK_SPACE => {
                        if let Some(s) = self.slots.get(self.hot.get()).filter(|slot|slot.ready.get()&&self.scope_valid()) {
                            return s.id;
                        }
                    }
                    key => {
                        let next = self.next(if key==VK_TAB&&GetKeyState(VK_SHIFT as i32)<0{VK_UP}else{key});
                        if next != self.hot.get() {
                            self.focus(next);
                            crate::accessibility::popup_event(hwnd,0x8005,(next+1)as i32);
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                },
                WM_KEYUP | WM_CHAR | WM_CONTEXTMENU | WM_RBUTTONUP => {}
                WM_SYSKEYDOWN | WM_SYSCHAR | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => break,
                WM_MOUSEWHEEL => {
                    let delta = (msg.wParam >> 16) as i16 as i32;
                    let offset = (self.offset.get() - delta.signum() * ROW).clamp(0, self.overflow);
                    if self.offset.replace(offset) != offset {
                        self.hot.set(NONE);
                        pressed = NONE;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    let x = msg.lParam as i16 as i32;
                    let y = (msg.lParam >> 16) as i16 as i32;
                    let hit = if msg.hwnd == hwnd {
                        self.hit(x, y)
                    } else {
                        NONE
                    };
                    if self.hot.replace(hit) != hit {
                        InvalidateRect(hwnd, null(), 0);
                    }
                    if msg.message == WM_LBUTTONDOWN {
                        if hit == NONE {
                            break;
                        }
                        pressed = hit;
                    } else if msg.message == WM_LBUTTONUP && pressed != NONE {
                        return if hit == pressed && self.slots[hit].ready.get()&&self.scope_valid() {
                            self.slots[hit].id
                        } else {
                            0
                        };
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        0
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Menu;
    let Some(menu) = raw.as_ref() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_GETOBJECT=>crate::accessibility::popup_object(hwnd,wp,lp).unwrap_or_else(||DefWindowProcW(hwnd,msg,wp,lp)),
        WM_TIMER if wp==1=>{if !menu.scope_valid(){menu.closed.set(true);PostMessageW(hwnd,WM_NULL,0,0);}else{InvalidateRect(hwnd,null(),0);}0},
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            menu.draw(dc, ps.rcPaint);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ACTIVATEAPP if wp != 0 => DefWindowProcW(hwnd, msg, wp, lp),
        WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE | WM_DPICHANGED | WM_ACTIVATEAPP
        | WM_DESTROY => {
            // A sent (rather than queued) message may arrive inside GetMessage.
            if !menu.closed.replace(true) {
                PostMessageW(null_mut(), WM_NULL, 0, 0);
            }
            0
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn anchor(at: i32, size: i32, lo: i32, hi: i32, gap: i32) -> i32 {
    let after = at + gap;
    let before = at - gap - size;
    let origin = if after + size <= hi || (before < lo && hi - at >= at - lo) {
        after
    } else {
        before
    };
    origin.max(lo).min(hi - size)
}

/// Coordinates are client pixels of the owner. Release all RefCell borrows first:
/// while tracking the menu the owner continues to receive paint and worker messages.
pub unsafe fn show(owner: HWND, items: &[(usize, String)], x: i32, y: i32) -> usize { show_impl(owner,&actions(items,false),None,x,y) }
/// Native menu rows reserve aligned checkmarks, have actual disabled state,
/// and use the exact same keyboard/hit geometry and MSAA provider as message menus.
pub(crate) struct EditorRow{pub id:usize,pub label:String,pub enabled:bool,pub checked:bool}
pub(crate) unsafe fn editor(app:&crate::App,rows:&[EditorRow],quick:&[(usize,&'static str,String,bool)],x:i32,y:i32)->usize{
    let mut items=quick.iter().map(|(id,glyph,label,checked)|MenuItem{id:*id,label:label.clone(),kind:Kind::QuickStyle{glyph,checked:*checked}}).collect::<Vec<_>>();
    items.extend(rows.iter().map(|r|MenuItem{id:r.id,label:r.label.clone(),kind:if r.id==0{Kind::Separator}else{Kind::EditorAction{enabled:r.enabled,checked:r.checked}}}));
    show_impl(app.hwnd,&items,Some(app),x,y)
}
/// A caller explicitly identifies destructive actions in its own namespace.
pub unsafe fn show_danger(owner:HWND,items:&[(usize,String)],danger:&[usize],x:i32,y:i32)->usize{
    let mut rows=actions(items,false);for item in &mut rows{if !matches!(item.kind,Kind::Separator)&&danger.contains(&item.id){item.kind=Kind::MessageAction{icon:"\u{e74d}",danger:true};}}show_impl(owner,&rows,None,x,y)
}

pub unsafe fn message(app:&crate::App,items:&[(usize,String)],keys:&[String],x:i32,y:i32)->usize{let mut rows=reactions(keys,|key|app.reaction_label(key));rows.extend(actions(items,true));show_impl(app.hwnd,&rows,Some(app),x,y)}
unsafe fn show_impl(owner: HWND, items:&[MenuItem], app:Option<&crate::App>,x: i32, y: i32) -> usize {
    #[cfg(test)]
    if let Some(choice) = TEST_CHOICE.take() {
        assert!(choice == 0 || items.iter().any(|i| i.id == choice&&!matches!(i.kind,Kind::EditorAction{enabled:false,..})));
        TEST_MENU.with(|m| *m.borrow_mut() = items.to_vec());
        return choice;
    }
    #[cfg(test)]
    if crate::check::headless_popup_guard(){panic!("Unexpected unconfigured native popup in hidden scenario; choice IDs {:?}",items.iter().map(|i|i.id).collect::<Vec<_>>());}
    let mut point = POINT { x, y };
    if !items.iter().any(|i|!matches!(i.kind,Kind::Separator))
        || IsWindow(owner) == 0
        || ClientToScreen(owner, &mut point) == 0
    {
        return 0;
    }
    let mut monitor: MONITORINFO = zeroed();
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) == 0
    {
        return 0;
    }
    let work = monitor.rcWork;
    let class = w!("Hadal.MessagePopup");
    let instance = GetModuleHandleW(null());
    let arrow = LoadCursorW(null_mut(), IDC_ARROW);
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        hCursor: arrow,
        lpszClassName: class,
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return 0;
    }
    // Get the DPI of the monitor under the pointer even if the owner spans two displays.
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        class,
        w!("Действия с сообщением"),
        WS_POPUP,
        point.x,
        point.y,
        1,
        1,
        owner,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return 0;
    }
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let margin = scale(5, dpi);
    let max_w = (work.right - work.left - margin * 2) * 96 / dpi;
    let max_h = (work.bottom - work.top - margin * 2) * 96 / dpi;
    if max_w < 128 || max_h < ROW + 2 * PAD {
        DestroyWindow(hwnd);
        return 0;
    }
    let menu = Menu::new(items,app,dpi,max_w,max_h);
    let g = menu.g;
    let (width, height) = (g.s(g.w), g.s(g.h));
    let x = anchor(
        point.x,
        width,
        work.left + margin,
        work.right - margin,
        g.s(3),
    );
    let y = anchor(
        point.y,
        height,
        work.top + margin,
        work.bottom - margin,
        g.s(3),
    );
    let d = g.s(24);
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, d, d);
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&menu as *const Menu) as isize);
    let result = if SetWindowPos(
        hwnd,
        HWND_TOP,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
    ) != 0
        && !menu.closed.get()
    {
        UpdateWindow(hwnd);
        SetCapture(hwnd);
        SetCursor(arrow);
        crate::accessibility::popup_event(hwnd,0x0006,0);
        if app.is_some(){SetTimer(hwnd,1,120,None);}
        let choice=menu.track(hwnd);
        KillTimer(hwnd,1);
        crate::accessibility::popup_event(hwnd,0x0007,0);
        choice
    } else {
        0
    };
    menu.closed.set(true);
    if GetCapture() == hwnd {
        ReleaseCapture();
    }
    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == (&menu as *const Menu) as isize {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        DestroyWindow(hwnd);
    }
    if IsWindow(owner) != 0 {
        result
    } else {
        0
    }
}

#[cfg(test)]
thread_local! {
    static TEST_CHOICE:Cell<Option<usize>>=const{Cell::new(None)};
    static TEST_MENU:std::cell::RefCell<Vec<MenuItem>>=const{std::cell::RefCell::new(Vec::new())};
}
#[cfg(test)]
pub fn choose_for_test(id: usize) {
    TEST_CHOICE.set(Some(id));
}
#[cfg(test)]
pub unsafe fn draw_for_test(dc: HDC, dpi: i32, x: i32, y: i32) {
    TEST_MENU.with(|list| {
        let items = list.borrow();
        let menu = Menu::new(&items,None,dpi,340,520);
        assert!(menu.slots.iter().any(|s| s.id == 7));
        menu.focus(menu.reactions);
        let g = menu.g;
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, g.s(x), g.s(y), null_mut());
        let clip = CreateRoundRectRgn(
            g.s(x),
            g.s(y),
            g.s(x + g.w) + 1,
            g.s(y + g.h) + 1,
            g.s(24),
            g.s(24),
        );
        ExtSelectClipRgn(dc, clip, RGN_AND);
        DeleteObject(clip);
        menu.draw(dc, g.rect(0, 0, g.w, g.h));
        RestoreDC(dc, saved);
        GdiFlush();
    });
}

pub(crate) unsafe fn accessible_geo(hwnd:HWND)->Option<Geo>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get(){None}else{Some(menu.g)}
}
pub(crate) unsafe fn accessible_nodes(hwnd:HWND)->Option<Vec<crate::accessibility::Node>>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get(){return None}
    Some(menu.slots.iter().enumerate().map(|(i,s)|crate::accessibility::Node::new(format!("slot:{i}"),&match s.kind{Kind::Reaction(key) if crate::social::custom_id(key).is_some()=>format!("Пользовательская реакция · {key}{}",if s.ready.get(){""}else{" · предпросмотр недоступен"}),Kind::EditorAction{enabled:false,..}=>format!("{} · недоступно",s.label),_=>s.label.into()},
        [s.x,s.y-menu.offset.get(),s.w,s.h],0x0c,matches!(s.kind,Kind::EditorAction{checked:true,..}|Kind::QuickStyle{checked:true,..}),crate::accessibility::Action::Popup(i))).collect())
}
pub(crate) unsafe fn accessible_focus_key(hwnd:HWND)->Option<String>{
    let menu=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()?;
    if menu.closed.get()||menu.hot.get()==NONE{None}else{Some(format!("slot:{}",menu.hot.get()))}
}
pub(crate) unsafe fn accessible_focus(hwnd:HWND,i:usize)->bool{
    let Some(menu)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()else{return false};
    if menu.closed.get()||i>=menu.slots.len(){return false}
    menu.focus(i);crate::accessibility::popup_event(hwnd,0x8005,(i+1)as i32);InvalidateRect(hwnd,null(),0);true
}
pub(crate) unsafe fn accessible_ready(hwnd:HWND,i:usize)->bool{
    (GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref().is_some_and(|menu|!menu.closed.get()&&menu.slots.get(i).is_some_and(|s|s.ready.get()))
}
pub(crate) unsafe fn accessible_action(hwnd:HWND,i:usize)->bool{
    let Some(menu)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Menu).as_ref()else{return false};
    if menu.closed.get()||GetCapture()!=hwnd{return false}
    let Some(slot)=menu.slots.get(i).filter(|s|s.ready.get()&&menu.scope_valid())else{return false};
    menu.access_choice.set(Some(slot.id));PostMessageW(hwnd,WM_NULL,0,0)!=0
}
#[test]fn ordinary_menu_ids_never_become_reactions(){
    unsafe{
        let items=(100..112).map(|i|(i,format!("item {i}"))).collect::<Vec<_>>();
        let items=actions(&items,false);let menu=Menu::new(&items,None,96,264,600);
        assert_eq!(menu.reactions,0);assert_eq!(menu.slots.len(),12);
        assert_eq!(menu.slots.iter().map(|s|s.id).collect::<Vec<_>>(),(100..112).collect::<Vec<_>>());
        assert!(menu.slots.iter().all(|s|matches!(s.kind,Kind::Action)));
    }
}

#[test]fn explicit_reactions_have_separate_semantics(){unsafe{
    let keys=["👍","🔥","❤️","🤔","😄","👎"].map(str::to_owned);
    let mut items=reactions(&keys,str::to_owned);items.extend(actions(&[(15,"Выделить фрагмент".into()),(5,"Удалить".into())],true));
    let m=Menu::new(&items,None,96,264,600);assert_eq!(m.reactions,6);assert_eq!(m.slots.len(),8);
    assert!(matches!(m.slots[6].kind,Kind::MessageAction{danger:false,..}));assert!(matches!(m.slots[7].kind,Kind::MessageAction{danger:true,..}));
}}

#[test]fn long_action_labels_fit_shared_hit_geometry(){unsafe{
    let label="Копировать безопасное представление сообщения без скрытых данных";
    let items=actions(&[(3,label.into()),(5,"Удалить".into())],true);
    for dpi in [96,120,144]{
        let wide=Menu::new(&items,None,dpi,1000,600);
        assert!(wide.g.w>264);
        let narrow=Menu::new(&items,None,dpi,170,600);
        assert_eq!(narrow.g.w,170);
        let first=&narrow.slots[0];
        let second=&narrow.slots[1];
        assert!(first.h>ROW);
        assert_eq!(second.y,first.y+first.h);
        assert_eq!(narrow.hit(narrow.g.s(20),narrow.g.s(first.y+first.h-2)),0);
        assert_eq!(narrow.hit(narrow.g.s(20),narrow.g.s(second.y+2)),1);
        assert_eq!(first.label,label);
    }
}}

#[test]fn quick_styles_are_compact_and_disabled_actions_cannot_invoke(){unsafe{
    let mut rows=vec![MenuItem{id:1,label:"Жирный · Ctrl+B".into(),kind:Kind::QuickStyle{glyph:"B",checked:true}},
        MenuItem{id:2,label:"Курсив · Ctrl+I".into(),kind:Kind::QuickStyle{glyph:"I",checked:false}},
        MenuItem{id:20,label:"Отменить".into(),kind:Kind::EditorAction{enabled:false,checked:false}},
        MenuItem{id:21,label:"Копировать".into(),kind:Kind::EditorAction{enabled:true,checked:false}}];
    for dpi in [96,120,144]{let m=Menu::new(&rows,None,dpi,340,500);
        assert_eq!(m.reactions,2);assert_eq!(m.slots[0].y,m.slots[1].y);assert_ne!(m.slots[0].x,m.slots[1].x);
        assert!(m.slots[2].y>=m.slots[0].y+ROW+QUICK_HINT);assert!(!m.slots[2].ready.get());assert!(m.slots[3].ready.get());
        m.focus(0);assert_eq!(m.next(VK_RIGHT),1);assert_eq!(m.next(VK_DOWN),2);
    }
    rows.clear();
}}
