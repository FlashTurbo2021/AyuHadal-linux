//! Bounded WinHTTP transfer of one explicitly authorized HTTPS media file.
//! No browser, cookies, credentials, referer, redirects, provider scraping,
//! playlist fetching or external codec network capability. This worker never
//! touches TDLib or the chat cache. Its only output is a short-lived local file.
use super::data::direct_data::{validate_headers, resolve_format, BodyGuard, Format, Source, webp_animation, WEBP_MAX_FILE};
use crate::paste::Temporary;
use std::{
    ffi::c_void, fs::{self, OpenOptions}, io::Write,
    sync::{Arc, mpsc, atomic::{AtomicBool,AtomicU64,Ordering}},
    ptr::{null,null_mut}, time::{Duration,Instant,SystemTime,UNIX_EPOCH},
};
use windows_sys::Win32::Foundation::GetLastError;

type Internet = *mut c_void;
#[link(name="winhttp")]
extern "system" {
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
const NO_PROXY:u32=1;
const SECURE:u32=0x0080_0000;
const OPT_RESPONSE_TIMEOUT:u32=7;
const OPT_DISABLE_FEATURE:u32=63;
const OPT_MAX_RESPONSE_HEADER:u32=91;
const OPT_AUTOLOGON:u32=77;
const OPT_SECURE_PROTOCOLS:u32=84;
const OPT_RESOLUTION_HOSTNAME:u32=165; // WinHTTP SDK: override DNS destination, preserve HTTPS host
const NO_COOKIES_REDIRECT_AUTH:u32=1|2|4;
const AUTOLOGON_HIGH:u32=2;
const TLS12:u32=0x800;
const TLS13:u32=0x2000;
const STATUS_CODE:u32=19|0x2000_0000;
const CONTENT_TYPE:u32=1;
const CONTENT_LENGTH:u32=5;
const CONTENT_ENCODING:u32=29;
const HEADER_NOT_FOUND:u32=12150;
const MAX_TIME:Duration=Duration::from_secs(8*60);

struct Handle(Internet);
impl Drop for Handle{fn drop(&mut self){unsafe{WinHttpCloseHandle(self.0);}}}
impl Handle{
    fn new(raw:Internet,where_:&str)->Result<Self,String>{if raw.is_null(){Err(win_error(where_))}else{Ok(Self(raw))}}
    fn option(&self,key:u32,value:u32)->bool{unsafe{WinHttpSetOption(self.0,key,(&value as *const u32).cast(),4)!=0}}
    fn header(&self,which:u32)->Result<Option<String>,String>{
        let mut b=[0u16;512];let mut len=(b.len()*2)as u32;
        let ok=unsafe{WinHttpQueryHeaders(self.0,which,null(),b.as_mut_ptr().cast(),&mut len,null_mut())};
        if ok==0{
            return if unsafe{GetLastError()}==HEADER_NOT_FOUND{Ok(None)}else{Err(win_error("Ответ источника содержит неподдерживаемый заголовок"))}
        }
        if len as usize>b.len()*2||len%2!=0{return Err("Некорректный заголовок ответа источника.".into())}
        let words=&b[..(len as usize/2).min(b.len())];
        let value=String::from_utf16(words).map_err(|_|"Некорректный заголовок ответа источника.")?;
        let value=value.trim_end_matches('\0').to_owned();
        if value.contains('\0'){return Err("Некорректный заголовок ответа источника.".into())}
        Ok(Some(value))
    }
    fn status(&self)->Result<u32,String>{
        let mut n=0u32;let mut len=4u32;
        if unsafe{WinHttpQueryHeaders(self.0,STATUS_CODE,null(),(&mut n as *mut u32).cast(),&mut len,null_mut())}==0||len!=4{
            return Err(win_error("Не удалось прочитать статус ответа"))
        }Ok(n)
    }
}
fn win_error(reason:&str)->String{let code=unsafe{GetLastError()};format!("{reason} (Windows {code}).")}
fn wide(value:&str)->Vec<u16>{value.encode_utf16().chain([0]).collect()}

#[derive(Default)] pub struct Progress{pub bytes:AtomicU64,pub total:AtomicU64,pub decoding:AtomicBool}
pub struct Complete{pub file:Arc<Temporary>,pub width:i32,pub height:i32,pub format:Format,pub webp:Option<Arc<super::webp_anim::Clip>>}
pub struct Job{pub block:usize,pub progress:Arc<Progress>,pub result:mpsc::Receiver<Result<Complete,String>>,cancel:Arc<AtomicBool>}
impl Drop for Job{fn drop(&mut self){self.cancel.store(true,Ordering::Release);}}
impl Job{
    pub fn spawn(block:usize,source:Source)->Result<Self,String>{
        let progress=Arc::new(Progress::default());let p=progress.clone();let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();
        let (sender,result)=mpsc::channel();
        std::thread::Builder::new().name("Hadal Direct Media".into()).spawn(move||{
            let output=download(source,&p,&c);if !c.load(Ordering::Acquire){let _=sender.send(output);}
        }).map_err(|_|"Не удалось запустить загрузку медиа.")?;
        Ok(Self{block,progress,result,cancel})
    }
}
fn active(cancel:&AtomicBool,start:Instant)->Result<(),String>{
    if cancel.load(Ordering::Acquire){Err("Загрузка отменена.".into())}
    else if start.elapsed()>MAX_TIME{Err("Источник слишком долго передаёт файл. Загрузка остановлена.".into())}
    else{Ok(())}
}
fn download(source:Source,progress:&Progress,cancel:&AtomicBool)->Result<Complete,String>{
    let start=Instant::now();active(cancel,start)?;
    let session=Handle::new(unsafe{WinHttpOpen(wide("Hadal Native Instant View").as_ptr(),NO_PROXY,null(),null(),0)},"Не удалось открыть WinHTTP")?;
    if unsafe{WinHttpSetTimeouts(session.0,5000,7000,10000,5000)}==0
        || !session.option(OPT_SECURE_PROTOCOLS,TLS12|TLS13)&&!session.option(OPT_SECURE_PROTOCOLS,TLS12){
        return Err(win_error("Не удалось настроить безопасное TLS-соединение"))
    }
    use std::net::ToSocketAddrs;
    let addresses=(source.host.as_str(),443).to_socket_addrs().map_err(|_|"Не удалось разрешить имя источника.")?;
    let address=super::data::direct_data::pinned_endpoint(addresses).ok_or("Источник разрешается в непубличный или неизвестный сетевой адрес.")?;
    let endpoint=wide(&address.to_string());let host=wide(&source.host);let object=wide(&source.request);active(cancel,start)?;
    let connection=Handle::new(unsafe{WinHttpConnect(session.0,host.as_ptr(),443,0)},"Не удалось подключиться к источнику")?;
    let request=Handle::new(unsafe{WinHttpOpenRequest(connection.0,wide("GET").as_ptr(),object.as_ptr(),null(),null(),null(),SECURE)},"Не удалось создать запрос медиа")?;
    // Pin checked numeric address before sending, original host remains for TLS.
    if unsafe{WinHttpSetOption(request.0,OPT_RESOLUTION_HOSTNAME,endpoint.as_ptr().cast(),((endpoint.len()-1)*2)as u32)}==0{
        return Err(win_error("Windows не поддерживает закрепление проверенного адреса источника"))
    }
    // Never auto-authenticate, follow a redirect or persist cookies. TLS
    // certificate/hostname errors are not ignored. There is deliberately no
    // HTTP fallback, custom CA, Referer, Origin or authenticated provider API.
    if !request.option(OPT_DISABLE_FEATURE,NO_COOKIES_REDIRECT_AUTH)||!request.option(OPT_AUTOLOGON,AUTOLOGON_HIGH)
        ||!request.option(OPT_RESPONSE_TIMEOUT,15000)||!request.option(OPT_MAX_RESPONSE_HEADER,64*1024){return Err(win_error("Не удалось ограничить автоматическую авторизацию, перенаправления и ответ источника"))}
    let accept=source.format.map(|f|format!("{}, application/octet-stream",f.mime())).unwrap_or_else(||"image/*, video/*, audio/*".into());
    let headers=wide(&format!("Accept: {accept}\r\nAccept-Encoding: identity\r\nCache-Control: no-store\r\n"));
    active(cancel,start)?;
    if unsafe{WinHttpSendRequest(request.0,headers.as_ptr(),(headers.len()-1)as u32,null_mut(),0,0,0)}==0{return Err(win_error("Не удалось запросить медиафайл"))}
    active(cancel,start)?;
    if unsafe{WinHttpReceiveResponse(request.0,null_mut())}==0{return Err(win_error("Не удалось получить ответ источника"))}
    let status=request.status()?;
    if status!=200{return Err(format!("Источник не вернул полный файл (HTTP {status}). Перенаправления не выполняются."))}
    let mime=request.header(CONTENT_TYPE)?.unwrap_or_default();
    let total=request.header(CONTENT_LENGTH)?.map(|s|s.trim().parse::<u64>().map_err(|_|"Некорректная длина файла в ответе источника.")).transpose()?;
    let encoding=request.header(CONTENT_ENCODING)?;
    // Resolve an explicit URL with no media suffix only from the actual
    // response Content-Type; no HTML body is downloaded or interpreted.
    let format=resolve_format(source.format,&mime)?;
    validate_headers(format,status,&mime,total,encoding.as_deref())?;
    progress.total.store(total.unwrap_or_default(),Ordering::Release);
    active(cancel,start)?;
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let folder=std::env::temp_dir().join(format!("Hadal-article-{}-{stamp}",std::process::id()));
    fs::create_dir(&folder).map_err(|_|"Не удалось создать временную папку медиа.")?;
    // The RAII temporary is installed before opening the file, so even a
    // failed validation or cancelled transfer removes the partial download.
    let temp=Arc::new(Temporary(folder.join(format!("media.{}",format.ext()))));
    let mut out=OpenOptions::new().create_new(true).write(true).open(&temp.0).map_err(|_|"Не удалось сохранить временный файл медиа.")?;
    // This download is exclusively owned by the native viewer, not a
    // persistent upload/draft. A failed proof simply leaves conservative
    // crash cleanup disabled; normal view lifetime still owns the file.
    let _=crate::paste::owned::mark(&temp.0,&out);

    let mut buf=vec![0u8;64*1024];let mut guard=BodyGuard::new(format,total);
    loop{
        active(cancel,start)?;
        let mut got=0u32;
        if unsafe{WinHttpReadData(request.0,buf.as_mut_ptr().cast(),buf.len()as u32,&mut got)}==0{return Err(win_error("Передача медиа прервалась"))}
        if got==0{break}
        if got as usize>buf.len(){return Err("Некорректный размер части медиа.".into())}
        let bytes=&buf[..got as usize];
        let n=guard.push(bytes)?;
        out.write_all(bytes).map_err(|_|"Не удалось записать временный файл медиа.")?;
        progress.bytes.store(n,Ordering::Release);
    }
    active(cancel,start)?;
    let received=guard.finish()?;
    out.flush().map_err(|_|"Не удалось закончить запись временного файла.")?;drop(out);
    let mut webp=None;
    if format==Format::Webp{
        let path=temp.0.to_str().ok_or("Некорректный путь к WebP.")?;
        let bytes=crate::pictures::local_bytes_bounded(path,WEBP_MAX_FILE as u64).ok_or("Временный WebP недоступен.")?;
        let animated=webp_animation(&bytes).ok_or("Повреждённая структура WebP.")?;
        if !animated&&received>crate::reader_media_data::MAX_PHOTO_BYTES as u64{return Err("Неподвижный WebP превышает предел изображения.".into())}
        progress.decoding.store(true,Ordering::Release);
        webp=Some(super::webp_anim::decode_bytes(bytes,cancel)?);
    }
    let dimensions=if let Some(clip)=webp.as_ref(){(clip.width,clip.height)}else if matches!(format.kind(),crate::reader_media_data::Kind::Photo|crate::reader_media_data::Kind::Animation){
        let path=temp.0.to_str().ok_or("Некорректный путь к временной копии.")?;
        let (w,h)=crate::media::photo_size(path).ok_or("Недоступные размеры изображения.")?;
        if !(1..=8192).contains(&w)||!(1..=8192).contains(&h)||w as i64*h as i64>32_000_000{return Err("Изображение слишком велико для нативного просмотра.".into())}
        (w,h)
    }else if matches!(format,Format::Mp4|Format::Mov){
        // Use dimensions from the actual MP4 rather than untrusted HTML width.
        temp.0.to_str().and_then(crate::media_input::probe_mp4).map(|p|(p.width,p.height)).unwrap_or_default()
    }else{(0,0)};
    active(cancel,start)?;
    Ok(Complete{file:temp,width:dimensions.0,height:dimensions.1,format,webp})
}
