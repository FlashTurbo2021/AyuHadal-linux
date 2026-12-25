//! Current-user Windows shell shortcuts, shared by installer and post-update
//! client. No registry autorun, no shell execution, no Search service changes.
//! Healthy links are reopened and reused; only a verified related link can
//! be retired by its exact locked file handle. Unrelated names are preserved.
#[path="shortcut_data.rs"] mod policy;
use policy::Decision;
use std::{fs::{self,File,OpenOptions},io,os::windows::{ffi::OsStrExt,fs::{OpenOptionsExt,MetadataExt},io::AsRawHandle},path::{Component,Path,PathBuf,Prefix},ptr::null_mut,time::{SystemTime,UNIX_EPOCH}};
use windows::{core::{Interface,PCWSTR},Win32::{System::Com::{CoCreateInstance,CoInitializeEx,CoTaskMemFree,CoUninitialize,CLSCTX_INPROC_SERVER,COINIT_APARTMENTTHREADED,IPersistFile,STGM_READ,STGM_SHARE_DENY_NONE},UI::Shell::{IShellLinkW,ShellLink,FOLDERID_Programs,FOLDERID_Desktop,SHGetKnownFolderPath,KF_FLAG_CREATE,SLGP_RAWPATH,SHChangeNotify,SHCNE_CREATE,SHCNE_UPDATEITEM,SHCNE_UPDATEDIR,SHCNF_PATHW,SHCNF_FLUSHNOWAIT}}};
use windows_sys::Win32::{Foundation::{GENERIC_READ,HANDLE},Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_ATTRIBUTE_HIDDEN,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,DELETE,SetFileInformationByHandle,FILE_RENAME_INFO,FileRenameInfo,MoveFileExW,MOVEFILE_WRITE_THROUGH,GetDriveTypeW,SetFileAttributesW}};
type Result<T>=std::result::Result<T,String>;
const APP_KEY:windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY=windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY{fmtid:windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),pid:5};
const MARKER:&str="Hadal — нативный клиент Telegram (ярлык Hadal)";
const MAX_LINK:u64=1024*1024;
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
/// PKEY_AppUserModel_ID is a string property. Construct the exact native
/// VT_LPWSTR representation directly (the SDK's InitPropVariantFromString
/// is inline, and converting a BSTR with PropVariantChangeType can fail).
/// COM owns this CoTaskMem allocation through PROPVARIANT's Drop.
fn string_property(value:&str)->Result<windows::core::PROPVARIANT>{unsafe{
    let units=wide(value);if value.contains('\0'){return Err("Invalid shell property string".into())}
    let ptr=windows::Win32::System::Com::CoTaskMemAlloc(units.len()*std::mem::size_of::<u16>()).cast::<u16>();
    if ptr.is_null(){return Err("Shell property allocation failed".into())}
    std::ptr::copy_nonoverlapping(units.as_ptr(),ptr,units.len());
    let mut raw:windows::core::imp::PROPVARIANT=std::mem::zeroed();
    raw.Anonymous.Anonymous.vt=windows::Win32::System::Variant::VT_LPWSTR.0;
    raw.Anonymous.Anonymous.Anonymous.pwszVal=ptr;
    Ok(windows::core::PROPVARIANT::from_raw(raw))
}}
fn shell_app_id_matches(value:&windows::core::PROPVARIANT)->bool{unsafe{
    if value.as_raw().Anonymous.Anonymous.vt!=windows::Win32::System::Variant::VT_LPWSTR.0{return false}
    let Ok(ptr)=windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(value)else{return false};
    let matches=!ptr.is_null()&&ptr.to_string().is_ok_and(|s|s==crate::toast_shell::APP_ID);CoTaskMemFree(Some(ptr.0.cast()));matches
}}

fn pw(p:&Path)->Vec<u16>{p.as_os_str().encode_wide().chain([0]).collect()}
fn err(what:&str,e:io::Error)->String{format!("{what}: {e}")}
struct Com(bool);
impl Com {fn init()->Result<Self>{let co=unsafe{CoInitializeEx(None,COINIT_APARTMENTTHREADED)};if co.is_ok(){Ok(Self(true))}else if co.0 as u32==0x80010106{Ok(Self(false))}else{Err(format!("Не удалось инициализировать Windows COM: 0x{:08X}",co.0 as u32))}}}
impl Drop for Com{fn drop(&mut self){if self.0{unsafe{CoUninitialize()}}}}
fn ordinary_file(m:&fs::Metadata)->bool{m.is_file()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn ordinary_dir(m:&fs::Metadata)->bool{m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT==0}
fn metadata(p:&Path)->Result<Option<fs::Metadata>>{match fs::symlink_metadata(p){Ok(m)=>Ok(Some(m)),Err(e)if e.kind()==io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(err("Не удалось проверить ярлык",e))}}
/// Windows local drive path only. This protects the shared updater path too.
fn local(path:&Path)->bool{
    let mut parts=path.components();let Some(Component::Prefix(prefix))=parts.next()else{return false};
    let drive=match prefix.kind(){Prefix::Disk(d)|Prefix::VerbatimDisk(d)=>d,_=>return false};
    if parts.next()!=Some(Component::RootDir)||!parts.all(|c|matches!(c,Component::Normal(_))){return false}
    let root=[u16::from(drive),58,92,0];matches!(unsafe{GetDriveTypeW(root.as_ptr())},2|3|6)
}
fn path_key(path:&Path)->Option<String>{if !local(path){return None}let s=path.to_str()?.replace('/',"\\");let s=s.strip_prefix(r"\\?\").unwrap_or(&s);Some(s.trim_end_matches('\\').to_lowercase())}
fn same_path(a:&Path,b:&Path)->bool{
    let(Some(a_key),Some(b_key))=(path_key(a),path_key(b))else{return false};if a_key==b_key{return true}
    // Only canonicalize previously checked ordinary local ancestor paths;
    // never resolve a UNC link or provider token to decide ownership.
    let(Some(ap),Some(bp))=(a.parent(),b.parent())else{return false};
    let(Ok(_a),Ok(_b))=(crate::update_winfile::lock_dirs(ap),crate::update_winfile::lock_dirs(bp))else{return false};
    if !metadata(a).ok().flatten().is_some_and(|m|ordinary_file(&m)||ordinary_dir(&m))||!metadata(b).ok().flatten().is_some_and(|m|ordinary_file(&m)||ordinary_dir(&m)){return false}
    fs::canonicalize(a).ok().and_then(|p|path_key(&p)).zip(fs::canonicalize(b).ok().and_then(|p|path_key(&p))).is_some_and(|(x,y)|x==y)
}
fn known(id:&windows::core::GUID)->Result<PathBuf>{unsafe{
    let p=SHGetKnownFolderPath(id,KF_FLAG_CREATE,None).map_err(|e|format!("Windows не вернула папку пользователя: {e}"))?;
    let result=p.to_string().map(PathBuf::from).map_err(|_|"Некорректный путь папки пользователя".into());CoTaskMemFree(Some(p.0.cast()));result
}}
fn lock_known(path:&Path)->Result<Vec<File>>{if !local(path){return Err("Известная папка Windows не находится на обычном локальном диске.".into())}crate::update_winfile::lock_dirs(path).map_err(|e|format!("Папка ярлыков недоступна: {e}"))}
fn read_file(path:&Path,for_rename:bool)->Result<File>{
    let mut opts=OpenOptions::new();opts.read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    if for_rename{opts.access_mode(GENERIC_READ|DELETE);}
    let f=opts.open(path).map_err(|e|err("Не удалось открыть ярлык",e))?;let m=f.metadata().map_err(|e|err("Не удалось проверить ярлык",e))?;
    if !ordinary_file(&m)||m.len()==0||m.len()>MAX_LINK{return Err("Ярлык является ссылкой, недопустимым файлом или слишком велик.".into())}Ok(f)
}
fn checked_exe(root:&Path)->Result<(PathBuf,Vec<File>,File)>{
    if !local(root){return Err("Папка Hadal должна находиться на обычном локальном диске.".into())}
    let dirs=crate::update_winfile::lock_dirs(root)?;let exe=root.join("Hadal.exe");
    let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&exe).map_err(|e|err("Не найден Hadal.exe для ярлыка",e))?;
    if !ordinary_file(&f.metadata().map_err(|e|err("Не удалось проверить Hadal.exe",e))?)||crate::update_winfile::file_product(&exe)?!="Hadal"||crate::update_winfile::file_version(&exe).is_err(){return Err("Не удалось подтвердить исполняемый файл продукта Hadal.".into())}
    Ok((exe,dirs,f))
}
#[derive(Clone,Debug)]struct LinkInfo{target:PathBuf,working:PathBuf,icon:PathBuf,icon_index:i32,description:String,args:String,hotkey:u16,app_id:bool}
fn buffer_string(buf:&[u16])->Result<String>{let at=buf.iter().position(|v|*v==0).ok_or("Строка ярлыка слишком длинная")?;String::from_utf16(&buf[..at]).map_err(|_|"Некорректная строка ярлыка".into())}
/// Native readback without Resolve() (which could access a network target or
/// show UI). Hold an ordinary link-file read lock throughout parser use.
fn inspect(path:&Path)->Result<(LinkInfo,[u8;32])>{unsafe{
    let mut f=read_file(path,false)?;let hash=crate::update_winfile::sha256(&mut f)?;
    let link:IShellLinkW=CoCreateInstance(&ShellLink,None,CLSCTX_INPROC_SERVER).map_err(|e|format!("Не удалось прочитать ярлык: {e}"))?;
    let persist:IPersistFile=link.cast().map_err(|e|e.to_string())?;let p=pw(path);persist.Load(PCWSTR(p.as_ptr()),STGM_READ|STGM_SHARE_DENY_NONE).map_err(|e|format!("Некорректный ярлык: {e}"))?;
    let mut b=vec![0u16;32768];link.GetPath(&mut b,null_mut(),SLGP_RAWPATH.0 as u32).map_err(|e|e.to_string())?;let target=PathBuf::from(buffer_string(&b)?);
    b.fill(0);link.GetWorkingDirectory(&mut b).map_err(|e|e.to_string())?;let working=PathBuf::from(buffer_string(&b)?);
    b.fill(0);let mut icon_index=0;link.GetIconLocation(&mut b,&mut icon_index).map_err(|e|e.to_string())?;let icon=PathBuf::from(buffer_string(&b)?);
    b.fill(0);link.GetDescription(&mut b).map_err(|e|e.to_string())?;let description=buffer_string(&b)?;
    b.fill(0);link.GetArguments(&mut b).map_err(|e|e.to_string())?;let args=buffer_string(&b)?;let hotkey=link.GetHotkey().map_err(|e|e.to_string())?;
    let app_id=link.cast::<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore>().ok().and_then(|store|store.GetValue(&APP_KEY).ok()).is_some_and(|v|shell_app_id_matches(&v));
    Ok((LinkInfo{target,working,icon,icon_index,description,args,hotkey,app_id},hash))
}}
impl LinkInfo{
    fn healthy(&self,exe:&Path,root:&Path)->bool{same_path(&self.target,exe)&&same_path(&self.working,root)&&same_path(&self.icon,exe)&&self.icon_index==0&&self.args.is_empty()&&self.hotkey==0&&self.app_id}
    fn decide(&self,exe:&Path,root:&Path)->Decision{
        let same=same_path(&self.target,exe);let healthy=self.healthy(exe,root);let marker=self.description==MARKER;
        let legacy=self.description.is_empty()&&(self.icon.as_os_str().is_empty()||same_path(&self.icon,exe))&&self.icon_index==0&&(self.working.as_os_str().is_empty()||same_path(&self.working,root));
        let stale=marker&&local(&self.target)&&self.target.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.eq_ignore_ascii_case("Hadal.exe"))&&self.target.parent().is_some_and(|parent|same_path(&self.working,parent)||path_key(&self.working)==path_key(parent))&&matches!(metadata(&self.target),Ok(None));
        policy::decision(same,healthy,legacy,marker,stale,self.args.is_empty()&&self.hotkey==0)
    }
}
/// Retire an exact previously verified link to a private sibling stage by its
/// own DELETE-capable file handle. The hash is rechecked after acquiring that
/// handle, which denies concurrent write/delete sharing. No path-based
/// ReplaceExisting on user-owned shortcuts, and no unrelated link clobber.
fn retire(path:&Path,expected:[u8;32],destination:&Path)->Result<()> {
    let mut file=read_file(path,true)?;
    if crate::update_winfile::sha256(&mut file)?!=expected{return Err("Ярлык изменился после проверки; он не был заменён.".into())}
    if !destination.is_absolute(){return Err("Путь ярлыка не абсолютный.".into())}
    let filename:Vec<u16>=destination.as_os_str().encode_wide().chain([0]).collect();let byte_len=(filename.len()-1).checked_mul(2).ok_or("Слишком длинный путь")?;
    let offset=std::mem::offset_of!(FILE_RENAME_INFO,FileName);let used=offset+byte_len+2;let mut buf=vec![0usize;used.max(std::mem::size_of::<FILE_RENAME_INFO>()).div_ceil(std::mem::size_of::<usize>())];
    unsafe{let header=buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();(*header).Anonymous.ReplaceIfExists=0;(*header).RootDirectory=null_mut();(*header).FileNameLength=byte_len as u32;
        std::ptr::copy_nonoverlapping(filename.as_ptr(),buf.as_mut_ptr().cast::<u8>().add(offset).cast::<u16>(),filename.len());
        if SetFileInformationByHandle(file.as_raw_handle()as HANDLE,FileRenameInfo,buf.as_ptr().cast(),(buf.len()*std::mem::size_of::<usize>())as u32)==0{return Err(err("Не удалось безопасно переместить прежний ярлык",io::Error::last_os_error()))}}
    Ok(())
}
fn publish(from:&Path,to:&Path)->Result<()>{let f=pw(from);let t=pw(to);if unsafe{MoveFileExW(f.as_ptr(),t.as_ptr(),MOVEFILE_WRITE_THROUGH)}==0{return Err(err("Не удалось опубликовать ярлык без перезаписи",io::Error::last_os_error()))}Ok(())}
struct Stage{dir:PathBuf,keep:bool}
impl Drop for Stage{fn drop(&mut self){if self.keep{return}
    if let Ok(locks)=crate::update_winfile::lock_dirs(&self.dir){for name in ["new.lnk","old.lnk","failed.lnk"]{let p=self.dir.join(name);if metadata(&p).ok().flatten().is_some_and(|m|ordinary_file(&m)){let _=fs::remove_file(p);}}drop(locks);let _=fs::remove_dir(&self.dir);}
}}
fn stage(folder:&Path)->Result<Stage>{
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_|"Неверное системное время")?.as_nanos();let dir=folder.join(format!(".hadal-link-{}-{stamp}",std::process::id()));fs::create_dir(&dir).map_err(|e|err("Не удалось создать временную папку ярлыка",e))?;
    if !metadata(&dir)?.is_some_and(|m|ordinary_dir(&m)){return Err("Небезопасная временная папка ярлыка".into())}
    // Dot-prefix alone doesn't hide files in Windows. Avoid a transient link
    // being indexed from the staging directory while it is under construction.
    let p=pw(&dir);unsafe{SetFileAttributesW(p.as_ptr(),FILE_ATTRIBUTE_HIDDEN);}
    Ok(Stage{dir,keep:false})
}
fn write_link(path:&Path,exe:&Path,root:&Path)->Result<()> {unsafe{
    let link:IShellLinkW=CoCreateInstance(&ShellLink,None,CLSCTX_INPROC_SERVER).map_err(|e|format!("Не удалось создать ярлык: {e}"))?;
    let target=pw(exe);let working=pw(root);let marker=wide(MARKER);let empty=[0u16];
    link.SetPath(PCWSTR(target.as_ptr())).map_err(|e|e.to_string())?;
    link.SetWorkingDirectory(PCWSTR(working.as_ptr())).map_err(|e|e.to_string())?;
    link.SetIconLocation(PCWSTR(target.as_ptr()),0).map_err(|e|e.to_string())?;
    link.SetDescription(PCWSTR(marker.as_ptr())).map_err(|e|e.to_string())?;
    link.SetArguments(PCWSTR(empty.as_ptr())).map_err(|e|e.to_string())?;
    let store:windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore=link.cast().map_err(|e|e.to_string())?;
    let prop=string_property(crate::toast_shell::APP_ID)?;
    store.SetValue(&APP_KEY,&prop).map_err(|e|format!("AppUserModelID SetValue: {e}"))?;store.Commit().map_err(|e|format!("AppUserModelID Commit: {e}"))?;
    let persist:IPersistFile=link.cast().map_err(|e|e.to_string())?;let p=pw(path);persist.Save(PCWSTR(p.as_ptr()),true).map_err(|e|format!("Windows не сохранила ярлык: {e}"))?;Ok(())
}}
fn notify(path:&Path,folder:&Path,created:bool){unsafe{
    let p=pw(path);let d=pw(folder);let flags=SHCNF_PATHW|SHCNF_FLUSHNOWAIT;
    SHChangeNotify(if created{SHCNE_CREATE}else{SHCNE_UPDATEITEM},flags,Some(p.as_ptr().cast()),None);
    SHChangeNotify(SHCNE_UPDATEDIR,flags,Some(d.as_ptr().cast()),None);
}}
fn ensure_in_mode(folder:&Path,root:&Path,create:bool)->Result<Option<PathBuf>>{
    let _folder=lock_known(folder)?;let(exe,_root,_exe)=checked_exe(root)?;
    let mut free=None;let mut repair=None;
    // Scan all installer-owned candidate names before creating anything. A
    // previous alternate link (primary name used by somebody else) is reused.
    for i in 1..=99{let path=folder.join(if i==1{"Hadal.lnk".into()}else{format!("Hadal ({i}).lnk")});
        match metadata(&path)?{None=>{if free.is_none(){free=Some(path)}},Some(m)if ordinary_file(&m)=>{
            if let Ok((info,hash))=inspect(&path){if !create&&!policy::can_repair_silently(info.description==MARKER,same_path(&info.target,&exe)){continue}match info.decide(&exe,root){Decision::Keep=>{notify(&path,folder,false);return Ok(Some(path))},Decision::Repair=>{if repair.is_none(){repair=Some((path,hash));}},Decision::Preserve=>{}}}
        },_=>{}}
    }
    if !create&&repair.is_none(){return Ok(None)}
    let(destination,previous)=if let Some((path,hash))=repair{(path,Some(hash))}else{(free.ok_or("Все доступные имена ярлыков Hadal заняты; чужие ярлыки оставлены без изменений.")?,None)};
    let mut stage=stage(folder)?;let lock=crate::update_winfile::lock_dirs(&stage.dir)?;
    let next=stage.dir.join("new.lnk");let old=stage.dir.join("old.lnk");write_link(&next,&exe,root)?;
    let (fresh,fresh_hash)=inspect(&next)?;if !fresh.healthy(&exe,root)||fresh.description!=MARKER{return Err("Windows сохранила ярлык с неправильной целью, значком или папкой; ярлык не опубликован.".into())}
    if let Some(hash)=previous{retire(&destination,hash,&old)?;stage.keep=true;}
    if let Err(e)=publish(&next,&destination){
        if previous.is_some(){match publish(&old,&destination){Ok(())=>stage.keep=false,Err(restore)=>return Err(format!("{e}. Прежний ярлык сохранён в {}. {restore}",old.display()))}}
        return Err(e)
    }
    // Reopen the actual final shell item, don't report success merely because
    // IPersistFile::Save returned S_OK or a rename completed.
    let verified=inspect(&destination).ok().is_some_and(|(info,hash)|hash==fresh_hash&&info.healthy(&exe,root)&&info.description==MARKER);
    if !verified{
        if retire(&destination,fresh_hash,&stage.dir.join("failed.lnk")).is_err(){return Err(format!("Не удалось подтвердить ярлык {}; чужие изменения не затронуты. Резерв: {}",destination.display(),stage.dir.display()))}
        if previous.is_some(){if let Err(e)=publish(&old,&destination){return Err(format!("Ярлык не прошёл проверку, прежний сохранён в {}. {e}",old.display()))}}
        stage.keep=false;return Err("Ярлык не прошёл проверку после записи.".into())
    }
    stage.keep=false;drop(lock);drop(stage);notify(&destination,folder,previous.is_none());Ok(Some(destination))
}
fn ensure_in(folder:&Path,root:&Path)->Result<PathBuf>{ensure_in_mode(folder,root,true)?.ok_or("Не удалось создать ярлык.".into())}
/// Update only an existing managed link for this exact installation, never
/// create one for portable users/opt-outs or transfer another target.
pub fn repair_start_menu(root:&Path)->Result<()>{let _com=Com::init()?;let folder=known(&FOLDERID_Programs)?;ensure_in_mode(&folder,root,false).map(|_|())}
pub fn remove_start_menu(root:&Path)->Result<usize>{let _com=Com::init()?;remove_in(&known(&FOLDERID_Programs)?,root)}
pub fn remove_desktop(root:&Path)->Result<usize>{let _com=Com::init()?;remove_in(&known(&FOLDERID_Desktop)?,root)}
/// Default current-user Start Menu Programs shortcut, idempotent and safe on
/// client auto-update; never clobber another installation or custom shortcut.
pub fn ensure_start_menu(root:&Path)->Result<PathBuf>{let _com=Com::init()?;let folder=known(&FOLDERID_Programs)?;ensure_in(&folder,root)}
/// Current-user desktop link. Only call following explicit installer choice.
pub fn ensure_desktop(root:&Path)->Result<PathBuf>{let _com=Com::init()?;let folder=known(&FOLDERID_Desktop)?;ensure_in(&folder,root)}

fn remove_in(folder:&Path,root:&Path)->Result<usize>{
    use windows_sys::Win32::Storage::FileSystem::{FILE_DISPOSITION_INFO,FileDispositionInfo};
    use windows::Win32::UI::Shell::SHCNE_DELETE;
    let _folder=lock_known(folder)?;let mut removed=0;
    for i in 1..=99{
        let path=folder.join(if i==1{"Hadal.lnk".into()}else{format!("Hadal ({i}).lnk")});
        if !metadata(&path)?.is_some_and(|m|ordinary_file(&m)){continue}
        let Ok((info,hash))=inspect(&path)else{continue};
        // Only explicitly managed, unchanged target/working/icon/args/hotkey
        // links belong to the selected installation. Legacy manual links stay.
        let owned_target=|p:&Path|p.file_name().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("Hadal.exe"))&&p.parent().is_some_and(|d|same_path(d,root));
        if info.description!=MARKER||!owned_target(&info.target)||!owned_target(&info.icon)||!same_path(&info.working,root)||info.icon_index!=0||!info.args.is_empty()||info.hotkey!=0{continue}
        let mut f=read_file(&path,true)?;
        if crate::update_winfile::sha256(&mut f)?!=hash{continue}
        let info=FILE_DISPOSITION_INFO{DeleteFile:1};
        if unsafe{SetFileInformationByHandle(f.as_raw_handle()as HANDLE,FileDispositionInfo,(&info as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32)}==0{return Err(err("Не удалось удалить проверенный ярлык",io::Error::last_os_error()))}
        drop(f);removed+=1;
        let p=pw(&path);unsafe{SHChangeNotify(SHCNE_DELETE,SHCNF_PATHW|SHCNF_FLUSHNOWAIT,Some(p.as_ptr().cast()),None);}
    }Ok(removed)
}
pub fn remove_managed(root:&Path)->Result<usize>{let _com=Com::init()?;let mut n=0;let mut failure=Vec::new();for id in [&FOLDERID_Programs,&FOLDERID_Desktop]{match known(id).and_then(|p|remove_in(&p,root)){Ok(v)=>n+=v,Err(e)=>failure.push(e)}}
 if failure.is_empty(){Ok(n)}else{Err(format!("Удалено {n}; {}",failure.join("; ")))}
}

#[cfg(test)]mod native_tests{
    use super::*;
    struct TestDir(PathBuf);
    impl Drop for TestDir{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    #[test]fn native_app_id_exact_lpwstr_property(){let _com=Com::init().unwrap();let value=string_property(crate::toast_shell::APP_ID).unwrap();assert!(shell_app_id_matches(&value));assert!(!shell_app_id_matches(&string_property("wrong.identity").unwrap()));assert!(string_property("embedded\0nul").is_err());}
    #[test]fn native_shell_shortcut_roundtrip_repair_and_preserve_unrelated(){
        // Actual COM/Win32 .lnk files, under an isolated temporary directory.
        // No real Desktop/Start Menu or user data is modified by this test.
        let _com=Com::init().unwrap();
        let stamp=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();let base=std::env::temp_dir().join(format!("hadal-shortcuts-test-{}-{stamp}",std::process::id()));fs::create_dir(&base).unwrap();let _cleanup=TestDir(base.clone());
        let root=base.join("install");let folder=base.join("programs");let other_folder=base.join("desktop");let old_root=base.join("old-install");
        for p in [&root,&folder,&other_folder,&old_root]{fs::create_dir(p).unwrap();}
        let source=std::env::var_os("HADAL_SHORTCUT_TEST_EXE").map(PathBuf::from).unwrap_or_else(||std::env::current_exe().unwrap());
        let target=root.join("Hadal.exe");fs::copy(&source,&target).unwrap();assert_eq!(crate::update_winfile::file_product(&target).unwrap(),"Hadal");
        assert_eq!(ensure_in_mode(&folder,&root,false).unwrap(),None);assert_eq!(fs::read_dir(&folder).unwrap().count(),0);let p=ensure_in(&folder,&root).unwrap();assert_eq!(p,folder.join("Hadal.lnk"));let(info,digest)=inspect(&p).unwrap();assert!(info.healthy(&target,&root));assert_eq!(info.description,MARKER);
        assert_eq!(ensure_in_mode(&folder,&root,false).unwrap(),Some(p.clone()));assert_eq!(ensure_in(&folder,&root).unwrap(),p);assert_eq!(inspect(&p).unwrap().1,digest,"reinstall must not duplicate/rewrite correctly configured link");
        // Managed link to a removed old installation must be repaired in place.
        let stale=old_root.join("Hadal.exe");fs::copy(&source,&stale).unwrap();fs::remove_file(&p).unwrap();write_link(&p,&stale,&old_root).unwrap();fs::remove_file(&stale).unwrap();
        let p2=ensure_in(&folder,&root).unwrap();assert_eq!(p2,p);assert!(inspect(&p2).unwrap().0.healthy(&target,&root));assert_eq!(fs::read_dir(&folder).unwrap().count(),1);
        // A differently named executable (even if it happens to contain the
        // same product resource) with the same shortcut name must be preserved.
        let unrelated=root.join("Other.exe");fs::copy(&source,&unrelated).unwrap();let occupied=other_folder.join("Hadal.lnk");write_link(&occupied,&unrelated,&root).unwrap();let original=fs::read(&occupied).unwrap();
        let alt=ensure_in(&other_folder,&root).unwrap();assert_eq!(alt,other_folder.join("Hadal (2).lnk"));assert_eq!(fs::read(&occupied).unwrap(),original);assert!(inspect(&alt).unwrap().0.healthy(&target,&root));assert_eq!(ensure_in(&other_folder,&root).unwrap(),alt);assert_eq!(fs::read_dir(&other_folder).unwrap().count(),2);
        assert_eq!(remove_in(&other_folder,&root).unwrap(),1);
        assert!(!alt.exists());assert_eq!(fs::read(&occupied).unwrap(),original);
        assert_eq!(remove_in(&folder,&root).unwrap(),1);assert!(!p.exists());
    }
}
