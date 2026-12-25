//! Windows visual preferences are sampled on startup and broadcast change.
//! All numbers passed as colors in the existing canvas remain semantic dark
//! palette values; the final raster boundary resolves them for this mode.
use std::cell::Cell;
use windows_sys::Win32::{Foundation::*,Graphics::Gdi::*,UI::WindowsAndMessaging::*};
#[derive(Clone,Copy,PartialEq,Eq)] enum Palette{Dark,Light,Contrast(u32,u32)}
thread_local!{
    static PALETTE:Cell<Palette>=const{Cell::new(Palette::Dark)};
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
pub fn resolve(c:u32)->u32{
    PALETTE.with(|p|match p.get(){
        Palette::Dark=>c,
        Palette::Light=>{
            let l=(((c>>16)&255)*54+((c>>8)&255)*183+(c&255)*19)/256;
            (255-l)*0x010101
        }
        Palette::Contrast(bg,ink)=>{
            let l=(((c>>16)&255)*54+((c>>8)&255)*183+(c&255)*19)/256;
            if l>=96{ink}else{bg}
        }
    })
}

pub fn text_scale()->u16{TEXT_SCALE.with(Cell::get)}
pub fn set_text_scale(scale:u16){TEXT_SCALE.with(|s|s.set(if crate::visual_data::TEXT_SCALES.contains(&scale){scale}else{100}));}
pub fn on_accent(accent:u32)->u32{if crate::visual_data::contrast_candidate(resolve(accent),resolve(0x101010),resolve(0xffffff)){0x101010}else{0xffffff}}
pub unsafe fn refresh_current(){refresh(CHOICE.with(Cell::get));}
#[link(name="uxtheme")]extern "system"{fn SetWindowTheme(hwnd:HWND,sub:*const u16,ids:*const u16)->i32;}
pub unsafe fn native_theme(hwnd:HWND){if hwnd.is_null(){return}let class=if high_contrast(){std::ptr::null()}else if wallpaper_allowed(){windows_sys::core::w!("DarkMode_Explorer")}else{windows_sys::core::w!("Explorer")};let _=SetWindowTheme(hwnd,class,std::ptr::null());}

pub fn set_compact_density(compact:bool){COMPACT_DENSITY.with(|v|v.set(compact));}
pub fn compact_density()->bool{COMPACT_DENSITY.with(Cell::get)}
pub fn chat_row_height()->i32{if compact_density(){62}else{70}}
pub fn history_gap(same_sender:bool)->i32{match (compact_density(),same_sender){(true,true)=>3,(true,false)=>8,(false,true)=>4,(false,false)=>12}}
#[test]fn compact_density_geometry_preserves_readable_rows(){
    set_compact_density(false);assert_eq!(chat_row_height(),70);assert_eq!(history_gap(false),12);
    set_compact_density(true);assert_eq!(chat_row_height(),62);assert_eq!(history_gap(true),3);assert_eq!(history_gap(false),8);
    set_compact_density(false);
}

/// Shared native dialog styling for dialogs with standard Win32 controls.
/// Subclassing changes only rendering; BUTTON retains its Win32 role, text,
/// press/default state, tab order, mnemonic handling and notifications.
struct DialogTheme{bg:Cell<HBRUSH>,field:Cell<HBRUSH>,font:Cell<HFONT>}
impl Drop for DialogTheme{fn drop(&mut self){unsafe{
    for obj in [self.bg.get(),self.field.get(),self.font.get() as HBRUSH]{if !obj.is_null(){DeleteObject(obj);}}
}}}
unsafe fn dialog_colors(hwnd:HWND,d:&DialogTheme){
    use windows_sys::Win32::Graphics::Dwm::*;
    let set=|attr:i32,value:u32|{let _=DwmSetWindowAttribute(hwnd,attr as u32,(&value as *const u32).cast(),4);};
    set(DWMWA_USE_IMMERSIVE_DARK_MODE,wallpaper_allowed()as u32);set(DWMWA_CAPTION_COLOR,if high_contrast(){0xffffffff}else{crate::gdi::rgb(0x191919)});set(DWMWA_TEXT_COLOR,if high_contrast(){0xffffffff}else{crate::gdi::rgb(0xf3f3f3)});
    for (brush,c) in [(&d.bg,0x191919),(&d.field,0x292929)]{let b=CreateSolidBrush(crate::gdi::rgb(c));if !b.is_null(){let old=brush.replace(b);if !old.is_null(){DeleteObject(old);}}}
}
unsafe fn standard_button(hwnd:HWND)->bool{let style=GetWindowLongPtrW(hwnd,GWL_STYLE)as u32;matches!(style&BS_TYPEMASK as u32,v if v==BS_PUSHBUTTON as u32||v==BS_DEFPUSHBUTTON as u32)&&style&(BS_ICON|BS_BITMAP)as u32==0}
unsafe fn paint_dialog_button(hwnd:HWND,dc:HDC){
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus,IsWindowEnabled};
    let mut r:RECT=std::mem::zeroed();GetClientRect(hwnd,&mut r);
    let enabled=IsWindowEnabled(hwnd)!=0;let state=SendMessageW(hwnd,BM_GETSTATE,0,0)as u32;let pressed=state&BST_PUSHED!=0;let default=(GetWindowLongPtrW(hwnd,GWL_STYLE)as u32&BS_TYPEMASK as u32)==BS_DEFPUSHBUTTON as u32;
    let hot=state&windows_sys::Win32::UI::Controls::BST_HOT!=0;let surface=if pressed{0x515151}else if default{if hot{0xf2f2f2}else{0xe0e0e0}}else if hot{0x454545}else{0x353535};let color=if !enabled{GetSysColor(COLOR_GRAYTEXT)}else if default&&!pressed{crate::gdi::rgb(on_accent(surface))}else{crate::gdi::rgb(0xf2f2f2)};
    let saved=SaveDC(dc);SetDCBrushColor(dc,crate::gdi::rgb(surface));FillRect(dc,&r,GetStockObject(DC_BRUSH));SetDCBrushColor(dc,if high_contrast(){GetSysColor(COLOR_WINDOWTEXT)}else{crate::gdi::rgb(if default{0xd0d0d0}else{0x888888})});FrameRect(dc,&r,GetStockObject(DC_BRUSH));
    SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,color);
    let font=SendMessageW(hwnd,WM_GETFONT,0,0)as HFONT;if !font.is_null(){SelectObject(dc,font);}else{SelectObject(dc,GetStockObject(DEFAULT_GUI_FONT));}
    let mut text=[0u16;257];let len=GetWindowTextW(hwnd,text.as_mut_ptr(),text.len()as i32);
    InflateRect(&mut r,-4,-2);let _=DrawTextW(dc,text.as_ptr(),len,&mut r,DT_CENTER|DT_VCENTER|DT_SINGLELINE|DT_END_ELLIPSIS);
    if GetFocus()==hwnd{DrawFocusRect(dc,&r);}
    RestoreDC(dc,saved);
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
            let mut class=[0u16;16];let n=GetClassNameW(lp as HWND,class.as_mut_ptr(),class.len()as i32);
            let name=String::from_utf16_lossy(&class[..n.max(0)as usize]).to_ascii_lowercase();
            let field=matches!(msg,WM_CTLCOLOREDIT|WM_CTLCOLORLISTBOX)||name=="edit";
            SetTextColor(wp as HDC,if windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(lp as HWND)==0{GetSysColor(COLOR_GRAYTEXT)}else{crate::gdi::rgb(0xf3f3f3)});
            SetBkColor(wp as HDC,crate::gdi::rgb(if field{0x292929}else{0x191919}));if field{d.field.get()as isize}else{d.bg.get()as isize}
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
    let font=CreateFontW(-crate::gdi::scale(((14*i32::from(text_scale())+50)/100).max(12),dpi),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,0,0,crate::gdi::text_face());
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
            assert_eq!(lb.lbColor,crate::gdi::rgb(0x292929));assert_eq!(GetTextColor(dc),crate::gdi::rgb(0xf3f3f3));
            assert_eq!(GetWindowLongPtrW(b,GWL_STYLE)as u32&BS_TYPEMASK as u32,BS_DEFPUSHBUTTON as u32);
            ReleaseDC(h,dc);DestroyWindow(h);
        }
        PALETTE.with(|c|c.set(Palette::Dark));
    }
}
