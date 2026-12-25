//! Reclaimable *viewer-only* files. Never mark drafts, receipts, clipboard
//! snapshots, recordings, uploaded/converted originals, or arbitrary exports.
//! A DPAPI-bound record ties an exclusively created disposable file to its
//! directory identity. The scanner requires an exact two-entry layout and
//! deletes by that same locked handle, not a path re-opened after verification.
use std::{fs::{self,File,OpenOptions},io::{Read,Write},os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},path::Path,ptr::{null,null_mut}};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{CryptProtectData,CryptUnprotectData,CRYPT_INTEGER_BLOB,CRYPTPROTECT_UI_FORBIDDEN},
    Storage::FileSystem::{GetFileInformationByHandle,BY_HANDLE_FILE_INFORMATION,FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,SetFileInformationByHandle,FileDispositionInfo,FILE_DISPOSITION_INFO,DELETE},
};
const MARKER:&str=".hadal-viewer-owner.dpapi";
fn kind(dir:&Path,name:&str)->bool{
 let Some(label)=dir.file_name().and_then(|n|n.to_str())else{return false};
 let (tail,valid)=if let Some(v)=label.strip_prefix("Hadal-article-"){
  (v, name.strip_prefix("media.").is_some_and(|s|matches!(s,"jpg"|"png"|"webp"|"gif"|"mp4"|"mov"|"webm"|"mkv"|"avi"|"wmv"|"ts"|"ogv"|"mp3"|"wav"|"m4a"|"ogg"|"opus"|"flac"|"aac"|"mka"|"wma"|"aiff"|"ac3"|"eac3"|"amr"|"ape"|"wv")))
 }else if let Some(v)=label.strip_prefix("Hadal-playback-"){(v,matches!(name,"playback.mp4"|"playback.wav"))}else{return false};
 let Some((pid,stamp))=tail.split_once('-')else{return false};
 valid&&pid.parse::<u32>().is_ok_and(|n|n>0)&&stamp.parse::<u128>().is_ok_and(|n|n>0)&&pid.bytes().all(|b|b.is_ascii_digit())&&stamp.bytes().all(|b|b.is_ascii_digit())
}
pub(crate) fn marked(path:&Path)->bool{
 path.parent().zip(path.file_name().and_then(|n|n.to_str())).is_some_and(|(d,n)|kind(d,n)&&d.join(MARKER).exists())
}
fn identity(f:&File,dir:bool)->Option<[u32;5]>{
 let m=f.metadata().ok()?;if m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||if dir{!m.is_dir()}else{!m.is_file()}{return None}
 let mut i:BY_HANDLE_FILE_INFORMATION=unsafe{std::mem::zeroed()};
 if unsafe{GetFileInformationByHandle(f.as_raw_handle().cast(),&mut i)}==0||!dir&&i.nNumberOfLinks!=1{return None}
 Some([i.dwVolumeSerialNumber,i.nFileIndexHigh,i.nFileIndexLow,i.ftCreationTime.dwHighDateTime,i.ftCreationTime.dwLowDateTime])
}
fn proof(dir:&File,file:&File,name:&str)->Option<Vec<u8>>{
 let mut b=b"Hadal disposable viewer v1\n".to_vec();
 for n in identity(dir,true)?.into_iter().chain(identity(file,false)?){b.extend_from_slice(&n.to_le_bytes());}
 b.extend_from_slice(name.as_bytes());Some(b)
}
fn dpapi(data:&[u8],dir:&Path,protect:bool)->Option<Vec<u8>>{
 if data.len()>4096{return None}let entropy=format!("Hadal/viewer-orphan/v1/{}",dir.to_str()?);
 let blob=|b:&[u8]|CRYPT_INTEGER_BLOB{cbData:b.len()as u32,pbData:b.as_ptr().cast_mut()};let input=blob(data);let e=blob(entropy.as_bytes());let mut out=CRYPT_INTEGER_BLOB{cbData:0,pbData:null_mut()};
 unsafe{
  let result=if protect{CryptProtectData(&input,null(),&e,null(),null(),CRYPTPROTECT_UI_FORBIDDEN,&mut out)}else{CryptUnprotectData(&input,null_mut(),&e,null(),null(),CRYPTPROTECT_UI_FORBIDDEN,&mut out)};
  if result==0||out.pbData.is_null(){return None}
  let bytes=(out.cbData<=4096).then(||std::slice::from_raw_parts(out.pbData,out.cbData as usize).to_vec());LocalFree(out.pbData.cast());bytes
 }
}
/// Mark an ordinary viewer-only cache copy before exposing it to playback.
pub(crate) fn mark(path:&Path,file:&File)->Option<()>{
 let dir=path.parent()?;let name=path.file_name()?.to_str()?;if !kind(dir,name){return None}
 let locks=crate::update_winfile::lock_dirs(dir).ok()?;let expected=proof(locks.last()?,file,name)?;let data=dpapi(&expected,dir,true)?;
 let mut marker=OpenOptions::new().create_new(true).write(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(dir.join(MARKER)).ok()?;
 marker.write_all(&data).ok()?;marker.sync_all().ok()?;Some(())
}
fn exclusive(path:&Path)->Option<File>{
 OpenOptions::new().access_mode(0x80000000|DELETE).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).ok()
}
fn delete_handle(f:&File)->bool{let v=FILE_DISPOSITION_INFO{DeleteFile:1};unsafe{SetFileInformationByHandle(f.as_raw_handle().cast(),FileDispositionInfo,(&v as *const FILE_DISPOSITION_INFO).cast(),std::mem::size_of::<FILE_DISPOSITION_INFO>()as u32)!=0}}
/// Caller must hold a dead-owner/age proof when scanning. Normal RAII Drop
/// may use the same path for a still-live owner with no remaining references.
pub(crate) fn cleanup(dir:&Path,expected_path:Option<&Path>)->bool{
 let Ok(locks)=crate::update_winfile::lock_dirs(dir)else{return false};
 let Some(parent)=locks.last()else{return false};
 let Ok(read)=fs::read_dir(dir)else{return false};let entries=read.take(3).collect::<Result<Vec<_>,_>>().ok();
 let Some(entries)=entries.filter(|v|v.len()==2)else{return false};
 let Some(entry)=entries.iter().find(|e|e.file_name()!=MARKER)else{return false};let name=entry.file_name();let Some(name)=name.to_str()else{return false};
 let path=entry.path();if !kind(dir,name)||expected_path.is_some_and(|p|p!=path){return false}
 let Some(mut marker)=exclusive(&dir.join(MARKER))else{return false};
 if identity(&marker,false).is_none()||marker.metadata().ok().is_none_or(|m|m.len()==0||m.len()>4096){return false}
 let mut data=vec![];if (&mut marker).take(4097).read_to_end(&mut data).is_err(){return false}
 let Some(file)=exclusive(&path)else{return false};
 let Some(expected)=proof(parent,&file,name)else{return false};
 if dpapi(&data,dir,false).as_deref()!=Some(&expected[..]){return false}
 // Both exact no-share-delete handles and parent identity are held. If
 // anything else is present or either handle is substituted, retain all.
 if !delete_handle(&file){return false}drop(file);
 if !delete_handle(&marker){return false}drop(marker);drop(locks);
 fs::remove_dir(dir).is_ok()
}
#[cfg(test)]
#[test]fn exact_owner_record_never_removes_unknown_or_replaced_files(){
 let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
 let dir=std::env::temp_dir().join(format!("Hadal-article-{}-{stamp}",std::process::id()));fs::create_dir(&dir).unwrap();
 let p=dir.join("media.jpg");let f=File::create_new(&p).unwrap();(&f).write_all(b"synthetic viewer").unwrap();mark(&p,&f).unwrap();drop(f);
 let unknown=dir.join("draft.jpg");fs::write(&unknown,b"keep").unwrap();assert!(!cleanup(&dir,None));assert!(p.exists());assert_eq!(fs::read(&unknown).unwrap(),b"keep");
 fs::remove_file(unknown).unwrap();assert!(cleanup(&dir,Some(&p)));assert!(!dir.exists());
}
