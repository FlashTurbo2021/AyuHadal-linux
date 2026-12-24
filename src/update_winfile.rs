//! Shared Windows file hashing and fixed executable version verification.
use crate::update_data::Version;
use std::{io::Read,path::Path,ptr::null_mut,os::windows::ffi::OsStrExt};
use windows_sys::{core::w,Win32::Security::Cryptography::{BCryptCreateHash,BCryptDestroyHash,BCryptFinishHash,BCryptHashData,BCRYPT_HASH_HANDLE,BCRYPT_SHA256_ALG_HANDLE}};
fn wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash{fn drop(&mut self){unsafe{BCryptDestroyHash(self.0);}}}
/// Hash all bytes from the reader's current position; caller holds source lock.
pub fn sha256(reader:&mut impl Read)->Result<[u8;32],String>{
    let mut state=null_mut();
    if unsafe{BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE,&mut state,null_mut(),0,null_mut(),0,0)}<0{return Err("Не удалось открыть SHA-256".into())}
    let h=Hash(state);let mut buf=[0u8;65536];
    loop{let n=reader.read(&mut buf).map_err(|e|format!("Ошибка чтения SHA-256: {e}"))?;if n==0{break}
        if unsafe{BCryptHashData(h.0,buf.as_ptr(),n as u32,0)}<0{return Err("Не удалось вычислить SHA-256".into())}
    }
    let mut result=[0u8;32];
    if unsafe{BCryptFinishHash(h.0,result.as_mut_ptr(),32,0)}<0{Err("Не удалось завершить SHA-256".into())}else{Ok(result)}
}
#[link(name="version")]
extern "system"{
    fn GetFileVersionInfoSizeW(file:*const u16,handle:*mut u32)->u32;
    fn GetFileVersionInfoW(file:*const u16,handle:u32,len:u32,data:*mut std::ffi::c_void)->i32;
    fn VerQueryValueW(data:*const std::ffi::c_void,sub:*const u16,value:*mut *mut std::ffi::c_void,len:*mut u32)->i32;
}
fn version_blob(path:&Path)->Result<Vec<u8>,String>{
    let path=wide(path);let mut h=0;
    let size=unsafe{GetFileVersionInfoSizeW(path.as_ptr(),&mut h)};
    if size==0||size>1024*1024{return Err("У файла Hadal нет корректного номера сборки".into())}
    let mut b=vec![0u8;size as usize];
    if unsafe{GetFileVersionInfoW(path.as_ptr(),0,size,b.as_mut_ptr().cast())}==0{return Err("Не удалось прочитать номер сборки".into())}
    Ok(b)
}
pub fn file_version(path:&Path)->Result<Version,String>{
    let b=version_blob(path)?;
    let mut ptr=std::ptr::null_mut();let mut len=0u32;
    if unsafe{VerQueryValueW(b.as_ptr().cast(),w!("\\"),&mut ptr,&mut len)}==0||ptr.is_null()||len<52{return Err("Нет информации о версии Hadal".into())}
    let at=(ptr as usize).checked_sub(b.as_ptr()as usize).ok_or("Некорректный ресурс версии")?;
    let bytes=b.get(at..at.checked_add(16).ok_or("Некорректный ресурс версии")?).ok_or("Некорректный ресурс версии")?;
    let v=|p:usize|u32::from_le_bytes(bytes[p..p+4].try_into().unwrap());
    if v(0)!=0xfeef04bd{return Err("Некорректный ресурс версии".into())}
    let ms=v(8);let ls=v(12);Ok(Version([(ms>>16)as u16,ms as u16,(ls>>16)as u16,ls as u16]))
}
pub fn file_product(path:&Path)->Result<String,String>{
    let b=version_blob(path)?;let mut ptr=std::ptr::null_mut();let mut len=0u32;
    if unsafe{VerQueryValueW(b.as_ptr().cast(),w!("\\StringFileInfo\\040904B0\\ProductName"),&mut ptr,&mut len)}==0||ptr.is_null()||len==0||len>128{return Err("Нет имени продукта в ресурсах файла".into())}
    let at=(ptr as usize).checked_sub(b.as_ptr()as usize).ok_or("Некорректный ресурс имени продукта")?;
    let bytes=b.get(at..at.checked_add(len as usize*2).ok_or("Некорректный ресурс имени продукта")?).ok_or("Некорректный ресурс имени продукта")?;
    let chars=bytes.chunks_exact(2).map(|p|u16::from_le_bytes([p[0],p[1]])).collect::<Vec<_>>();
    let name=String::from_utf16(&chars).map_err(|_|"Некорректное имя продукта")?;
    let name=name.trim_end_matches('\0').to_owned();
    if name.is_empty()||name.contains('\0'){return Err("Некорректное имя продукта".into())}Ok(name)
}
/// Hold every ordinary directory in the path open without delete sharing.
/// Reject traversals/reparse points; callers retain the returned handles until
/// after all sensitive filesystem operations.
pub fn lock_dirs(dir:&Path)->Result<Vec<std::fs::File>,String>{
    use std::{fs::OpenOptions,os::windows::fs::{OpenOptionsExt,MetadataExt},path::{Component,PathBuf}};
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_BACKUP_SEMANTICS,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE};
    if !dir.is_absolute(){return Err("Папка обновления должна иметь абсолютный путь".into())}
    let mut prefix=PathBuf::new();let mut locks=Vec::new();
    for component in dir.components(){
        if matches!(component,Component::ParentDir){return Err("Небезопасный путь к папке".into())}
        prefix.push(component);
        if !matches!(component,Component::Normal(_)){continue}
        let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ|FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT|FILE_FLAG_BACKUP_SEMANTICS)
            .open(&prefix).map_err(|e|format!("Недоступна папка обновления: {e}"))?;
        let m=f.metadata().map_err(|e|format!("Не удалось проверить папку: {e}"))?;
        if !m.is_dir()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err("Путь к папке содержит ссылку/reparse point".into())}
        locks.push(f);
    }
    Ok(locks)
}
pub fn probe_runtime(dir:&Path)->Result<(),String>{
 use std::{process::{Command,Stdio},os::windows::process::CommandExt,time::{Duration,Instant}};
 let mut child=Command::new(dir.join("Hadal.exe")).current_dir(dir).arg("--runtime-probe").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW).spawn().map_err(|e|e.to_string())?;
 let start=Instant::now();loop{match child.try_wait(){Ok(Some(s))if s.success()=>return Ok(()),Ok(Some(s))=>return Err(format!("Локальная проверка сборки не прошла: {s}")),Ok(None)=>{},Err(e)=>{let _=child.kill();let _=child.wait();return Err(e.to_string())}}
 if start.elapsed()>Duration::from_secs(30){let _=child.kill();let _=child.wait();return Err("Локальная проверка не завершилась.".into())}std::thread::sleep(Duration::from_millis(100));}
}
#[cfg(test)]mod native_tests{
    use super::*;
    #[test]fn cng_sha256_known_vector(){
        let mut b=&b"abc"[..];
        let digest=sha256(&mut b).unwrap().iter().map(|n|format!("{n:02x}")).collect::<String>();
        assert_eq!(digest,"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
    #[test]fn windows_version_resource_matches_build(){
        let p=std::env::current_exe().unwrap();
        assert_eq!(file_version(&p).unwrap(),Version::installed(env!("HADAL_BUILD")).unwrap());
        assert_eq!(file_product(&p).unwrap(),"Hadal");
    }
}
