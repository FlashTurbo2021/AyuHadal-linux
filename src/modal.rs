//! Native, synchronous dialogs. Release any RefCell borrows before entering the modal loop.
use std::{cell::Cell, mem::zeroed, ptr::null};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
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
const PREVIOUS:i32=105;
use crate::visual_system::tone::{BASE as BG, FIELD as SURFACE, INK};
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
#[derive(Clone,Copy,PartialEq,Eq)]enum Intent{Ordinary,Danger,Information,ReadOnly,Journal{back:bool,more:bool}}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Page { Previous, Next, Close }

pub(crate) fn journal_page(parent:HWND,title:&str,text:&str,back:bool,more:bool,guard:&dyn Fn()->bool) -> Page {
    let result=run_dialog(parent,title,text,"Далее",None,false,
        Some((&serde_json::Value::Null,guard,None,None)),None,Intent::Journal{back,more},None);
    match result.command {
        PREVIOUS if back=>Page::Previous,
        IDOK if more=>Page::Next,
        _=>Page::Close,
    }
}

pub fn guarded_text(parent: HWND, title: &str, text: &str, button: &str, guard: &dyn Fn() -> bool) -> bool {
    run_inner_options(parent, title, text, button, None, false,
        Some((&serde_json::Value::Null, guard, None, None)), None, Intent::ReadOnly, None).is_some()
}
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
    field_bounds: Cell<Option<RECT>>,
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
    let result=run_dialog(parent,title,text,approve,input,capture,rich,initial,intent,chart);
    if result.command!=IDOK {return None}
    result.output.map(|text|(text,result.selection))
}

struct ClosedDialog {
    command:i32,
    output:Option<String>,
    selection:Option<(u32,u32)>,
}
fn run_dialog(parent:HWND,title:&str,text:&str,approve:&str,input:Option<(bool,usize)>,capture:bool,rich:Option<(&serde_json::Value,&dyn Fn()->bool,Option<&str>,Option<&str>)>,initial:Option<&str>,intent:Intent,chart:Option<&crate::stats_chart::Chart>)->ClosedDialog{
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
            field_bounds: Cell::new(None),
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
        ClosedDialog { command:result as i32, output:dialog.output.take(), selection:dialog.selection.take() }
    }
}

fn compact_confirm_body(measured:i32,measured_width:i32,inner:i32,max_body:i32,available:i32,overhead:i32)->Option<i32>{
    (measured<=max_body&&measured+overhead<=available&&measured_width<=inner).then_some(measured)
}

impl Dialog<'_> {
    fn cancel_caption(&self) -> &'static str {
        if matches!(self.intent,Intent::Journal{..}) {"Закрыть"} else {"Отмена"}
    }
    fn confirmation(&self)->bool{!matches!(self.intent,Intent::ReadOnly|Intent::Journal{..})&&self.chart.is_none()&&self.input.is_none()&&!self.capture&&(self.approve!="Закрыть"||self.intent==Intent::Information)&&self.archive_source.is_none()&&self.archive_fallback.is_none()}

    unsafe fn theme(&self,hwnd:HWND,replace:bool){
        crate::visual_system::dialog_caption(hwnd);
        if replace{let b=CreateSolidBrush(crate::gdi::rgb(BG));if !b.is_null(){DeleteObject(self.bg.replace(b));}let f=CreateSolidBrush(crate::gdi::rgb(SURFACE));if !f.is_null(){DeleteObject(self.field.replace(f));}}
        let field=GetDlgItem(hwnd,FIELD);if !field.is_null(){crate::visual_system::native_theme(field);if crate::rich::is_rich_editor(field){use windows::Win32::UI::Controls::RichEdit::*;SendMessageW(field,EM_SETBKGNDCOLOR,0,crate::gdi::rgb(SURFACE)as isize);let mut cf=CHARFORMAT2W::default();cf.Base.cbSize=size_of::<CHARFORMAT2W>()as u32;cf.Base.dwMask=CFM_COLOR;cf.Base.crTextColor=windows::Win32::Foundation::COLORREF(crate::gdi::rgb(INK));SendMessageW(field,EM_SETCHARFORMAT,SCF_ALL as usize,(&cf as *const CHARFORMAT2W)as isize);}}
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
            || child(w!("BUTTON"), IDCANCEL, button, wide(self.cancel_caption()).as_ptr()).is_null()
        {
            return false;
        }
        if let Intent::Journal{back,more}=self.intent {
            let prev=child(w!("BUTTON"),PREVIOUS,button,w!("Назад"));
            if prev.is_null(){return false}
            EnableWindow(prev,i32::from(back));
            EnableWindow(GetDlgItem(hwnd,IDOK),i32::from(more));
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
            SendMessageW(field,EM_SETBKGNDCOLOR,0,crate::gdi::rgb(SURFACE)as isize);
            let mut base=CHARFORMAT2W::default();base.Base.cbSize=std::mem::size_of::<CHARFORMAT2W>()as u32;base.Base.dwMask=CFM_COLOR|CFM_BACKCOLOR|CFM_SIZE|CFM_FACE;base.Base.crTextColor=windows::Win32::Foundation::COLORREF(crate::gdi::rgb(INK));base.Base.dwEffects=CFE_AUTOBACKCOLOR;base.Base.yHeight=240*crate::visual_system::text_scale()as i32/100;let face=crate::gdi::text_face();for i in 0..base.Base.szFaceName.len()-1{let ch=*face.add(i);if ch==0{break}base.Base.szFaceName[i]=ch;}SendMessageW(field,EM_SETCHARFORMAT,SCF_ALL as usize,(&base as *const CHARFORMAT2W)as isize);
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
        for id in [LABEL, FIELD, IDOK, IDCANCEL, CONFIRM_BODY, PREVIOUS] {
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
        let compact = crate::visual_system::compact_density();
        let pad = s(if compact { 12 } else { 16 });
        let gap = s(8);
        let button_h = s(if crate::visual_system::text_scale() >= 125 { 36 } else if compact { 30 } else { 32 });
        let button_gap = s(if compact { 8 } else { 12 });
        let footer = pad + button_h + button_gap;
        let dc = GetDC(hwnd);
        let previous = SelectObject(dc, font);
        let mut metrics: TEXTMETRICW = zeroed();
        GetTextMetricsW(dc, &mut metrics);
        let action_width = |text: &str| {
            let mut r: RECT = zeroed();
            DrawTextW(dc, wide(text).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            (r.right + s(28)).max(s(80))
        };
        let cancel_w = if self.intent == Intent::Information { 0 } else { action_width(self.cancel_caption()) };
        let prev_w = if matches!(self.intent,Intent::Journal{..}) {action_width("Назад")} else {0};
        let reserved = if cancel_w > 0 { cancel_w + gap } else { 0 };
        let approve_w = action_width(self.approve);
        SelectObject(dc, previous);
        ReleaseDC(hwnd, dc);
        let width = s(if image { 980 } else if self.input.is_some() || self.confirmation() { 472 } else { 592 })
            .max(2 * pad + reserved + approve_w + if prev_w>0 {prev_w+gap} else {0})
            .min(work.right - work.left - dx);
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
            top += r.bottom + s(8);
        }
        let available=work.bottom-work.top-dy;
        if image{let image_h=(available-top-s(170)).min(s(if self.chart.is_some(){340}else{660})).max(s(90));MoveWindow(GetDlgItem(hwnd,ARCHIVE_IMAGE),pad,top,inner,image_h,0);top+=image_h+s(8);}
        let mut short_body=None;
        if self.confirmation() && self.text.len() <= 4096 {
            let dc=GetDC(hwnd);
            let previous=SelectObject(dc,font);
            let mut r=RECT{right:inner,..zeroed()};
            DrawTextW(dc,wide(self.text).as_ptr(),-1,&mut r,DT_CALCRECT|DT_WORDBREAK|DT_NOPREFIX);
            SelectObject(dc,previous);ReleaseDC(hwnd,dc);
            let measured=(r.bottom+s(4)).max(s(20));
            short_body=compact_confirm_body(measured,r.right,inner,s(180),available,top+footer);
        }
        let field = GetDlgItem(hwnd, FIELD);
        let single = self.input.is_some() && self.initial.is_none();
        let horizontal = s(10);
        let field_w = (inner-2*horizontal).max(1);
        let max_read = (available-top-footer-s(24)).clamp(s(60),s(516));
        let body_h = if let Some(h) = short_body { h }
            else if single { (metrics.tmHeight+s(8)).max(s(if compact { 32 } else { 36 })) }
            else if self.initial.unwrap_or(self.text).len() > 4096 { max_read }
            else {
                // Ask the native editor at the final width, including its
                // scrollbar. Long URLs and explicit newlines wrap differently
                // from the static confirmation label.
                MoveWindow(field,pad+horizontal,top,field_w,s(64),0);
                let lines = SendMessageW(field,EM_GETLINECOUNT,0,0).clamp(1,4096) as i32;
                let (minimum, extra) = if self.initial.is_some() { (s(112),2) }
                    else { (s(44),i32::from(self.rich.is_some())) };
                ((lines+extra)*metrics.tmHeight+s(16)).max(minimum).min(max_read)
            };
        let height = (top + body_h + footer).min(available);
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
        let buttons = height - pad - button_h;
        let field_h = (buttons - top - button_gap).max(1);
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
        self.field_bounds.set(short_body.is_none().then_some(RECT {
            left: pad, top, right: width-pad, bottom: top+field_h,
        }));
        let vertical = if single {
            ((field_h-metrics.tmHeight-s(2))/2).max(0)
        } else { s(6).min((field_h-1)/2) };
        MoveWindow(field, pad+horizontal, top+vertical, field_w, field_h-2*vertical, 0);
        if single {
            SendMessageW(field, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0);
        }
        let approve_width = approve_w.min((inner-reserved).max(1));
        if prev_w>0 {
            MoveWindow(GetDlgItem(hwnd,PREVIOUS),pad,buttons,
                prev_w.min((inner-reserved-approve_width-gap).max(1)),button_h,0);
        }
        let left = width - pad - approve_width;
        MoveWindow(
            GetDlgItem(hwnd, IDOK),
            left,
            buttons,
            approve_width,
            button_h,
            0,
        );
        MoveWindow(
            GetDlgItem(hwnd, IDCANCEL),
            left - reserved,
            buttons,
            cancel_w,
            button_h,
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
        if saved == 0 { return }
        let ok = item.CtlID == IDOK as u32;
        let mut r = item.rcItem;
        let dpi = GetDpiForWindow(item.hwndItem).max(96) as i32;
        crate::visual_system::ButtonStyle {
            primary: ok,
            danger: ok && self.intent == Intent::Danger,
            disabled: item.itemState & ODS_DISABLED != 0,
            hot: item.itemState & ODS_HOTLIGHT != 0,
            pressed: item.itemState & ODS_SELECTED != 0,
            focused: item.itemState & ODS_FOCUS != 0,
        }.paint(dc, r, dpi);
        SelectObject(dc, self.font.get());
        let caption = wide(if ok {self.approve} else if item.CtlID==PREVIOUS as u32 {"Назад"} else {self.cancel_caption()});
        DrawTextW(
            dc,
            caption.as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        RestoreDC(dc, saved);
    }

    unsafe fn background(&self, hwnd: HWND, dc: HDC, area: &RECT) {
        FillRect(dc, area, self.bg.get());
        if let Some(b) = self.field_bounds.get() {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let focused = GetFocus() == GetDlgItem(hwnd, FIELD);
            crate::gdi::outlined_field(dc, b, crate::gdi::scale(12, dpi),
                crate::visual_system::tone::ACCENT, if focused {crate::gdi::scale(2,dpi)} else {0});
        }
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
        WM_COMMAND if (wp & 0xffff) == FIELD as usize => {
            if matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) {
                if let Some(b) = dialog.field_bounds.get() { InvalidateRect(hwnd, &b, 0); }
            }
            return 0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            if dialog.field_bounds.get().is_some_and(|b|
                (b.left..b.right).contains(&x) && (b.top..b.bottom).contains(&y)) {
                SetFocus(GetDlgItem(hwnd, FIELD));
                return 1
            }
            return 0
        }
        WM_COMMAND if (wp & 0xffff)==PREVIOUS as usize => {
            if matches!(dialog.intent,Intent::Journal{back:true,..}) && dialog.rich.is_some_and(|(_,guard,_,_)|guard()) {
                EndDialog(hwnd,PREVIOUS as isize);
            }
            return 1
        }
        WM_COMMAND if (wp & 0xffff) == IDOK as usize => {
            if dialog.rich.is_some_and(|(_,guard,_,_)|!guard()){EndDialog(hwnd,IDCANCEL as isize);return 1}
            if let Intent::Journal{back,more}=dialog.intent {
                let focus=GetFocus();
                if focus==GetDlgItem(hwnd,PREVIOUS) && back { EndDialog(hwnd,PREVIOUS as isize); }
                else if focus==GetDlgItem(hwnd,IDCANCEL) {EndDialog(hwnd,IDCANCEL as isize);}
                else if more {EndDialog(hwnd,IDOK as isize);}
                return 1
            }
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
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            dialog.background(hwnd, dc, &ps.rcPaint);
            EndPaint(hwnd, &ps);
            return 1
        }
        WM_CTLCOLORDLG => return dialog.bg.get() as isize,
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let field = GetDlgCtrlID(lp as HWND) == FIELD;
            SetTextColor(wp as HDC,crate::gdi::rgb(INK));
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

#[test]
fn hidden_prompt_and_confirmation_fit_the_actual_font() {
    let previous = crate::visual_system::text_scale();
    let compact = crate::visual_system::compact_density();
    unsafe {
        for (percent,tight) in [(90,false),(100,false),(130,false),(90,true),(100,true),(130,true)] {
            crate::visual_system::set_text_scale(percent);
            crate::visual_system::set_compact_density(tight);
            for (input, long) in [(Some((false,80)),false),(None,false),(None,true)] {
                let d = Dialog {
                    intent: if input.is_some() { Intent::Ordinary } else { Intent::Danger },
                    title:"Тест",
                    text: if long { "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12" }
                        else { "Подтвердите действие с этой записью." },
                    approve:"Сохранить в черновиках", input, initial:None,
                    output:Cell::default(),capture:false,rich:None,archive_picture:Default::default(),
                    archive_source:None,archive_fallback:None,chart:None,selection:Cell::default(),
                    font:Cell::default(),field_bounds:Cell::default(),
                    bg:Cell::new(CreateSolidBrush(crate::gdi::rgb(BG))),
                    field:Cell::new(CreateSolidBrush(crate::gdi::rgb(SURFACE))),
                };
                let template = [STYLE,0,0,0,0,0];
                let hwnd = CreateDialogIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),
                    std::ptr::null_mut(),Some(procedure),(&d as *const Dialog) as isize);
                assert!(!hwnd.is_null());
                assert_eq!(IsWindowVisible(hwnd),0);
                let bounds = |id| {
                    let mut r: RECT = zeroed();
                    GetWindowRect(GetDlgItem(hwnd,id),&mut r);
                    r
                };
                let ok = bounds(IDOK);
                let cancel = bounds(IDCANCEL);
                let content = bounds(if input.is_some() || long { FIELD } else { CONFIRM_BODY });
                assert!(content.bottom < ok.top && cancel.right < ok.left);
                assert_eq!(ok.top,cancel.top);
                let dc = GetDC(hwnd);
                let old = SelectObject(dc,d.font.get());
                let mut caption: RECT = zeroed();
                DrawTextW(dc,wide(d.approve).as_ptr(),-1,&mut caption,DT_CALCRECT|DT_SINGLELINE|DT_NOPREFIX);
                assert!(caption.right < ok.right-ok.left);
                assert!(caption.bottom < ok.bottom-ok.top);
                assert!(caption.bottom <= content.bottom-content.top);
                if long {
                    let mut metrics: TEXTMETRICW = zeroed();
                    GetTextMetricsW(dc,&mut metrics);
                    assert!(d.field_bounds.get().is_some());
                    assert!(content.bottom-content.top <= metrics.tmHeight*13);
                }
                SelectObject(dc,old);
                ReleaseDC(hwnd,dc);
                DestroyWindow(hwnd);
                for object in [d.font.get(),d.field.get(),d.bg.get()] { DeleteObject(object); }
            }
        }
    }
    crate::visual_system::set_text_scale(previous);
    crate::visual_system::set_compact_density(compact);
}

#[test]
#[ignore="native dialog commands on an isolated test desktop only"]
fn journal_native_buttons_and_guard(){
    assert_eq!(std::env::var("HADAL_PRIVATE_DESKTOP").as_deref(),Ok("1"));
    use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Instant,Duration}};
    unsafe{
        let _apartment=crate::accessibility::Apartment::new();
        let _graphics=crate::rich_layout::ThreadGraphics;
        let a=crate::create().unwrap();
        ShowWindow(a.hwnd,SW_SHOWNA);
        for (back,more,command,expected) in [
            (false,true,IDOK,Page::Next),
            (true,false,PREVIOUS,Page::Previous),
            (true,true,IDCANCEL,Page::Close),
            (true,true,IDOK,Page::Close),
        ]{
            let parent=a.hwnd as usize;
            let valid=Arc::new(AtomicBool::new(true));
            let permit=valid.clone();
            let handle=std::thread::spawn(move||{
                let owner=parent as HWND;
                let start=Instant::now();
                loop{
                    let hwnd=GetLastActivePopup(owner);
                    if hwnd!=owner && !hwnd.is_null() && GetWindow(hwnd,GW_OWNER)==owner
                        && IsWindowVisible(hwnd)!=0 && !GetDlgItem(hwnd,PREVIOUS).is_null() {
                        let rect=|id|{
                            let mut r: RECT=std::mem::zeroed();
                            GetWindowRect(GetDlgItem(hwnd,id),&mut r);
                            r
                        };
                        let old=rect(PREVIOUS);
                        let next=rect(IDOK);
                        let cancel=rect(IDCANCEL);
                        let mut buttons=[old,next,cancel];
                        buttons.sort_by_key(|r|r.left);
                        let ok=buttons.windows(2).all(|pair|pair[0].right<=pair[1].left)
                            && buttons.iter().all(|r|r.right-r.left>0&&r.bottom-r.top>0)
                            && (IsWindowEnabled(GetDlgItem(hwnd,PREVIOUS))!=0)==back
                            && (IsWindowEnabled(GetDlgItem(hwnd,IDOK))!=0)==more;
                        if expected==Page::Close && command==IDOK {permit.store(false,Ordering::Release);}
                        PostMessageW(GetDlgItem(hwnd,command),BM_CLICK,0,0);
                        // Never block a suite indefinitely on a broken dialog.
                        while IsWindow(hwnd)!=0 && start.elapsed()<Duration::from_secs(5){
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        if IsWindow(hwnd)!=0 {PostMessageW(hwnd,WM_CLOSE,0,0);return false}
                        return ok;
                    }
                    if start.elapsed()>Duration::from_secs(5){
                        if hwnd!=owner && !hwnd.is_null() && GetWindow(hwnd,GW_OWNER)==owner{
                            PostMessageW(hwnd,WM_CLOSE,0,0);
                        }
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let page=journal_page(a.hwnd,"Журнал","Тестовая страница",back,more,&||valid.load(Ordering::Acquire));
            assert!(handle.join().unwrap());
            assert_eq!(page,expected);
            assert_ne!(IsWindowEnabled(a.hwnd),0);
        }
        DestroyWindow(a.hwnd);
    }
}
