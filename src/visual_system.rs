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
pub fn history_gap(same_sender:bool)->i32{match (compact_density(),same_sender){(true,true)=>3,(true,false)=>7,(false,true)=>6,(false,false)=>13}}
#[test]fn compact_density_geometry_preserves_readable_rows(){
    set_compact_density(false);assert_eq!(chat_row_height(),70);assert_eq!(history_gap(false),13);
    set_compact_density(true);assert_eq!(chat_row_height(),62);assert_eq!(history_gap(true),3);assert_eq!(history_gap(false),7);
    set_compact_density(false);
}
