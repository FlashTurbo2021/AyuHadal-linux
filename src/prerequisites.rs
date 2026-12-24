//! Native prerequisite detection and consent-gated official Microsoft install.
use std::{fs::{self,File,OpenOptions},io::Write,os::windows::{ffi::OsStrExt,fs::{OpenOptionsExt,MetadataExt},io::AsRawHandle},path::Path,ptr::null_mut};
use windows_sys::{core::w,Win32::{
 Foundation::{CloseHandle,FreeLibrary,HANDLE,WAIT_OBJECT_0},
 Security::{Cryptography::*,WinTrust::*},
 Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT,FILE_ATTRIBUTE_REPARSE_POINT,FILE_SHARE_READ},
 System::{LibraryLoader::{LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32},Threading::{WaitForSingleObject,GetExitCodeProcess}},
 UI::{WindowsAndMessaging::{MessageBoxW,MB_ICONWARNING,MB_YESNO,MB_DEFBUTTON2,IDYES,MB_OK,SW_SHOWNORMAL},Shell::{ShellExecuteExW,SHELLEXECUTEINFOW,SEE_MASK_NOCLOSEPROCESS}},
}};
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
fn loadable(names:&[&str])->bool{names.iter().all(|n|unsafe{let h=LoadLibraryExW(wide(n).as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32);if h.is_null(){false}else{FreeLibrary(h);true}})}
pub fn vc_ready()->bool{loadable(&["msvcp140.dll","vcruntime140.dll","vcruntime140_1.dll"])}
pub fn media_ready()->bool{loadable(&["mf.dll","mfplat.dll","mfreadwrite.dll"])}
fn ask(s:&str)->bool{unsafe{MessageBoxW(null_mut(),wide(s).as_ptr(),w!("Hadal · Системные компоненты"),MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)==IDYES}}
fn note(s:&str){unsafe{MessageBoxW(null_mut(),wide(s).as_ptr(),w!("Hadal · Системные компоненты"),MB_OK|MB_ICONWARNING);}}
fn verify_ms(path:&Path,file:&File)->Result<(),String>{unsafe{
 let p:Vec<u16>=path.as_os_str().encode_wide().chain([0]).collect();
 let mut info:WINTRUST_FILE_INFO=std::mem::zeroed();info.cbStruct=std::mem::size_of::<WINTRUST_FILE_INFO>()as u32;info.pcwszFilePath=p.as_ptr();info.hFile=file.as_raw_handle()as HANDLE;
 let mut d:WINTRUST_DATA=std::mem::zeroed();d.cbStruct=std::mem::size_of::<WINTRUST_DATA>()as u32;d.dwUIChoice=WTD_UI_NONE;d.fdwRevocationChecks=WTD_REVOKE_WHOLECHAIN;d.dwUnionChoice=WTD_CHOICE_FILE;d.Anonymous.pFile=&mut info;d.dwStateAction=WTD_STATEACTION_VERIFY;d.dwProvFlags=WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT|WTD_DISABLE_MD2_MD4;
 let mut action=WINTRUST_ACTION_GENERIC_VERIFY_V2;let status=WinVerifyTrust(null_mut(),&mut action,(&mut d as *mut WINTRUST_DATA).cast());let mut valid=false;
 if status==0{let provider=WTHelperProvDataFromStateData(d.hWVTStateData);if !provider.is_null(){let signer=WTHelperGetProvSignerFromChain(provider,0,0,0);if !signer.is_null()&&(*signer).dwError==0&&(*signer).csCertChain>0&&!(*signer).pasCertChain.is_null(){let cert=(*(*signer).pasCertChain).pCert;if !cert.is_null(){let mut name=[0u16;256];let n=CertGetNameStringW(cert,CERT_NAME_ATTR_TYPE,0,szOID_ORGANIZATION_NAME.cast(),name.as_mut_ptr(),256);valid=n>1&&n<=256&&String::from_utf16_lossy(&name[..n as usize-1])=="Microsoft Corporation";}}}}
 d.dwStateAction=WTD_STATEACTION_CLOSE;WinVerifyTrust(null_mut(),&mut action,(&mut d as *mut WINTRUST_DATA).cast());if valid{Ok(())}else{Err(format!("Подпись Microsoft VC++ не подтверждена (WinTrust {status:#x}). Запуск заблокирован."))}
}}
fn install_vc()->Result<(),String>{
 let root=std::env::temp_dir().join(format!("hadal-vc-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()));
 let _parents=crate::update_winfile::lock_dirs(root.parent().ok_or("Нет временной папки.")?)?;fs::create_dir(&root).map_err(|e|e.to_string())?;let path=root.join("vc_redist.x64.exe");
 let result=(||->Result<(),String>{let _root=crate::update_winfile::lock_dirs(&root)?;
 let mut out=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).map_err(|e|e.to_string())?;crate::update_http::vc_redist(&mut out)?;out.flush().and_then(|_|out.sync_all()).map_err(|e|e.to_string())?;drop(out);
 let file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).map_err(|e|e.to_string())?;
 let m=file.metadata().map_err(|e|e.to_string())?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err("Некорректный пакет Microsoft.".into())}verify_ms(&path,&file)?;
 let p:Vec<u16>=path.as_os_str().encode_wide().chain([0]).collect();unsafe{let mut e:SHELLEXECUTEINFOW=std::mem::zeroed();e.cbSize=std::mem::size_of::<SHELLEXECUTEINFOW>()as u32;e.fMask=SEE_MASK_NOCLOSEPROCESS;e.lpVerb=w!("runas");e.lpFile=p.as_ptr();e.lpParameters=w!("/install /passive /norestart");e.nShow=SW_SHOWNORMAL;if ShellExecuteExW(&mut e)==0||e.hProcess.is_null(){return Err("Установка Microsoft VC++ отменена или не запущена.".into())}
 let wait=WaitForSingleObject(e.hProcess,15*60*1000);let mut code=0u32;let ok=GetExitCodeProcess(e.hProcess,&mut code)!=0;CloseHandle(e.hProcess);if wait!=WAIT_OBJECT_0||!ok{return Err("Дождись окончания установки Microsoft VC++ и повтори.".into())}if !matches!(code,0|3010|1641|1638){return Err(format!("Microsoft VC++ завершилась с кодом {code}."))}}
 if !vc_ready(){return Err("VC++ runtime ещё недоступен. Перезагрузи Windows и повтори.".into())}Ok(())})();
 let _=fs::remove_file(&path);let _=fs::remove_dir(&root);result
}
pub fn ensure()->Result<(),String>{
 if !vc_ready(){if !ask("Отсутствует Microsoft Visual C++ Redistributable x64. Скачать официальный пакет, проверить подпись Microsoft и запустить установку с UAC?"){return Err("Установка отменена: необходим VC++ x64.".into())}install_vc()?;}
 if !media_ready(){if !ask("Отсутствует Windows Media Foundation. Windows 10/11 N/KN требует Media Feature Pack. Открыть системные дополнительные компоненты?"){return Err("Требуется Media Feature Pack.".into())}
 unsafe{let mut e:SHELLEXECUTEINFOW=std::mem::zeroed();e.cbSize=std::mem::size_of::<SHELLEXECUTEINFOW>()as u32;e.lpVerb=w!("open");e.lpFile=w!("ms-settings:optionalfeatures");e.nShow=SW_SHOWNORMAL;if ShellExecuteExW(&mut e)==0{return Err("Не удалось открыть дополнительные компоненты.".into())}}
 note("Установи Media Feature Pack в настройках. Нажми OK после установки; Hadal повторно проверит компоненты.");if !media_ready(){return Err("Media Feature Pack ещё недоступен. Заверши установку, перезагрузи Windows и повтори.".into())}}
 Ok(())
}
