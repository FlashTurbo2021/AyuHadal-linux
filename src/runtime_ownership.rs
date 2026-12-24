//! Installation ownership receipt: exact eight validated files only. Shared
//! by native installer, updater and uninstaller; never stores profile data.
use crate::{update_data::{FILES,Version},update_winfile};
use std::{fs::{self,File,OpenOptions},io::{Read,Write,Seek,SeekFrom},path::{Path,PathBuf},os::windows::{fs::{OpenOptionsExt,MetadataExt},ffi::OsStrExt,io::AsRawHandle},time::{SystemTime,UNIX_EPOCH}};
use windows_sys::Win32::{Foundation::{HANDLE,CloseHandle,WAIT_OBJECT_0,WAIT_ABANDONED,GENERIC_READ},System::Threading::{CreateMutexW,ReleaseMutex,WaitForSingleObject},Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_FLAG_DELETE_ON_CLOSE,FILE_SHARE_READ,MoveFileExW,MOVEFILE_WRITE_THROUGH,DELETE,SetFileInformationByHandle,FILE_RENAME_INFO,FileRenameInfo,FILE_DISPOSITION_INFO,FileDispositionInfo}};
#[path="runtime_ownership_data.rs"] mod data;
pub use data::{NAME,Hashes,Ownership,profile_id,target_record,profile_record,draft_dir,draft_blob};
type Result<T>=std::result::Result<T,String>;
fn wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
fn good(m:&fs::Metadata)->bool{m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn open(path:&Path)->Result<File>{let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|e|e.to_string())?;if !good(&f.metadata().map_err(|e|e.to_string())?){return Err("Необычный файл в папке Hadal".into())}Ok(f)}
pub fn read(root:&Path)->Result<Option<Ownership>>{
 let path=root.join(NAME);match fs::symlink_metadata(&path){Err(e)if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None),Ok(m)if good(&m)=>{},_=>return Err("Небезопасная запись владения Hadal".into())}
 let mut b=Vec::new();open(&path)?.take(8193).read_to_end(&mut b).map_err(|e|e.to_string())?;
 Ownership::decode(&b).map(Some).ok_or("Не распознана запись владения Hadal; неизвестный файл сохранён.".into())
}
fn rename_handle(file:&File,destination:&Path)->Result<()>{
    if !destination.is_absolute(){return Err("Путь записи владения не абсолютный.".into())}
    let name:Vec<u16>=destination.as_os_str().encode_wide().chain([0]).collect();let len=(name.len()-1).checked_mul(2).ok_or("Слишком длинный путь.")?;
    let offset=std::mem::offset_of!(FILE_RENAME_INFO,FileName);let n=(offset+len+2).max(std::mem::size_of::<FILE_RENAME_INFO>()).div_ceil(std::mem::size_of::<usize>());
    let mut buf=vec![0usize;n];let info=buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe{(*info).Anonymous.ReplaceIfExists=0;(*info).RootDirectory=std::ptr::null_mut();(*info).FileNameLength=len as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(),buf.as_mut_ptr().cast::<u8>().add(offset).cast::<u16>(),name.len());
        if SetFileInformationByHandle(file.as_raw_handle()as HANDLE,FileRenameInfo,buf.as_ptr().cast(),(n*std::mem::size_of::<usize>())as u32)==0{return Err("Не удалось сохранить прежнюю запись владения.".into())}
    }Ok(())
}
pub fn publish(root:&Path,receipt:&Ownership)->Result<()>{
 let _dirs=update_winfile::lock_dirs(root)?;
 let previous=read(root)?;
 if previous.as_ref()==Some(receipt){return Ok(())}
 let target=root.join(NAME);let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos();
 let temp=root.join(format!(".hadal-runtime-{}-{stamp}.tmp",std::process::id()));
 let backup=root.join(format!(".hadal-runtime-{}-{stamp}.old",std::process::id()));
 let mut f=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&temp).map_err(|e|e.to_string())?;
 let result=(||{f.write_all(&receipt.encode()).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;drop(f);
  let retired=if let Some(expected)=previous{
      let old=OpenOptions::new().access_mode(GENERIC_READ|DELETE).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&target).map_err(|e|e.to_string())?;
      if !good(&old.metadata().map_err(|e|e.to_string())?){return Err("Запись владения подменена.".into())}
      let mut bytes=Vec::new();(&old).take(8193).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
      if Ownership::decode(&bytes).as_ref()!=Some(&expected){return Err("Запись владения изменилась.".into())}
      rename_handle(&old,&backup)?;Some(old)
  }else{None};
  if unsafe{MoveFileExW(wide(&temp).as_ptr(),wide(&target).as_ptr(),MOVEFILE_WRITE_THROUGH)}==0{
      if let Some(old)=retired{let _=rename_handle(&old,&target);}
      return Err("Не удалось сохранить запись владения; чужая запись не заменена.".into())
  }
  if let Some(old)=retired{let info=FILE_DISPOSITION_INFO{DeleteFile:1};unsafe{SetFileInformationByHandle(old.as_raw_handle()as HANDLE,FileDispositionInfo,(&info as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32);}}
  Ok(())})();if result.is_err(){let _=fs::remove_file(&temp);}result
}
pub fn collect(root:&Path,version:Version)->Result<Ownership>{
 let _dirs=update_winfile::lock_dirs(root)?;let mut hashes=Hashes::new();for name in FILES{let mut f=open(&root.join(name))?;hashes.insert(name,update_winfile::sha256(&mut f)?);}
 Ok(Ownership{version,hashes})
}
/// One named per-session/root mutex shared by app startup and runtime
/// operations. Canonical existing parent collapses alternate path aliases.
pub struct Operation(HANDLE);
impl Drop for Operation{fn drop(&mut self){unsafe{ReleaseMutex(self.0);CloseHandle(self.0);}}}
fn normalized(root:&Path)->Result<PathBuf>{
 if let Ok(real)=fs::canonicalize(root){return Ok(real)}
 let parent=root.parent().ok_or("Нет родительской папки установки")?;
 Ok(fs::canonicalize(parent).map_err(|e|e.to_string())?.join(root.file_name().ok_or("Нет имени папки установки")?))
}
impl Operation{
 pub fn acquire(root:&Path)->Result<Self>{
  let canonical=normalized(root)?.to_string_lossy().to_lowercase();let hash=update_winfile::sha256(&mut canonical.as_bytes())?;
  let name=format!("Local\\Hadal.runtime.{}",hash.iter().map(|b|format!("{b:02x}")).collect::<String>());
  let wide:Vec<u16>=name.encode_utf16().chain([0]).collect();let h=unsafe{CreateMutexW(std::ptr::null(),0,wide.as_ptr())};
  if h.is_null(){return Err("Не удалось установить блокировку операции Hadal.".into())}
  let wait=unsafe{WaitForSingleObject(h,0)};if wait!=WAIT_OBJECT_0&&wait!=WAIT_ABANDONED{unsafe{CloseHandle(h);}return Err("Другая операция установки, запуска или удаления ещё выполняется.".into())}
  Ok(Self(h))
 }
}
/// Historical runtime ownership, never authorization for installing bytes.
pub fn official_ownership(version:Version)->Result<Ownership>{
    let rel=crate::update_http::exact(version)?;
    match crate::update_http::signed(&rel,&std::sync::atomic::AtomicBool::new(false)).and_then(|s|s.check(&rel)){
        Ok(signed)=>return Ok(Ownership{version,hashes:signed.files}),
        Err(e) if !crate::update_data::legacy_unsigned_allowed(version)=>return Err(e),
        Err(_)=>{}
    }
    // A second exact metadata request must prove both signature assets absent
    // and the archive digest/size unchanged. Never downgrade a signed release.
    if crate::update_http::exact_unsigned_legacy(version)?!=rel{
        return Err("Исторический релиз изменился; файлы сохранены. Восстановите клиент вручную.".into())
    }
    let dir=std::env::temp_dir();let _dirs=update_winfile::lock_dirs(&dir)?;
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos();
    let path=dir.join(format!(".hadal-legacy-{}-{stamp}.zip",std::process::id()));
    // Exclusive create/no sharing/reparse, delete-on-close on every exit.
    let mut f=OpenOptions::new().read(true).write(true).create_new(true).share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE|FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path).map_err(|e|format!("Не удалось открыть временный архив: {e}"))?;
    if !good(&f.metadata().map_err(|e|e.to_string())?){return Err("Небезопасный временный архив".into())}
    crate::update_http::download(&rel,&mut f,&std::sync::atomic::AtomicU64::new(0),&std::sync::atomic::AtomicBool::new(false))?;
    f.sync_all().map_err(|e|e.to_string())?;
    if f.metadata().map_err(|e|e.to_string())?.len()!=rel.size{return Err("Размер архивной версии не совпал.".into())}
    f.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
    if update_winfile::sha256(&mut f)?!=rel.digest{return Err("SHA-256 архивной версии не совпал.".into())}
    let entries=crate::update_data::stored_entries(&mut f).ok_or("Не распознан исторический ZIP Hadal; файлы сохранены.")?;
    let mut hashes=Hashes::new();
    for entry in entries{
        entry.copy_to(&mut f,&mut std::io::sink(),||false).map_err(|e|e.to_string())?;
        let mut payload=entry.payload(&mut f).map_err(|e|e.to_string())?;
        let digest=update_winfile::sha256(&mut payload)?;
        if payload.limit()!=0{return Err("Исторический ZIP усечён.".into())}
        hashes.insert(entry.name,digest);
    }
    Ok(Ownership{version,hashes})
}
/// Match actual members to a receipt, or to the exact historical portable
/// release if not yet installed through a receipt-aware installer.
pub fn verify_existing(root:&Path,version:Version,allow_missing:bool)->Result<Ownership>{
 let receipt=match read(root)?{
 Some(r)if r.version==version=>r,Some(_)=>return Err("Запись владения другой версии.".into()),None=>{
 // The caller already protects the root and actual PE version must match.
 if update_winfile::file_product(&root.join("Hadal.exe"))?!="Hadal"||update_winfile::file_version(&root.join("Hadal.exe"))?!=version{
     return Err("Версия или продукт установленного Hadal.exe не совпали.".into())
 }
 official_ownership(version)?
 }};
 let mut foreign=Vec::new();for name in FILES{let path=root.join(name);match fs::symlink_metadata(&path){Err(e)if allow_missing&&e.kind()==std::io::ErrorKind::NotFound=>{},Ok(m)if good(&m)=>{let mut f=open(&path)?;if update_winfile::sha256(&mut f)?!=receipt.hashes[name]{foreign.push(name)}},_=>foreign.push(name)}}
 if !foreign.is_empty(){return Err(format!("Неподтверждённые файлы сохранены: {}. Выбери новую папку или восстанови исходный комплект.",foreign.join(", ")))}Ok(receipt)
}
