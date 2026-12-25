//! Installer/current-user shell identity for native Windows notifications.
//! The activation URI carries only an opaque, single-use, session token.
use std::{path::Path,ptr::{null,null_mut},os::windows::ffi::OsStrExt};
use windows_sys::{Win32::{Foundation::*,System::Registry::*}};
pub const APP_ID:&str="KPKH.Hadal.Desktop";
pub const URI_PREFIX:&str="hadal-notice://open/";
const ROOT:&str=r"Software\Classes\hadal-notice";
const OWNER:&str="HadalNativeNotificationProtocol";
fn wide(v:&str)->Vec<u16>{v.encode_utf16().chain([0]).collect()}
type Result<T>=std::result::Result<T,String>;
struct Key(HKEY);impl Drop for Key{fn drop(&mut self){unsafe{RegCloseKey(self.0);}}}
fn path(suffix:&str)->String{format!("{ROOT}{suffix}")}
fn open(suffix:&str,write:bool)->Result<Option<Key>>{let mut h=null_mut();let rc=unsafe{RegOpenKeyExW(HKEY_CURRENT_USER,wide(&path(suffix)).as_ptr(),0,KEY_QUERY_VALUE|if write{KEY_SET_VALUE}else{0},&mut h)};
 if rc==ERROR_FILE_NOT_FOUND{return Ok(None)}if rc!=ERROR_SUCCESS{return Err(format!("Регистрация уведомлений Windows недоступна ({rc})."))}Ok(Some(Key(h)))}
fn new(suffix:&str)->Result<Key>{let mut h=null_mut();let mut disposition=0;let rc=unsafe{RegCreateKeyExW(HKEY_CURRENT_USER,wide(&path(suffix)).as_ptr(),0,null_mut(),0,KEY_QUERY_VALUE|KEY_SET_VALUE,null(),&mut h,&mut disposition)};if rc!=ERROR_SUCCESS{return Err(format!("Не удалось зарегистрировать уведомления ({rc})."))}Ok(Key(h))}
fn get(key:&Key,name:&str)->Result<Option<Vec<u16>>>{let mut b=vec![0u16;32768];let mut len=(b.len()*2)as u32;let mut kind=0;let rc=unsafe{RegQueryValueExW(key.0,wide(name).as_ptr(),null_mut(),&mut kind,b.as_mut_ptr().cast(),&mut len)};if rc==ERROR_FILE_NOT_FOUND{return Ok(None)}if rc!=ERROR_SUCCESS||kind!=REG_SZ||len==0||len%2!=0||len as usize>b.len()*2{return Err("Неизвестная регистрация URI; не изменена.".into())}b.truncate(len as usize/2);Ok(Some(b))}
fn put(k:&Key,name:&str,value:&[u16])->Result<()>{let rc=unsafe{RegSetValueExW(k.0,wide(name).as_ptr(),0,REG_SZ,value.as_ptr().cast(),(value.len()*2)as u32)};if rc!=ERROR_SUCCESS{return Err(format!("Регистрация URI не сохранена ({rc})."))}Ok(())}
fn command(exe:&Path)->Result<Vec<u16>>{let units:Vec<u16>=exe.as_os_str().encode_wide().collect();if !exe.is_absolute()||units.len()>32000||units.iter().any(|c|matches!(*c,0|10|13|34)){return Err("Недопустимый путь Hadal.".into())}let mut b=vec![34];b.extend(units);b.extend("\" --toast-uri \"%1\"".encode_utf16());b.push(0);Ok(b)}
pub fn reply_token(uri:&str)->Option<&str>{let v=uri.strip_prefix("hadal-notice://reply/")?;(v.len()==32&&v.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))).then_some(v)}
pub fn token(uri:&str)->Option<&str>{let v=uri.strip_prefix(URI_PREFIX)?;(v.len()==32&&v.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))).then_some(v)}
pub fn registered(exe:&Path)->bool{
 let Ok(Some(root))=open("",false)else{return false};let Ok(Some(cmd))=open(r"\shell\open\command",false)else{return false};
 get(&root,"HadalOwner").ok().flatten()==Some(wide(OWNER))&&get(&root,"URL Protocol").ok().flatten()==Some(vec![0])&&get(&cmd,"").ok().flatten()==command(exe).ok()
}
pub fn register(exe:&Path)->Result<()>{
 let cmd=command(exe)?;
 if let Some(k)=open("",false)?{
   if get(&k,"HadalOwner")?!=Some(wide(OWNER)){return Err("URI hadal-notice принадлежит другой программе.".into())}
   if let Some(old)=open(r"\shell\open\command",false)?{if get(&old,"")?.is_some_and(|v|v!=cmd){return Err("URI уведомлений принадлежит другой установке Hadal.".into())}}
 }
 let root=new("")?;put(&root,"HadalOwner",&wide(OWNER))?;put(&root,"",&wide("URL:Hadal уведомления"))?;put(&root,"URL Protocol",&[0])?;
 let key=new(r"\shell\open\command")?;put(&key,"",&cmd)?;
 if !registered(exe){return Err("Windows не подтвердила регистрацию URI.".into())}Ok(())
}
pub fn unregister(exe:&Path)->Result<()>{
 if !registered(exe){return Ok(())}
 // Remove exact known values before deleting only empty keys. No recursive
 // deletion of a user's URI registrations or foreign extensions.
 for (suffix,names) in [(r"\shell\open\command",&[""][..]),("",&["HadalOwner","URL Protocol",""][..])]{
   if let Some(k)=open(suffix,true)?{for name in names{unsafe{RegDeleteValueW(k.0,wide(name).as_ptr());}}}
 }
 for suffix in [r"\shell\open\command",r"\shell\open",r"\shell",""]{
   if let Some(k)=open(suffix,false)?{let mut children=0;let mut values=0;let rc=unsafe{RegQueryInfoKeyW(k.0,null_mut(),null_mut(),null_mut(),&mut children,null_mut(),null_mut(),&mut values,null_mut(),null_mut(),null_mut(),null_mut())};drop(k);
      if rc==ERROR_SUCCESS&&children==0&&values==0{unsafe{RegDeleteKeyW(HKEY_CURRENT_USER,wide(&path(suffix)).as_ptr());}}
   }
 }
 Ok(())
}
#[test]fn token_is_opaque_and_strict(){assert!(token("hadal-notice://open/0123456789abcdef0123456789abcdef").is_some());for bad in ["hadal-notice://open/1","hadal-notice://open/0123456789abcdef0123456789abcdef?chat=4","https://example.com","hadal-notice://open/0123456789abcdef0123456789abcdeF"]{assert!(token(bad).is_none());}}
