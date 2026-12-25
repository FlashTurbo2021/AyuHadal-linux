//! Release preparation and isolated post-exit updater. It never writes
//! profile data and never executes arbitrary archive contents or scripts.
use crate::{update_data::{self,Release,Version,FILES},update_http};
use std::{
    fs::{self,File,OpenOptions},
    io::{Read,Seek,SeekFrom,Write},
    path::{Path,PathBuf},os::windows::{ffi::OsStrExt,fs::{OpenOptionsExt,MetadataExt},process::CommandExt},
    process::{self,Child,Command,Stdio},
    sync::atomic::{AtomicBool,AtomicU64},thread,time::{Duration,Instant,SystemTime,UNIX_EPOCH},
};
use windows_sys::{core::w,Win32::{
    Foundation::{CloseHandle,HANDLE,WAIT_OBJECT_0,WAIT_TIMEOUT},
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,MOVEFILE_REPLACE_EXISTING,MOVEFILE_WRITE_THROUGH,MoveFileExW},
    System::Threading::{OpenProcess,QueryFullProcessImageNameW,WaitForSingleObject,PROCESS_QUERY_LIMITED_INFORMATION,PROCESS_SYNCHRONIZE,CREATE_NO_WINDOW},
    UI::WindowsAndMessaging::{MessageBoxW,MB_ICONERROR,MB_ICONWARNING},
}};
const STAGE:&str=".hadal-update-";
const PACKAGE:&str="package.zip";
const WORKER:&str="Updater.exe";
const RECOVERY:&str="Recovery.exe";
const MARKERS:[&str;9]=["ready","commit","backup-complete","started","done","recover-ready","operation.lock","error","owner"];
type Result<T>=std::result::Result<T,String>;
pub fn current()->Version{Version::installed(env!("HADAL_BUILD")).expect("Hadal build version")}
fn wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
fn msg(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn ioerr(s:&str,e:std::io::Error)->String{format!("{s}: {e}")}
fn is_name(p:&Path,name:&str)->bool{p.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case(name))}
fn no_reparse(m:&fs::Metadata)->bool{m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn dir(p:&Path)->bool{fs::symlink_metadata(p).is_ok_and(|m|m.is_dir()&&no_reparse(&m))}
fn regular(p:&Path)->bool{fs::symlink_metadata(p).is_ok_and(|m|m.is_file()&&no_reparse(&m))}
fn stage_name(s:&str)->bool{
    let Some(s)=s.strip_prefix(STAGE)else{return false};
    let Some((pid,stamp))=s.split_once('-')else{return false};
    !pid.is_empty()&&!stamp.is_empty()&&pid.len()<=10&&stamp.len()<=24&&pid.bytes().all(|b|b.is_ascii_digit())&&stamp.bytes().all(|b|b.is_ascii_digit())
}
fn install_root()->Result<PathBuf>{
    let exe=std::env::current_exe().map_err(|e|ioerr("Не удалось определить путь Hadal",e))?;
    if !is_name(&exe,"Hadal.exe")||!regular(&exe){return Err("Обновление работает только для обычного Hadal.exe".into())}
    let root=exe.parent().ok_or("Не найдена папка Hadal")?.to_owned();
    if crate::update_winfile::lock_dirs(&root).is_err(){return Err("Папка приложения содержит недопустимую ссылку".into())}
    Ok(root)
}
fn own_stage(worker:&str)->Result<(PathBuf,PathBuf)>{
    let exe=std::env::current_exe().map_err(|e|ioerr("Не найден обновляющий процесс",e))?;
    if !is_name(&exe,worker)||!regular(&exe){return Err("Обновляющий процесс запущен не из своей папки".into())}
    let stage=exe.parent().ok_or("Не найдена временная папка")?.to_owned();
    let root=stage.parent().ok_or("Не найдена папка Hadal")?.to_owned();
    validate_stage(&root,&stage)?;
    Ok((root,stage))
}
fn validate_stage(root:&Path,stage:&Path)->Result<()>{
    if stage.parent()!=Some(root)||!stage.file_name().and_then(|x|x.to_str()).is_some_and(stage_name)||!dir(stage)||crate::update_winfile::lock_dirs(stage).is_err(){return Err("Небезопасный путь обновления".into())}
    Ok(())
}
fn open_read(p:&Path)->Result<File>{
    let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|ioerr("Не удалось открыть файл обновления",e))?;
    let m=f.metadata().map_err(|e|ioerr("Не удалось проверить файл",e))?;
    if !m.is_file()||!no_reparse(&m){return Err("Файл обновления является ссылкой или не является обычным файлом".into())}
    Ok(f)
}
fn create_file(p:&Path)->Result<File>{
    OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|ioerr("Не удалось создать файл обновления",e))
}
fn write_new(p:&Path,b:&[u8])->Result<()>{
    let mut f=create_file(p)?;f.write_all(b).and_then(|_|f.sync_all()).map_err(|e|ioerr("Не удалось записать файл обновления",e))
}
fn marker(stage:&Path,name:&str)->Result<()>{write_new(&stage.join(name),b"Hadal native updater v1\n")}
fn has(stage:&Path,name:&str)->bool{read_bounded(&stage.join(name),64).is_ok_and(|b|b==b"Hadal native updater v1\n")}
fn lock(stage:&Path)->Result<File>{
    let f=OpenOptions::new().read(true).write(true).create(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(stage.join("operation.lock")).map_err(|e|ioerr("Обновление уже выполняется или папка недоступна",e))?;
    let m=f.metadata().map_err(|e|ioerr("Не удалось проверить блокировку обновления",e))?;
    if !m.is_file()||!no_reparse(&m){return Err("Небезопасный файл блокировки".into())}
    Ok(f)
}
fn safe_remove(p:&Path){if regular(p){let _=fs::remove_file(p);}}
/// Remove only names belonging to this updater. Never recursively delete an
/// arbitrary directory or follow links.
pub fn clean(stage:&Path){
    let Some(root)=stage.parent()else{return};if validate_stage(root,stage).is_err(){return}
    if !has(stage,"owner")&&!has(stage,"ready")&&!has(stage,"commit")&&!has(stage,"done"){return}
    if has(stage,"backup-complete")&&!has(stage,"done"){return}
    let Ok(dirs)=crate::update_winfile::lock_dirs(stage)else{return};
    let Ok(operation)=lock(stage)else{return};
    for d in ["new","backup","restore"]{
        let d=stage.join(d);if let Ok(locks)=crate::update_winfile::lock_dirs(&d){for name in FILES{safe_remove(&d.join(name));}drop(locks);let _=fs::remove_dir(&d);}
    }
    for n in [PACKAGE,WORKER,RECOVERY,"manifest","signature","journal.json"]{safe_remove(&stage.join(n));}
    if [PACKAGE,WORKER,RECOVERY,"manifest","signature","journal.json","new","backup","restore"].into_iter().any(|n|stage.join(n).exists()){return}
    for n in MARKERS {if n!="operation.lock"{safe_remove(&stage.join(n));}}
    drop(operation);safe_remove(&stage.join("operation.lock"));drop(dirs);
    let _=fs::remove_dir(stage);
}
fn copy_locked(source:&Path,dest:&Path,max:u64)->Result<()>{
    let mut f=open_read(source)?;
    let len=f.metadata().map_err(|e|ioerr("Не удалось проверить размер",e))?.len();
    if len==0||len>max{return Err("Недопустимый размер файла".into())}
    let mut out=create_file(dest)?;
    let n=std::io::copy(&mut f,&mut out).map_err(|e|ioerr("Не удалось скопировать файл",e))?;
    if n!=len{return Err("Размер копии изменился".into())}
    out.sync_all().map_err(|e|ioerr("Не удалось сохранить копию",e))
}
fn read_bounded(p:&Path,cap:u64)->Result<Vec<u8>>{let mut b=Vec::new();open_read(p)?.take(cap+1).read_to_end(&mut b).map_err(|e|e.to_string())?;if b.len()as u64>cap{return Err("Слишком большой служебный файл.".into())}Ok(b)}
fn hash(f:&mut File)->Result<[u8;32]>{f.seek(SeekFrom::Start(0)).map_err(|e|ioerr("Не удалось перечитать файл",e))?;crate::update_winfile::sha256(f)}
fn verify_zip(stage:&Path,rel:&Release)->Result<File>{
    let mut f=open_read(&stage.join(PACKAGE))?;
    if f.metadata().map_err(|e|ioerr("Не удалось проверить пакет",e))?.len()!=rel.size||hash(&mut f)?!=rel.digest{return Err("SHA-256 или размер пакета не совпадает с GitHub".into())}
    f.seek(SeekFrom::Start(0)).map_err(|e|ioerr("Не удалось перечитать пакет",e))?;
    Ok(f)
}
fn cancelled(cancel:&AtomicBool)->Result<()>{if cancel.load(std::sync::atomic::Ordering::Acquire){Err("Обновление отменено".into())}else{Ok(())}}
fn validated_member(path:&Path,name:&str,m:&crate::release_signature::Manifest)->Result<File>{
    let mut f=open_read(path)?;let size=f.metadata().map_err(|e|e.to_string())?.len();
    if size!=*m.sizes.get(name).ok_or("Компонент вне манифеста")?||!m.matches_member(name,size,hash(&mut f)?){return Err(format!("Размер или SHA-256 компонента {name} не совпал с подписью."))}
    Ok(f)
}
/// Copy only from a locked, exact matching file. No name-based trust:
/// its size and SHA must match the new signed manifest before *and* after
/// copying. Missing/changed local files are always downloaded instead.
fn copy_reusable(source:&Path,dest:&Path,name:&str,m:&crate::release_signature::Manifest,cancel:&AtomicBool)->Result<bool>{
    let Ok(mut f)=open_read(source)else{return Ok(false)};
    let size=f.metadata().map_err(|e|e.to_string())?.len();
    if size!=*m.sizes.get(name).ok_or("Компонент вне манифеста")?{return Ok(false)}
    // SHA calculation on the locked handle; cancel between bounded reads.
    struct ReadCancel<'a>{f:&'a mut File,stop:&'a AtomicBool}
    impl Read for ReadCancel<'_>{fn read(&mut self,b:&mut [u8])->std::io::Result<usize>{if self.stop.load(std::sync::atomic::Ordering::Acquire){return Err(std::io::Error::other("cancelled"))}self.f.read(b)}}
    let digest=crate::update_winfile::sha256(&mut ReadCancel{f:&mut f,stop:cancel})?;if !m.matches_member(name,size,digest){return Ok(false)}
    f.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;let mut out=create_file(dest)?;
    let len=std::io::copy(&mut ReadCancel{f:&mut f,stop:cancel},&mut out).map_err(|e|ioerr("Не удалось скопировать компонент",e))?;
    if len!=size{return Err("Размер локальной копии изменился.".into())}
    out.sync_all().map_err(|e|e.to_string())?;drop(out);validated_member(dest,name,m)?;Ok(true)
}
fn clear_new(dest:&Path)->Result<()>{
    let locks=crate::update_winfile::lock_dirs(dest)?;
    for item in fs::read_dir(dest).map_err(|e|e.to_string())?{
        let item=item.map_err(|e|e.to_string())?;let path=item.path();
        if item.file_name().to_str().is_none_or(|n|!FILES.contains(&n))||!regular(&path){return Err("Папка компонентов содержит неизвестный файл.".into())}
        fs::remove_file(path).map_err(|e|e.to_string())?;
    }
    drop(locks);fs::remove_dir(dest).map_err(|e|e.to_string())
}
fn prepare_members(root:&Path,stage:&Path,m:&crate::release_signature::Manifest,progress:&AtomicU64,cancel:&AtomicBool)->Result<bool>{
    let complete=prepare_members_with(root,stage,m,progress,cancel,|name,out,base|update_http::download_member(&m.release,m,name,out,progress,cancel,base))?;
    if complete{verify_members(&stage.join("new"),m,false)?;progress.store(m.release.size,std::sync::atomic::Ordering::Release);}
    Ok(complete)
}
fn prepare_members_with(root:&Path,stage:&Path,m:&crate::release_signature::Manifest,progress:&AtomicU64,cancel:&AtomicBool,mut fetch:impl FnMut(&'static str,&mut dyn Write,u64)->Result<bool>)->Result<bool>{
    let _source_dirs=crate::update_winfile::lock_dirs(root)?;
    let dest=stage.join("new");fs::create_dir(&dest).map_err(|e|e.to_string())?;
    let locks=crate::update_winfile::lock_dirs(&dest)?;
    let mut staged=0u64;
    for name in FILES{
        cancelled(cancel)?;let target=dest.join(name);
        if !copy_reusable(&root.join(name),&target,name,m,cancel)?{
            let mut out=create_file(&target)?;
            if !fetch(name,&mut out,staged)?{
                // Only 404 means an older signed release with no optional
                // member transport. Discard only the owned staged names and
                // fall back to the original, fully verified ZIP protocol.
                drop(out);drop(locks);clear_new(&dest)?;progress.store(0,std::sync::atomic::Ordering::Release);return Ok(false)
            }
            out.sync_all().map_err(|e|e.to_string())?;drop(out);validated_member(&target,name,m)?;
        }
        staged=staged.checked_add(m.sizes[name]).ok_or("Размер обновления превышен.")?;
        progress.store(staged,std::sync::atomic::Ordering::Release);
    }
    cancelled(cancel)?;verify_member_set(&dest,m)?;Ok(true)
}
fn verify_member_set(dest:&Path,m:&crate::release_signature::Manifest)->Result<Vec<File>>{
    let _locks=crate::update_winfile::lock_dirs(dest)?;
    let names=fs::read_dir(dest).map_err(|e|e.to_string())?.take(FILES.len()+1).collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    if names.len()!=FILES.len()||names.iter().any(|e|e.file_name().to_str().is_none_or(|n|!FILES.contains(&n))){return Err("Неверный полный набор компонентов обновления.".into())}
    FILES.into_iter().map(|name|validated_member(&dest.join(name),name,m)).collect()
}
fn verify_members(dest:&Path,m:&crate::release_signature::Manifest,probe:bool)->Result<crate::runtime_ownership::Ownership>{
    let _locks=crate::update_winfile::lock_dirs(dest)?;
    // Hold the exact executable AND every DLL with no write/delete share
    // through the independent runtime probe. Neither can be replaced
    // between verification and CreateProcess/module load.
    let _files=verify_member_set(dest,m)?;
    if crate::update_winfile::file_version(&dest.join("Hadal.exe"))?!=m.release.version||crate::update_winfile::file_product(&dest.join("Hadal.exe"))?!="Hadal"{return Err("Версия или имя Hadal.exe не совпали с подписанным релизом".into())}
    if probe{crate::update_winfile::probe_runtime(dest)?;}
    Ok(crate::runtime_ownership::Ownership{version:m.release.version,hashes:m.files.clone()})
}
pub fn prepare(rel:&Release,progress:&AtomicU64,cancel:&AtomicBool)->Result<PathBuf>{
    crate::prerequisites::ensure()?;
    let root=install_root()?;
    let _runtime=crate::runtime_ownership::Operation::acquire(&root)?;
    crate::runtime_ownership::verify_existing(&root,current(),false)?;
    // Require a complete portable installation, otherwise refuse to replace
    // anything (including a possibly unrelated file of the same name).
    if FILES.iter().any(|name|!regular(&root.join(name))){return Err("Распакуй полный комплект Hadal в обычную папку перед обновлением".into())}
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|"Неверное системное время")?.as_nanos();
    let stage=root.join(format!("{STAGE}{}-{stamp}",process::id()));
    fs::create_dir(&stage).map_err(|e|ioerr("Папка Hadal недоступна для обновления",e))?;
    let result=(||->Result<()>{
        validate_stage(&root,&stage)?;
        marker(&stage,"owner")?;
        let _dirs=crate::update_winfile::lock_dirs(&stage)?;
        let _operation=lock(&stage)?;
        let signed=update_http::signed(rel,cancel)?;let manifest=signed.check(rel)?;write_new(&stage.join("manifest"),&signed.manifest)?;write_new(&stage.join("signature"),&signed.signature)?;
        if !prepare_members(&root,&stage,&manifest,progress,cancel)?{
            let mut f=create_file(&stage.join(PACKAGE))?;
            update_http::download(rel,&mut f,progress,cancel)?;
            f.sync_all().map_err(|e|ioerr("Не удалось завершить загрузку",e))?;drop(f);
            verify_zip(&stage,rel)?;
        }
        if cancel.load(std::sync::atomic::Ordering::Acquire){return Err("Обновление отменено".into())}
        copy_locked(&root.join("Hadal.exe"),&stage.join(WORKER),update_data::MAX_PACKAGE)?;
        Ok(())
    })();
    match result {Ok(())=>Ok(stage),Err(e)=>{clean(&stage);Err(e)}}
}
fn hex(digest:&[u8;32])->String{digest.iter().map(|n|format!("{n:02x}")).collect()}
pub fn launch(stage:&Path,rel:&Release)->Result<Child>{
    let root=install_root()?;validate_stage(&root,stage)?;
    let _dirs=crate::update_winfile::lock_dirs(stage)?;
    if !regular(&stage.join(WORKER)) {return Err("Нет проверенного помощника обновления".into())}
    let mut a=open_read(&root.join("Hadal.exe"))?;let mut b=open_read(&stage.join(WORKER))?;
    if hash(&mut a)?!=hash(&mut b)?{return Err("Помощник обновления не совпал с текущим Hadal".into())}
    // Locks remain held through CreateProcess: the verified helper cannot
    // be replaced between verification and execution.
    Command::new(stage.join(WORKER)).current_dir(&root)
        .arg("--update-worker").arg(process::id().to_string()).arg(rel.version.tag()).arg(hex(&rel.digest)).arg(rel.size.to_string())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW)
        .spawn().map_err(|e|ioerr("Не удалось запустить помощник обновления",e))
}
pub fn ready(stage:&Path)->bool{has(stage,"ready")}
pub fn commit(stage:&Path)->Result<()>{if !ready(stage){return Err("Помощник не готов".into())}marker(stage,"commit")}
pub fn error(stage:&Path)->Option<String>{
    let mut f=open_read(&stage.join("error")).ok()?;
    let mut b=String::new();std::io::Read::by_ref(&mut f).take(4096).read_to_string(&mut b).ok()?;Some(b)
}
fn log_error(stage:&Path,e:&str){let _=write_new(&stage.join("error"),e.as_bytes());}
fn alert(e:&str){unsafe{MessageBoxW(std::ptr::null_mut(),msg(e).as_ptr(),w!("Hadal · Обновление"),MB_ICONERROR);}}
struct Parent(HANDLE);
impl Drop for Parent{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
fn parent(pid:u32,root:&Path)->Result<Parent>{
    if pid==0||pid==process::id(){return Err("Неверный родительский процесс".into())}
    let handle=unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,0,pid)};
    if handle.is_null(){return Err("Родительский Hadal уже вышел".into())}
    let p=Parent(handle);
    let mut name=vec![0u16;32768];let mut len=name.len()as u32;
    if unsafe{QueryFullProcessImageNameW(p.0,0,name.as_mut_ptr(),&mut len)}==0{return Err("Не удалось проверить родительский процесс".into())}
    let name=PathBuf::from(std::ffi::OsString::from_wide(&name[..len as usize]));
    let expected=fs::canonicalize(root.join("Hadal.exe")).map_err(|e|ioerr("Не найден Hadal",e))?;
    let actual=fs::canonicalize(name).map_err(|e|ioerr("Не удалось проверить родительский путь",e))?;
    if actual!=expected{return Err("Родитель процесса не совпал с Hadal".into())}
    Ok(p)
}
use std::os::windows::ffi::OsStringExt;
fn wait_exit(parent:&Parent,stage:&Path,require_commit:bool)->Result<()>{
    let start=Instant::now();
    loop{
        let r=unsafe{WaitForSingleObject(parent.0,250)};
        if r==WAIT_OBJECT_0{
            if require_commit&&!has(stage,"commit"){return Err("Hadal закрыт без подтверждения установки".into())}
            return Ok(())
        }
        if r!=WAIT_TIMEOUT||start.elapsed()>Duration::from_secs(300){return Err("Hadal не завершил работу".into())}
    }
}
fn extract(stage:&Path,rel:&Release)->Result<crate::runtime_ownership::Ownership>{
    let signature=crate::release_signature::Signed{manifest:read_bounded(&stage.join("manifest"),8192)?,signature:read_bounded(&stage.join("signature"),384)?}.check(rel)?;
    // Independent helper re-verifies signature and every byte of the final
    // staged exact runtime set before probing or touching the installation.
    if !stage.join(PACKAGE).exists(){
        let dest=stage.join("new");return verify_members(&dest,&signature,true)
    }
    let mut f=verify_zip(stage,rel)?;
    let entries=update_data::stored_entries(&mut f).ok_or("Недопустимый формат ZIP обновления")?;
    let dest=stage.join("new");fs::create_dir(&dest).map_err(|e|ioerr("Не удалось создать папку извлечения",e))?;
    let _dest=crate::update_winfile::lock_dirs(&dest)?;
    for entry in entries{
        if signature.sizes[entry.name]!=entry.size{return Err("Размер файла не совпал с подписью.".into())}
        let path=dest.join(entry.name);let mut out=create_file(&path)?;
        entry.copy_to(&mut f,&mut out,||false).map_err(|e|ioerr("Не удалось извлечь ZIP",e))?;
        out.sync_all().map_err(|e|ioerr("Не удалось сохранить файл обновления",e))?;drop(out);
    }
    verify_members(&dest,&signature,true)
}
fn backup(root:&Path,stage:&Path,receipt:&crate::runtime_ownership::Ownership)->Result<crate::installer_data::Journal>{
    let original=crate::runtime_ownership::verify_existing(root,current(),false)?;
    let backup=stage.join("backup");fs::create_dir(&backup).map_err(|e|ioerr("Не удалось создать резервную копию",e))?;
    let _backup=crate::update_winfile::lock_dirs(&backup)?;
    // Copy and flush every original BEFORE touching a single runtime file.
    for name in FILES{copy_locked(&root.join(name),&backup.join(name),update_data::MAX_PACKAGE)?;if file_hash(&backup.join(name))?!=original.hashes[name]{return Err(format!("Резерв {name} повреждён."))}}
    let journal=crate::installer_data::Journal{stage:stage.file_name().unwrap().to_string_lossy().into_owned(),version:receipt.version,before:original.hashes.iter().map(|(n,h)|(*n,Some(*h))).collect(),after:receipt.hashes.clone()};
    write_new(&stage.join("journal.json"),&journal.encode())?;marker(stage,"backup-complete")?;Ok(journal)
}
fn move_replace(source:&Path,target:&Path)->Result<()>{
    if !regular(source){return Err("Исходный файл обновления отсутствует или является ссылкой".into())}
    match fs::symlink_metadata(target){
        Ok(m) if m.is_file()&&no_reparse(&m)=>{},
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{}, // rollback can restore a missing member
        _=>return Err("Целевой файл обновления не является обычным файлом".into())
    }
    let s=wide(source);let t=wide(target);
    if unsafe{MoveFileExW(s.as_ptr(),t.as_ptr(),MOVEFILE_REPLACE_EXISTING|MOVEFILE_WRITE_THROUGH)}==0{
        return Err(ioerr("Не удалось атомарно заменить файл",std::io::Error::last_os_error()))
    }
    Ok(())
}
fn file_hash(p:&Path)->Result<[u8;32]>{hash(&mut open_read(p)?)}
fn current_hash(p:&Path)->Result<Option<[u8;32]>>{match fs::symlink_metadata(p){Err(e)if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),Ok(_)=>file_hash(p).map(Some),Err(e)=>Err(e.to_string())}}
fn read_journal(stage:&Path)->Result<crate::installer_data::Journal>{
 let j=crate::installer_data::Journal::parse(&read_bounded(&stage.join("journal.json"),16384)?).ok_or("Не распознан журнал; резерв сохранён.")?;
 if stage.file_name().and_then(|s|s.to_str())!=Some(j.stage.as_str())||j.before.values().any(Option::is_none){return Err("Журнал не соответствует папке.".into())}
 let signed=crate::release_signature::Signed{manifest:read_bounded(&stage.join("manifest"),8192)?,signature:read_bounded(&stage.join("signature"),384)?};let rel=signed.release()?;let verified=signed.check(&rel)?;
 if j.version!=rel.version||j.after!=verified.files{return Err("Журнал не соответствует подписанному релизу.".into())}Ok(j)
}
fn check_recovery(root:&Path,stage:&Path,j:&crate::installer_data::Journal)->Result<()>{
 let _backup=crate::update_winfile::lock_dirs(&stage.join("backup"))?;
 for n in FILES{if Some(file_hash(&stage.join("backup").join(n))?)!=j.before[n]{return Err(format!("Резерв {n} повреждён; файлы сохранены."))}
 if !crate::installer_data::recoverable(j.before[n],j.after[n],current_hash(&root.join(n))?){return Err(format!("Файл {n} изменён извне; файлы сохранены."))}}
 Ok(())
}
fn restore_file(root:&Path,stage:&Path,name:&'static str,j:&crate::installer_data::Journal)->Result<()>{
    if !crate::installer_data::recoverable(j.before[name],j.after[name],current_hash(&root.join(name))?){return Err(format!("Файл {name} изменён извне."))}
    let backup=stage.join("backup");let restore=stage.join("restore");if Some(file_hash(&backup.join(name))?)!=j.before[name]{return Err(format!("Резерв {name} повреждён."))}
    let _backup=crate::update_winfile::lock_dirs(&backup)?;
    if !dir(&restore){fs::create_dir(&restore).map_err(|e|ioerr("Не удалось создать папку восстановления",e))?;}
    let _restore=crate::update_winfile::lock_dirs(&restore)?;
    // If a member was never replaced (e.g. another instance has the DLL
    // mapped), its intact original is already restored. Avoid attempting an
    // unnecessary rename of that mapped file.
    if let (Ok(mut old),Ok(mut installed))=(open_read(&backup.join(name)),open_read(&root.join(name))){
        if let (Ok(a),Ok(b))=(hash(&mut old),hash(&mut installed)){if a==b{return Ok(())}}
    }
    let dest=restore.join(name);
    if regular(&dest){safe_remove(&dest);}
    // Keep originals in backup untouched until successful recovery, so even
    // interrupted rollback is repeatable.
    copy_locked(&backup.join(name),&dest,update_data::MAX_PACKAGE)?;
    if Some(file_hash(&dest)?)!=j.before[name]{return Err("Резерв изменился.".into())}
    move_replace(&dest,&root.join(name))
}
fn restore(root:&Path,stage:&Path,j:&crate::installer_data::Journal)->Result<()>{check_recovery(root,stage,j)?;for n in update_data::install_order(){restore_file(root,stage,n,j)?;}Ok(())}
fn restart_old(root:&Path)->Result<()>{
    Command::new(root.join("Hadal.exe")).current_dir(root).spawn().map(|_|()).map_err(|e|ioerr("Не удалось перезапустить Hadal",e))
}
fn restart_new(root:&Path,stage:&Path)->Result<()>{
    let name=stage.file_name().ok_or("Нет имени временной папки")?;
    let mut child=Command::new(root.join("Hadal.exe")).current_dir(root).arg("--update-post").arg(name).spawn().map_err(|e|ioerr("Не удалось запустить новую версию",e))?;
    let start=Instant::now();
    loop{
        if has(stage,"started"){return Ok(())}
        match child.try_wait(){Ok(Some(_))=>return Err("Новая версия завершилась до подтверждения запуска".into()),Err(e)=>{let _=child.kill();let _=child.wait();return Err(ioerr("Не удалось проверить запуск новой версии",e))},_=>{}}
        if start.elapsed()>Duration::from_secs(60){
            let _=child.kill();let _=child.wait();
            return Err("Новая версия не подтвердила запуск".into())
        }
        thread::sleep(Duration::from_millis(100));
    }
}
fn install(root:&Path,stage:&Path,receipt:crate::runtime_ownership::Ownership)->Result<()>{
    let _op=crate::runtime_ownership::Operation::acquire(root)?;
    let _new=crate::update_winfile::lock_dirs(&stage.join("new"))?;
    if !crate::prerequisites::vc_ready(){return Err("Системные компоненты недоступны.".into())}
    let journal=match backup(root,stage,&receipt){Ok(j)=>j,Err(e)=>{if marker(stage,"done").is_ok(){drop(_op);let _=restart_old(root);}return Err(format!("Обновление не начато. {e}"))}};
    let apply=(||->Result<()>{check_recovery(root,stage,&journal)?;
    for name in update_data::install_order(){if current_hash(&root.join(name))?!=journal.before[name]{return Err(format!("Файл {name} изменился."))}let source=stage.join("new").join(name);if file_hash(&source)?!=receipt.hashes[name]{return Err("Проверенный файл изменился.".into())}if journal.before[name]!=Some(receipt.hashes[name]){move_replace(&source,&root.join(name))?;}}
    if crate::runtime_ownership::collect(root,receipt.version)?!=receipt{return Err("Установленные файлы изменились.".into())}Ok(())})();
    if let Err(e)=apply{if restore(root,stage,&journal).is_ok(){marker(stage,"done")?;drop(_op);let _=restart_old(root);return Err(format!("Восстановлена прежняя версия. {e}"))}return Err(format!("Резерв сохранён, восстановление требует проверки. {e}"))}
    match restart_new(root,stage){
        Ok(())=>{if crate::runtime_ownership::collect(root,receipt.version)?!=receipt{return Err("Файлы изменились после проверки запуска.".into())}crate::runtime_ownership::publish(root,&receipt)?;marker(stage,"done")?;Ok(())}
        Err(e)=>{
            if restore(root,stage,&journal).is_ok(){marker(stage,"done")?;drop(_op);let _=restart_old(root);Err(format!("Новая версия не запустилась, восстановлена предыдущая. {e}"))}
            else{Err(format!("Новая версия не запустилась; резервная копия сохранена. Повторный запуск Hadal продолжит восстановление. {e}"))}
        }
    }
}
fn worker_inner(args:Vec<std::ffi::OsString>)->Result<()>{
    let (root,stage)=own_stage(WORKER)?;
    let result=(||->Result<()>{
        if args.len()!=4{return Err("Некорректные параметры помощника".into())}
        let pid=args[0].to_str().and_then(|v|v.parse::<u32>().ok()).ok_or("Неверный PID")?;
        let version=args[1].to_str().and_then(Version::parse_tag).ok_or("Неверный тег обновления")?;
        let digest=update_data::parse_digest(&format!("sha256:{}",args[2].to_str().ok_or("Нет SHA-256")?)).ok_or("Неверный SHA-256")?;
        let size=args[3].to_str().and_then(|s|s.parse::<u64>().ok()).filter(|n|*n>0&&*n<=update_data::MAX_PACKAGE).ok_or("Неверный размер")?;
        let rel=Release{version,digest,size};
        let _dirs=crate::update_winfile::lock_dirs(&stage)?;
        let _operation=lock(&stage)?;
        let parent=parent(pid,&root)?;
        // Resolve the release again through the pinned repository; never
        // trust a manually supplied digest as the source of authorization.
        if update_http::latest(current())?!=Some(rel.clone()){return Err("Релиз GitHub изменился; проверь обновления снова".into())}
        let receipt=extract(&stage,&rel)?;
        marker(&stage,"ready")?;
        wait_exit(&parent,&stage,true)?;
        install(&root,&stage,receipt)
    })();
    if let Err(e)=&result{log_error(&stage,e);if has(&stage,"commit"){alert(e);}}
    result
}
pub fn worker()->i32{if worker_inner(std::env::args_os().skip(2).collect()).is_ok(){0}else{2}}

/// New process only acknowledges after real UI startup has succeeded. It
/// accepts a basename of a stage under its own installation, never a path.
pub fn post_start(name:&std::ffi::OsStr)->Result<()>{
    if !name.to_str().is_some_and(stage_name){return Err("Некорректный идентификатор обновления".into())}
    let root=install_root()?;let stage=root.join(name);validate_stage(&root,&stage)?;
    if !has(&stage,"commit")||!has(&stage,"backup-complete")||has(&stage,"done"){return Err("Нет активной операции обновления".into())}
    let after=if !stage.join("journal.json").exists(){
      let helper=stage.join(WORKER);let _helper=open_read(&helper)?;let v=crate::update_winfile::file_version(&helper)?;
      if v>Version([0,0,1,18])||crate::update_winfile::file_product(&helper)?!="Hadal"{return Err("Нет журнала нового обновления.".into())}
      let cancel=AtomicBool::new(false);let rel=update_http::exact(current())?;update_http::signed(&rel,&cancel)?.check(&rel)?.files
    }else{let j=read_journal(&stage)?;if j.version!=current(){return Err("Версия не совпала с журналом.".into())}j.after};
    if crate::runtime_ownership::collect(&root,current())?.hashes!=after{return Err("Комплект новой версии изменился.".into())}
    marker(&stage,"started")?;let start=Instant::now();while !has(&stage,"done"){if start.elapsed()>Duration::from_secs(60){return Err("Помощник не завершил транзакцию; профиль не открыт.".into())}thread::sleep(Duration::from_millis(100));}Ok(())
}
/// Repair current-user Start Menu integration only after successful update
/// startup. A Shell failure is non-fatal and never rolls back client files.
pub fn repair_start_menu()->Result<()> {
    let root=install_root()?;
    crate::install_integration::refresh(&root,current())?;if crate::install_integration::start_menu_repair_allowed(&root)?{crate::shortcuts::repair_start_menu(&root)?;}Ok(())
}
fn stages(root:&Path)->Result<Vec<PathBuf>>{
 let mut found=Vec::new();for result in fs::read_dir(root).map_err(|e|e.to_string())?{let e=result.map_err(|e|e.to_string())?;if !e.file_name().to_str().is_some_and(stage_name){continue}if !e.file_type().map_err(|e|e.to_string())?.is_dir(){continue}let p=e.path();validate_stage(root,&p)?;if found.len()>=64{return Err("Слишком много папок обновления.".into())}found.push(p)}Ok(found)
}
pub fn maintenance(root:&Path)->Result<()>{
 for p in stages(root)?{if !has(&p,"owner")&&!has(&p,"ready")&&!has(&p,"commit")&&!has(&p,"done"){continue}
 let guard=lock(&p)?;if has(&p,"backup-complete")&&!has(&p,"done"){return Err("Есть незавершённое обновление.".into())}drop(guard);clean(&p);
 if has(&p,"owner")||has(&p,"ready")||has(&p,"commit")||has(&p,"done"){return Err("Не удалось очистить папку обновления.".into())}}
 Ok(())
}
pub fn inspect_stages(root:&Path)->Result<()>{for p in stages(root)?{if has(&p,"backup-complete")&&!has(&p,"done"){return Err("Есть незавершённое обновление. Сначала восстанови его.".into())}}Ok(())}
pub fn cleanup_finished(){if let Ok(root)=install_root(){if let Ok(_op)=crate::runtime_ownership::Operation::acquire(&root){if let Ok(paths)=stages(&root){for p in paths{let same=p.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.starts_with(&format!("{STAGE}{}-",process::id())));if has(&p,"done")||!same&&!has(&p,"commit")&&!has(&p,"backup-complete"){clean(&p)}}}}}}
pub fn ensure_closed(root:&Path)->Result<()>{
 let _dirs=crate::update_winfile::lock_dirs(root)?;
 for n in FILES{let p=root.join(n);match fs::symlink_metadata(&p){Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},Ok(m)if m.is_file()&&no_reparse(&m)=>{let f=OpenOptions::new().read(true).write(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&p).map_err(|_|format!("Файл {n} используется; полностью закрой Hadal, включая трей."))?;if !no_reparse(&f.metadata().map_err(|e|e.to_string())?){return Err("Файл изменился.".into())}},_=>return Err(format!("Небезопасный файл {n}."))}}Ok(())
}
fn recover_transaction(root:&Path,stage:&Path)->Result<()>{
 let j=read_journal(stage)?;if has(stage,"started"){let receipt=crate::runtime_ownership::Ownership{version:j.version,hashes:j.after.clone()};if crate::runtime_ownership::collect(root,j.version)?!=receipt{return Err("Подтверждённый комплект новой версии изменился; резерв сохранён.".into())}crate::runtime_ownership::publish(root,&receipt)?;}else{restore(root,stage,&j)?;}marker(stage,"done")
}
pub fn recover_stages(root:&Path)->Result<()>{
 let _runtime=crate::runtime_ownership::Operation::acquire(root)?;ensure_closed(root)?;
 for stage in stages(root)?{if has(&stage,"done")||!has(&stage,"backup-complete"){continue}let _dirs=crate::update_winfile::lock_dirs(&stage)?;let _guard=lock(&stage)?;recover_transaction(root,&stage)?;}maintenance(root)
}
/// Recover on ordinary startup if an earlier installer was forcibly stopped
/// between atomic moves. Use a copy of the currently executing EXE, never
/// execute leftover staged content selected by a directory name.
pub fn preflight()->bool{
    let Ok(root)=install_root()else{return true};
    let stages=match stages(&root){Ok(v)=>v,Err(e)=>{alert(&e);return false}};
    for stage in stages{
        if has(&stage,"done"){clean(&stage);continue}
        if !has(&stage,"commit"){clean(&stage);continue}
        let dirs=match crate::update_winfile::lock_dirs(&stage){Ok(v)=>v,Err(e)=>{alert(&e);return false}};
        let operation=match lock(&stage){Ok(x)=>x,Err(_)=>{unsafe{MessageBoxW(std::ptr::null_mut(),w!("Hadal ещё обновляется. Повтори запуск после завершения."),w!("Hadal"),MB_ICONWARNING);}return false}};
        if !has(&stage,"backup-complete"){drop(operation);drop(dirs);clean(&stage);continue}
        let recovery=stage.join(RECOVERY);safe_remove(&recovery);
        if let Err(e)=copy_locked(&root.join("Hadal.exe"),&recovery,update_data::MAX_PACKAGE){alert(&e);return false}
        safe_remove(&stage.join("recover-ready"));
        let mut child=match Command::new(&recovery).current_dir(&root).arg("--update-recover").arg(process::id().to_string()).creation_flags(CREATE_NO_WINDOW).spawn(){Ok(c)=>c,Err(e)=>{alert(&ioerr("Не удалось запустить восстановление",e));return false}};
        drop(operation);drop(dirs);
        let start=Instant::now();
        while start.elapsed()<Duration::from_secs(10){
            if has(&stage,"recover-ready"){return false}
            if child.try_wait().ok().flatten().is_some(){break}
            thread::sleep(Duration::from_millis(100));
        }
        let _=child.kill();let _=child.wait();alert("Не удалось подготовить восстановление предыдущей версии. Резервные файлы оставлены в папке обновления.");return false
    }
    true
}
fn recover_inner()->Result<()>{
    let (root,stage)=own_stage(RECOVERY)?;
    let pid=std::env::args_os().nth(2).and_then(|v|v.to_str().and_then(|v|v.parse::<u32>().ok())).ok_or("Нет PID восстановления")?;
    // Parent holds the mutex briefly through launch, then releases it.
    let _dirs=crate::update_winfile::lock_dirs(&stage)?;
    let deadline=Instant::now()+Duration::from_secs(3);
    let _operation=loop{match lock(&stage){Ok(v)=>break v,Err(e)=>{if Instant::now()>=deadline{return Err(e)}thread::sleep(Duration::from_millis(50));}}};
    let p=parent(pid,&root)?;
    if !has(&stage,"commit")||!has(&stage,"backup-complete")||has(&stage,"done"){return Err("Нет незавершённого обновления".into())}
    marker(&stage,"recover-ready")?;
    wait_exit(&p,&stage,false)?;
    let runtime=crate::runtime_ownership::Operation::acquire(&root)?;
    recover_transaction(&root,&stage)?;
    drop(runtime);
    restart_old(&root)
}
pub fn recovery()->i32{match recover_inner(){Ok(())=>0,Err(e)=>{alert(&e);2}}}
#[cfg(test)]mod recovery_tests{
 use super::*;
 fn temp()->PathBuf{let p=std::env::temp_dir().join(format!("hadal-updater-fixture-{}-{}",process::id(),SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&p).unwrap();p}
 fn fixture(root:&Path)->(PathBuf,crate::installer_data::Journal){
 let stage=root.join(".hadal-update-123-456");fs::create_dir(&stage).unwrap();fs::create_dir(stage.join("backup")).unwrap();marker(&stage,"owner").unwrap();marker(&stage,"commit").unwrap();marker(&stage,"backup-complete").unwrap();
 let mut before=std::collections::BTreeMap::new();let mut after=std::collections::BTreeMap::new();for n in FILES{fs::write(stage.join("backup").join(n),format!("original {n}")).unwrap();fs::write(root.join(n),format!("update {n}")).unwrap();before.insert(n,Some(file_hash(&stage.join("backup").join(n)).unwrap()));after.insert(n,file_hash(&root.join(n)).unwrap());}
 (stage,crate::installer_data::Journal{stage:".hadal-update-123-456".into(),version:Version([0,0,1,19]),before,after})
 }
 #[test]fn rollback_checks_entire_backup_before_touching_any_file(){
 let root=temp();let(stage,j)=fixture(&root);fs::write(stage.join("backup").join("ffmpeg.exe"),b"corrupt").unwrap();assert!(restore(&root,&stage,&j).is_err());for n in FILES{assert_eq!(file_hash(&root.join(n)).unwrap(),j.after[n]);}
 fs::write(stage.join("backup").join("ffmpeg.exe"),b"original ffmpeg.exe").unwrap();fs::write(root.join("tdjson.dll"),b"foreign").unwrap();assert!(restore(&root,&stage,&j).is_err());assert_eq!(fs::read(root.join("tdjson.dll")).unwrap(),b"foreign");assert_eq!(file_hash(&root.join("Hadal.exe")).unwrap(),j.after["Hadal.exe"]);
 fs::write(root.join("tdjson.dll"),b"update tdjson.dll").unwrap();restore(&root,&stage,&j).unwrap();restore(&root,&stage,&j).unwrap();for n in FILES{assert_eq!(Some(file_hash(&root.join(n)).unwrap()),j.before[n]);fs::remove_file(root.join(n)).unwrap();}marker(&stage,"done").unwrap();clean(&stage);fs::remove_dir(root).unwrap();
 }
 #[test]fn stages_clean_orphan_and_done_but_preserve_unknown(){
 let root=temp();let orphan=root.join(".hadal-update-1-1");let done=root.join(".hadal-update-2-2");let unknown=root.join(".hadal-update-3-3");for p in [&orphan,&done,&unknown]{fs::create_dir(p).unwrap();}marker(&orphan,"owner").unwrap();fs::write(orphan.join(PACKAGE),b"partial").unwrap();marker(&done,"owner").unwrap();marker(&done,"backup-complete").unwrap();marker(&done,"done").unwrap();fs::write(unknown.join("personal.txt"),b"preserve").unwrap();maintenance(&root).unwrap();assert!(!orphan.exists()&&!done.exists());assert_eq!(fs::read(unknown.join("personal.txt")).unwrap(),b"preserve");fs::remove_file(unknown.join("personal.txt")).unwrap();fs::remove_dir(unknown).unwrap();fs::remove_dir(root).unwrap();
 }
}

#[cfg(test)]
mod member_transport_tests{
 use super::*;
 #[test]fn changed_member_bytes_only_legacy_fallback_and_tamper(){
    use std::collections::BTreeMap;
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let root=std::env::temp_dir().join(format!("Hadal-update-transport-{}-{stamp}",process::id()));fs::create_dir(&root).unwrap();
    let mut payloads=BTreeMap::new();let mut hashes=BTreeMap::new();let mut sizes=BTreeMap::new();
    for (i,name) in FILES.iter().enumerate(){let n=if *name=="Hadal.exe"{8192}else{64*1024};let bytes=vec![(i+1)as u8;n];sizes.insert(*name,n as u64);hashes.insert(*name,crate::update_winfile::sha256(&mut &bytes[..]).unwrap());payloads.insert(*name,bytes);fs::write(root.join(name),&payloads[name]).unwrap();}
    let full=sizes.values().sum::<u64>()+1024;let m=crate::release_signature::Manifest{release:Release{version:Version([0,0,2,1]),digest:[0;32],size:full},commit:"00".repeat(20),installer_size:1,installer_digest:[0;32],files:hashes,sizes};
    let stop=AtomicBool::new(false);let progress=AtomicU64::new(0);let stage=root.join("staging");fs::create_dir(&stage).unwrap();
    // Same-size changed executable; the remaining seven runtime files are
    // exact digest matches. The transport receives actual body bytes only.
    fs::write(root.join("Hadal.exe"),vec![0u8;8192]).unwrap();let mut fetched=vec![];let mut body_bytes=0usize;
    assert!(prepare_members_with(&root,&stage,&m,&progress,&stop,|name,out,_|{fetched.push(name);out.write_all(&payloads[name]).unwrap();body_bytes+=payloads[name].len();Ok(true)}).unwrap());
    assert_eq!(fetched,vec!["Hadal.exe"]);assert_eq!(body_bytes,8192);assert!((body_bytes as u64)<full/10);
    // Actual staged set fails if any reused byte is altered.
    fs::write(stage.join("new").join("tdjson.dll"),vec![0;64*1024]).unwrap();assert!(verify_member_set(&stage.join("new"),&m).is_err());clear_new(&stage.join("new")).unwrap();
    fs::write(root.join("tdjson.dll"),vec![0;64*1024]).unwrap();let mut fetched=vec![];let mut body_bytes=0;
    assert!(prepare_members_with(&root,&stage,&m,&progress,&stop,|name,out,_|{fetched.push(name);out.write_all(&payloads[name]).unwrap();body_bytes+=payloads[name].len();Ok(true)}).unwrap());
    assert_eq!(fetched,vec!["Hadal.exe","tdjson.dll"]);assert_eq!(body_bytes,8192+64*1024);clear_new(&stage.join("new")).unwrap();
    // A missing local component is also never assumed identical. The
    // normal client still refuses an incomplete/unknown installation;
    // this staging path cannot silently omit the missing member.
    fs::remove_file(root.join("tdjson.dll")).unwrap();let mut fetched=vec![];
    assert!(prepare_members_with(&root,&stage,&m,&progress,&stop,|name,out,_|{fetched.push(name);out.write_all(&payloads[name]).unwrap();Ok(true)}).unwrap());assert_eq!(fetched,vec!["Hadal.exe","tdjson.dll"]);clear_new(&stage.join("new")).unwrap();
    fs::write(root.join("tdjson.dll"),&payloads["tdjson.dll"]).unwrap();
    assert!(!prepare_members_with(&root,&stage,&m,&progress,&stop,|_,_,_|Ok(false)).unwrap());assert!(!stage.join("new").exists());assert_eq!(progress.load(std::sync::atomic::Ordering::Acquire),0);
    // A corrupt served member is rejected, never treated as legacy.
    assert!(prepare_members_with(&root,&stage,&m,&progress,&stop,|name,out,_|{out.write_all(&vec![0;payloads[name].len()]).unwrap();Ok(true)}).is_err());clear_new(&stage.join("new")).unwrap();
    fs::remove_dir(stage).unwrap();for name in FILES{fs::remove_file(root.join(name)).unwrap();}fs::remove_dir(root).unwrap();
 }
}
