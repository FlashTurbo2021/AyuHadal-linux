//! Native, synchronous dialogs. Release any RefCell borrows before entering the modal loop.
use std::{cell::Cell, mem::zeroed, ptr::null};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*,
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus},
            WindowsAndMessaging::*,
        },
    },
};

const FIELD: i32 = 101;
const LABEL: i32 = 102;
const ARCHIVE_IMAGE:i32=103;
const CONFIRM_BODY:i32=104;
const BG: u32 = 0x191919;
const SURFACE: u32 = 0x292929;
const STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME as u32;

pub fn prompt(parent: HWND, title: &str, hint: &str, secret: bool, max: usize) -> Option<String> {
    run(parent, title, hint, "Продолжить", Some((secret, max)))
}

/// Informational windows share the native, themed modal layout; short
/// text is selectable in a real read-only EDIT when it needs scrolling.
pub fn notice(parent:HWND,title:&str,text:&str){
    let _=run_inner_options(parent,title,text,"Закрыть",None,false,None,None,Intent::Information,None);
}

pub fn confirm(parent: HWND, title: &str, description: &str, approve: &str) -> bool {
    run(parent, title, description, approve, None).is_some()
}
pub fn confirm_danger(parent:HWND,title:&str,description:&str,approve:&str)->bool{
    run_inner_options(parent,title,description,approve,None,false,None,None,Intent::Danger,None).is_some()
}
pub fn guarded_confirm_danger(parent:HWND,title:&str,text:&str,approve:&str,guard:&dyn Fn()->bool)->bool{
    run_inner_options(parent,title,text,approve,None,false,Some((&serde_json::Value::Null,guard,None,None)),None,Intent::Danger,None).is_some()
}

pub fn select_text(parent:HWND,title:&str,text:&str,approve:&str)->Option<(u32,u32)>{
    run_inner(parent,title,text,approve,None,true)?.1
}

/// Native read-only rich preview used by the local edit-history UI. The
/// guard closes the window if the account/chat's authorization is revoked.
pub fn rich_preview(parent:HWND,title:&str,text:&str,fmt:&serde_json::Value,preview:Option<&str>,fallback:Option<&str>,guard:&dyn Fn()->bool){let _=run_inner_opts(parent,title,text,"Закрыть",None,false,Some((fmt,guard,preview,fallback)));}

pub fn chart_preview(parent:HWND,title:&str,text:&str,chart:&crate::stats_chart::Chart,more:bool,guard:&dyn Fn()->bool)->bool{
    run_inner_options(parent,title,text,if more{"Следующие значения"}else{"Закрыть"},None,false,Some((&serde_json::Value::Null,guard,None,None)),None,Intent::Ordinary,Some(chart)).is_some()
}
pub fn guarded_multiline(parent: HWND,title:&str,hint:&str,initial:&str,max:usize,guard:&dyn Fn()->bool)->Option<String>{
    run_inner_options(parent,title,hint,"Сохранить",Some((false,max)),false,Some((&serde_json::Value::Null,guard,None,None)),Some(initial),Intent::Ordinary,None).map(|p|p.0)
}
pub fn guarded_confirm(parent:HWND,title:&str,text:&str,button:&str,guard:&dyn Fn()->bool)->bool{
    run_inner_opts(parent,title,text,button,None,false,Some((&serde_json::Value::Null,guard,None,None))).is_some()
}
#[derive(Clone,Copy,PartialEq,Eq)]enum Intent{Ordinary,Danger,Information}
struct Dialog<'a> {
    intent:Intent,
    title: &'a str,
    text: &'a str,
    approve: &'a str,
    input: Option<(bool, usize)>,
    initial:Option<&'a str>,
    output: Cell<Option<String>>,
    capture:bool,
    rich:Option<(&'a serde_json::Value,&'a dyn Fn()->bool,Option<&'a str>,Option<&'a str>)>,
    archive_picture:std::cell::RefCell<crate::pictures::Cache>,
    archive_source:Option<std::sync::Arc<str>>,
    chart:Option<&'a crate::stats_chart::Chart>,
    archive_fallback:Option<std::sync::Arc<str>>,
    selection:Cell<Option<(u32,u32)>>,
    font: Cell<HFONT>,
    bg: Cell<HBRUSH>,
    field: Cell<HBRUSH>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn run(
    parent: HWND,
    title: &str,
    text: &str,
    approve: &str,
    input: Option<(bool, usize)>,
) -> Option<String> {
    run_inner(parent,title,text,approve,input,false).map(|p|p.0)
}
fn run_inner(parent:HWND,title:&str,text:&str,approve:&str,input:Option<(bool,usize)>,capture:bool)->Option<(String,Option<(u32,u32)>)>{run_inner_opts(parent,title,text,approve,input,capture,None)}
fn run_inner_opts(parent:HWND,title:&str,text:&str,approve:&str,input:Option<(bool,usize)>,capture:bool,rich:Option<(&serde_json::Value,&dyn Fn()->bool,Option<&str>,Option<&str>)>)->Option<(String,Option<(u32,u32)>)>{
    run_inner_options(parent,title,text,approve,input,capture,rich,None,Intent::Ordinary,None)
}
fn run_inner_options(parent:HWND,title:&str,text:&str,approve:&str,input:Option<(bool,usize)>,capture:bool,rich:Option<(&serde_json::Value,&dyn Fn()->bool,Option<&str>,Option<&str>)>,initial:Option<&str>,intent:Intent,chart:Option<&crate::stats_chart::Chart>)->Option<(String,Option<(u32,u32)>)>{
    #[cfg(test)] if crate::check::headless_popup_guard(){panic!("Unexpected modal in hidden scenario: {title}");}
    unsafe {
        let dialog = Dialog {
            intent,title,
            text,
            approve,
            input,initial,
            output: Cell::new(None),
            capture,rich,chart,archive_picture:Default::default(),archive_source:rich.and_then(|(_,_,preview,_)|preview).map(std::sync::Arc::from),archive_fallback:rich.and_then(|(_,_,_,fallback)|fallback).map(std::sync::Arc::from),
            selection:Cell::new(None),
            font: Cell::default(),
            bg: Cell::new(CreateSolidBrush(crate::gdi::rgb(BG))),
            field: Cell::new(CreateSolidBrush(crate::gdi::rgb(SURFACE))),
        };
        // DWORD-aligned DLGTEMPLATE with zero controls, menu, class and caption.
        // USER32 manages focus, keyboard navigation and reposts WM_QUIT.
        let template = [STYLE, 0, 0, 0, 0, 0];
        let enabled = !parent.is_null() && IsWindowEnabled(parent) != 0;
        let result = DialogBoxIndirectParamW(
            GetModuleHandleW(null()),
            template.as_ptr().cast(),
            parent,
            Some(procedure),
            (&dialog as *const Dialog) as isize,
        );
        // WM_QUIT can interrupt the loop without EndDialog re-enabling the owner.
        if enabled && IsWindow(parent) != 0 && IsWindowEnabled(parent) == 0 {
            EnableWindow(parent, 1);
        }
        DeleteObject(dialog.bg.get());
        DeleteObject(dialog.field.get());
        DeleteObject(dialog.font.get());
        if result == IDOK as isize {
            dialog.output.take().map(|text|(text,dialog.selection.take()))
        } else {
            None
        }
    }
}

fn compact_confirm_body(measured:i32,measured_width:i32,inner:i32,max_body:i32,available:i32,overhead:i32)->Option<i32>{
    (measured<=max_body&&measured+overhead<=available&&measured_width<=inner).then_some(measured)
}

impl Dialog<'_> {
    fn confirmation(&self)->bool{self.chart.is_none()&&self.input.is_none()&&!self.capture&&(self.approve!="Закрыть"||self.intent==Intent::Information)&&self.archive_source.is_none()&&self.archive_fallback.is_none()}

    unsafe fn theme(&self,hwnd:HWND,replace:bool){
        let hc=crate::visual_system::high_contrast();let dark=crate::visual_system::wallpaper_allowed();
        let set=|attr:i32,value:u32|{DwmSetWindowAttribute(hwnd,attr as u32,(&value as *const u32).cast(),4);};
        set(DWMWA_USE_IMMERSIVE_DARK_MODE,dark as u32);set(DWMWA_CAPTION_COLOR,if hc{0xffffffff}else{crate::gdi::rgb(BG)});set(DWMWA_TEXT_COLOR,if hc{0xffffffff}else{crate::gdi::rgb(0xececec)});
        if replace{let b=CreateSolidBrush(crate::gdi::rgb(BG));if !b.is_null(){DeleteObject(self.bg.replace(b));}let f=CreateSolidBrush(crate::gdi::rgb(SURFACE));if !f.is_null(){DeleteObject(self.field.replace(f));}}
        let field=GetDlgItem(hwnd,FIELD);if !field.is_null(){crate::visual_system::native_theme(field);if crate::rich::is_rich_editor(field){use windows::Win32::UI::Controls::RichEdit::*;SendMessageW(field,EM_SETBKGNDCOLOR,0,crate::gdi::rgb(SURFACE)as isize);let mut cf=CHARFORMAT2W::default();cf.Base.cbSize=size_of::<CHARFORMAT2W>()as u32;cf.Base.dwMask=CFM_COLOR;cf.Base.crTextColor=windows::Win32::Foundation::COLORREF(crate::gdi::rgb(0xececec));SendMessageW(field,EM_SETCHARFORMAT,SCF_ALL as usize,(&cf as *const CHARFORMAT2W)as isize);}}
    }
    unsafe fn init(&self, hwnd: HWND) -> bool {
        SetWindowTextW(hwnd, wide(self.title).as_ptr());
        self.theme(hwnd,false);
        let child = |class, id: i32, style, text| {
            CreateWindowExW(
                0,
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                1,
                1,
                hwnd,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        let style = match self.input {
            Some(_) if self.initial.is_some()=>WS_VSCROLL|(ES_MULTILINE|ES_AUTOVSCROLL|ES_WANTRETURN)as u32,
            Some((secret, _)) => (ES_AUTOHSCROLL | if secret { ES_PASSWORD } else { 0 }) as u32,
            None => WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        };
        static RICH:std::sync::OnceLock<bool>=std::sync::OnceLock::new();let use_rich=self.rich.is_some()&&!self.confirmation()&&self.initial.is_none()&&*RICH.get_or_init(||!windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(w!("Msftedit.dll"),std::ptr::null_mut(),windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32).is_null());
        let field = child(if use_rich{w!("RICHEDIT50W")}else{w!("EDIT")}, FIELD, style | WS_TABSTOP, null());
        let button = BS_OWNERDRAW as u32 | WS_TABSTOP;
        if field.is_null()
            || child(w!("BUTTON"), IDOK, button, wide(self.approve).as_ptr()).is_null()
            || child(w!("BUTTON"), IDCANCEL, button, w!("Отмена")).is_null()
        {
            return false;
        }
        crate::visual_system::native_theme(field);
        if self.intent==Intent::Information { let cancel=GetDlgItem(hwnd,IDCANCEL);ShowWindow(cancel,SW_HIDE);EnableWindow(cancel,0); }
        if self.confirmation()&&child(w!("STATIC"),CONFIRM_BODY,0x80,wide(self.text).as_ptr()).is_null(){return false}
        if (self.chart.is_some()||self.archive_source.is_some()||self.archive_fallback.is_some())&&child(w!("STATIC"),ARCHIVE_IMAGE,0x0000000d,null()).is_null(){return false}
        if let Some((secret, max)) = self.input {
            const SS_NOPREFIX: u32 = 0x80;
            if child(w!("STATIC"), LABEL, SS_NOPREFIX, wide(self.text).as_ptr()).is_null() {
                return false;
            }
            // ES_PASSWORD prevents WM_COPY / WM_CUT in a native single-line EDIT.
            if secret {
                SendMessageW(field, EM_SETPASSWORDCHAR, '●' as usize, 0);
            }
            SendMessageW(field, EM_SETLIMITTEXT, max.max(1), 0);
            if let Some(initial)=self.initial{let text=crate::code_extras_data::normalize(initial).replace('\n',"\r\n");if SetWindowTextW(field,wide(&text).as_ptr())==0{return false}}
        } else {
            let body = self
                .text
                .replace("\r\n", "\n")
                .replace(['\r', '\n'], "\r\n");
            SendMessageW(field,EM_SETLIMITTEXT,body.encode_utf16().count().max(32767),0);
            if body.contains('\0') || SetWindowTextW(field, wide(&body).as_ptr()) == 0 {
                return false;
            }
            SendMessageW(field, EM_SETSEL, 0, 0);
        }
        self.layout(hwnd, None);
        if let Some((fmt,guard,_,_))=self.rich{if !guard()||SetTimer(hwnd,crate::timer_ids::ARCHIVE_DIALOG,200,None)==0{return false}if use_rich{use windows::Win32::UI::Controls::RichEdit::*;
            SendMessageW(field,EM_SETBKGNDCOLOR,0,crate::gdi::rgb(0x292929)as isize);
            let mut base=CHARFORMAT2W::default();base.Base.cbSize=std::mem::size_of::<CHARFORMAT2W>()as u32;base.Base.dwMask=CFM_COLOR|CFM_BACKCOLOR|CFM_SIZE|CFM_FACE;base.Base.crTextColor=windows::Win32::Foundation::COLORREF(crate::gdi::rgb(0xececec));base.Base.dwEffects=CFE_AUTOBACKCOLOR;base.Base.yHeight=240*crate::visual_system::text_scale()as i32/100;let face=crate::gdi::text_face();for i in 0..base.Base.szFaceName.len()-1{let ch=*face.add(i);if ch==0{break}base.Base.szFaceName[i]=ch;}SendMessageW(field,EM_SETCHARFORMAT,SCF_ALL as usize,(&base as *const CHARFORMAT2W)as isize);
            let len=self.text.encode_utf16().count()as i64;for e in fmt["entities"].as_array().into_iter().flatten(){let start=crate::live::number(&e["offset"]);let n=crate::live::number(&e["length"]);let end=start.saturating_add(n);if start<0||n<=0||end>len{continue}let mut cf=CHARFORMAT2W::default();cf.Base.cbSize=std::mem::size_of::<CHARFORMAT2W>()as u32;match e["type"]["@type"].as_str().unwrap_or_default(){"textEntityTypeBold"=>{cf.Base.dwMask=CFM_BOLD;cf.Base.dwEffects=CFE_BOLD},"textEntityTypeItalic"|"textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote"=>{cf.Base.dwMask=CFM_ITALIC;cf.Base.dwEffects=CFE_ITALIC},"textEntityTypeUnderline"=>{cf.Base.dwMask=CFM_UNDERLINE;cf.Base.dwEffects=CFE_UNDERLINE},"textEntityTypeStrikethrough"=>{cf.Base.dwMask=CFM_STRIKEOUT;cf.Base.dwEffects=CFE_STRIKEOUT},"textEntityTypeCode"|"textEntityTypePre"=>{cf.Base.dwMask=CFM_FACE;for(i,u)in "Consolas".encode_utf16().enumerate(){cf.Base.szFaceName[i]=u;}},_=>continue}SendMessageW(field,windows_sys::Win32::UI::Controls::EM_SETSEL,start as usize,end as isize);SendMessageW(field,EM_SETCHARFORMAT,SCF_SELECTION as usize,(&cf as *const CHARFORMAT2W)as isize);}
            SendMessageW(field,windows_sys::Win32::UI::Controls::EM_SETSEL,0,0);
        }}
        if self.intent==Intent::Information{SetFocus(GetDlgItem(hwnd,IDOK));}
        else if self.confirmation(){
            SetFocus(GetDlgItem(hwnd,IDCANCEL));
        }else{SetFocus(field);}
        true
    }

    unsafe fn layout(&self, hwnd: HWND, suggested: Option<RECT>) {
        let owner = GetWindow(hwnd, GW_OWNER);
        let anchor = if suggested.is_some() || owner.is_null() {
            hwnd
        } else {
            owner
        };
        let dpi = GetDpiForWindow(anchor).max(96) as i32;
        let s = |n: i32| (n * dpi + 48) / 96;
        let font = CreateFontW(
            -s((16*crate::visual_system::text_scale() as i32+50)/100),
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
            crate::gdi::text_face(),
        );
        let old = self.font.replace(font);
        for id in [LABEL, FIELD, IDOK, IDCANCEL, CONFIRM_BODY] {
            let control = GetDlgItem(hwnd, id);
            if !control.is_null() {
                SendMessageW(control, WM_SETFONT, font as usize, 0);
            }
        }
        DeleteObject(old);
        let mut monitor: MONITORINFO = zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(
            MonitorFromWindow(anchor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let work = monitor.rcWork;
        let mut frame: RECT = zeroed();
        AdjustWindowRectExForDpi(&mut frame, STYLE, 0, WS_EX_DLGMODALFRAME, dpi as u32);
        let dx = frame.right - frame.left;
        let dy = frame.bottom - frame.top;
        let image=self.chart.is_some()||self.archive_source.is_some()||self.archive_fallback.is_some();
        let width=s(if image{980}else if self.input.is_some()||self.confirmation(){470}else{570}).min(work.right-work.left-dx);
        let pad = s(20);
        let inner = width - 2 * pad;
        let mut top = pad;
        if self.input.is_some() {
            let dc = GetDC(hwnd);
            let prev = SelectObject(dc, font);
            let mut r = RECT {
                right: inner,
                ..zeroed()
            };
            DrawTextW(
                dc,
                wide(self.text).as_ptr(),
                -1,
                &mut r,
                DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
            );
            SelectObject(dc, prev);
            ReleaseDC(hwnd, dc);
            MoveWindow(GetDlgItem(hwnd, LABEL), pad, pad, inner, r.bottom, 0);
            top += r.bottom + s(12);
        }
        let available=work.bottom-work.top-dy;
        if image{let image_h=(available-top-s(170)).min(s(if self.chart.is_some(){340}else{660})).max(s(90));MoveWindow(GetDlgItem(hwnd,ARCHIVE_IMAGE),pad,top,inner,image_h,0);top+=image_h+s(8);}
        let mut short_body=None;
        if self.confirmation(){
            let dc=GetDC(hwnd);
            let previous=SelectObject(dc,font);
            let mut r=RECT{right:inner,..zeroed()};
            DrawTextW(dc,wide(self.text).as_ptr(),-1,&mut r,DT_CALCRECT|DT_WORDBREAK|DT_NOPREFIX);
            SelectObject(dc,previous);ReleaseDC(hwnd,dc);
            let measured=(r.bottom+s(4)).max(s(20));
            short_body=compact_confirm_body(measured,r.right,inner,s(180),available,top+pad+s(57));
        }
        let height=short_body.map_or_else(||(top+s(if self.initial.is_some(){390}else if self.input.is_some(){105}else if image{165}else{390})).min(available),|h|top+h+pad+s(57));
        let mut bounds = suggested.unwrap_or_else(|| zeroed());
        if suggested.is_none() {
            GetWindowRect(anchor, &mut bounds);
            bounds.left = (bounds.left + bounds.right - width - dx) / 2;
            bounds.top = (bounds.top + bounds.bottom - height - dy) / 2;
        }
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            bounds.left.min(work.right - width - dx).max(work.left),
            bounds.top.min(work.bottom - height - dy).max(work.top),
            width + dx,
            height + dy,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let field = GetDlgItem(hwnd, FIELD);
        let buttons = height - pad - s(37);
        let field_h = buttons - top - s(20);
        if self.confirmation(){
            let body=GetDlgItem(hwnd,CONFIRM_BODY);
            if let Some(h)=short_body{
                if GetFocus()==field{SetFocus(GetDlgItem(hwnd,if self.intent==Intent::Information{IDOK}else{IDCANCEL}));}
                ShowWindow(field,SW_HIDE);
                MoveWindow(body,pad,top,inner,h,0);ShowWindow(body,SW_SHOW);
            }else{
                ShowWindow(body,SW_HIDE);ShowWindow(field,SW_SHOW);
            }
        }
        MoveWindow(field, pad, top, inner, field_h, 0);
        if self.input.is_some() {
            SendMessageW(
                field,
                EM_SETMARGINS,
                (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
                (s(9) * 0x10001) as isize,
            );
        } else {
            let mut rect: RECT = zeroed();
            GetClientRect(field, &mut rect);
            InflateRect(&mut rect, -s(10), -s(8));
            SendMessageW(field, EM_SETRECT, 0, (&rect as *const RECT) as isize);
        }
        let approve_width = s(195).min(inner - s(118));
        let left = width - pad - approve_width;
        MoveWindow(
            GetDlgItem(hwnd, IDOK),
            left,
            buttons,
            approve_width,
            s(37),
            0,
        );
        MoveWindow(
            GetDlgItem(hwnd, IDCANCEL),
            left - s(118),
            buttons,
            s(108),
            s(37),
            0,
        );
        RedrawWindow(
            hwnd,
            null(),
            std::ptr::null_mut(),
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        );
    }

    unsafe fn button(&self, item: &DRAWITEMSTRUCT) {
        let dc = item.hDC;
        let saved = SaveDC(dc);
        let ok = item.CtlID == IDOK as u32;
        let mut r = item.rcItem;
        FillRect(dc, &r, self.bg.get());
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        let danger=ok&&self.intent==Intent::Danger;
        SetDCBrushColor(
            dc,
            if danger&&!crate::visual_system::high_contrast(){
                if item.itemState&ODS_SELECTED!=0{0x0034349e}else{0x003f3fbd}
            }else{crate::gdi::rgb(match (ok, item.itemState & ODS_SELECTED != 0) {
                (true, false) => 0xf3f3f3,
                (true, true) => 0xcccccc,
                (false, false) => 0x363636,
                (false, true) => 0x484848,
            })},
        );
        let radius = r.bottom / 3;
        RoundRect(dc, 0, 0, r.right + 1, r.bottom + 1, radius, radius);
        if crate::visual_system::high_contrast(){SetDCBrushColor(dc,GetSysColor(COLOR_WINDOWTEXT));FrameRect(dc,&r,GetStockObject(DC_BRUSH));}
        SetBkMode(dc, TRANSPARENT as i32);
        if item.itemState&ODS_DISABLED!=0{SetTextColor(dc,if crate::visual_system::high_contrast(){GetSysColor(COLOR_GRAYTEXT)}else{crate::gdi::rgb(0xa2a2a2)});}else if danger&&!crate::visual_system::high_contrast(){SetTextColor(dc,0xffffff);}else{SetTextColor(dc,crate::gdi::rgb(if ok{crate::visual_system::on_accent(if item.itemState&ODS_SELECTED!=0{0xcccccc}else{0xf3f3f3})}else{0xffffff}));}
        SelectObject(dc, self.font.get());
        let caption = wide(if ok { self.approve } else { "Отмена" });
        DrawTextW(
            dc,
            caption.as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        if item.itemState & ODS_FOCUS != 0 {
            InflateRect(&mut r, -4, -4);
            DrawFocusRect(dc, &r);
        }
        RestoreDC(dc, saved);
    }
}

unsafe fn read_input(field: HWND, max: usize) -> Option<String> {
    let len = GetWindowTextLengthW(field) as usize;
    if len > max {
        return None;
    }
    let mut buf = vec![0u16; len + 1];
    let count = GetWindowTextW(field, buf.as_mut_ptr(), buf.len() as i32) as usize;
    // Reserve enough for the entire UTF-8 result. Do not retain a second secret on reallocation.
    let mut value = String::with_capacity(count * 3);
    value.extend(
        char::decode_utf16(buf[..count].iter().copied())
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
    );
    for ch in &mut buf {
        std::ptr::write_volatile(ch, 0);
    }
    Some(value)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
        if !(*(lp as *const Dialog)).init(hwnd) {
            EndDialog(hwnd, IDCANCEL as isize);
        }
        return 0;
    }
    let Some(dialog) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else {
        return 0;
    };
    match msg {
        WM_COMMAND if (wp & 0xffff) == IDOK as usize => {
            if dialog.rich.is_some_and(|(_,guard,_,_)|!guard()){EndDialog(hwnd,IDCANCEL as isize);return 1}
            // With BS_OWNERDRAW the dialog manager sends IDOK even on Enter over Cancel.
            if GetFocus() == GetDlgItem(hwnd, IDCANCEL) || (dialog.confirmation() && dialog.intent!=Intent::Information && GetFocus()!=GetDlgItem(hwnd,IDOK) && lp!=GetDlgItem(hwnd,IDOK) as isize) {
                EndDialog(hwnd, IDCANCEL as isize);
                return 1;
            }
            let field = GetDlgItem(hwnd, FIELD);
            if dialog.capture {
                let (mut a,mut b)=(0u32,0u32);
                SendMessageW(field,EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
                if a==b{SetFocus(field);return 1}
                dialog.selection.set(Some((a,b)));
            }
            let result = match dialog.input {
                Some((_, limit)) => read_input(field, limit),
                None => Some(String::new()),
            };
            if result.is_some() {
                dialog.output.set(result);
                EndDialog(hwnd, IDOK as isize);
            } else {
                SetFocus(field);
            }
        }
        WM_CLOSE | WM_COMMAND if msg == WM_CLOSE || (wp & 0xffff) == IDCANCEL as usize => {
            EndDialog(hwnd, IDCANCEL as isize);
        }
        WM_TIMER if wp==crate::timer_ids::ARCHIVE_DIALOG=>{if dialog.rich.is_some_and(|(_,guard,_,_)|!guard()){EndDialog(hwnd,IDCANCEL as isize);}return 1},
        WM_CTLCOLORDLG => return dialog.bg.get() as isize,
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let field = GetDlgCtrlID(lp as HWND) == FIELD;
            SetTextColor(wp as HDC,crate::gdi::rgb(if field{0xffffff}else{0xdcdcdc}));
            SetBkColor(wp as HDC,crate::gdi::rgb(if field{SURFACE}else{BG}));
            return if field{dialog.field.get()}else{dialog.bg.get()} as isize;
        }
        WM_DRAWITEM => {let item=&*(lp as *const DRAWITEMSTRUCT);if item.CtlID==ARCHIVE_IMAGE as u32{FillRect(item.hDC,&item.rcItem,dialog.field.get());if let Some(chart)=dialog.chart{if dialog.rich.is_some_and(|(_,guard,_,_)|guard()){chart.paint(item.hDC,item.rcItem);}return 1}if let Some((_,guard,_,_))=dialog.rich{if guard(){let mut cache=dialog.archive_picture.borrow_mut();let painted=dialog.archive_source.as_ref().is_some_and(|data|cache.paint_memory_text_arc(hwnd,item.hDC,"dev-archive:modal",data,item.rcItem,crate::pictures::Shape::Image(0)));if !painted{if let Some(data)=dialog.archive_fallback.as_ref(){let _=cache.paint_memory_text_arc(hwnd,item.hDC,"dev-archive:modal:thumb",data,item.rcItem,crate::pictures::Shape::Image(0));}}}}}else{dialog.button(item);}},
        crate::pictures::READY=>{dialog.archive_picture.borrow_mut().drain();InvalidateRect(GetDlgItem(hwnd,ARCHIVE_IMAGE),null(),0);return 1},
        WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{crate::visual_system::refresh_current();dialog.theme(hwnd,true);RedrawWindow(hwnd,null(),std::ptr::null_mut(),RDW_INVALIDATE|RDW_ERASE|RDW_ALLCHILDREN);return 1},
        WM_DPICHANGED => dialog.layout(hwnd, Some(*(lp as *const RECT))),
        WM_DESTROY => {
            KillTimer(hwnd,crate::timer_ids::ARCHIVE_DIALOG);dialog.archive_picture.borrow_mut().clear();
            let field = GetDlgItem(hwnd, FIELD);
            SetWindowTextW(field, w!(""));
            SendMessageW(field, EM_EMPTYUNDOBUFFER, 0, 0);
            return 0;
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            return 0;
        }
        _ => return 0,
    }
    1
}


#[test]fn short_confirmation_body_fits_without_scroll(){
    assert_eq!(compact_confirm_body(54,300,430,180,600,97),Some(54));
    assert_eq!(compact_confirm_body(181,300,430,180,600,97),None);
    assert_eq!(compact_confirm_body(54,431,430,180,600,97),None);
    assert_eq!(compact_confirm_body(54,300,430,180,150,97),None);
}
