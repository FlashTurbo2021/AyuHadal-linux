//! Native TLS-only public GitHub release checks and bounded download.
use crate::update_data::{self,Release,Version,REPOSITORY};
use std::{ffi::c_void,io::Write,ptr::{null,null_mut},time::{Duration,Instant},sync::atomic::{AtomicU64,AtomicBool,Ordering}};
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
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn err(s:&str)->String{format!("{s} (Windows {})",unsafe{windows_sys::Win32::Foundation::GetLastError()})}
impl Handle{
    fn new(raw:Internet,msg:&str)->Result<Self,String>{if raw.is_null(){Err(err(msg))}else{Ok(Self(raw))}}
    fn opt(&self,k:u32,v:u32)->bool{unsafe{WinHttpSetOption(self.0,k,(&v as *const u32).cast(),4)!=0}}
    fn status(&self)->Result<u32,String>{let mut n=0u32;let mut len=4;let success=unsafe{WinHttpQueryHeaders(self.0,19|0x20000000,null(),(&mut n as *mut u32).cast(),&mut len,null_mut())};if success==0||len!=4{Err(err("Нет HTTP-статуса"))}else{Ok(n)}}
    fn header(&self,which:u32)->Result<Option<String>,String>{
        let mut b=vec![0u16;16385];let mut len=(b.len()*2)as u32;
        let result=unsafe{WinHttpQueryHeaders(self.0,which,null(),b.as_mut_ptr().cast(),&mut len,null_mut())};
        if result==0{return if unsafe{windows_sys::Win32::Foundation::GetLastError()}==12150{Ok(None)}else{Err(err("Не удалось получить HTTP-заголовок"))}}
        if len as usize>b.len()*2 || len%2!=0{return Err("Некорректный HTTP-заголовок".into())}
        let s=String::from_utf16(&b[..len as usize/2]).map_err(|_|"Некорректный HTTP-заголовок")?;
        let s=s.trim_end_matches('\0').to_owned();
        if s.contains('\0'){return Err("Некорректный HTTP-заголовок".into())}
        Ok(Some(s))
    }
}
struct Response{request:Handle,_connection:Handle,_session:Handle}
fn get(host:&str,path:&str,api:bool)->Result<Response,String>{
    // No HTTP fallback, credentials, cookies, automatic redirects or
    // certificate/hostname bypass. Requests use no inherited OAuth tokens.
    let session=Handle::new(unsafe{WinHttpOpen(wide("Hadal Native Updater").as_ptr(),4,null(),null(),0)},"Не удалось открыть WinHTTP")?;
    if unsafe{WinHttpSetTimeouts(session.0,5000,10000,15000,15000)}==0
        || !session.opt(84,0x800|0x2000)&&!session.opt(84,0x800){return Err(err("Не удалось настроить TLS"))}
    let host=wide(host);let path=wide(path);
    let conn=Handle::new(unsafe{WinHttpConnect(session.0,host.as_ptr(),443,0)},"Не удалось подключиться к GitHub")?;
    let request=Handle::new(unsafe{WinHttpOpenRequest(conn.0,wide("GET").as_ptr(),path.as_ptr(),null(),null(),null(),0x00800000|64|128)},"Не удалось создать запрос")?;
    if !request.opt(63,1|2|4)||!request.opt(77,2)||!request.opt(91,64*1024){return Err(err("Не удалось ограничить HTTP-сеанс"))}
    let headers=wide(if api{"Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\n"}else{"Accept: application/octet-stream\r\nAccept-Encoding: identity\r\nCache-Control: no-cache\r\n"});
    if unsafe{WinHttpSendRequest(request.0,headers.as_ptr(),(headers.len()-1)as u32,null_mut(),0,0,0)}==0 || unsafe{WinHttpReceiveResponse(request.0,null_mut())}==0 {return Err(err("GitHub недоступен"))}
    Ok(Response{request,_connection:conn,_session:session})
}
fn body(response:&Response,out:&mut dyn Write,limit:u64,exact:bool,start:Instant,progress:&AtomicU64,cancel:&AtomicBool,max_time:Duration,base:u64)->Result<(),String>{
    let request=&response.request;
    if request.header(29)?.as_deref().is_some_and(|s|!s.eq_ignore_ascii_case("identity")){return Err("Сервер применил неподдерживаемое сжатие".into())}
    if let Some(len)=request.header(5)? {let n=len.parse::<u64>().map_err(|_|"Некорректный HTTP-размер")?;if n>limit || exact && n!=limit{return Err("Размер ответа не совпал с ожидаемым".into())}}
    let mut buffer=[0u8;65536];let mut total=0u64;
    loop{
        if cancel.load(Ordering::Acquire){return Err("Обновление отменено".into())}
        if start.elapsed()>max_time{return Err("Истекло время ожидания обновления".into())}
        let mut got=0u32;
        if unsafe{WinHttpReadData(request.0,buffer.as_mut_ptr().cast(),buffer.len()as u32,&mut got)}==0{return Err(err("Загрузка прервана"))}
        if got==0{break}
        if got as usize>buffer.len(){return Err("Некорректный объём ответа".into())}
        total=total.checked_add(got as u64).filter(|n|*n<=limit).ok_or("Превышен размер пакета обновления")?;
        out.write_all(&buffer[..got as usize]).map_err(|_|"Не удалось сохранить пакет обновления")?;
        progress.store(base.saturating_add(total),Ordering::Release);
    }
    if exact&&total!=limit{return Err("Пакет скачан не полностью".into())}
    Ok(())
}
pub fn latest(current:Version)->Result<Option<Release>,String>{latest_info(current).map(|found|found.map(|(rel,_)|rel))}
pub fn latest_info(current:Version)->Result<Option<(Release,String)>,String>{
    let now=Instant::now();
    let r=get("api.github.com",&format!("/repos/{REPOSITORY}/releases/latest"),true)?;
    match r.request.status()? {404=>return Ok(None),200=>{},s=>return Err(format!("GitHub API вернул HTTP {s}"))}
    let mut bytes=Vec::new();
    body(&r,&mut bytes,2*1024*1024,false,now,&AtomicU64::new(0),&AtomicBool::new(false),Duration::from_secs(60),0)?;
    let v=serde_json::from_slice(&bytes).map_err(|_|"Некорректные данные GitHub")?;
    update_data::latest(&v,current).map(|release|release.map(|rel|(rel,update_data::release_notes(&v)))).map_err(str::to_owned)
}
fn exact_metadata(version:Version)->Result<serde_json::Value,String>{
    let now=Instant::now();
    let r=get("api.github.com",&format!("/repos/{REPOSITORY}/releases/tags/{}",version.tag()),true)?;
    if r.request.status()?!=200{return Err("Официальный релиз установленной версии недоступен.".into())}
    let mut bytes=Vec::new();body(&r,&mut bytes,2*1024*1024,false,now,&AtomicU64::new(0),&AtomicBool::new(false),Duration::from_secs(60),0)?;
    serde_json::from_slice(&bytes).map_err(|_|"Некорректные данные GitHub".into())
}
pub fn exact(version:Version)->Result<Release,String>{
    let v=exact_metadata(version)?;
    let rel=update_data::latest(&v,Version([0,0,0,0])).map_err(str::to_owned)?.ok_or("Некорректный релиз")?;
    if rel.version!=version{return Err("GitHub вернул другую версию.".into())}Ok(rel)
}
pub fn exact_unsigned_legacy(version:Version)->Result<Release,String>{
    if !update_data::legacy_unsigned_allowed(version){return Err("Устаревший неподписанный формат для этой версии запрещён.".into())}
    let v=exact_metadata(version)?;
    update_data::legacy_unsigned_release(&v,version).ok_or("Нет точного официального неподписанного архива; восстановите клиент вручную из проверенного источника.".into())
}
pub fn download(rel:&Release,out:&mut dyn Write,progress:&AtomicU64,cancel:&AtomicBool)->Result<(),String>{
    let url=rel.download_url();
    let path=url.strip_prefix("https://github.com").ok_or("Неверный официальный URL")?;
    download_path(path,out,rel.size,true,progress,cancel)
}
fn download_path(path:&str,out:&mut dyn Write,limit:u64,exact:bool,progress:&AtomicU64,cancel:&AtomicBool)->Result<(),String>{
    download_path_optional(path,out,limit,exact,progress,cancel,0,false).map(|_|())
}
fn download_path_optional(path:&str,out:&mut dyn Write,limit:u64,exact:bool,progress:&AtomicU64,cancel:&AtomicBool,base:u64,optional:bool)->Result<bool,String>{
    let start=Instant::now();let mut r=get("github.com",path,false)?;
    for _ in 0..4{
        if cancel.load(Ordering::Acquire)||start.elapsed()>Duration::from_secs(600){return Err("Загрузка остановлена".into())}
        let status=r.request.status()?;
        if status==200{body(&r,out,limit,exact,start,progress,cancel,Duration::from_secs(600),base)?;return Ok(true)}
        if status==404&&optional{return Ok(false)}
        if !matches!(status,301|302|303|307|308){return Err(format!("GitHub вернул HTTP {status}"))}
        let redirect=r.request.header(33)?.ok_or("Нет адреса перенаправления GitHub")?;
        let (host,path)=update_data::cdn(&redirect).ok_or("Перенаправление за пределы GitHub заблокировано")?;
        r=get(host,path,false)?;
    }
    Err("Слишком много перенаправлений GitHub".into())
}

/// Only canonical runtime member names from the verified signed manifest
/// can form release URLs. A missing asset is the sole legacy-fallback case.
pub fn download_member(rel:&Release,manifest:&crate::release_signature::Manifest,name:&'static str,out:&mut dyn Write,progress:&AtomicU64,cancel:&AtomicBool,base:u64)->Result<bool,String>{
    if &manifest.release!=rel{return Err("Манифест другого релиза.".into())}
    let asset=update_data::member_asset(name).ok_or("Недопустимый компонент обновления.")?;
    let size=*manifest.sizes.get(name).ok_or("Компонент отсутствует в подписи.")?;
    let path=format!("/{REPOSITORY}/releases/download/{}/{asset}",rel.version.tag());
    download_path_optional(&path,out,size,true,progress,cancel,base,true)
}

pub fn signed(rel:&Release,cancel:&AtomicBool)->Result<crate::release_signature::Signed,String>{
 use crate::release_signature::*;let mut manifest=Vec::new();let mut signature=Vec::new();let progress=AtomicU64::new(0);
 let prefix=format!("/{REPOSITORY}/releases/download/{}",rel.version.tag());
 download_path(&format!("{prefix}/{MANIFEST}"),&mut manifest,MAX_MANIFEST,false,&progress,cancel)?;
 download_path(&format!("{prefix}/{SIGNATURE}"),&mut signature,SIG_BYTES,true,&progress,cancel)?;
 let signed=Signed{manifest,signature};signed.check(rel)?;Ok(signed)
}
pub fn vc_redist(out:&mut dyn Write)->Result<(),String>{
 let mut r=get("aka.ms","/vs/17/release/vc_redist.x64.exe",false)?;let start=Instant::now();let progress=AtomicU64::new(0);let cancel=AtomicBool::new(false);
 for _ in 0..5{let status=r.request.status()?;
 if status==200{return body(&r,out,128*1024*1024,false,start,&progress,&cancel,Duration::from_secs(600),0)}
 if !matches!(status,301|302|303|307|308){return Err(format!("Microsoft вернула HTTP {status}"))}
 let url=r.request.header(33)?.ok_or("Нет адреса Microsoft")?;let(host,path)=url.strip_prefix("https://").and_then(|s|s.split_once('/')).ok_or("Недопустимый URL Microsoft")?;
 if !matches!(host,"download.visualstudio.microsoft.com"|"download.microsoft.com"|"aka.ms")||path.len()>16000||path.is_empty()||!path.bytes().all(|b|b.is_ascii_alphanumeric()||b"-._~!$&'()*+,;=:@/?%".contains(&b)){return Err("Перенаправление за пределы Microsoft заблокировано.".into())}
 r=get(host,&format!("/{path}"),false)?;
 }Err("Слишком много перенаправлений Microsoft.".into())
}
pub fn installer_asset(rel:&Release,manifest:&crate::release_signature::Manifest,out:&mut dyn Write,cancel:&AtomicBool)->Result<(),String>{
 if &manifest.release!=rel{return Err("Манифест другого релиза.".into())}
 let path=format!("/{REPOSITORY}/releases/download/{}/HadalInstaller.exe",rel.version.tag());
 download_path(&path,out,manifest.installer_size,true,&AtomicU64::new(0),cancel)
}
