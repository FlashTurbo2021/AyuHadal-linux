//! Pure contracts for Explorer callback versions and the close-to-tray default.
//! Kept independent of Win32 so migrations and event routing can be tested on
//! hosts that do not run the Windows shell.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Event{Ignore,Restore,Menu}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Close{Exit,Hide,Minimize}
/// Legacy v1 settings were saved with close_to_tray=false even if the user
/// never changed that switch. Build17's v2 establishes a new default; only a
/// recorded v2 choice can opt out of it.
pub fn close_preference(version:u64,explicit:Option<bool>)->bool{if version<=1{true}else{explicit.unwrap_or(true)}}
pub fn close_action(enabled:bool,explicit_exit:bool,icon_confirmed:bool)->Close{if explicit_exit||!enabled{Close::Exit}else if icon_confirmed{Close::Hide}else{Close::Minimize}}
/// NIN_SELECT, NIN_KEYSELECT, NIN_BALLOONUSERCLICK, WM_LBUTTONUP/DBLCLK,
/// WM_CONTEXTMENU and WM_RBUTTONUP are the shell's actual Win32 constants.
/// In version 4 the icon ID is HIWORD(lParam), event LOWORD(lParam); for
/// legacy callbacks wParam is the icon ID. Explorer implementations may send
/// both a mouse event and its NIN/menu counterpart; the GUI deduplicates those.
pub fn callback(version4:bool,w:usize,l:isize,id:u32)->Event{let event=if version4{(l as u32)&0xffff}else{l as u32};let icon=if version4{(l as u32)>>16}else{w as u32};if icon!=id{return Event::Ignore}match event{0x0400|0x0401|0x0405|0x0202|0x0203=>Event::Restore,0x007b|0x0205=>Event::Menu,_=>Event::Ignore}}
#[cfg(test)]mod tests{use super::*;
 #[test]fn migration_never_overrides_a_new_explicit_choice(){assert!(close_preference(1,None));assert!(close_preference(1,Some(false)));assert!(close_preference(1,Some(true)));assert!(close_preference(2,None));assert!(!close_preference(2,Some(false)));assert!(close_preference(2,Some(true)));}
 #[test]fn close_never_exits_when_tray_requested_without_confirmed_icon(){assert_eq!(close_action(true,false,true),Close::Hide);assert_eq!(close_action(true,false,false),Close::Minimize);assert_eq!(close_action(true,true,true),Close::Exit);assert_eq!(close_action(true,true,false),Close::Exit);assert_eq!(close_action(false,false,true),Close::Exit);}
 #[test]fn v4_and_legacy_left_restore_right_menu(){for event in [0x0400,0x0401,0x0405,0x0202,0x0203]{assert_eq!(callback(true,0,((1u32<<16)|event)as isize,1),Event::Restore);assert_eq!(callback(false,1,event as isize,1),Event::Restore);}for event in [0x007b,0x0205]{assert_eq!(callback(true,0,((1u32<<16)|event)as isize,1),Event::Menu);assert_eq!(callback(false,1,event as isize,1),Event::Menu);}assert_eq!(callback(true,0,((2u32<<16)|0x0202)as isize,1),Event::Ignore);assert_eq!(callback(false,2,0x0205,1),Event::Ignore);assert_eq!(callback(true,0,((1u32<<16)|0x0200)as isize,1),Event::Ignore);}
}
