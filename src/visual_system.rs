//! Windows visual preferences are sampled on startup and broadcast change.
//! All numbers passed as colors in the existing canvas remain semantic dark
//! palette values; the final raster boundary resolves them for this mode.
use crate::visual_data::colors;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,UI::WindowsAndMessaging::*};
/// Keep the existing drawing keys stable. Raster caches and native controls
/// see the selected RGB only at the drawing boundary.
pub(crate) mod tone {
    use super::colors::{Scheme, PIXEL};
    pub const WALL: u32 = PIXEL.dark.wall;
    pub const RAIL: u32 = PIXEL.dark.rail;
    pub const BASE: u32 = PIXEL.dark.base;
    pub const BUBBLE: u32 = PIXEL.dark.bubble;
    pub const FIELD: u32 = PIXEL.dark.field;
    pub const HOVER: u32 = PIXEL.dark.hover;
    pub const LINE: u32 = PIXEL.dark.line;
    pub const OWN: u32 = PIXEL.dark.own;
    pub const PICKED: u32 = PIXEL.dark.picked;
    pub const INK: u32 = PIXEL.dark.ink;
    pub const SECONDARY: u32 = PIXEL.dark.secondary;
    pub const SOFT: u32 = PIXEL.dark.soft;
    pub const ACCENT: u32 = PIXEL.dark.accent;
    pub const ON_ACCENT: u32 = PIXEL.dark.on_accent;
    pub const DANGER: u32 = 0xffb4ab;
    pub const ON_DANGER: u32 = 0x601410;
    pub const DANGER_CONTAINER: u32 = 0x532c2d;
    pub const MENU: u32 = PIXEL.dark.menu;
    pub const OUTLINE: u32 = PIXEL.dark.outline;

    #[inline]
    pub(super) fn resolve_tone(c: u32, scheme: &Scheme, light: bool, neutral: bool) -> u32 {
        match c {
            WALL => scheme.wall,
            RAIL => scheme.rail,
            BASE => scheme.base,
            BUBBLE => scheme.bubble,
            FIELD => scheme.field,
            HOVER => scheme.hover,
            LINE => scheme.line,
            OWN => scheme.own,
            PICKED => scheme.picked,
            INK => scheme.ink,
            SECONDARY => scheme.secondary,
            SOFT => scheme.soft,
            ACCENT => scheme.accent,
            ON_ACCENT => scheme.on_accent,
            MENU => scheme.menu,
            OUTLINE => scheme.outline,
            // Neutral initials from Hadal's first palette. Photographs, topic
            // colours, sender identity and status colours are independent.
            0x304866 if neutral => if light { 0xd4d4d4 } else { 0x494949 },
            0x344f45 if neutral => if light { 0xdcdcdc } else { 0x383838 },
            0x4b4267 if neutral => if light { 0xd9d9d9 } else { 0x434343 },
            0x5c4039 if neutral => if light { 0xdedede } else { 0x393939 },
            0x594054 if neutral => if light { 0xd3d3d3 } else { 0x4b4b4b },
            0x2f4f59 if neutral => if light { 0xdddddd } else { 0x393939 },
            0x4e5040 if neutral => if light { 0xd5d5d5 } else { 0x484848 },
            0x404969 if neutral => if light { 0xdadada } else { 0x404040 },
            _ if !light => c,
            0x83c5ff | 0x78b9ff => 0x124f94,
            ON_DANGER => 0xffffff,
            DANGER | 0xff9292 | 0xf38f8f => 0xa42422,
            DANGER_CONTAINER => 0xffdad6,
            // Author colours and their muted avatar containers.
            0xff8989 => 0x9b282e,
            0xffaf65 | 0xf5c479 => 0x88420a,
            0xc0a1ff => 0x6139a1,
            0x71dca6 | 0x71cf9a | 0x3cba82 => 0x10623e,
            0x64dbe0 => 0x065c66,
            0x79baff => 0x1e5191,
            0xff86bf => 0x943564,
            0x304866 => 0xbdd8fc,
            0x344f45 => 0xb9e3ce,
            0x4b4267 => 0xdacefa,
            0x5c4039 => 0xf6d0bb,
            0x594054 => 0xf2cfe7,
            0x2f4f59 => 0xbbe3eb,
            0x4e5040 => 0xdce5bb,
            0x404969 => 0xcbd6fa,
            // Legacy neutral shades and procedural gradients.
            _ => {
                let l = (((c >> 16) & 255) * 54 + ((c >> 8) & 255) * 183 + (c & 255) * 19) / 256;
                (255 - l) * 0x010101
            }
        }
    }
}
#[derive(Clone,Copy,PartialEq,Eq)] enum Palette{Dark,Light,Contrast(u32,u32)}
thread_local!{
    static PALETTE:Cell<Palette>=const{Cell::new(Palette::Dark)};
    static COLORS: RefCell<(bool, colors::Pair)> = const { RefCell::new((true, colors::HADAL)) };
    static SYSTEM_MOTION:Cell<bool>=const{Cell::new(true)};
    static COMPACT_DENSITY:Cell<bool>=const{Cell::new(false)};
    static TEXT_SCALE:Cell<u16>=const{Cell::new(100)};static CHOICE:Cell<u8>=const{Cell::new(0)};
}
#[repr(C)] struct Contrast{size:u32,flags:u32,scheme:*mut u16}
#[repr(C)] struct Power{ac:u8,battery:u8,percent:u8,saver:u8,life:u32,full:u32}
#[link(name="kernel32")]extern "system"{fn GetSystemPowerStatus(status:*mut Power)->BOOL;}
#[link(name="advapi32")]extern "system"{fn RegGetValueW(key:isize,sub:*const u16,value:*const u16,flags:u32,kind:*mut u32,data:*mut std::ffi::c_void,size:*mut u32)->i32;}
fn from_colorref(c:u32)->u32{c.swap_bytes()>>8}
unsafe fn system_light()->bool{
    let mut value=0u32;let mut size=4u32;
    RegGetValueW(0x80000001u32 as i32 as isize,windows_sys::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),windows_sys::core::w!("AppsUseLightTheme"),16,std::ptr::null_mut(),(&mut value as *mut u32).cast(),&mut size)==0&&size==4&&value!=0
}
pub unsafe fn refresh(choice:u8){
    CHOICE.with(|c|c.set(choice));
    let mut hc=Contrast{size:std::mem::size_of::<Contrast>()as u32,flags:0,scheme:std::ptr::null_mut()};
    let contrast=SystemParametersInfoW(0x0042,hc.size,(&mut hc as *mut Contrast).cast(),0)!=0&&hc.flags&1!=0;
    let palette=if contrast {Palette::Contrast(from_colorref(GetSysColor(COLOR_WINDOW)),from_colorref(GetSysColor(COLOR_WINDOWTEXT)))}
        else if choice==2 || choice==0&&system_light(){Palette::Light}else{Palette::Dark};
    PALETTE.with(|p|p.set(palette));
    let mut enabled=1i32;
    let _=SystemParametersInfoW(0x1042,0,(&mut enabled as *mut i32).cast(),0); // SPI_GETCLIENTAREAANIMATION
    let mut power:Power=std::mem::zeroed();
    let saver=GetSystemPowerStatus(&mut power)!=0&&power.saver==1;
    SYSTEM_MOTION.with(|v|v.set(enabled!=0&&!saver&&!contrast));
}
pub fn wallpaper_allowed()->bool{PALETTE.with(|v|v.get()==Palette::Dark)}
pub fn high_contrast()->bool{PALETTE.with(|v|matches!(v.get(),Palette::Contrast(..)))}
pub fn motion_enabled(preference:bool)->bool{preference&&SYSTEM_MOTION.with(Cell::get)}
/// Preserve user-chosen RGB in either scheme. High contrast still takes precedence.
pub fn fixed_rgb(rgb: u32) -> u32 { (rgb & 0x00ff_ffff) | 0x0100_0000 }
pub(crate) fn set_colors(id: u8, accent: Option<u32>) {
    let pair = colors::pair(id, accent);
    COLORS.with_borrow_mut(|current| *current = (id == 0 || id > colors::MAX_PALETTE, pair));
}
#[inline]
pub fn resolve(c:u32)->u32{
    PALETTE.with(|p|match p.get(){
        Palette::Dark | Palette::Light if c >> 24 == 1 => c & 0x00ff_ffff,
        mode @ (Palette::Dark | Palette::Light) => COLORS.with_borrow(|(neutral, pair)| {
            let light = mode == Palette::Light;
            tone::resolve_tone(c, if light { &pair.light } else { &pair.dark }, light, *neutral)
        }),
        Palette::Contrast(bg,ink)=>{
            let l=(((c>>16)&255)*54+((c>>8)&255)*183+(c&255)*19)/256;
            if l>=96{ink}else{bg}
        }
    })
}

pub fn text_scale()->u16{TEXT_SCALE.with(Cell::get)}
pub fn set_text_scale(scale:u16){TEXT_SCALE.with(|s|s.set(if crate::visual_data::TEXT_SCALES.contains(&scale){scale}else{100}));}
pub fn on_accent(accent: u32) -> u32 {
    match accent {
        tone::ACCENT => tone::ON_ACCENT,
        tone::DANGER => tone::ON_DANGER,
        _ if crate::visual_data::contrast_candidate(resolve(accent),resolve(0),resolve(0xffffff)) => 0,
        _ => 0xffffff,
    }
}
pub unsafe fn refresh_current(){refresh(CHOICE.with(Cell::get));}
use windows_sys::Win32::UI::Controls::SetWindowTheme;
pub unsafe fn native_theme(hwnd:HWND){if hwnd.is_null(){return}let class=if high_contrast(){std::ptr::null()}else if wallpaper_allowed(){windows_sys::core::w!("DarkMode_Explorer")}else{windows_sys::core::w!("Explorer")};let _=SetWindowTheme(hwnd,class,std::ptr::null());}

pub fn set_compact_density(compact:bool){COMPACT_DENSITY.with(|v|v.set(compact));}
pub fn compact_density()->bool{COMPACT_DENSITY.with(Cell::get)}
pub fn chat_row_height() -> i32 {
    let base = if compact_density() { 46 } else { 56 };
    if text_scale() >= 125 { base + 6 } else { base }
}
pub fn history_gap(same_sender: bool) -> i32 {
    match (compact_density(), same_sender) {
        (true, true) => 2,
        (true, false) => 4,
        (false, true) => 3,
        (false, false) => 6,
    }
}
#[test]fn compact_density_geometry_preserves_readable_rows(){
    set_compact_density(false);assert_eq!(chat_row_height(),if text_scale()>=125 {62} else {56});assert_eq!((history_gap(true),history_gap(false)),(3,6));
    set_compact_density(true);assert_eq!(chat_row_height(),if text_scale()>=125 {52} else {46});assert_eq!((history_gap(true),history_gap(false)),(2,4));
    set_compact_density(false);
}

/// Shared native dialog styling for dialogs with standard Win32 controls.
/// Subclassing changes only rendering; BUTTON retains its Win32 role, text,
/// press/default state, tab order, mnemonic handling and notifications.
struct DialogTheme{bg:Cell<HBRUSH>,field:Cell<HBRUSH>,font:Cell<HFONT>}
impl Drop for DialogTheme{fn drop(&mut self){unsafe{
    for obj in [self.bg.get(),self.field.get(),self.font.get() as HBRUSH]{if !obj.is_null(){DeleteObject(obj);}}
}}}

unsafe fn dialog_font(dpi: i32) -> HFONT {
    let size = ((14*i32::from(text_scale())+50)/100).max(12);
    CreateFontW(-crate::gdi::scale(size,dpi),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,
        0,0,CLEARTYPE_QUALITY as u32,0,crate::gdi::text_face())
}

unsafe extern "system" fn replace_dialog_font(control: HWND, lp: isize) -> BOOL {
    let [old, new] = *(lp as *const [HFONT;2]);
    // Explicit fonts assigned by the form itself retain their own DPI policy.
    if SendMessageW(control,WM_GETFONT,0,0) as HFONT == old {
        SendMessageW(control,WM_SETFONT,new as usize,1);
    }
    1
}
pub(crate) unsafe fn dialog_caption(hwnd: HWND) {
    use windows_sys::Win32::Graphics::Dwm::*;
    let set = |attr: i32, value: u32| {
        let _ = DwmSetWindowAttribute(hwnd, attr as u32, (&value as *const u32).cast(), 4);
    };
    let color = |c| if high_contrast() { 0xffffffff } else { crate::gdi::rgb(c) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, wallpaper_allowed() as u32);
    set(DWMWA_CAPTION_COLOR, color(tone::BASE));
    set(DWMWA_TEXT_COLOR, color(tone::INK));
    set(DWMWA_BORDER_COLOR, color(tone::LINE));
}

unsafe fn dialog_colors(hwnd: HWND, d: &DialogTheme) {
    dialog_caption(hwnd);
    for (brush, c) in [(&d.bg, tone::BASE), (&d.field, tone::FIELD)] {
        let b = CreateSolidBrush(crate::gdi::rgb(c));
        if !b.is_null() {
            let old = brush.replace(b);
            if !old.is_null() { DeleteObject(old); }
        }
    }
}

unsafe fn standard_button(hwnd: HWND) -> bool {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    matches!(style & BS_TYPEMASK as u32, v if v == BS_PUSHBUTTON as u32 || v == BS_DEFPUSHBUTTON as u32)
        && style & (BS_ICON | BS_BITMAP) as u32 == 0
}

const DANGER_PROP: *const u16 = windows_sys::core::w!("Hadal.DialogDanger");

/// The caller owns the wording and semantics. Colour is only an additional cue.
pub(crate) unsafe fn dialog_danger(control: HWND, enabled: bool) {
    if control.is_null() { return }
    if enabled { SetPropW(control, DANGER_PROP, 1usize as HANDLE); }
    else { RemovePropW(control, DANGER_PROP); }
    InvalidateRect(control, std::ptr::null(), 0);
}

#[derive(Default)]
pub(crate) struct ButtonStyle {
    pub primary: bool,
    pub danger: bool,
    pub disabled: bool,
    pub hot: bool,
    pub pressed: bool,
    pub focused: bool,
}

impl ButtonStyle {
    fn colors(&self) -> (u32, u32) {
        use tone::*;
        if self.disabled { return (FIELD, SOFT) }
        match (self.danger, self.primary, self.pressed, self.hot) {
            (true, true, true, _) => (DANGER_CONTAINER, DANGER),
            (true, true, _, _) | (true, false, true, _) => (DANGER, ON_DANGER),
            (true, false, _, _) => (DANGER_CONTAINER, DANGER),
            (false, true, true, _) => (PICKED, ACCENT),
            (false, true, _, true) => (INK, ON_ACCENT),
            (false, true, _, _) => (ACCENT, ON_ACCENT),
            (false, false, true, _) => (PICKED, ACCENT),
            (false, false, _, true) => (HOVER, ACCENT),
            (false, false, _, _) => (FIELD, INK),
        }
    }

    /// Keep a full-size native hit area, including the transparent corners.
    pub(crate) unsafe fn paint(&self, dc: HDC, rect: RECT, dpi: i32) {
        use crate::gdi::{focused_button, rgb, rounded, scale};
        let (surface, ink) = self.colors();
        let radius = (rect.bottom - rect.top) / 2;
        if self.focused && !high_contrast() {
            let edge = if self.primary && !self.pressed { tone::INK }
                else if self.danger { tone::DANGER } else { tone::ACCENT };
            focused_button(dc, rect, surface, edge, scale(2,dpi));
        } else {
            rounded(dc, rect, radius, surface, tone::BASE);
            if self.focused {
                let mut r = rect;
                let inset = scale(3, dpi);
                InflateRect(&mut r, -inset, -inset);
                DrawFocusRect(dc, &r);
            }
        }
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if self.disabled && high_contrast() { GetSysColor(COLOR_GRAYTEXT) } else { rgb(ink) });
    }
}

unsafe fn paint_dialog_button(hwnd: HWND, dc: HDC) {
    use windows_sys::Win32::UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled}};
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let state = SendMessageW(hwnd, BM_GETSTATE, 0, 0) as u32;
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    let saved = SaveDC(dc);
    if saved == 0 { return }
    ButtonStyle {
        primary: style & BS_TYPEMASK as u32 == BS_DEFPUSHBUTTON as u32,
        danger: !GetPropW(hwnd, DANGER_PROP).is_null(),
        disabled: IsWindowEnabled(hwnd) == 0,
        pressed: state & BST_PUSHED != 0,
        hot: state & windows_sys::Win32::UI::Controls::BST_HOT != 0,
        focused: GetFocus() == hwnd,
    }.paint(dc, r, dpi);
    let font = SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT;
    SelectObject(dc, if font.is_null() { GetStockObject(DEFAULT_GUI_FONT) } else { font });
    let mut text = [0u16; 257];
    let len = GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32);
    InflateRect(&mut r, -crate::gdi::scale(6, dpi), 0);
    let multiline = style & BS_MULTILINE as u32 != 0;
    let flags = if multiline {
        let mut measured = r;
        DrawTextW(dc, text.as_ptr(), len, &mut measured, DT_CALCRECT | DT_WORDBREAK);
        r.top += ((r.bottom - measured.bottom) / 2).max(0);
        DT_WORDBREAK
    } else { DT_SINGLELINE | DT_VCENTER };
    DrawTextW(dc, text.as_ptr(), len, &mut r, DT_CENTER | DT_END_ELLIPSIS | flags);
    RestoreDC(dc, saved);
}
unsafe extern "system" fn dialog_button_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,_:usize)->isize{
    use windows_sys::Win32::UI::Shell::{DefSubclassProc,RemoveWindowSubclass};
    match msg{
        WM_PAINT=>{let mut ps:PAINTSTRUCT=std::mem::zeroed();let dc=BeginPaint(hwnd,&mut ps);paint_dialog_button(hwnd,dc);EndPaint(hwnd,&ps);0}
        WM_PRINTCLIENT=>{paint_dialog_button(hwnd,wp as HDC);0}
        WM_ERASEBKGND=>1,
        WM_NCDESTROY=>{RemoveWindowSubclass(hwnd,Some(dialog_button_proc),id);DefSubclassProc(hwnd,msg,wp,lp)}
        _=>{let result=DefSubclassProc(hwnd,msg,wp,lp);
            if matches!(msg,WM_SETFOCUS|WM_KILLFOCUS|WM_ENABLE|WM_SETTEXT|WM_SETFONT|BM_SETSTATE|BM_SETSTYLE|WM_LBUTTONDOWN|WM_LBUTTONUP|WM_KEYDOWN|WM_KEYUP|WM_THEMECHANGED){InvalidateRect(hwnd,std::ptr::null(),0);}
            result
        }
    }
}
unsafe extern "system" fn dialog_child(hwnd:HWND,lp:isize)->BOOL{
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    let d=&*(lp as *const DialogTheme);let mut class=[0u16;40];let n=GetClassNameW(hwnd,class.as_mut_ptr(),class.len()as i32);if n<=0{return 1}
    let class=String::from_utf16_lossy(&class[..n as usize]).to_ascii_lowercase();
    native_theme(hwnd);
    if matches!(class.as_str(),"static"|"edit"|"button"|"listbox"|"combobox"){
        let current=SendMessageW(hwnd,WM_GETFONT,0,0)as HFONT;
        if current.is_null()||current==GetStockObject(DEFAULT_GUI_FONT)as HFONT||current==GetStockObject(SYSTEM_FONT)as HFONT{let font=d.font.get();if !font.is_null(){SendMessageW(hwnd,WM_SETFONT,font as usize,0);}}
    }
    if class=="button"&&standard_button(hwnd){SetWindowSubclass(hwnd,Some(dialog_button_proc),0x48414442,0);}
    1
}
unsafe extern "system" fn dialog_theme_proc(hwnd:HWND,msg:u32,wp:usize,lp:isize,id:usize,data:usize)->isize{
    use windows_sys::Win32::UI::Shell::{DefSubclassProc,RemoveWindowSubclass};
    let d=&*(data as *const DialogTheme);
    match msg{
        WM_CTLCOLORDLG=>d.bg.get()as isize,
        WM_CTLCOLORSTATIC|WM_CTLCOLORBTN|WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX=>{
            let control = lp as HWND;
            let mut class = [0u16; 8];
            let field = matches!(msg, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX)
                || msg == WM_CTLCOLORSTATIC && GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) == 4
                    && class[..4].iter().zip(b"edit").all(|(c, b)| *c | 32 == u16::from(*b));
            let disabled = windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(control) == 0;
            let color = if disabled {
                if high_contrast() { GetSysColor(COLOR_GRAYTEXT) } else { crate::gdi::rgb(tone::SOFT) }
            } else if msg == WM_CTLCOLORSTATIC && !GetPropW(control, DANGER_PROP).is_null() {
                crate::gdi::rgb(tone::DANGER)
            } else { crate::gdi::rgb(tone::INK) };
            SetTextColor(wp as HDC, color);
            SetBkColor(wp as HDC,crate::gdi::rgb(if field { tone::FIELD } else { tone::BASE }));
            if field { d.field.get() as isize } else { d.bg.get() as isize }
        }
        WM_DPICHANGED => {
            let font = dialog_font(((wp & 0xffff) as i32).max(96));
            if !font.is_null() {
                let old = d.font.replace(font);
                if !old.is_null() {
                    let pair = [old,font];
                    EnumChildWindows(hwnd,Some(replace_dialog_font),pair.as_ptr() as isize);
                    DeleteObject(old);
                }
            }
            DefSubclassProc(hwnd,msg,wp,lp)
        }
        WM_THEMECHANGED|WM_SETTINGCHANGE|WM_SYSCOLORCHANGE=>{refresh_current();dialog_colors(hwnd,d);RedrawWindow(hwnd,std::ptr::null(),std::ptr::null_mut(),RDW_INVALIDATE|RDW_ERASE|RDW_ALLCHILDREN);DefSubclassProc(hwnd,msg,wp,lp)}
        WM_NCDESTROY=>{RemoveWindowSubclass(hwnd,Some(dialog_theme_proc),id);let result=DefSubclassProc(hwnd,msg,wp,lp);drop(Box::from_raw(data as *mut DialogTheme));result}
        _=>DefSubclassProc(hwnd,msg,wp,lp)
    }
}
pub(crate) unsafe fn dialog_theme(hwnd:HWND){
    use windows_sys::Win32::UI::{HiDpi::GetDpiForWindow,Shell::{GetWindowSubclass,SetWindowSubclass}};
    if hwnd.is_null(){return}
    let mut existing=0;if GetWindowSubclass(hwnd,Some(dialog_theme_proc),0x48414444,&mut existing)!=0{return}
    let dpi=GetDpiForWindow(hwnd).max(96)as i32;
    let font=dialog_font(dpi);
    let d=Box::new(DialogTheme{bg:Cell::new(std::ptr::null_mut()),field:Cell::new(std::ptr::null_mut()),font:Cell::new(font)});
    dialog_colors(hwnd,&d);
    if d.bg.get().is_null()||d.field.get().is_null(){return}
    let raw=Box::into_raw(d);
    if SetWindowSubclass(hwnd,Some(dialog_theme_proc),0x48414444,raw as usize)==0{drop(Box::from_raw(raw));return}
    EnumChildWindows(hwnd,Some(dialog_child),raw as isize);
}

#[test]fn native_dialog_control_colors_follow_dark_light_and_high_contrast_without_activation(){
    unsafe{
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        let instance=GetModuleHandleW(std::ptr::null());
        for palette in [Palette::Dark,Palette::Light,Palette::Contrast(0x000000,0xffff00)]{
            PALETTE.with(|c|c.set(palette));
            let h=CreateWindowExW(0,windows_sys::core::w!("STATIC"),std::ptr::null(),WS_POPUP,0,0,240,120,std::ptr::null_mut(),std::ptr::null_mut(),instance,std::ptr::null());assert!(!h.is_null());
            let e=CreateWindowExW(0,windows_sys::core::w!("EDIT"),std::ptr::null(),WS_CHILD|WS_TABSTOP,8,8,200,25,h,1 as HMENU,instance,std::ptr::null());
            let b=CreateWindowExW(0,windows_sys::core::w!("BUTTON"),windows_sys::core::w!("Закрыть"),WS_CHILD|WS_TABSTOP|BS_DEFPUSHBUTTON as u32,120,40,90,30,h,2 as HMENU,instance,std::ptr::null());assert!(!e.is_null()&&!b.is_null());
            dialog_theme(h);
            assert_eq!(IsWindowVisible(h),0);
            let dc=GetDC(h);let brush=SendMessageW(h,WM_CTLCOLOREDIT,dc as usize,e as isize)as HBRUSH;assert!(!brush.is_null());let mut lb:LOGBRUSH=std::mem::zeroed();assert_ne!(GetObjectW(brush,std::mem::size_of::<LOGBRUSH>()as i32,(&mut lb as *mut LOGBRUSH).cast()),0);
            assert_eq!(lb.lbColor,crate::gdi::rgb(tone::FIELD));assert_eq!(GetTextColor(dc),crate::gdi::rgb(tone::INK));
            let label=CreateWindowExW(0,windows_sys::core::w!("STATIC"),windows_sys::core::w!("Ошибка"),WS_CHILD,8,72,160,20,h,3 as HMENU,instance,std::ptr::null());
            assert!(!label.is_null());
            for enabled in [true,false] {
                dialog_danger(label,enabled);
                SendMessageW(h,WM_CTLCOLORSTATIC,dc as usize,label as isize);
                assert_eq!(GetTextColor(dc),crate::gdi::rgb(if enabled { tone::DANGER } else { tone::INK }));
            }
            let custom = GetStockObject(DEFAULT_GUI_FONT);
            SendMessageW(label,WM_SETFONT,custom as usize,0);
            let bounds = RECT {left:0,top:0,right:360,bottom:180};
            SendMessageW(h,WM_DPICHANGED,144*0x10001,(&bounds as *const RECT) as isize);
            let resized = SendMessageW(e,WM_GETFONT,0,0) as HFONT;
            let mut description: LOGFONTW = std::mem::zeroed();
            assert_ne!(GetObjectW(resized,size_of::<LOGFONTW>() as i32,(&mut description as *mut LOGFONTW).cast()),0);
            assert_eq!(description.lfHeight,-crate::gdi::scale((14*i32::from(text_scale())+50)/100,144));
            assert_eq!(SendMessageW(label,WM_GETFONT,0,0) as HFONT,custom);
            assert_eq!(GetWindowLongPtrW(b,GWL_STYLE)as u32&BS_TYPEMASK as u32,BS_DEFPUSHBUTTON as u32);
            ReleaseDC(h,dc);DestroyWindow(h);
        }
        PALETTE.with(|c|c.set(Palette::Dark));
    }
}

#[test]
fn theme_contrast_on_surfaces_and_button_states() {
    use crate::visual_data::contrast;
    use tone::*;
    let before = PALETTE.with(Cell::get);
    for palette in [Palette::Dark, Palette::Light, Palette::Contrast(0,0xffff00), Palette::Contrast(0xffffff,0)] {
        PALETTE.with(|c| c.set(palette));
        let check = |fg, bg| {
            let ratio = contrast(resolve(fg), resolve(bg));
            assert!(ratio >= 4.5, "{fg:06x} over {bg:06x}, contrast {ratio:.2}");
            ratio
        };
        let mut minimum = 21f64;
        for bg in [BASE, RAIL, WALL, BUBBLE, FIELD, PICKED, OWN, MENU, HOVER] {
            for fg in [INK, SECONDARY, SOFT, ACCENT, DANGER, 0x83c5ff] {
                minimum = minimum.min(check(fg, bg));
            }
        }
        for color in [0x304866,0x344f45,0x4b4267,0x5c4039,0x594054,0x2f4f59,0x4e5040,0x404969] {
            check(INK,color);
        }
        for fg in [0xff8989,0xffaf65,0xc0a1ff,0x71dca6,0x64dbe0,0x79baff,0xff86bf] {
            for bg in [BUBBLE, OWN] { check(fg, bg); }
        }
        for i in 0..32 {
            let style = ButtonStyle {
                primary: i&1 != 0, danger: i&2 != 0, disabled: i&4 != 0,
                hot: i&8 != 0, pressed: i&16 != 0, focused: false,
            };
            let (bg, fg) = style.colors();
            check(fg, bg);
        }
        for color in [0,0x343434,0x808080,0xf5c479,0xffffff] {
            let fixed = fixed_rgb(color);
            if !high_contrast() { assert_eq!(resolve(fixed), color); }
            check(on_accent(fixed),fixed);
        }
        eprintln!("surface #{:06x}, minimum {minimum:.2}:1, primary {:.2}:1", resolve(BASE), check(ON_ACCENT, ACCENT));
    }
    PALETTE.with(|c| c.set(before));
}

#[test]
fn selected_colors_survive_scheme_changes_and_yield_to_system_contrast() {
    use tone::*;
    let before = PALETTE.with(Cell::get);
    let original = COLORS.with_borrow(|p| *p);
    for id in 0..=colors::MAX_PALETTE {
        for accent in [None, Some(0x000000), Some(0xffffff), Some(0xec0055), Some(0x00ed84)] {
            set_colors(id, accent);
            let pair = colors::pair(id, accent);
            for (mode, scheme) in [(Palette::Dark, pair.dark), (Palette::Light, pair.light)] {
                PALETTE.with(|c| c.set(mode));
                assert_eq!(resolve(BASE), scheme.base);
                assert_eq!(resolve(ACCENT), scheme.accent);
                assert_eq!(resolve(ON_ACCENT), scheme.on_accent);
                assert_eq!(resolve(fixed_rgb(ACCENT)), ACCENT);
                let check = |fg, bg| {
                    let ratio = crate::visual_data::contrast(resolve(fg), resolve(bg));
                    assert!(ratio >= 4.5, "{id} {accent:?}: {fg:06x} over {bg:06x} {ratio:.2}");
                };
                for bg in [BASE, RAIL, WALL, BUBBLE, FIELD, PICKED, OWN, MENU, HOVER] {
                    for fg in [INK, SECONDARY, SOFT, ACCENT, DANGER, 0x83c5ff] { check(fg, bg); }
                }
                for fg in [0xff8989, 0xffaf65, 0xc0a1ff, 0x71dca6, 0x64dbe0, 0x79baff, 0xff86bf] {
                    for bg in [BUBBLE, OWN] { check(fg, bg); }
                }
                for color in [0x304866,0x344f45,0x4b4267,0x5c4039,0x594054,0x2f4f59,0x4e5040,0x404969] {
                    check(INK, color);
                }
            }
            PALETTE.with(|c| c.set(Palette::Contrast(0, 0xffff00)));
            assert_eq!(resolve(ACCENT), 0xffff00);
            assert_eq!(resolve(ON_ACCENT), 0);
            assert_eq!(resolve(fixed_rgb(0xffffff)), 0xffff00);
            assert_eq!(resolve(BASE), 0);
        }
    }
    COLORS.with_borrow_mut(|p| *p = original);
    PALETTE.with(|c| c.set(before));
}

#[test]
fn pill_pixels_mirror_and_blend_resolved_colors_at_native_dpi() {
    unsafe {
        let before = PALETTE.with(Cell::get);
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 256;
        info.bmiHeader.biHeight = -144;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(screen,&info,DIB_RGB_COLORS,&mut bits,std::ptr::null_mut(),0);
        assert!(!dc.is_null() && !bitmap.is_null() && !bits.is_null());
        let old = SelectObject(dc,bitmap);
        for palette in [Palette::Dark,Palette::Light] {
            PALETTE.with(|c| c.set(palette));
            let fill = resolve(tone::ACCENT);
            let bg = resolve(tone::BASE);
            for dpi in [96,120,144,192] {
                let g = crate::gdi::Geo::from_pixels(256,144,dpi);
                let r = g.rect(2,2,118,48);
                crate::gdi::rounded(dc,r,g.s(24),tone::ACCENT,tone::BASE);
                GdiFlush();
                let px = |x:i32,y:i32| *bits.cast::<u32>().add((y*256+x) as usize)&0x00ff_ffff;
                let mut mixed = 0;
                for y in 0..g.s(24) {
                    for x in 0..g.s(24) {
                        let c = px(r.left+x,r.top+y);
                        assert_eq!(c,px(r.right-1-x,r.top+y));
                        assert_eq!(c,px(r.left+x,r.bottom-1-y));
                        assert_eq!(c,px(r.right-1-x,r.bottom-1-y));
                        if c != fill && c != bg { mixed += 1; }
                        for shift in [0,8,16] {
                            let a = (fill>>shift)&255;
                            let b = (bg>>shift)&255;
                            assert!((a.min(b)..=a.max(b)).contains(&((c>>shift)&255)));
                        }
                    }
                }
                assert!(mixed > 0);
                assert_eq!(px(r.left,r.top),bg);
                assert_eq!(px((r.left+r.right)/2,r.top),fill);
            }
        }
        SelectObject(dc,old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(),screen);
        PALETTE.with(|c| c.set(before));
    }
}
