//! Downloads requested through the Mini Apps API, not WebView's arbitrary
//! download manager. The caller must receive Telegram's checkWebAppFileDownload
//! approval and a native per-file user confirmation before starting a job.
//! Never forward cookies, credentials, referrer, Telegram init data or automatic
//! redirects. Store in a new file, publish only a complete download.
use serde_json::Value;
use std::{ffi::c_void,fs::{self,OpenOptions},io::Write,os::windows::{ffi::OsStrExt,fs::OpenOptionsExt,io::AsRawHandle},path::{Component,Path,PathBuf,Prefix},ptr::{null,null_mut},sync::{Arc,atomic::{AtomicBool,AtomicU64,AtomicUsize,Ordering}},thread,time::{Duration,Instant}};
use windows_sys::Win32::{Foundation::{HWND,GENERIC_WRITE},Storage::FileSystem::{DELETE,FILE_FLAG_DELETE_ON_CLOSE,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE,FILE_SHARE_DELETE,FILE_DISPOSITION_INFO,FILE_DISPOSITION_INFO_EX,FILE_DISPOSITION_FLAG_ON_CLOSE,FILE_RENAME_INFO,FileDispositionInfo,FileDispositionInfoEx,FileRenameInfo,GetDriveTypeW,SetFileInformationByHandle},UI::{Controls::Dialogs::*,WindowsAndMessaging::*}};
use windows_sys::core::w;

const MAX_SIZE:u64=4*1024*1024*1024;
const MAX_TIME:Duration=Duration::from_secs(60*60);
#[derive(Clone,Debug,PartialEq,Eq)]
pub(super) struct Spec{pub url:String,pub name:String,pub origin:String,host:String,port:u16,object:String}
impl Drop for Spec{fn drop(&mut self){crate::config::wipe(&mut self.url);crate::config::wipe(&mut self.object);}}
fn device(name:&str)->bool{
 let stem=name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
 matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$"|"CLOCK$")||
 stem.strip_prefix("COM").or_else(||stem.strip_prefix("LPT")).is_some_and(|s|matches!(s,"0"|"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))
}
fn valid_name(s:&str)->bool{
 !s.is_empty()&&s.encode_utf16().count()<=180&&!s.starts_with(char::is_whitespace)&&!s.ends_with(|c:char|c=='.'||c.is_whitespace())&&!device(s)&&
 !s.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|'<'|'>'|':'|'"'|'|'|'?'|'*'|'%'|'\u{ad}'|'\u{61c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'))
}
fn public_ip(ip:std::net::IpAddr)->bool{
 match ip{
    std::net::IpAddr::V4(v)=>{let [a,b,c,_]=v.octets();!(a==0||a==10||a==127||a>=224||a==100&&(64..128).contains(&b)||a==169&&b==254||a==172&&(16..32).contains(&b)||a==192&&(b==168||b==0&&matches!(c,0|2)||b==88&&c==99)||a==198&&(matches!(b,18|19)||b==51&&c==100)||a==203&&b==0&&c==113)},
    std::net::IpAddr::V6(v)=>{let [a,b,_,_,_,_,_,_]=v.segments();a&0xe000==0x2000&&a!=0x2002&&!(a==0x2001&&(b<0x0200||b==0x0db8))&&!(a==0x3fff&&b<0x1000)}
 }
}
fn resolved_public(spec:&Spec)->Result<std::net::IpAddr,&'static str>{
 use std::net::ToSocketAddrs;
 // Pin the DNS result through WinHTTP's request-resolution override,
 // preserving the original HTTPS name for host/SNI and certificate checks.
 // A DNS name resolving to any LAN, loopback or special-use address is
 // rejected, including a later resolver change to rebinding destinations.
 let mut addresses=(spec.host.as_str(),spec.port).to_socket_addrs().map_err(|_|"Не удалось разрешить адрес сервера.")?;
 let mut first=None;let mut ipv4=None;let mut count=0;for address in addresses.by_ref(){count+=1;if count>64||!public_ip(address.ip()){return Err("Адрес файла не является публичным Internet-адресом.")}if first.is_none(){first=Some(address.ip());}if ipv4.is_none()&&address.is_ipv4(){ipv4=Some(address.ip());}}
 ipv4.or(first).ok_or("Сервер не имеет публичного Internet-адреса.")
}
fn public_hostname(name:&str)->bool{
 // Require an explicit DNS host (not IP literals or short/intranet names).
 // DNS/certificate resolution remains WinHTTP's responsibility; server and
 // user must both have approved this exact destination.
 let host=name.to_ascii_lowercase();
 host.len()<=253&&host.contains('.')&&host.split('.').all(|s|!s.is_empty()&&s.len()<=63&&!s.starts_with('-')&&!s.ends_with('-')&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'))&&
 host.rsplit('.').next().is_some_and(|last|last.bytes().any(|b|b.is_ascii_alphabetic())&&!matches!(last,"local"|"localhost"|"internal"|"lan"|"home"|"test"|"invalid"|"onion"|"arpa"))&&
 host!="localhost"
}
pub(super) fn spec(data:&Value)->Option<Spec>{
 let name=data["file_name"].as_str()?;if !valid_name(name){return None}
 let url=data["url"].as_str()?;if !url.starts_with("https://")||url.contains('#'){return None}
 let (url,origin)=crate::fix_data::mini_external_url(url)?;
 let authority=origin.strip_prefix("https://")?;
 let (host,port)=match authority.rsplit_once(':'){Some((h,p))=>(h,p.parse::<u16>().ok()?),None=>(authority,443)};
 if !public_hostname(host)||port!=443{return None}
 let tail=url.strip_prefix("https://")?;let end=tail.find(['/', '?']).unwrap_or(tail.len());
 let object=if end==tail.len(){"/".into()}else if tail[end..].starts_with('?'){format!("/{}",&tail[end..])}else{tail[end..].to_owned()};
 let host=host.to_owned();Some(Spec{url,name:name.into(),origin,host,port,object})
}
fn destination_valid(p:&Path)->bool{
 let mut c=p.components();let prefix=match c.next(){Some(Component::Prefix(p))=>p.kind(),_=>return false};
 if !matches!(prefix,Prefix::Disk(_)|Prefix::VerbatimDisk(_))||!matches!(c.next(),Some(Component::RootDir)){return false}
 if !c.all(|c|matches!(c,Component::Normal(s) if s.to_str().is_some_and(valid_name))){return false}
 p.file_name().and_then(|v|v.to_str()).is_some_and(valid_name)
}
unsafe extern "system" fn hook(hwnd:HWND,msg:u32,_wp:usize,lp:isize)->usize{
 if msg==WM_INITDIALOG{let p=&*(lp as *const OPENFILENAMEW);SetWindowLongPtrW(hwnd,GWLP_USERDATA,p.lCustData);if SetTimer(hwnd,1,100,None)==0{PostMessageW(GetParent(hwnd),WM_COMMAND,IDCANCEL as usize,0);}return 0}
 if msg==WM_TIMER{if let Some(stop)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const AtomicBool).as_ref(){if stop.load(Ordering::Acquire){PostMessageW(GetParent(hwnd),WM_COMMAND,IDCANCEL as usize,0);}}}
 if msg==WM_DESTROY{KillTimer(hwnd,1);}0
}
/// Only a native Save As dialog can choose the destination. Never overwrite an
/// existing file; the final move also checks existence atomically.
pub(super) unsafe fn choose(hwnd:HWND,name:&str,stop:&AtomicBool)->Option<PathBuf>{
 if !valid_name(name)||stop.load(Ordering::Acquire){return None}
 let mut file=vec![0u16;32768];for (dst,u) in file.iter_mut().zip(name.encode_utf16()){*dst=u;}
 let mut par=OPENFILENAMEW{lStructSize:std::mem::size_of::<OPENFILENAMEW>()as u32,hwndOwner:hwnd,lpstrTitle:w!("Сохранить файл Mini App (без перезаписи)"),lpstrFilter:w!("Все файлы (*.*)\0*.*\0"),nFilterIndex:1,
 lpstrFile:file.as_mut_ptr(),nMaxFile:file.len()as u32,Flags:OFN_EXPLORER|OFN_ENABLEHOOK|OFN_NOCHANGEDIR|OFN_PATHMUSTEXIST|OFN_NODEREFERENCELINKS|OFN_DONTADDTORECENT|OFN_NOREADONLYRETURN|OFN_NOTESTFILECREATE,lCustData:stop as *const AtomicBool as isize,lpfnHook:Some(hook),..std::mem::zeroed()};
 if GetSaveFileNameW(&mut par)==0||stop.load(Ordering::Acquire){return None}
 let len=file.iter().position(|u|*u==0)?;let path=PathBuf::from(String::from_utf16(&file[..len]).ok()?);
 if !destination_valid(&path)||fs::symlink_metadata(&path).is_ok(){return None}Some(path)
}

type Internet=*mut c_void;
#[link(name="winhttp")]
extern "system"{
 fn WinHttpOpen(agent:*const u16,access:u32,proxy:*const u16,bypass:*const u16,flags:u32)->Internet;
 fn WinHttpConnect(session:Internet,host:*const u16,port:u16,reserved:u32)->Internet;
 fn WinHttpOpenRequest(connect:Internet,verb:*const u16,object:*const u16,version:*const u16,referer:*const u16,accept:*const *const u16,flags:u32)->Internet;
 fn WinHttpSetOption(handle:Internet,option:u32,value:*const c_void,len:u32)->i32;
 fn WinHttpSetTimeouts(handle:Internet,resolve:i32,connect:i32,send:i32,receive:i32)->i32;
 fn WinHttpSendRequest(handle:Internet,headers:*const u16,len:u32,optional:*mut c_void,optional_len:u32,total_len:u32,context:usize)->i32;
 fn WinHttpReceiveResponse(handle:Internet,reserved:*mut c_void)->i32;
 fn WinHttpQueryHeaders(handle:Internet,level:u32,name:*const u16,buffer:*mut c_void,len:*mut u32,index:*mut u32)->i32;
 fn WinHttpReadData(handle:Internet,buffer:*mut c_void,count:u32,read:*mut u32)->i32;
 fn WinHttpCloseHandle(handle:Internet)->i32;
}
struct Handle(Internet);
impl Drop for Handle{fn drop(&mut self){unsafe{WinHttpCloseHandle(self.0);}}}
impl Handle{
 fn new(raw:Internet)->Result<Self,&'static str>{if raw.is_null(){Err("WinHTTP недоступен.")}else{Ok(Self(raw))}}
 fn opt(&self,k:u32,v:u32)->bool{unsafe{WinHttpSetOption(self.0,k,(&v as *const u32).cast(),4)!=0}}
 fn status(&self)->Option<u32>{let(mut n,mut len)=(0u32,4);let ok=unsafe{WinHttpQueryHeaders(self.0,19|0x20000000,null(),(&mut n as *mut u32).cast(),&mut len,null_mut())};(ok!=0&&len==4).then_some(n)}
 fn header(&self,which:u32)->Result<Option<String>,&'static str>{let mut buf=[0u16;256];let mut len=(buf.len()*2)as u32;
 let ok=unsafe{WinHttpQueryHeaders(self.0,which,null(),buf.as_mut_ptr().cast(),&mut len,null_mut())};
 if ok==0{return if unsafe{windows_sys::Win32::Foundation::GetLastError()}==12150{Ok(None)}else{Err("Некорректный HTTP-заголовок.")}}
 if len%2!=0||len as usize>buf.len()*2{return Err("Некорректный HTTP-заголовок.")}let s=String::from_utf16(&buf[..len as usize/2]).map_err(|_|"Некорректный HTTP-заголовок.")?;
 Ok(Some(s.trim_end_matches('\0').to_owned()))
 }
}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn path_wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
fn local_disk(p:&Path)->bool{
 let mut c=p.components();let prefix=match c.next(){Some(Component::Prefix(p))=>p.as_os_str(),_=>return false};
 let mut root=prefix.to_os_string();root.push(char::from(92).to_string());matches!(unsafe{GetDriveTypeW(path_wide(Path::new(&root)).as_ptr())},2|3)
}
fn canceled(stop:&AtomicBool,cancel:&AtomicBool,start:Instant)->bool{stop.load(Ordering::Acquire)||cancel.load(Ordering::Acquire)||start.elapsed()>=MAX_TIME}
struct Part{file:fs::File,path:PathBuf,committed:bool}
impl Part{
 fn open(parent:&Path)->Result<Self,&'static str>{
    let nonce=crate::profiles::mcp_nonce().map_err(|_|"Не удалось создать временное имя.")?;
    let path=parent.join(format!(".hadal-miniapp-{nonce}.part"));
    let file=OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_WRITE|DELETE).share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT|FILE_FLAG_DELETE_ON_CLOSE).open(&path).map_err(|_|"Не удалось создать временный файл.")?;
    Ok(Self{file,path,committed:false})
 }
 fn mark_internet(&self)->Result<(),&'static str>{
    let mut ads=self.path.as_os_str().to_os_string();ads.push(":Zone.Identifier");
    let mut zone=OpenOptions::new().write(true).create_new(true).share_mode(FILE_SHARE_READ|FILE_SHARE_WRITE|FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(PathBuf::from(ads)).map_err(|_|"Диск не поддерживает метку безопасности Internet.")?;
    zone.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n").and_then(|_|zone.sync_all()).map_err(|_|"Не удалось поставить метку безопасности.")
 }
 fn publish(&mut self,path:&Path)->Result<(),&'static str>{
    // Check an occupied name here as well as before transfer. The subsequent
    // kernel rename is still atomically no-replacement, including a target
    // created between this check and the rename.
    match fs::symlink_metadata(path){
        Ok(_)=>return Err("Файл уже существует."),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{},
        Err(_)=>return Err("Не удалось проверить путь сохранения.")
    }
    let file=self.file.as_raw_handle().cast();
    // Before publication the OS itself removes a partial on process death.
    // Clear delete-on-close only after the full data and Internet mark are
    // flushed. The guard erases an uncommitted file by HANDLE if rename fails.
    let disposition=FILE_DISPOSITION_INFO_EX{Flags:FILE_DISPOSITION_FLAG_ON_CLOSE};
    if unsafe{SetFileInformationByHandle(file,FileDispositionInfoEx,(&disposition as *const FILE_DISPOSITION_INFO_EX).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO_EX>()as u32)}==0{return Err("Не удалось безопасно завершить временный файл.")}
    rename_no_replace(&self.file,path)?;
    self.committed=true;Ok(())
 }
}
// Handle-bound rename, no target substitution. Initialize ALL four bytes of
// the FILE_RENAME_INFO union: assigning its one-byte BOOLEAN union variant
// as a whole value can copy uninitialized bytes into the DWORD Flags field.
fn rename_no_replace(file:&fs::File,path:&Path)->Result<(),&'static str>{
    let target:Vec<u16>=path.as_os_str().encode_wide().collect();
    let name_bytes=target.len().checked_mul(2).and_then(|n|u32::try_from(n).ok()).ok_or("Недопустимый путь.")?;
    let bytes=std::mem::offset_of!(FILE_RENAME_INFO,FileName).checked_add(name_bytes as usize).and_then(|n|n.checked_add(2)).ok_or("Недопустимый путь.")?.max(std::mem::size_of::<FILE_RENAME_INFO>());
    let length=u32::try_from(bytes).map_err(|_|"Недопустимый путь.")?;
    let mut buffer=vec![0u64;bytes.div_ceil(8)];let info=buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe{
        (*info).Anonymous.Flags=0;
        (*info).RootDirectory=null_mut();
        (*info).FileNameLength=name_bytes;
        let dst=std::ptr::addr_of_mut!((*info).FileName).cast::<u16>();
        std::ptr::copy_nonoverlapping(target.as_ptr(),dst,target.len());*dst.add(target.len())=0;
        if SetFileInformationByHandle(file.as_raw_handle().cast(),FileRenameInfo,info.cast(),length)==0{return Err("Файл не сохранён: имя занято или папка недоступна.")}
    }
    Ok(())
}
impl Drop for Part{fn drop(&mut self){if !self.committed{let disposition=FILE_DISPOSITION_INFO{DeleteFile:1};unsafe{SetFileInformationByHandle(self.file.as_raw_handle().cast(),FileDispositionInfo,(&disposition as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32);}}}}
fn transfer(spec:&Spec,path:&Path,progress:&AtomicU64,stop:&AtomicBool,cancel:&AtomicBool)->Result<(),&'static str>{
 if !destination_valid(path)||!local_disk(path){return Err("Небезопасный путь сохранения.")}
 let parent=path.parent().ok_or("Недопустимый путь.")?;
 let _locks=crate::update_winfile::lock_dirs(parent).map_err(|_|"Недоступная или небезопасная папка.")?;
 if fs::symlink_metadata(path).is_ok(){return Err("Файл уже существует.")}
 let start=Instant::now();if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 // Default transport is TLS 1.2/1.3, no proxy/ambient credentials, cookie
 // jar, redirect or referrer. Exact API-approved HTTPS URL only.
 let addr=resolved_public(spec)?;if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 let session=Handle::new(unsafe{WinHttpOpen(wide("Hadal Mini App").as_ptr(),1,null(),null(),0)})?;
 if unsafe{WinHttpSetTimeouts(session.0,5000,10000,15000,10000)}==0||!session.opt(84,0x800|0x2000)&&!session.opt(84,0x800){return Err("Не удалось настроить TLS.")}
 let connection=Handle::new(unsafe{WinHttpConnect(session.0,wide(&spec.host).as_ptr(),spec.port,0)})?;
 let request=Handle::new(unsafe{WinHttpOpenRequest(connection.0,wide("GET").as_ptr(),wide(&spec.object).as_ptr(),null(),null(),null(),0x00800000|64|128)})?;
 let address=wide(&addr.to_string());
 // WINHTTP_OPTION_RESOLUTION_HOSTNAME (165) pins the public address without
 // replacing the original hostname used for server authentication.
 if !request.opt(63,1|2|4)||!request.opt(77,2)||!request.opt(91,64*1024)||unsafe{WinHttpSetOption(request.0,165,address.as_ptr().cast(),(address.len()*2)as u32)}==0{return Err("Не удалось ограничить HTTP-сеанс.")}
 if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 let headers=wide("Accept: */*\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\n");
 if unsafe{WinHttpSendRequest(request.0,headers.as_ptr(),(headers.len()-1)as u32,null_mut(),0,0,0)}==0||unsafe{WinHttpReceiveResponse(request.0,null_mut())}==0{return Err("Не удалось получить файл.")}
 if request.status()!=Some(200){return Err("Сервер не вернул файл (HTTP 200).")}
 if request.header(29)?.as_deref().is_some_and(|s|!s.eq_ignore_ascii_case("identity")){return Err("Сервер применил неподдерживаемое сжатие.")}
 let expected=request.header(5)?.map(|x|x.parse::<u64>().map_err(|_|"Некорректный размер файла.")).transpose()?;
 if expected.is_some_and(|n|n>MAX_SIZE){return Err("Превышен лимит файла Mini App: 4 ГБ.")}
 if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 let mut part=Part::open(parent)?;let mut buf=[0u8;65536];let mut total=0u64;
 loop{
    if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
    let mut count=0;if unsafe{WinHttpReadData(request.0,buf.as_mut_ptr().cast(),buf.len()as u32,&mut count)}==0{return Err("Загрузка прервана.")}
    if count==0{break}if count as usize>buf.len(){return Err("Некорректный размер блока.")}
    total=total.checked_add(count as u64).filter(|n|*n<=MAX_SIZE&&expected.is_none_or(|e|*n<=e)).ok_or("Превышен размер файла.")?;
    part.file.write_all(&buf[..count as usize]).map_err(|_|"Не удалось записать файл.")?;progress.store(total,Ordering::Release);
 }
 if expected.is_some_and(|v|v!=total){return Err("Получен неполный файл.")}
 if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 part.file.sync_all().map_err(|_|"Не удалось завершить запись.")?;
 part.mark_internet()?;
 if canceled(stop,cancel,start){return Err("Загрузка отменена.")}
 part.publish(path)?;Ok(())
}
const MAX_ACTIVE:usize=4;
static ACTIVE:AtomicUsize=AtomicUsize::new(0);
struct Slot;impl Drop for Slot{fn drop(&mut self){ACTIVE.fetch_sub(1,Ordering::AcqRel);}}
pub(super) struct Job{pub name:String,pub progress:Arc<AtomicU64>,pub cancel:Arc<AtomicBool>,handle:Option<thread::JoinHandle<Result<(),&'static str>>>}
impl Job{
 pub fn start(spec:Spec,path:PathBuf,stop:Arc<AtomicBool>)->Option<Self>{
 let name=path.file_name()?.to_str()?.to_owned();
 ACTIVE.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<MAX_ACTIVE).then_some(n+1)).ok()?;let slot=Slot;
 let progress=Arc::new(AtomicU64::new(0));let cancel=Arc::new(AtomicBool::new(false));let p=progress.clone();let c=cancel.clone();
 let handle=thread::Builder::new().name("hadal-miniapp-download".into()).spawn(move||{let _slot=slot;transfer(&spec,&path,&p,&stop,&c)}).ok()?;
 Some(Self{name,progress,cancel,handle:Some(handle)})
 }
 pub fn result(&mut self)->Option<Result<(),&'static str>>{
 if self.handle.as_ref().is_some_and(|h|h.is_finished()){Some(self.handle.take()?.join().unwrap_or(Err("Не удалось завершить загрузку.")))}else{None}
 }
}
impl Drop for Job{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
#[cfg(test)]mod tests{
 use super::*;use serde_json::json;
 #[test]fn exact_download_request(){let s=spec(&json!({"url":"https://EXAMPLE.org/report?a=1","file_name":"Отчёт.pdf"})).unwrap();assert_eq!(s.origin,"https://example.org");assert_eq!(s.url,"https://EXAMPLE.org/report?a=1");assert_eq!(s.object,"/report?a=1");
 for url in ["http://example.org/f","https://localhost/f","https://127.0.0.1/f","https://node.local/f","https://user@example.org/f","https://example.org:444/f","https://example.org/f#fragment","https://example.org/f?tgWebAppData=x"]{assert!(spec(&json!({"url":url,"file_name":"a.zip"})).is_none(),"{url}")}
 for name in ["../a.zip","C:\\a.txt","COM1.jpg","file.txt:ads","file. ",". ","a\u{202e}exe","a\0b"]{assert!(spec(&json!({"url":"https://example.org/f","file_name":name})).is_none(),"{name:?}")}}
 #[test]fn save_paths_are_local_and_plain(){for path in ["C:\\foo\\doc.pdf","D:\\Отчёт.xlsx"]{assert!(destination_valid(Path::new(path)),"{path}")}
 for path in ["foo.pdf","C:\\foo\\..\\name.pdf","C:\\foo\\doc.pdf:stream","\\\\server\\file.pdf","C:\\foo\\NUL"]{assert!(!destination_valid(Path::new(path)),"{path}")}}
 #[test]fn reject_nonpublic_resolved_addresses(){
    for ip in ["127.0.0.1","0.1.2.3","10.0.0.1","169.254.169.254","192.168.1.2","100.64.0.1","198.18.0.1","203.0.113.1","::1","fc00::1","2001:db8::1","2002:ac10::1","::ffff:127.0.0.1"]{assert!(!public_ip(ip.parse().unwrap()),"{ip}")}
    for ip in ["8.8.8.8","1.1.1.1","2606:4700:4700::1111"]{assert!(public_ip(ip.parse().unwrap()),"{ip}")}
 }
 #[test]fn kernel_rename_never_replaces_even_after_preflight_race(){
    let root=std::env::temp_dir().join(format!("hadal-miniapp-rename-race-{}",crate::profiles::mcp_nonce().unwrap()));
    fs::create_dir(&root).unwrap();let target=root.join("occupied.txt");let source=root.join("partial.txt");
    fs::write(&target,b"existing").unwrap();fs::write(&source,b"download").unwrap();
    let file=OpenOptions::new().write(true).access_mode(GENERIC_WRITE|DELETE).share_mode(FILE_SHARE_READ|FILE_SHARE_WRITE|FILE_SHARE_DELETE)
       .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&source).unwrap();
    for _ in 0..64{assert!(rename_no_replace(&file,&target).is_err(),"an atomic no-replace kernel rename must never clobber an occupied name");}
    assert_eq!(fs::read(&target).unwrap(),b"existing");assert_eq!(fs::read(&source).unwrap(),b"download");drop(file);
    fs::remove_file(target).unwrap();fs::remove_file(source).unwrap();fs::remove_dir(root).unwrap();
 }
 #[test]fn handle_publish_marks_internet_and_never_replaces(){
    let root=std::env::temp_dir().join(format!("hadal-miniapp-test-{}",crate::profiles::mcp_nonce().unwrap()));fs::create_dir(&root).unwrap();
    let target=root.join("file.txt");fs::write(&target,b"existing").unwrap();
    {let mut p=Part::open(&root).unwrap();p.file.write_all(b"replacement").unwrap();p.file.sync_all().unwrap();p.mark_internet().unwrap();let partial=p.path.clone();assert!(p.publish(&target).is_err());drop(p);assert!(!partial.exists());assert_eq!(fs::read(&target).unwrap(),b"existing");}
    let saved=root.join("saved.txt");{let mut p=Part::open(&root).unwrap();p.file.write_all(b"complete").unwrap();p.file.sync_all().unwrap();p.mark_internet().unwrap();p.publish(&saved).unwrap();}
    assert_eq!(fs::read(&saved).unwrap(),b"complete");let mut ads=saved.as_os_str().to_os_string();ads.push(":Zone.Identifier");assert_eq!(fs::read(PathBuf::from(ads)).unwrap(),b"[ZoneTransfer]\r\nZoneId=3\r\n");
    fs::remove_file(target).unwrap();fs::remove_file(saved).unwrap();fs::remove_dir(root).unwrap();
 }

}
