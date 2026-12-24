//! Fresh-install/reinstall transaction. Same shared release/ZIP validation as
//! the app updater, no profile paths, no scripts, no recursive deletion.
use crate::{installer_data::{self,Journal,JOURNAL,PREFIX},update_data::{self,Release,Version,FILES},update_http,update_winfile};
use std::{collections::BTreeMap,fs::{self,File,OpenOptions},io::{Read,Seek,SeekFrom,Write,ErrorKind},path::{Component,Path,PathBuf},os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},sync::atomic::{AtomicU8,AtomicU64,AtomicBool,Ordering},time::{SystemTime,UNIX_EPOCH},process};
use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,MOVEFILE_REPLACE_EXISTING,MOVEFILE_WRITE_THROUGH,MoveFileExW,GetDriveTypeW};
type Result<T>=std::result::Result<T,String>;
pub const DOWNLOAD:u8=0;
pub const VERIFY:u8=1;
pub const COMMIT:u8=2;
pub const CANCELLED:u8=3;
fn err(label:&str,e:std::io::Error)->String{format!("{label}: {e}")}
fn wide(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
fn regular(m:&fs::Metadata)->bool{m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn ordinary_dir(m:&fs::Metadata)->bool{m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn metadata(p:&Path)->Result<Option<fs::Metadata>>{match fs::symlink_metadata(p){Ok(m)=>Ok(Some(m)),Err(e) if e.kind()==ErrorKind::NotFound=>Ok(None),Err(e)=>Err(err("Не удалось проверить путь",e))}}
fn is_dir(p:&Path)->bool{metadata(p).ok().flatten().is_some_and(|m|ordinary_dir(&m))}
fn open_read(p:&Path)->Result<File>{
    let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|err("Не удалось открыть файл",e))?;
    if !regular(&f.metadata().map_err(|e|err("Не удалось проверить файл",e))?){return Err("Файл является ссылкой или не является обычным файлом".into())}Ok(f)
}
fn create_file(p:&Path)->Result<File>{OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|err("Не удалось создать файл",e))}
fn write_new(p:&Path,b:&[u8])->Result<()>{let mut f=create_file(p)?;f.write_all(b).and_then(|_|f.sync_all()).map_err(|e|err("Не удалось сохранить файл",e))}
fn hash_file(p:&Path)->Result<[u8;32]>{let mut f=open_read(p)?;let n=f.metadata().map_err(|e|err("Не удалось проверить размер",e))?.len();if n==0||n>update_data::MAX_PACKAGE{return Err("Недопустимый размер файла Hadal".into())}update_winfile::sha256(&mut f)}
fn hash_optional(p:&Path)->Result<Option<[u8;32]>>{if metadata(p)?.is_none(){Ok(None)}else{hash_file(p).map(Some)}}
fn copy_checked(from:&Path,to:&Path,expected:Option<[u8;32]>)->Result<[u8;32]>{
    let mut source=open_read(from)?;let size=source.metadata().map_err(|e|err("Не удалось проверить исходный файл",e))?.len();if size==0||size>update_data::MAX_PACKAGE{return Err("Недопустимый размер файла Hadal".into())}
    let hash=update_winfile::sha256(&mut source)?;if expected.is_some_and(|e|hash!=e){return Err("Файл был изменён после проверки".into())}
    source.seek(SeekFrom::Start(0)).map_err(|e|err("Не удалось перечитать файл",e))?;
    let mut output=create_file(to)?;if std::io::copy(&mut source,&mut output).map_err(|e|err("Не удалось скопировать файл",e))?!=size{return Err("Размер копии изменился".into())}
    output.sync_all().map_err(|e|err("Не удалось сохранить копию",e))?;drop(output);if hash_file(to)?!=hash{return Err("Проверка резервной копии не прошла".into())}Ok(hash)
}
fn remove_regular(p:&Path)->Result<()>{match metadata(p)?{None=>Ok(()),Some(m)if regular(&m)=>fs::remove_file(p).map_err(|e|err("Не удалось удалить временный файл",e)),_=>Err("Не удаляю ссылку или неизвестный файл".into())}}
fn mv(from:&Path,to:&Path,replace:bool)->Result<()>{let f=wide(from);let t=wide(to);let flags=MOVEFILE_WRITE_THROUGH|if replace{MOVEFILE_REPLACE_EXISTING}else{0};if unsafe{MoveFileExW(f.as_ptr(),t.as_ptr(),flags)}==0{return Err(err("Не удалось атомарно переместить файл",std::io::Error::last_os_error()))}Ok(())}
/// Folder path is interpreted literally, never resolved through junctions or
/// redirected drives. Ensure no path under the real Hadal profile directory.
pub fn target(input:&str,profile:&Path)->Result<PathBuf>{
    let normal=installer_data::lexical(input).ok_or("Укажи абсолютную локальную папку без ссылок, '..' и системных имён.")?;
    if normal.encode_utf16().count()>180{return Err("Путь слишком длинный для безопасной установки всех файлов Windows. Выбери папку с более коротким путём.".into())}
    if installer_data::inside(&normal,&profile.to_string_lossy()){return Err("Папка профилей Hadal не может быть папкой установки.".into())}
    // Also protect the application's actual environment-based profile path if
    // the Windows known-folder mapping differs from LOCALAPPDATA.
    if let Some(local)=std::env::var_os("LOCALAPPDATA"){if installer_data::inside(&normal,&PathBuf::from(local).join("Hadal").to_string_lossy()){return Err("Нельзя устанавливать в папку данных Hadal.".into())}}
    let root=[normal.as_bytes()[0]as u16,58,92,0];if !matches!(unsafe{GetDriveTypeW(root.as_ptr())},2|3|6){return Err("Установка разрешена только на локальный диск.".into())}
    let p=PathBuf::from(normal);
    // Validate all existing ancestors, without creating anything in UI.
    let mut prefix=PathBuf::new();let mut existing=PathBuf::new();for c in p.components(){prefix.push(c);if !matches!(c,Component::Normal(_)){existing=prefix.clone();continue}match metadata(&prefix)?{Some(m)if ordinary_dir(&m)=>existing=prefix.clone(),None=>break,_=>return Err("Путь содержит ссылку или файл вместо папки.".into())}}
    // Resolve existing ordinary directory aliases/8.3 names so a short DOS
    // alias cannot disguise the profile folder from the lexical guard.
    let _locks=update_winfile::lock_dirs(&existing)?;
    if let (Ok(real),Ok(suffix))=(fs::canonicalize(&existing),p.strip_prefix(&existing)){
        let real=real.join(suffix);let real=real.to_string_lossy();let real=real.strip_prefix(r"\\?\").unwrap_or(&real);
        let mut protected=vec![profile.to_owned()];if let Some(local)=std::env::var_os("LOCALAPPDATA"){protected.push(PathBuf::from(local).join("Hadal"));}
        for path in protected{if let Ok(canonical)=fs::canonicalize(path){let text=canonical.to_string_lossy();let text=text.strip_prefix(r"\\?\").unwrap_or(&text);if installer_data::inside(real,text){return Err("Нельзя устанавливать в папку данных Hadal.".into())}}}
    }
    Ok(p)
}
/// Keep parent handles open across creation, preventing ancestor substitution.
fn ensure_parent(path:&Path)->Result<Vec<File>>{
    let mut prefix=PathBuf::new();let mut locks=Vec::new();
    for c in path.components(){prefix.push(c);if !matches!(c,Component::Normal(_)){continue}
        match metadata(&prefix)?{None=>fs::create_dir(&prefix).map_err(|e|err("Не удалось создать папку установки",e))?,Some(m) if ordinary_dir(&m)=>{},_=>return Err("Небезопасный путь к папке установки".into())}
        locks=update_winfile::lock_dirs(&prefix)?;
    }Ok(locks)
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Plan{Missing,Empty,Existing{version:Option<Version>,names:Vec<&'static str>}}
impl Plan{pub fn existing(&self)->bool{matches!(self,Self::Existing{..})}pub fn version(&self)->Option<Version>{if let Self::Existing{version,..}=self{*version}else{None}}}
fn pe(p:&Path,dll:bool)->Result<bool>{let f=open_read(p)?;let mut data=Vec::new();f.take(1024*1024+64).read_to_end(&mut data).map_err(|e|err("Не удалось проверить PE",e))?;Ok(update_data::pe_x64(&data,dll))}
pub fn inspect(root:&Path)->Result<Plan>{
    let Some(m)=metadata(root)?else{return Ok(Plan::Missing)};if !ordinary_dir(&m){return Err("Папка установки является ссылкой или не является папкой.".into())}let _locks=update_winfile::lock_dirs(root)?;
    if metadata(&root.join(JOURNAL))?.is_some(){return Err("Обнаружена незавершённая установка. Восстанови прежнюю версию кнопкой «Восстановить».".into())}
    let mut entries=fs::read_dir(root).map_err(|e|err("Не удалось проверить папку установки",e))?;
    if entries.next().is_none(){return Ok(Plan::Empty)}
    crate::update_install::inspect_stages(root)?;
    let exe=root.join("Hadal.exe");if !pe(&exe,false).unwrap_or(false){return Err("Папка не пуста и это не распознанная установка Hadal. Выбери новую пустую папку.".into())}
    let product=update_winfile::file_product(&exe).ok();let version=update_winfile::file_version(&exe).ok();
    let mut names=Vec::new();for name in FILES{let p=root.join(name);if let Some(m)=metadata(&p)?{if !regular(&m)||!pe(&p,name.ends_with(".dll"))?{return Err(format!("Существующий файл {name} не является допустимым файлом Hadal x64."))}names.push(name);}}
    if product.as_deref().is_some_and(|p|p!="Hadal"){return Err("Существующий файл имеет другое имя продукта. Выбери новую папку.".into())}
    // Older builds before the version resource used the exact native runtime
    // layout. Reinstall is only possible if all recognizable core files exist.
    if product.is_none(){ // legacy detection, no reliance on a filename alone
        if !["Hadal.exe","tdjson.dll","rlottie.dll","WebView2Loader.dll","ffmpeg.exe"].iter().all(|n|names.contains(n)){return Err("Не удалось подтвердить, что эта папка содержит старый Hadal. Выбери новую папку.".into())}
    }
    Ok(Plan::Existing{version,names})
}
fn preflight_closed(root:&Path,plan:&Plan)->Result<()>{if let Plan::Existing{names,..}=plan{for name in names{let p=root.join(name);let f=OpenOptions::new().read(true).write(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&p).map_err(|_|format!("Файл {name} используется или недоступен. Полностью закрой Hadal и повтори установку."))?;if !regular(&f.metadata().map_err(|e|err("Не удалось проверить файл Hadal",e))?){return Err("Файл Hadal изменился".into())}}}Ok(())}
struct Stage{path:PathBuf,keep:bool}
impl Drop for Stage{fn drop(&mut self){if !self.keep{clean(&self.path)}}}
fn new_stage(parent:&Path)->Result<Stage>{
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|"Неверное системное время")?.as_nanos();let path=parent.join(format!("{PREFIX}{}-{stamp}",process::id()));
    fs::create_dir(&path).map_err(|e|err("Не удалось создать временную папку рядом с установкой",e))?;if !is_dir(&path){return Err("Небезопасная временная папка".into())}Ok(Stage{path,keep:false})
}
fn safe_stage(parent:&Path,path:&Path)->bool{path.parent()==Some(parent)&&path.file_name().and_then(|s|s.to_str()).is_some_and(installer_data::stage_name)&&is_dir(path)&&update_winfile::lock_dirs(path).is_ok()}
fn clean(stage:&Path){
    let Some(parent)=stage.parent()else{return};if !safe_stage(parent,stage){return}let Ok(stage_lock)=update_winfile::lock_dirs(stage)else{return};
    for d in ["new","backup","restore"]{let dir=stage.join(d);if is_dir(&dir){if let Ok(lock)=update_winfile::lock_dirs(&dir){for name in FILES{let _=remove_regular(&dir.join(name));}if d=="new"{let _=remove_regular(&dir.join(crate::runtime_ownership::NAME));}drop(lock);let _=fs::remove_dir(dir);}}}
    for n in ["package.zip","transaction.json","maintenance.exe","manifest","signature"]{let _=remove_regular(&stage.join(n));}drop(stage_lock);let _=fs::remove_dir(stage);
}
fn checked_package(stage:&Path,rel:&Release,offline:Option<&Path>,progress:&AtomicU64,cancel:&AtomicBool,phase:&AtomicU8)->Result<(BTreeMap<&'static str,[u8;32]>,crate::release_signature::Manifest)>{
    let envelope=if let Some(dir)=offline{crate::release_signature::local(dir)?}else{update_http::signed(rel,cancel)?};
    let signed=envelope.check(rel)?;
    write_new(&stage.join("manifest"),&envelope.manifest)?;
    write_new(&stage.join("signature"),&envelope.signature)?;
    let path=stage.join("package.zip");let mut out=create_file(&path)?;
    if let Some(dir)=offline{let _dirs=update_winfile::lock_dirs(dir)?;let mut f=open_read(&dir.join(update_data::ASSET))?;if f.metadata().map_err(|e|e.to_string())?.len()!=rel.size{return Err("Размер локального архива не совпал с подписью.".into())}let mut buffer=[0u8;65536];let mut copied=0u64;loop{if cancel.load(Ordering::Acquire){return Err("Установка отменена.".into())}let n=f.read(&mut buffer).map_err(|e|e.to_string())?;if n==0{break}copied+=n as u64;if copied>rel.size{return Err("Размер архива изменился.".into())}out.write_all(&buffer[..n]).map_err(|e|e.to_string())?;progress.store(copied,Ordering::Release);}}
    else{update_http::download(rel,&mut out,progress,cancel)?;}out.sync_all().map_err(|e|err("Не удалось завершить загрузку",e))?;drop(out);
    phase.compare_exchange(DOWNLOAD,VERIFY,Ordering::AcqRel,Ordering::Acquire).map_err(|_|"Установка отменена")?;
    let mut f=open_read(&path)?;if f.metadata().map_err(|e|err("Не удалось проверить пакет",e))?.len()!=rel.size||update_winfile::sha256(&mut f)?!=rel.digest{return Err("SHA-256 или размер пакета не совпал с GitHub.".into())}
    let entries=update_data::stored_entries(&mut f).ok_or("Недопустимый формат ZIP установщика")?;
    let dir=stage.join("new");fs::create_dir(&dir).map_err(|e|err("Не удалось создать папку извлечения",e))?;let _dirs=update_winfile::lock_dirs(&dir)?;
    let mut hashes=BTreeMap::new();
    for entry in entries{
        if signed.sizes[entry.name]!=entry.size{return Err("Размер файла не совпал с подписью.".into())}
        let path=dir.join(entry.name);let mut out=create_file(&path)?;
        entry.copy_to(&mut f,&mut out,||cancel.load(Ordering::Acquire)).map_err(|e|err("Не удалось извлечь ZIP",e))?;
        out.sync_all().map_err(|e|err("Не удалось сохранить файл",e))?;drop(out);
        hashes.insert(entry.name,hash_file(&path)?);
    }
    if hashes!=signed.files{return Err("Хэши файлов не совпали с подписью.".into())}
    let exe=dir.join("Hadal.exe");if update_winfile::file_version(&exe)?!=rel.version||update_winfile::file_product(&exe)?!="Hadal"{return Err("Двоичный Hadal.exe не соответствует тегу или продукту релиза.".into())}
    update_winfile::probe_runtime(&dir)?;crate::install_integration::prepare(stage,rel,&signed,offline,cancel)?;
    Ok((hashes,signed))
}
fn prepare_journal(root:&Path,stage:&Path,rel:&Release,after:BTreeMap<&'static str,[u8;32]>)->Result<Journal>{
    let backup=stage.join("backup");fs::create_dir(&backup).map_err(|e|err("Не удалось создать папку резервной копии",e))?;let _dirs=update_winfile::lock_dirs(&backup)?;
    let mut before=BTreeMap::new();for name in FILES{let p=root.join(name);let hash=match metadata(&p)?{None=>None,Some(m)if regular(&m)=>Some(copy_checked(&p,&backup.join(name),None)?),_=>return Err("Файл установки изменился или является ссылкой".into())};before.insert(name,hash);}
    let stage_name=stage.file_name().and_then(|s|s.to_str()).ok_or("Некорректная временная папка")?.into();
    Ok(Journal{stage:stage_name,version:rel.version,before,after})
}
fn current_hashes(root:&Path,journal:&Journal)->Result<()>{for name in FILES{let current=hash_optional(&root.join(name))?;if !installer_data::recoverable(journal.before[name],journal.after[name],current){return Err(format!("Файл {name} был изменён отдельно. Не трогаю его; резервная копия сохранена."))}}Ok(())}
fn restore(root:&Path,stage:&Path,journal:&Journal)->Result<()>{
    let backup=stage.join("backup");let _backup_dirs=update_winfile::lock_dirs(&backup)?;let restore=stage.join("restore");if metadata(&restore)?.is_none(){fs::create_dir(&restore).map_err(|e|err("Не удалось создать папку восстановления",e))?;}let _restore_dirs=update_winfile::lock_dirs(&restore)?;
    // Validate all original bytes before replacing anything.
    for name in FILES{if let Some(hash)=journal.before[name]{if hash_file(&backup.join(name))?!=hash{return Err(format!("Резервная копия {name} повреждена."))}}}
    current_hashes(root,journal)?;
    let mut failures=Vec::new();for name in update_data::install_order(){let result=(||->Result<()>{
        let destination=root.join(name);let current=hash_optional(&destination)?;let original=journal.before[name];
        if !installer_data::recoverable(original,journal.after[name],current){return Err(format!("{name} изменён вне установки"))}
        if current==original{return Ok(())}
        if let Some(hash)=original{let temp=restore.join(name);remove_regular(&temp)?;copy_checked(&backup.join(name),&temp,Some(hash))?;mv(&temp,&destination,current.is_some())?;if hash_file(&destination)?!=hash{return Err(format!("Не совпала восстановленная копия {name}"))}}
        else if current==Some(journal.after[name]){remove_regular(&destination)?;}
        Ok(())})();if let Err(e)=result{failures.push(e)}}
    if !failures.is_empty(){return Err(format!("Не все файлы восстановлены; резерв сохранён: {}",failures.join("; ")))}
    remove_regular(&root.join(JOURNAL))?;Ok(())
}
pub fn recover(root:&Path,profile:&Path)->Result<()>{
    let _operation=crate::runtime_ownership::Operation::acquire(root)?;
    target(&root.to_string_lossy(),profile)?;let _root=update_winfile::lock_dirs(root)?;target(&root.to_string_lossy(),profile)?;crate::update_install::ensure_closed(root)?;let f=open_read(&root.join(JOURNAL))?;let mut bytes=Vec::new();f.take(16385).read_to_end(&mut bytes).map_err(|e|err("Не удалось прочитать журнал установки",e))?;
    let journal=Journal::parse(&bytes).ok_or("Журнал незавершённой установки повреждён; файлы не изменены.")?;let parent=root.parent().ok_or("Некорректная папка")?;let stage=parent.join(&journal.stage);
    if !safe_stage(parent,&stage){return Err("Резервная папка отсутствует или небезопасна.".into())}
    {let _stage=update_winfile::lock_dirs(&stage)?;
        let receipt=crate::runtime_ownership::Ownership{version:journal.version,hashes:journal.after.clone()};
        let all_after=FILES.into_iter().all(|n|hash_optional(&root.join(n)).is_ok_and(|h|h==Some(journal.after[n])));
        // Only a signed journal matching all new file hashes may be finished.
        // Old journals (without the signature) retain their rollback behavior.
        let verified=(||->Result<bool>{
            let mut manifest=Vec::new();open_read(&stage.join("manifest"))?.take(8193).read_to_end(&mut manifest).map_err(|e|e.to_string())?;
            let mut signature=Vec::new();open_read(&stage.join("signature"))?.take(385).read_to_end(&mut signature).map_err(|e|e.to_string())?;
            let envelope=crate::release_signature::Signed{manifest,signature};let rel=envelope.release()?;
            let signed=envelope.check(&rel)?;
            Ok(rel.version==journal.version&&signed.files==journal.after)
        })().unwrap_or(false);
        if all_after&&verified{
            crate::runtime_ownership::publish(root,&receipt)?;
            remove_regular(&root.join(JOURNAL))?;
        }else{
            // A previously published new receipt must never be left paired
            // with old files if the stage was tampered with.
            if crate::runtime_ownership::read(root)?.as_ref()==Some(&receipt){return Err("Запись владения обновлена, но новая установка изменена. Резерв сохранён.".into())}
            restore(root,&stage,&journal)?;
        }
    }
    clean(&stage);Ok(())
}
#[derive(Debug)]pub struct Installed{pub root:PathBuf,pub version:Version,pub ownership_ready:bool,pub integration_error:Option<String>,verified:BTreeMap<&'static str,[u8;32]>}
pub fn install(root:PathBuf,profile:PathBuf,plan:Plan,rel:Release,offline:Option<PathBuf>,start_menu:bool,progress:&AtomicU64,cancel:&AtomicBool,phase:&AtomicU8)->Result<Installed>{
    crate::prerequisites::ensure()?;
    target(&root.to_string_lossy(),&profile)?;
    if plan.version().is_some_and(|v|v>rel.version){return Err("Установленная версия новее стабильного релиза. Понижение не выполняется.".into())}
    let parent=root.parent().ok_or("Некорректная папка установки")?;let _parents=ensure_parent(parent)?;
    let _op=crate::runtime_ownership::Operation::acquire(&root)?;
    if inspect(&root)?!=plan{return Err("Папка изменилась после подтверждения. Выбери её повторно.".into())}
    let _root=if plan==Plan::Missing{Vec::new()}else{update_winfile::lock_dirs(&root)?};target(&root.to_string_lossy(),&profile)?;preflight_closed(&root,&plan)?;if plan!=Plan::Missing{crate::update_install::maintenance(&root)?;}
    let owned=if plan.existing(){Some(crate::runtime_ownership::verify_existing(&root,plan.version().ok_or("Версия старой установки неизвестна; выбери новую папку.")?,true)?)}else{None};
    let mut stage=new_stage(parent)?;let _stage=update_winfile::lock_dirs(&stage.path)?;
    let (after,signed)=checked_package(&stage.path,&rel,offline.as_deref(),progress,cancel,phase)?;let verified=after.clone();
    if inspect(&root)?!=plan{return Err("Папка установки изменилась во время загрузки. Ничего не установлено.".into())}
    preflight_closed(&root,&plan)?;
    if phase.compare_exchange(VERIFY,COMMIT,Ordering::AcqRel,Ordering::Acquire).is_err(){return Err("Установка отменена.".into())}
    if plan==Plan::Missing{
        // One same-volume directory rename publishes the entire verified new
        // install; no partially installed target if power is interrupted.
        let receipt=crate::runtime_ownership::Ownership{version:rel.version,hashes:verified.clone()};
        crate::runtime_ownership::publish(&stage.path.join("new"),&receipt)?;
        mv(&stage.path.join("new"),&root,false)?;
    }else{
        // Existing/empty folder: preserve every unknown file and all profile
        // data; backup originals, journal transaction, publish each runtime file
        // atomically (EXE last), rollback on error or next run after interruption.
        let journal=prepare_journal(&root,&stage.path,&rel,after)?;if let Some(owned)=&owned{for name in FILES{if journal.before[name].is_some_and(|h|h!=owned.hashes[name]){return Err(format!("Файл {name} изменился; сохранён."))}}}
        if inspect(&root)?!=plan{return Err("Папка установки изменилась во время резервирования. Файлы не заменены.".into())}
        let marker=stage.path.join("transaction.json");write_new(&marker,&journal.encode())?;
        mv(&marker,&root.join(JOURNAL),false)?;stage.keep=true;
        let apply=(||->Result<()>{
            for name in update_data::install_order(){let destination=root.join(name);let before=journal.before[name];if hash_optional(&destination)?!=before{return Err(format!("Файл {name} изменился перед установкой"))};let new=stage.path.join("new").join(name);if hash_file(&new)?!=journal.after[name]{return Err(format!("Подготовленный файл {name} изменился"))};mv(&new,&destination,before.is_some())?;}
            for name in FILES{if hash_file(&root.join(name))?!=journal.after[name]{return Err(format!("Не совпал установленный файл {name}"))}}
            Ok(())
        })();
        if let Err(e)=apply{match restore(&root,&stage.path,&journal){Ok(())=>{stage.keep=false;return Err(format!("Установка отменена, прежние файлы восстановлены. {e}"))},Err(restore)=>return Err(format!("Установка прервана. {e}. {restore}. Резерв: {}. Запусти установщик и нажми «Восстановить».",stage.path.display()))}}
        // A crash once all members have moved is recoverable by checking
        // the signed manifest and publishing the exact receipt again.
        let receipt=crate::runtime_ownership::Ownership{version:rel.version,hashes:verified.clone()};
        crate::runtime_ownership::publish(&root,&receipt)?;
        remove_regular(&root.join(JOURNAL))?;
        stage.keep=false;
    }
    // Keep parent/root handles until publishing is done. Stage lock must be
    // released before cleanup; Drop only removes installer-owned files.
    drop(_stage);
    let _installed_dirs=update_winfile::lock_dirs(&root)?;
    for name in FILES{if hash_file(&root.join(name))?!=verified[name]{return Err(format!("Установленный файл {name} изменился после публикации."))}}
    let receipt=crate::runtime_ownership::Ownership{version:rel.version,hashes:verified.clone()};
    let ownership_ready=crate::runtime_ownership::publish(&root,&receipt).is_ok();
    let integration_error=if ownership_ready{crate::install_integration::register(&root,&receipt,&stage.path.join("maintenance.exe"),&signed,start_menu).err()}else{Some("Запись владения не сохранена; Installed Apps не зарегистрирован.".into())};
    Ok(Installed{root,version:rel.version,verified,ownership_ready,integration_error})
}

/// Explicit post-install launch. Hold read/delete/write exclusion through
/// process creation and re-check version/product rather than invoke a shell.
pub fn launch_installed(installed:&Installed)->Result<()>{
    let _dirs=update_winfile::lock_dirs(&installed.root)?;let exe=installed.root.join("Hadal.exe");let mut locks=Vec::new();
    for name in FILES{let mut f=open_read(&installed.root.join(name))?;if update_winfile::sha256(&mut f)?!=installed.verified[name]{return Err(format!("Установленный файл {name} был изменён перед запуском."))}locks.push(f);}
    if update_winfile::file_version(&exe)?!=installed.version||update_winfile::file_product(&exe)?!="Hadal"{return Err("Установленный Hadal был изменён перед запуском.".into())}
    std::process::Command::new(exe).current_dir(&installed.root).spawn().map(|_|()).map_err(|e|err("Не удалось запустить Hadal",e))
}
