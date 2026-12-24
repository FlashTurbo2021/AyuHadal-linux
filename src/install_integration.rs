//! Per-user Installed Apps registration. Only installer-managed installations
//! get an entry; portable runtime updates may repair an existing owned entry.
//! The local signed maintenance executable lives outside the eight-file
//! runtime and never requires GitHub when a valid runtime receipt exists.
use crate::{runtime_ownership::{self,Ownership},update_winfile,update_data::{Version,Release},release_signature::Manifest};
use std::{fs::{self,File,OpenOptions},io::Write,path::{Path,PathBuf},os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},ptr::{null,null_mut}};
use windows_sys::Win32::{Foundation::{ERROR_SUCCESS,ERROR_FILE_NOT_FOUND,GENERIC_READ,HANDLE},System::Registry::*,Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_DELETE,DELETE,SetFileInformationByHandle,FILE_DISPOSITION_INFO_EX,FileDispositionInfoEx,FILE_DISPOSITION_FLAG_DELETE,FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,FILE_DISPOSITION_INFO,FileDispositionInfo}};
type Result<T>=std::result::Result<T,String>;
const BASE:&str=r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const TYPE:&str="Hadal managed installation v1";
fn w(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn hex(b:&[u8])->String{b.iter().map(|v|format!("{v:02x}")).collect()}
fn normalized(root:&Path)->Result<String>{Ok(fs::canonicalize(root).map_err(|e|e.to_string())?.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase())}
fn key_id(root:&Path)->Result<String>{Ok(hex(&update_winfile::sha256(&mut normalized(root)?.as_bytes())?))}
#[cfg(test)]thread_local!{static TEST_SCOPE:std::cell::RefCell<Option<(String,PathBuf)>>=const{std::cell::RefCell::new(None)};}
fn key_path(id:&str)->String{
 #[cfg(test)]if let Some(path)=TEST_SCOPE.with(|s|s.borrow().as_ref().map(|v|format!("{}\\Hadal-{id}",v.0))){return path}
 format!("{BASE}\\Hadal-{id}")
}
fn regular(m:&fs::Metadata)->bool{m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn open(p:&Path)->Result<File>{let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|e.to_string())?;if !regular(&f.metadata().map_err(|e|e.to_string())?){return Err("Небезопасный файл обслуживания.".into())}Ok(f)}
fn checked(p:&Path,size:u64,digest:[u8;32])->Result<File>{let mut f=open(p)?;if f.metadata().map_err(|e|e.to_string())?.len()!=size||update_winfile::sha256(&mut f)?!=digest{return Err("Хэш программы обслуживания не совпал с подписью.".into())}use std::io::{Seek,SeekFrom};f.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;Ok(f)}
fn create(p:&Path)->Result<File>{OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(p).map_err(|e|e.to_string())}
fn copy(mut f:File,p:&Path)->Result<()>{let mut out=create(p)?;std::io::copy(&mut f,&mut out).and_then(|_|out.sync_all()).map_err(|e|e.to_string())?;Ok(())}
/// Assemble the signed maintenance launcher before any runtime file changes.
pub fn prepare(stage:&Path,rel:&Release,m:&Manifest,offline:Option<&Path>,cancel:&std::sync::atomic::AtomicBool)->Result<()>{
 let dest=stage.join("maintenance.exe");let me=std::env::current_exe().map_err(|e|e.to_string())?;
 if let Ok(f)=checked(&me,m.installer_size,m.installer_digest){copy(f,&dest)?;}
 else if let Some(dir)=offline{let parent=dir.parent().ok_or("Нет папки установщика.")?;let _dirs=update_winfile::lock_dirs(parent)?;copy(checked(&parent.join("HadalInstaller.exe"),m.installer_size,m.installer_digest)?,&dest)?;}
 else{let mut f=create(&dest)?;crate::update_http::installer_asset(rel,m,&mut f,cancel)?;f.flush().and_then(|_|f.sync_all()).map_err(|e|e.to_string())?;}
 let _verified=checked(&dest,m.installer_size,m.installer_digest)?;
 if update_winfile::file_version(&dest)?!=rel.version||update_winfile::file_product(&dest)?!="Hadal"{return Err("Программа обслуживания не соответствует выпуску.".into())}Ok(())
}
struct Key(HKEY);
impl Drop for Key{fn drop(&mut self){unsafe{RegCloseKey(self.0);}}}
impl Key{
 fn open(id:&str,write:bool)->Result<Option<Self>>{unsafe{let mut k=null_mut();let rc=RegOpenKeyExW(HKEY_CURRENT_USER,w(&key_path(id)).as_ptr(),0,if write{KEY_READ|KEY_SET_VALUE}else{KEY_READ},&mut k);if rc==ERROR_FILE_NOT_FOUND{return Ok(None)}if rc!=ERROR_SUCCESS{return Err(format!("Не удалось открыть запись Installed Apps ({rc})."))}Ok(Some(Self(k)))}}
 fn create(id:&str)->Result<Self>{unsafe{let mut k=null_mut();let mut disposition=0;let rc=RegCreateKeyExW(HKEY_CURRENT_USER,w(&key_path(id)).as_ptr(),0,null_mut(),0,KEY_READ|KEY_SET_VALUE,null(),&mut k,&mut disposition);if rc!=ERROR_SUCCESS{return Err(format!("Не удалось создать запись Installed Apps ({rc})."))}let key=Self(k);if disposition!=REG_CREATED_NEW_KEY{return Err("Запись Installed Apps уже существует.".into())}Ok(key)}}
 fn string(&self,name:&str)->Result<String>{unsafe{let mut bytes=vec![0u16;32768];let mut len=(bytes.len()*2)as u32;let mut ty=0;let rc=RegQueryValueExW(self.0,w(name).as_ptr(),null_mut(),&mut ty,bytes.as_mut_ptr().cast(),&mut len);if rc!=ERROR_SUCCESS||ty!=REG_SZ||len<2||len%2!=0||len as usize>bytes.len()*2{return Err(format!("Не распознано значение Installed Apps {name}."))}let b=&bytes[..len as usize/2];if b.last()!=Some(&0)||b[..b.len()-1].contains(&0){return Err("Неверная строка Installed Apps.".into())}String::from_utf16(&b[..b.len()-1]).map_err(|_|"Неверная строка Installed Apps.".into())}}
 fn setstr(&self,name:&str,s:&str)->Result<()>{let b=w(s);let rc=unsafe{RegSetValueExW(self.0,w(name).as_ptr(),0,REG_SZ,b.as_ptr().cast(),(b.len()*2)as u32)};if rc!=ERROR_SUCCESS{Err(format!("Не удалось сохранить Installed Apps {name} ({rc})."))}else{Ok(())}}
 fn number(&self,name:&str,n:u32)->Result<()>{let rc=unsafe{RegSetValueExW(self.0,w(name).as_ptr(),0,REG_DWORD,(&n as *const u32).cast(),4)};if rc!=ERROR_SUCCESS{Err(format!("Не удалось сохранить Installed Apps {name} ({rc})."))}else{Ok(())}}
}
fn maintenance_base()->Result<PathBuf>{
 #[cfg(test)]if let Some(path)=TEST_SCOPE.with(|s|s.borrow().as_ref().map(|v|v.1.clone())){return Ok(path)}
 Ok(PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Нет локальной папки Windows.")?).join("Programs").join("HadalMaintenance"))
}
fn dirs(id:&str)->Result<PathBuf>{let base=maintenance_base()?;let dir=base.join(id);
 // Lock existing ancestors on each creation, and reject reparse points.
 let mut prefix=PathBuf::new();let mut locks=Vec::new();for c in dir.components(){prefix.push(c);if !matches!(c,std::path::Component::Normal(_)){continue}
 match fs::symlink_metadata(&prefix){Ok(m)if m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0=>{},Err(e)if e.kind()==std::io::ErrorKind::NotFound=>fs::create_dir(&prefix).map_err(|e|e.to_string())?,_=>return Err("Небезопасная папка обслуживания.".into())}locks=update_winfile::lock_dirs(&prefix)?;}drop(locks);Ok(dir)}
fn launcher_name(digest:[u8;32])->String{format!("HadalMaintenance-{}.exe",hex(&digest))}
struct Entry{launcher:PathBuf,hash:[u8;32]}
fn existing(root:&Path,id:&str,k:&Key)->Result<Entry>{
 if k.string("HadalOwner")?!=TYPE||k.string("HadalRootId")?!=id||!k.string("InstallLocation")?.eq_ignore_ascii_case(&root.to_string_lossy()){return Err("Чужая запись Installed Apps оставлена.".into())}
 let hash=crate::update_data::parse_digest(&k.string("HadalLauncherHash")?).ok_or("Некорректный хэш обслуживания.")?;
 let launcher=maintenance_base()?.join(id).join(launcher_name(hash));
 if k.string("UninstallString")?!=command(&launcher,root){return Err("Команда удаления изменена; запись сохранена.".into())}
 Ok(Entry{launcher,hash})
}
fn command(launcher:&Path,root:&Path)->String{format!("\"{}\" --managed-uninstall \"{}\"",launcher.display(),root.display())}
fn fields(k:&Key,root:&Path,receipt:&Ownership)->Result<()>{
 k.setstr("DisplayVersion",&receipt.version.tag())?;k.setstr("Publisher","Hadal")?;k.setstr("DisplayIcon",&format!(r#""{}",0"#,root.join("Hadal.exe").display()))?;
 let size=crate::update_data::FILES.iter().filter_map(|n|fs::metadata(root.join(n)).ok().map(|m|m.len())).sum::<u64>().div_ceil(1024).min(u32::MAX as u64)as u32;
 k.number("EstimatedSize",size)?;k.number("NoModify",1)?;k.number("NoRepair",1)?;Ok(())
}
/// Register only after runtime receipt is durable. A preexisting foreign key
/// is never replaced. Signed launcher verifies before copying/publishing.
pub fn register(root:&Path,receipt:&Ownership,staged:&Path,m:&Manifest,start_menu:bool)->Result<()>{
 if runtime_ownership::read(root)?.as_ref()!=Some(receipt)||runtime_ownership::collect(root,receipt.version)?!=*receipt{return Err("Комплект для Installed Apps не подтверждён.".into())}
 let id=key_id(root)?;let dir=dirs(&id)?;let _dirs=update_winfile::lock_dirs(&dir)?;
 let old=if let Some(k)=Key::open(&id,true)?{match existing(root,&id,&k){Ok(e)=>Some(e),Err(err)=>{
   // New registrations publish DisplayName last. A crash before that
   // point can leave our hidden partial key. Only repair exact owner+ID;
   // do not replace a visible or foreign entry.
   if k.string("HadalOwner").ok().as_deref()==Some(TYPE)&&k.string("HadalRootId").ok().as_deref()==Some(id.as_str())&&k.string("DisplayName").is_err(){
     if k.string("InstallLocation").is_ok_and(|v|!v.eq_ignore_ascii_case(&root.to_string_lossy())){return Err(err)}
     drop(k);let rc=unsafe{RegDeleteKeyW(HKEY_CURRENT_USER,w(&key_path(&id)).as_ptr())};if rc!=ERROR_SUCCESS{return Err(err)}None
   }else{return Err(err)}
 }}}else{None};
 // Keep an already verified working launcher for updates/reinstalls, so
 // registration never changes an active launcher underneath an uninstall.
 if let Some(old)=&old{if let Ok(mut f)=open(&old.launcher){if update_winfile::sha256(&mut f)?==old.hash{let k=Key::open(&id,true)?.ok_or("Запись Installed Apps исчезла.")?;fields(&k,root,receipt)?;k.setstr("HadalStartMenu",if start_menu{"yes"}else{"no"})?;return Ok(())}}return Err("Программа обслуживания существующей установки изменена; исходная запись сохранена.".into())}
 let launcher=dir.join(launcher_name(m.installer_digest));if launcher.exists(){let _verified=checked(&launcher,m.installer_size,m.installer_digest)?;}else{copy(checked(staged,m.installer_size,m.installer_digest)?,&launcher)?;}
 let _verified=checked(&launcher,m.installer_size,m.installer_digest)?;
 let k=Key::create(&id)?;let result=(||->Result<()>{k.setstr("HadalOwner",TYPE)?;k.setstr("HadalRootId",&id)?;k.setstr("InstallLocation",&root.to_string_lossy())?;k.setstr("HadalLauncherHash",&format!("sha256:{}",hex(&m.installer_digest)))?;k.setstr("UninstallString",&command(&launcher,root))?;fields(&k,root,receipt)?;k.setstr("HadalStartMenu",if start_menu{"yes"}else{"no"})?;k.setstr("DisplayName","Hadal")?;Ok(())})();drop(k);
 if result.is_err(){unsafe{RegDeleteKeyW(HKEY_CURRENT_USER,w(&key_path(&id)).as_ptr());}}result
}
pub fn start_menu_repair_allowed(root:&Path)->Result<bool>{let id=key_id(root)?;let Some(k)=Key::open(&id,false)?else{return Ok(true)};existing(root,&id,&k)?;Ok(k.string("HadalStartMenu")?=="yes")}
pub fn refresh(root:&Path,version:Version)->Result<()>{let id=key_id(root)?;let Some(k)=Key::open(&id,true)?else{return Ok(())};existing(root,&id,&k)?;let r=runtime_ownership::read(root)?.ok_or("Нет записи владения.")?;if r.version!=version{return Err("Версия не соответствует записи владения.".into())}fields(&k,root,&r)}
/// Validate actual process image and entry before allowing the offline route.
pub fn validate_launcher(root:&Path)->Result<()>{
 let id=key_id(root)?;let k=Key::open(&id,false)?.ok_or("Нет записи Installed Apps.")?;let e=existing(root,&id,&k)?;
 let _dirs=update_winfile::lock_dirs(e.launcher.parent().ok_or("Нет папки обслуживания.")?)?;
 let running=std::env::current_exe().map_err(|e|e.to_string())?;
 if normalized(&running)?!=normalized(&e.launcher)?{return Err("Команда удаления запущена не из зарегистрированной программы.".into())}
 let mut f=open(&e.launcher)?;if update_winfile::sha256(&mut f)?!=e.hash{return Err("Программа удаления изменена.".into())}
 if runtime_ownership::read(root)?.is_none(){return Err("Нет записи владения; офлайн-удаление остановлено.".into())}Ok(())
}
fn remove_cached_launcher(e:&Entry)->bool{
 let Ok(_dirs)=update_winfile::lock_dirs(e.launcher.parent().unwrap_or(Path::new("")))else{return false};
 let mut f=match OpenOptions::new().access_mode(GENERIC_READ|DELETE).share_mode(FILE_SHARE_READ|FILE_SHARE_DELETE).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&e.launcher){Ok(f)=>f,Err(err)if err.kind()==std::io::ErrorKind::NotFound=>return true,Err(_)=>return false};
 if !f.metadata().is_ok_and(|m|regular(&m))||update_winfile::sha256(&mut f).ok()!=Some(e.hash){return false}
 let handle=f.as_raw_handle()as HANDLE;
 // POSIX delete semantics can unlink the currently mapped launcher on
 // supported filesystems; otherwise retain only the verified cache.
 let info=FILE_DISPOSITION_INFO_EX{Flags:FILE_DISPOSITION_FLAG_DELETE|FILE_DISPOSITION_FLAG_POSIX_SEMANTICS};
 let ok=unsafe{SetFileInformationByHandle(handle,FileDispositionInfoEx,(&info as *const FILE_DISPOSITION_INFO_EX).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO_EX>()as u32)}!=0
 ||{let legacy=FILE_DISPOSITION_INFO{DeleteFile:1};(unsafe{SetFileInformationByHandle(handle,FileDispositionInfo,(&legacy as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32)})!=0};
 drop(f);ok
}
/// Returns whether the verified launcher was removed. If Windows does not
/// permit deletion of a mapped program, report the retained offline cache.
pub fn unregister(root:&Path)->Result<bool>{
 let id=key_id(root)?;let Some(k)=Key::open(&id,true)?else{return Ok(true)};let e=existing(root,&id,&k)?;drop(k);
 let rc=unsafe{RegDeleteKeyW(HKEY_CURRENT_USER,w(&key_path(&id)).as_ptr())};if rc!=ERROR_SUCCESS&&rc!=ERROR_FILE_NOT_FOUND{return Err(format!("Запись Installed Apps не удалена ({rc})."))}
 let removed=remove_cached_launcher(&e);if removed{if let Some(dir)=e.launcher.parent(){let _=fs::remove_dir(dir);}}Ok(removed)
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn command_quotes_unicode_and_only_one_root(){let root=PathBuf::from(r"C:\Users\Example\Мой Hadal");let launcher=PathBuf::from(r"C:\Users\Example\Programs\HadalMaintenance\HadalMaintenance.exe");assert_eq!(command(&launcher,&root),r#""C:\Users\Example\Programs\HadalMaintenance\HadalMaintenance.exe" --managed-uninstall "C:\Users\Example\Мой Hadal""#);}
 #[test]fn registry_fixture_is_not_overwritten(){
  let id=format!("test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
  let key=Key::create(&id).unwrap();key.setstr("HadalOwner","test fixture").unwrap();assert!(Key::create(&id).is_err());assert_eq!(key.string("HadalOwner").unwrap(),"test fixture");drop(key);
  assert_eq!(unsafe{RegDeleteKeyW(HKEY_CURRENT_USER,w(&key_path(&id)).as_ptr())},ERROR_SUCCESS);
 }
 #[test]fn isolated_installed_apps_register_refresh_opt_out_uninstall(){
  let unique=format!("{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
  let base=std::env::temp_dir().join(format!("hadal-installed-app-fixture-{unique}"));fs::create_dir(&base).unwrap();
  let registry=format!("Software\\HadalIntegrationTest\\{unique}");TEST_SCOPE.with(|s|*s.borrow_mut()=Some((registry.clone(),base.join("maintenance"))));
  struct Fixture{registry:String,base:PathBuf}
  impl Drop for Fixture{fn drop(&mut self){unsafe{RegDeleteTreeW(HKEY_CURRENT_USER,w(&self.registry).as_ptr());}TEST_SCOPE.with(|s|*s.borrow_mut()=None);let _=fs::remove_dir_all(&self.base);}}
  let _fixture=Fixture{registry,base:base.clone()};let root=base.join("install");fs::create_dir(&root).unwrap();
  let mut hashes=runtime_ownership::Hashes::new();for n in crate::update_data::FILES{let bytes=format!("fixture {n}");fs::write(root.join(n),bytes.as_bytes()).unwrap();hashes.insert(n,update_winfile::sha256(&mut bytes.as_bytes()).unwrap());}
  let version=Version([0,0,1,19]);let receipt=Ownership{version,hashes};runtime_ownership::publish(&root,&receipt).unwrap();
  let staged=base.join("installer.exe");fs::copy(std::env::current_exe().unwrap(),&staged).unwrap();let mut file=open(&staged).unwrap();let digest=update_winfile::sha256(&mut file).unwrap();let size=file.metadata().unwrap().len();drop(file);
  let manifest=Manifest{release:Release{version,size:123,digest:[1;32]},commit:"12".repeat(20),installer_size:size,installer_digest:digest,files:receipt.hashes.clone(),sizes:crate::update_data::FILES.into_iter().map(|n|(n,10)).collect()};
  // Portable root has no entry and silent update can't create one.
  refresh(&root,version).unwrap();let id=key_id(&root).unwrap();assert!(Key::open(&id,false).unwrap().is_none());
  register(&root,&receipt,&staged,&manifest,false).unwrap();assert!(!start_menu_repair_allowed(&root).unwrap());
  let k=Key::open(&id,false).unwrap().unwrap();let e=existing(&root,&id,&k).unwrap();assert_eq!(k.string("DisplayName").unwrap(),"Hadal");assert_eq!(k.string("DisplayVersion").unwrap(),version.tag());assert_eq!(k.string("UninstallString").unwrap(),command(&e.launcher,&root));assert!(e.launcher.is_file());drop(k);
  let next=Ownership{version:Version([0,0,1,20]),hashes:receipt.hashes.clone()};runtime_ownership::publish(&root,&next).unwrap();refresh(&root,next.version).unwrap();
  let k=Key::open(&id,false).unwrap().unwrap();assert_eq!(k.string("DisplayVersion").unwrap(),next.version.tag());drop(k);
  register(&root,&next,&staged,&manifest,true).unwrap();assert!(start_menu_repair_allowed(&root).unwrap());
  assert!(unregister(&root).unwrap());assert!(Key::open(&id,false).unwrap().is_none());assert!(!e.launcher.exists());assert!(root.join("Hadal.exe").is_file());
 }
}
