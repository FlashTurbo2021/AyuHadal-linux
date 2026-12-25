//! Optional per-user Startup Apps registration. No administrator access,
//! background services, scheduler, or credentials. Only the exact value
//! belonging to this installation can be changed or removed.
use std::{path::Path,ptr::{null,null_mut},os::windows::ffi::OsStrExt};
use windows_sys::{core::w,Win32::{Foundation::*,System::Registry::*}};
type Result<T>=std::result::Result<T,String>;
const KEY:*const u16=w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME:*const u16=w!("HadalDesktop");
struct Key(HKEY);
impl Drop for Key{fn drop(&mut self){unsafe{RegCloseKey(self.0);}}}
fn expected(exe:&Path,tray:bool)->Result<Vec<u16>>{
    if !exe.is_absolute(){return Err("Путь Hadal не абсолютный.".into())}
    let units:Vec<u16>=exe.as_os_str().encode_wide().collect();
    if units.is_empty()||units.len()>32000||units.iter().any(|c|matches!(*c,0|34|10|13)){return Err("Недопустимый путь Hadal.".into())}
    let mut cmd=vec![34];cmd.extend(units);cmd.extend(if tray{"\" --start-in-tray"}else{"\" --start-visible"}.encode_utf16());cmd.push(0);Ok(cmd)
}
fn open(write:bool)->Result<Option<Key>>{unsafe{
    let mut h=null_mut();let access=KEY_QUERY_VALUE|if write{KEY_SET_VALUE}else{0};
    let status=RegOpenKeyExW(HKEY_CURRENT_USER,KEY,0,access,&mut h);
    if status==ERROR_FILE_NOT_FOUND{return Ok(None)}
    if status!=ERROR_SUCCESS{return Err(format!("Автозапуск недоступен ({status})."))}Ok(Some(Key(h)))
}}
fn value(key:&Key)->Result<Option<Vec<u16>>>{unsafe{
    let mut data=vec![0u16;32768];let mut len=(data.len()*2)as u32;let mut kind=0;
    let rc=RegQueryValueExW(key.0,NAME,null_mut(),&mut kind,data.as_mut_ptr().cast(),&mut len);
    if rc==ERROR_FILE_NOT_FOUND{return Ok(None)}
    if rc!=ERROR_SUCCESS||kind!=REG_SZ||len==0||len%2!=0||len as usize>data.len()*2{return Err("Обнаружена неизвестная запись автозапуска; не изменена.".into())}
    data.truncate(len as usize/2);Ok(Some(data))
}}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Mode{Off,Window,Tray}
pub fn mode(exe:&Path)->Result<Mode>{let tray=expected(exe,true)?;let window=expected(exe,false)?;let Some(key)=open(false)?else{return Ok(Mode::Off)};match value(&key)?{None=>Ok(Mode::Off),Some(v) if v==tray=>Ok(Mode::Tray),Some(v) if v==window=>Ok(Mode::Window),_=>Err("Автозапуск уже относится к другой копии Hadal.".into())}}
pub fn set(exe:&Path,on:Mode)->Result<()>{
    let tray=expected(exe,true)?;let window=expected(exe,false)?;let cmd=if on==Mode::Tray{&tray}else{&window};
    let key=if let Some(k)=open(true)?{k}else if on==Mode::Off{return Ok(())}else{unsafe{let mut h=null_mut();let rc=RegCreateKeyExW(HKEY_CURRENT_USER,KEY,0,null_mut(),0,KEY_QUERY_VALUE|KEY_SET_VALUE,null(),&mut h,null_mut());if rc!=ERROR_SUCCESS{return Err(format!("Не удалось открыть автозапуск ({rc})."))}Key(h)}};
    let old=value(&key)?;if old.as_ref().is_some_and(|v|*v!=tray&&*v!=window){return Err("Чужая запись автозапуска сохранена.".into())}
    let rc=unsafe{if on!=Mode::Off{RegSetValueExW(key.0,NAME,0,REG_SZ,cmd.as_ptr().cast(),(cmd.len()*2)as u32)}else if old.is_some(){RegDeleteValueW(key.0,NAME)}else{ERROR_SUCCESS}};
    if rc!=ERROR_SUCCESS{return Err(format!("Не удалось изменить автозапуск ({rc})."))}Ok(())
}
pub fn remove_managed(exe:&Path)->Result<bool>{match mode(exe){Ok(Mode::Tray|Mode::Window)=>{set(exe,Mode::Off)?;Ok(true)},Ok(Mode::Off)=>Ok(false),Err(e)=>Err(e)}}
#[test]fn quoted_unicode_executable_and_tray_argument(){let p=Path::new(r"C:\Программы\Hadal\Hadal.exe");let cmd=expected(p,true).unwrap();assert_eq!(String::from_utf16(&cmd[..cmd.len()-1]).unwrap(),r#""C:\Программы\Hadal\Hadal.exe" --start-in-tray"#);}
