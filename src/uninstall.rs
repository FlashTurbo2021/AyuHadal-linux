//! Explicit per-user uninstall, neither a shell script nor a recursive folder
//! deletion. Only exact runtime hashes and managed links can be removed.
use crate::{installer_fs, runtime_ownership::{self,Ownership},update_data::{self,FILES,Version},update_http,update_winfile,shortcuts};
use std::{fs::{self,File,OpenOptions},io::Read,path::{Path,PathBuf},os::windows::{ffi::OsStringExt,io::AsRawHandle,fs::{MetadataExt,OpenOptionsExt}},sync::atomic::{AtomicU64,AtomicBool},time::{Duration,Instant},thread};
use windows_sys::Win32::{Foundation::{HANDLE,CloseHandle,GENERIC_READ},System::Threading::{OpenProcess,QueryFullProcessImageNameW,PROCESS_QUERY_LIMITED_INFORMATION},Storage::FileSystem::{DELETE,FILE_FLAG_OPEN_REPARSE_POINT,FILE_ATTRIBUTE_REPARSE_POINT,FILE_DISPOSITION_INFO,FileDispositionInfo,SetFileInformationByHandle}};
type Result<T>=std::result::Result<T,String>;
#[link(name="psapi")]extern "system"{fn EnumProcesses(ids:*mut u32,size:u32,used:*mut u32)->i32;}
fn meta(path:&Path)->Result<Option<fs::Metadata>>{match fs::symlink_metadata(path){Ok(m)=>Ok(Some(m)),Err(e)if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(e.to_string())}}
fn file(m:&fs::Metadata)->bool{m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn path_key(path:&Path)->String{fs::canonicalize(path).unwrap_or_else(|_|path.to_owned()).to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()}
fn running(exe:Option<&Path>)->Result<bool>{
 let mut ids=vec![0u32;4096];loop{let mut used=0u32;let cap=(ids.len()*4)as u32;
  if unsafe{EnumProcesses(ids.as_mut_ptr(),cap,&mut used)}==0{return Err("Не удалось проверить запущенные процессы.".into())}
  if used<cap{ids.truncate((used/4)as usize);break}if ids.len()>=65536{return Err("Слишком много процессов для безопасной проверки.".into())}ids.resize(ids.len()*2,0);
 }
 let wanted=exe.map(path_key);let mut path=vec![0u16;32768];
 for id in ids.into_iter().filter(|id|*id>0&&*id!=std::process::id()){
  let h=unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,id)};if h.is_null(){continue}
  let mut n=path.len()as u32;let ok=unsafe{QueryFullProcessImageNameW(h,0,path.as_mut_ptr(),&mut n)}!=0;unsafe{CloseHandle(h);}
  if !ok{continue}let p=PathBuf::from(std::ffi::OsString::from_wide(&path[..n as usize]));
  if wanted.as_ref().is_some_and(|w|path_key(&p)==*w){return Ok(true)}
  if wanted.is_none()&&p.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.eq_ignore_ascii_case("Hadal.exe")){return Ok(true)}
 }Ok(false)
}
fn wait_closed(exe:Option<&Path>)->Result<()>{
 let at=Instant::now();while running(exe)?{
  if at.elapsed()>=Duration::from_secs(90){return Err("Hadal всё ещё работает. Выбери «Выход» в трее (крестик только скрывает окно), затем повтори удаление. Никакие процессы не завершены принудительно.".into())}
  thread::sleep(Duration::from_millis(300));
 }Ok(())
}
fn guard_journal(root:&Path)->Result<()>{
 if meta(&root.join(crate::installer_data::JOURNAL))?.is_some(){return Err("Есть незавершённая установка. Сначала выбери «Восстановить».".into())}
 crate::update_install::inspect_stages(root)
}
fn verify_official(version:Version)->Result<Ownership>{
 let rel=update_http::exact(version)?;
 let mut raw=Vec::new();
 update_http::download(&rel,&mut raw,&AtomicU64::new(0),&AtomicBool::new(false))?;
 if raw.len()as u64!=rel.size||update_winfile::sha256(&mut raw.as_slice())?!=rel.digest{return Err("SHA-256 архивного релиза не совпал.".into())}
 let entries=update_data::entries(&raw).ok_or("Архив не является точным пакетом Hadal.")?;
 let mut hashes=runtime_ownership::Hashes::new();for entry in entries{hashes.insert(entry.name,update_winfile::sha256(&mut &entry.bytes[..])?);}
 Ok(Ownership{version,hashes})
}
fn lock_delete(path:&Path)->Result<File>{
 let f=OpenOptions::new().access_mode(GENERIC_READ|DELETE).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|e|format!("{}: {e}",path.display()))?;
 if !file(&f.metadata().map_err(|e|e.to_string())?){return Err("Не удаляю ссылку или другой тип файла.".into())}Ok(f)
}
fn delete_handle(f:&File)->Result<()>{
 let info=FILE_DISPOSITION_INFO{DeleteFile:1};
 if unsafe{SetFileInformationByHandle(f.as_raw_handle()as HANDLE,FileDispositionInfo,(&info as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32)}==0{return Err(format!("Windows не разрешила удалить проверенный файл: {}",std::io::Error::last_os_error()))}Ok(())
}
fn remove_verified_runtime(root:&Path,receipt:&Ownership)->Result<(usize,Vec<&'static str>)>{
 // All eight exact candidates are checked while holding exclusive file
 // handles before any deletion. Foreign same-name files are not touched.
 let mut owned=Vec::new();let mut preserved=Vec::new();
 for name in FILES{let p=root.join(name);match meta(&p)?{
  None=>{},Some(m)if file(&m)=>{let mut f=lock_delete(&p)?;if update_winfile::sha256(&mut f)?==receipt.hashes[name]{if m.permissions().readonly(){return Err(format!("Файл {name} доступен только для чтения; ничего не удалено."))}owned.push((name,f));}
   else if name=="Hadal.exe"{return Err("Hadal.exe отличается от проверенного релиза. Удаление остановлено; ни один файл не затронут.".into())}
   else{preserved.push(name);}
  },_=>preserved.push(name),
 }}
 if running(Some(&root.join("Hadal.exe")))?{return Err("Hadal успел запуститься. Выйди из приложения; ничего не удалено.".into())}
 // EXE first, to make a new launch impossible even for pre-guard old builds.
 owned.sort_by_key(|(name,_)|if *name=="Hadal.exe"{0}else{1});
 let mut removed_names=Vec::new();for (name,f) in owned{if let Err(e)=delete_handle(&f){return Err(format!("Частичное удаление. Уже удалены: {}. Файл {name} не удалён: {e}. Запись владения и ярлыки сохранены; повтори удаление, даже если Hadal.exe отсутствует.",if removed_names.is_empty(){"нет".into()}else{removed_names.join(", ")}))}drop(f);removed_names.push(name);}let removed=removed_names.len();

 Ok((removed,preserved))
}
pub fn uninstall(root:PathBuf,profile:PathBuf)->Result<String>{uninstall_inner(root,profile,false)}
pub fn uninstall_managed(root:PathBuf,profile:PathBuf)->Result<String>{crate::install_integration::validate_launcher(&root)?;uninstall_inner(root,profile,true)}
fn uninstall_inner(root:PathBuf,profile:PathBuf,offline_only:bool)->Result<String>{
 installer_fs::target(&root.to_string_lossy(),&profile)?;
 let _dirs=update_winfile::lock_dirs(&root)?;guard_journal(&root)?;
 let exe=root.join("Hadal.exe");wait_closed(Some(&exe))?;
 let _operation=runtime_ownership::Operation::acquire(&root)?;guard_journal(&root)?;crate::update_install::maintenance(&root)?;
 installer_fs::target(&root.to_string_lossy(),&profile)?;
 let existing=runtime_ownership::read(&root)?;
 let version=if let Some(m)=meta(&exe)?{
  if !file(&m)||update_winfile::file_product(&exe)?!="Hadal"{return Err("Выбранный Hadal.exe не распознан как Hadal. Ничего не удалено.".into())}
  update_winfile::file_version(&exe)?
 }else{existing.as_ref().ok_or("Не найден Hadal.exe или известная запись предыдущего удаления.")?.version};
 let receipt=if let Some(r)=existing.filter(|r|r.version==version){r}else{if offline_only{return Err("Не совпала локальная запись владения; файлы сохранены.".into())}let r=verify_official(version)?;runtime_ownership::publish(&root,&r)?;r};
 let (removed,preserved)=remove_verified_runtime(&root,&receipt)?;
 let links=shortcuts::remove_managed(&root);
 // Keep the ownership receipt for an interrupted deletion or preserved
 // foreign members. Otherwise delete just the exact, recognized record.
 let launcher_removed=if links.is_ok(){crate::install_integration::unregister(&root)?}else{false};
 if preserved.is_empty()&&links.is_ok(){
  let marker=root.join(runtime_ownership::NAME);if meta(&marker)?.is_some(){let mut f=lock_delete(&marker)?;let mut bytes=Vec::new();(&mut f).take(8193).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
   if Ownership::decode(&bytes).as_ref()==Some(&receipt){delete_handle(&f)?;}
  }
 }
 let link_msg=match links{Ok(n)=>format!("Своих ярлыков удалено: {n}.{}",if launcher_removed{""}else{" Windows оставила проверенную программу обслуживания в локальном кэше; запись Installed Apps удалена."}),Err(e)=>format!("Не все ярлыки удалены: {e}. Чужие не изменены.")};
 Ok(format!("Удалено проверенных файлов: {removed}. {link_msg}\nПрофили, сессии и пользовательские файлы сохранены.{}",
  if preserved.is_empty(){String::new()}else{format!("\nНе принадлежат этому релизу, сохранены: {}.",preserved.join(", "))}))
}

use runtime_ownership::{profile_id,target_record,profile_record,draft_dir,draft_blob};
#[derive(Clone)]struct DeleteEntry{path:PathBuf,directory:bool}
fn ordinary_dir(m:&fs::Metadata)->bool{m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
/// Explicit, bounded walk of *only* the recognized TDLib database/files for
/// a confirmed profile ID. Reject the entire plan on any substituted junction
/// or symlink; never recurse through one, never call remove_dir_all.
fn scan_session(path:&Path,depth:usize,entries:&mut Vec<DeleteEntry>)->Result<()>{
 if depth>24||entries.len()>=200_000{return Err("Слишком много данных профилей для безопасного удаления за одну операцию.".into())}
 let Some(m)=meta(path)?else{return Ok(())};if !ordinary_dir(&m){return Err(format!("Небезопасная папка профиля: {}",path.display()))}
 let _dirs=update_winfile::lock_dirs(path)?;
 for item in fs::read_dir(path).map_err(|e|e.to_string())?{let p=item.map_err(|e|e.to_string())?.path();let m=meta(&p)?.ok_or("Файл профиля изменился.")?;
  if file(&m){if entries.len()>=200_000{return Err("Превышен предел количества файлов.".into())}entries.push(DeleteEntry{path:p,directory:false});}
  else if ordinary_dir(&m){scan_session(&p,depth+1,entries)?;}
  else{return Err(format!("Обнаружена ссылка/неизвестный объект в профиле: {}. Ничего не удалено.",p.display()))}
 }
 entries.push(DeleteEntry{path:path.to_owned(),directory:true});Ok(())
}
fn exact_file(path:&Path,entries:&mut Vec<DeleteEntry>)->Result<()>{
 if let Some(m)=meta(path)?{if !file(&m){return Err(format!("Необычный файл профиля: {}",path.display()))}entries.push(DeleteEntry{path:path.to_owned(),directory:false});}
 Ok(())
}
fn read_record(path:&Path,max:u64)->Result<Vec<u8>>{
 let f=OpenOptions::new().read(true).share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|e|e.to_string())?;
 let m=f.metadata().map_err(|e|e.to_string())?;if !file(&m)||m.len()>max{return Err("Запись профиля повреждена или является ссылкой.".into())}
 let mut b=Vec::new();f.take(max+1).read_to_end(&mut b).map_err(|e|e.to_string())?;Ok(b)
}
fn purge_plan(root:&Path)->Result<(usize,Vec<DeleteEntry>)>{
 let profiles=root.join("profiles");let mut ids=Vec::new();let _dirs=if let Some(m)=meta(&profiles)?{if !ordinary_dir(&m){return Err("Небезопасная папка записей профилей.".into())}Some(update_winfile::lock_dirs(&profiles)?)}else{None};
 for e in if _dirs.is_some(){Some(fs::read_dir(&profiles).map_err(|e|e.to_string())?)}else{None}.into_iter().flatten(){let e=e.map_err(|e|e.to_string())?;let name=e.file_name();let Some(id)=name.to_str().and_then(|s|s.strip_suffix(".json"))else{continue};if !profile_id(id){continue}
  let v:serde_json::Value=serde_json::from_slice(&read_record(&e.path(),2048)?).map_err(|_|"Запись профиля повреждена.")?;
  if v["version"]!=1||v["id"].as_str()!=Some(id)||v["name"].as_str().is_none()||v["bot"].as_bool().is_none(){return Err("Не распознана запись профиля. Ничего не удалено.".into())}ids.push(id.to_owned());
 }
 if ids.len()>4096{return Err("Слишком много профилей.".into())}
 // Lock directory ancestry during every plan read. For missing dirs, preserve
 // unrelated records; do not assume that a same-named folder is owned.
 for name in ["keys","sessions","targets"]{if let Some(m)=meta(&root.join(name))?{if !ordinary_dir(&m){return Err(format!("Небезопасная папка {name}."))}}}
 let mut entries=Vec::new();
 for id in &ids{
  let session=root.join("sessions").join(id);
  if let Some(m)=meta(&session)?{if !ordinary_dir(&m){return Err("Сеанс является ссылкой.".into())}let _d=update_winfile::lock_dirs(&session)?;
   for name in ["database","files"]{scan_session(&session.join(name),0,&mut entries)?;}
  }

 }
 for e in fs::read_dir(root).map_err(|e|e.to_string())?{let e=e.map_err(|e|e.to_string())?;if e.file_name().to_str().is_some_and(profile_record){exact_file(&e.path(),&mut entries)?;}}
 let keys=root.join("keys");if let Some(m)=meta(&keys)?{if !ordinary_dir(&m){return Err("Небезопасная папка ключей.".into())}let _d=update_winfile::lock_dirs(&keys)?;for e in fs::read_dir(&keys).map_err(|e|e.to_string())?{let e=e.map_err(|e|e.to_string())?;if e.file_name().to_str().and_then(|s|s.strip_suffix(".dpapi")).is_some_and(profile_id){exact_file(&e.path(),&mut entries)?;}}}
 let targets=root.join("targets");if let Some(m)=meta(&targets)?{if !ordinary_dir(&m){return Err("Небезопасная папка адресатов.".into())}
  let _d=update_winfile::lock_dirs(&targets)?;for e in fs::read_dir(&targets).map_err(|e|e.to_string())?{
   let e=e.map_err(|e|e.to_string())?;if e.file_name().to_str().is_some_and(target_record){exact_file(&e.path(),&mut entries)?;}else if e.file_name().to_str().is_some_and(draft_dir){let path=e.path();let _lock=update_winfile::lock_dirs(&path)?;let mut unknown=false;for child in fs::read_dir(&path).map_err(|e|e.to_string())?{let child=child.map_err(|e|e.to_string())?;if child.file_name().to_str().is_some_and(draft_blob){exact_file(&child.path(),&mut entries)?;}else{unknown=true}}if !unknown{entries.push(DeleteEntry{path,directory:true});}}
  }
 }
 let active=root.join("active-profile");if meta(&active)?.is_some(){let bytes=read_record(&active,32)?;if std::str::from_utf8(&bytes).is_ok_and(profile_id){exact_file(&active,&mut entries)?}}
 // Delete the profile records last; they identify what is still recoverable if
 // a cache file cannot be deleted. Unrelated records and general prefs stay.
 for id in &ids{exact_file(&profiles.join(format!("{id}.json")),&mut entries)?;}
 Ok((ids.len(),entries))
}
fn delete_profile_entry(entry:&DeleteEntry)->Result<()>{
 let Some(parent)=entry.path.parent()else{return Err("Нет родительской папки.".into())};let _locks=update_winfile::lock_dirs(parent)?;
 if meta(&entry.path)?.is_none(){return Ok(())}
 let mut flags=FILE_FLAG_OPEN_REPARSE_POINT;if entry.directory{flags|=windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;}
 let f=OpenOptions::new().access_mode(GENERIC_READ|DELETE).share_mode(0).custom_flags(flags).open(&entry.path).map_err(|e|format!("{}: {e}",entry.path.display()))?;
 let m=f.metadata().map_err(|e|e.to_string())?;
 if (entry.directory&&!ordinary_dir(&m))||(!entry.directory&&!file(&m)){return Err("Тип объекта изменился; ссылка не удалена.".into())}
 delete_handle(&f)?;drop(f);Ok(())
}
pub fn purge_profiles(root:&Path)->Result<String>{
 let expected=std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("Hadal")).ok_or("Нет локальной папки данных Windows.")?;
 if path_key(root)!=path_key(&expected){return Err("Папка пользователя Windows отличается от фактической папки Hadal.".into())}
 if meta(root)?.is_none(){return Ok("Локальных профилей нет.".into())}
 let _dirs=update_winfile::lock_dirs(root)?;
 wait_closed(None)?;let _guard=runtime_ownership::Operation::acquire(root)?;if running(None)?{return Err("Hadal успел запуститься. Выход из всех окон обязателен.".into())}
 let(count,entries)=purge_plan(root)?;
 let autoload=root.join("autoload.json");if meta(&autoload)?.is_some(){
 let bytes=read_record(&autoload,64*1024)?;let mut v:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|"Повреждена политика автозагрузки.")?;
 if v["version"]!=1||v["limits"].as_array().is_none()||v["blocked"].as_array().is_none(){return Err("Не распознана политика автозагрузки.".into())}
 v["blocked"].as_array_mut().unwrap().retain(|entry|!entry.as_array().is_some_and(|p|p.len()==2&&p[0].as_str().is_some_and(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit()))&&p[1].as_i64().is_some()));
 let temp=root.join(format!(".hadal-autoload-purge-{}.tmp",std::process::id()));use std::io::Write;let mut f=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&temp).map_err(|e|e.to_string())?;f.write_all(&serde_json::to_vec(&v).map_err(|e|e.to_string())?).and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;drop(f);
 let wide=|p:&Path|->Vec<u16>{use std::os::windows::ffi::OsStrExt;p.as_os_str().encode_wide().chain([0]).collect()};if read_record(&autoload,64*1024)?!=bytes||unsafe{windows_sys::Win32::Storage::FileSystem::MoveFileExW(wide(&temp).as_ptr(),wide(&autoload).as_ptr(),windows_sys::Win32::Storage::FileSystem::MOVEFILE_REPLACE_EXISTING|windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH)}==0{let _=fs::remove_file(&temp);return Err("Политика автозагрузки изменилась.".into())}
 }
 for e in &entries{delete_profile_entry(e)?;}
 // Empty profile-specific session directories can remain intentionally;
 // no recursive deletion of root or unknown objects is attempted.
 Ok(format!("Удалены локальные данные {count} профилей и {} известных объектов. Облачные чаты Telegram, общие настройки, PIN, API credentials и неизвестные файлы не удалены.",entries.len()))
}


#[cfg(test)]mod tests{
 use super::*;
 #[test]fn verified_runtime_deletion_preserves_foreign_named_and_other_files(){
  let root=std::env::temp_dir().join(format!("hadal-remove-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
  fs::create_dir(&root).unwrap();
  let mut hashes=runtime_ownership::Hashes::new();
  for name in FILES{let bytes=format!("official fixture {name}");fs::write(root.join(name),bytes.as_bytes()).unwrap();hashes.insert(name,update_winfile::sha256(&mut bytes.as_bytes()).unwrap());}
  fs::write(root.join("tdjson.dll"),b"modified foreign DLL").unwrap();fs::write(root.join("personal.txt"),b"leave me").unwrap();
  let receipt=Ownership{version:Version([0,0,1,18]),hashes};
  runtime_ownership::publish(&root,&receipt).unwrap();assert_eq!(runtime_ownership::read(&root).unwrap(),Some(receipt.clone()));
  let readonly=root.join("ffmpeg.exe");let mut perm=fs::metadata(&readonly).unwrap().permissions();perm.set_readonly(true);fs::set_permissions(&readonly,perm.clone()).unwrap();assert!(remove_verified_runtime(&root,&receipt).is_err());for name in FILES{assert!(root.join(name).exists());}perm.set_readonly(false);fs::set_permissions(&readonly,perm).unwrap();let result=remove_verified_runtime(&root,&receipt).unwrap();assert_eq!(result,(7,vec!["tdjson.dll"]));
  assert_eq!(fs::read(root.join("tdjson.dll")).unwrap(),b"modified foreign DLL");
  assert_eq!(fs::read(root.join("personal.txt")).unwrap(),b"leave me");
  assert!(root.join(runtime_ownership::NAME).exists());
  // Test fixtures only, exact files.
  fs::remove_file(root.join("tdjson.dll")).unwrap();fs::remove_file(root.join("personal.txt")).unwrap();fs::remove_file(root.join(runtime_ownership::NAME)).unwrap();fs::remove_dir(root).unwrap();
 }
 #[test]fn explicit_profile_plan_only_touches_recognized_data(){
  let root=std::env::temp_dir().join(format!("hadal-purge-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
  let id="0123456789abcdef0123456789abcdef";
  for p in ["profiles","keys","sessions","targets"]{fs::create_dir_all(root.join(p)).unwrap();}
  fs::create_dir_all(root.join("sessions").join(id).join("database")).unwrap();
  fs::write(root.join("profiles").join(format!("{id}.json")),format!(r#"{{"version":1,"id":"{id}","name":"fixture","bot":false}}"#)).unwrap();
  fs::write(root.join("keys").join(format!("{id}.dpapi")),b"fixture").unwrap();
  fs::write(root.join("sessions").join(id).join("database").join("db"),b"fixture").unwrap();
  fs::write(root.join("targets").join(format!("{id}.targets.snippets.dpapi")),b"fixture").unwrap();fs::write(root.join("targets").join(format!("{id}.targets.aux.dpapi")),b"fixture").unwrap();
  let orphan="fedcba9876543210fedcba9876543210";fs::write(root.join("targets").join(format!("{orphan}.targets.local-extras.dpapi")),b"fixture").unwrap();
  let blobs=root.join("targets").join(format!("{id}.targets.draft-blobs"));fs::create_dir(&blobs).unwrap();fs::write(blobs.join(format!("{}.snapshot.dpapi","aa".repeat(32))),b"fixture").unwrap();
  fs::write(root.join("active-profile"),id).unwrap();fs::write(root.join("settings.json"),b"keep").unwrap();fs::write(root.join("targets").join("other.txt"),b"keep").unwrap();
  let(n,plan)=purge_plan(&root).unwrap();assert_eq!(n,1);for entry in &plan{delete_profile_entry(entry).unwrap();}
  assert_eq!(fs::read(root.join("settings.json")).unwrap(),b"keep");assert_eq!(fs::read(root.join("targets").join("other.txt")).unwrap(),b"keep");assert!(!blobs.exists());assert!(!root.join("targets").join(format!("{orphan}.targets.local-extras.dpapi")).exists());
  // Only synthetic temporary fixture directory, still no recursive deletion.
  fs::remove_file(root.join("settings.json")).unwrap();fs::remove_file(root.join("targets").join("other.txt")).unwrap();
  fs::remove_dir(root.join("sessions").join(id)).unwrap();for p in ["sessions","profiles","keys","targets"]{fs::remove_dir(root.join(p)).unwrap();}fs::remove_dir(root).unwrap();
 }
}
