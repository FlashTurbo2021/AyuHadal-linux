//! Strict user-selected portable backup. Password encryption uses Windows
//! CNG (PBKDF2-HMAC-SHA256, AES-256-GCM). No session records are read.
use super::*;
use std::{fs::{self,OpenOptions},io::{Read,Write},os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},path::{Path,Component,Prefix}};
use windows_sys::Win32::{Security::Cryptography::*,Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,MoveFileExW,MOVEFILE_WRITE_THROUGH}};
use crate::local_extras_data::{Row,Label};
const MAGIC:&[u8;8]=b"HDBAK\0\x01\0";
const HEAD:usize=36;
const TAG:usize=16;
const MAX:usize=4*1024*1024;
const ROUNDS:u64=600_000;
const ERROR:&str="Неверный пароль, формат или повреждённая резервная копия.";
struct Secret(Vec<u8>);impl Drop for Secret{fn drop(&mut self){for b in &mut self.0{unsafe{std::ptr::write_volatile(b,0)}}}}
struct Password(String);impl Drop for Password{fn drop(&mut self){config::wipe(&mut self.0)}}
struct Alg(BCRYPT_ALG_HANDLE);impl Drop for Alg{fn drop(&mut self){unsafe{BCryptCloseAlgorithmProvider(self.0,0);}}}
struct Cipher(BCRYPT_KEY_HANDLE);impl Drop for Cipher{fn drop(&mut self){unsafe{BCryptDestroyKey(self.0);}}}
fn random(b:&mut [u8])->Result<(),String>{if unsafe{BCryptGenRandom(null_mut(),b.as_mut_ptr(),b.len()as u32,BCRYPT_USE_SYSTEM_PREFERRED_RNG)}<0{return Err("Генератор Windows недоступен.".into())}Ok(())}
fn alg(id:*const u16,flags:u32)->Result<Alg,String>{let mut a=null_mut();if unsafe{BCryptOpenAlgorithmProvider(&mut a,id,null(),flags)}<0{return Err("Криптография Windows недоступна.".into())}Ok(Alg(a))}
fn cipher(password:&str,head:&[u8;HEAD],input:&[u8],tag:&mut [u8;TAG],encrypt:bool)->Result<Secret,String>{
 if password.encode_utf16().count()<12||password.len()>1024||input.is_empty()||input.len()>MAX||&head[..8]!=MAGIC{return Err(ERROR.into())}
 let h=alg(BCRYPT_SHA256_ALGORITHM,BCRYPT_ALG_HANDLE_HMAC_FLAG)?;let mut key=Secret(vec![0u8;32]);
 if unsafe{BCryptDeriveKeyPBKDF2(h.0,password.as_ptr(),password.len()as u32,head[8..24].as_ptr(),16,ROUNDS,key.0.as_mut_ptr(),32,0)}<0{return Err(ERROR.into())}
 let a=alg(BCRYPT_AES_ALGORITHM,0)?;let mode:Vec<u16>="ChainingModeGCM".encode_utf16().chain([0]).collect();
 if unsafe{BCryptSetProperty(a.0,BCRYPT_CHAINING_MODE,mode.as_ptr().cast(),(mode.len()*2)as u32,0)}<0{return Err(ERROR.into())}
 let mut size=0u32;let mut written=0u32;if unsafe{BCryptGetProperty(a.0,BCRYPT_OBJECT_LENGTH,(&mut size as *mut u32).cast(),4,&mut written,0)}<0||written!=4||size==0||size>1024*1024{return Err(ERROR.into())}
 let mut storage=Secret(vec![0u8;size as usize]);let mut raw=null_mut();if unsafe{BCryptGenerateSymmetricKey(a.0,&mut raw,storage.0.as_mut_ptr(),size,key.0.as_ptr(),32,0)}<0{return Err(ERROR.into())}let k=Cipher(raw);
 let mut nonce=head[24..36].to_vec();let mut aad=head.to_vec();
 let mut auth:BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO=unsafe{zeroed()};auth.cbSize=std::mem::size_of_val(&auth)as u32;auth.dwInfoVersion=BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION;auth.pbNonce=nonce.as_mut_ptr();auth.cbNonce=12;auth.pbAuthData=aad.as_mut_ptr();auth.cbAuthData=HEAD as u32;auth.pbTag=tag.as_mut_ptr();auth.cbTag=TAG as u32;
 let mut out=Secret(vec![0u8;input.len()]);let mut len=0u32;
 let status=unsafe{if encrypt{BCryptEncrypt(k.0,input.as_ptr(),input.len()as u32,(&mut auth as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast(),null_mut(),0,out.0.as_mut_ptr(),out.0.len()as u32,&mut len,0)}else{BCryptDecrypt(k.0,input.as_ptr(),input.len()as u32,(&mut auth as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast(),null_mut(),0,out.0.as_mut_ptr(),out.0.len()as u32,&mut len,0)}};
 if status<0||len as usize!=input.len(){return Err(ERROR.into())}Ok(out)
}
fn seal(password:&str,plain:&[u8])->Result<Vec<u8>,String>{let mut head=[0;HEAD];head[..8].copy_from_slice(MAGIC);random(&mut head[8..])?;let mut tag=[0;TAG];let enc=cipher(password,&head,plain,&mut tag,true)?;let mut out=Vec::with_capacity(HEAD+enc.0.len()+TAG);out.extend(head);out.extend_from_slice(&enc.0);out.extend(tag);Ok(out)}
fn open(password:&str,bytes:&[u8])->Result<Secret,String>{if bytes.len()<=HEAD+TAG||bytes.len()>HEAD+MAX+TAG{return Err(ERROR.into())}let head:&[u8;HEAD]=bytes[..HEAD].try_into().unwrap();let mut tag=bytes[bytes.len()-TAG..].try_into().unwrap();cipher(password,head,&bytes[HEAD..bytes.len()-TAG],&mut tag,false)}
unsafe fn pick_backup(owner:HWND,save:bool)->Result<Option<String>,String>{
 use windows_sys::Win32::UI::Controls::Dialogs::*;
 let mut file=vec![0u16;32768];if save{for (dst,u)in file.iter_mut().zip("Hadal-local.hdbak".encode_utf16()){*dst=u}}
 let mut ofn=OPENFILENAMEW{lStructSize:std::mem::size_of::<OPENFILENAMEW>()as u32,hwndOwner:owner,lpstrTitle:if save{w!("Сохранить зашифрованную резервную копию")}else{w!("Открыть локальную резервную копию (без отправки)")},lpstrFilter:w!("Резервные копии Hadal (*.hdbak)\0*.hdbak\0"),nFilterIndex:1,lpstrFile:file.as_mut_ptr(),nMaxFile:file.len()as u32,lpstrDefExt:w!("hdbak"),Flags:OFN_EXPLORER|OFN_NOCHANGEDIR|OFN_PATHMUSTEXIST|OFN_DONTADDTORECENT|OFN_NODEREFERENCELINKS|if save{OFN_NOTESTFILECREATE|OFN_NOREADONLYRETURN}else{OFN_FILEMUSTEXIST},..zeroed()};
 let ok=if save{GetSaveFileNameW(&mut ofn)}else{GetOpenFileNameW(&mut ofn)};
 if ok==0{let e=CommDlgExtendedError();return if e==0{Ok(None)}else{Err("Не удалось выбрать резервную копию.".into())}}
 let len=file.iter().position(|u|*u==0).ok_or("Недопустимый путь.")?;let path=String::from_utf16(&file[..len]).map_err(|_|"Недопустимый путь.")?;local_path(Path::new(&path))?;Ok(Some(path))
}
fn local_path(path:&Path)->Result<&Path,String>{let mut parts=path.components();if !matches!(parts.next(),Some(Component::Prefix(p))if matches!(p.kind(),Prefix::Disk(_)))||!matches!(parts.next(),Some(Component::RootDir))||!parts.all(|p|matches!(p,Component::Normal(_)))||!path.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("hdbak"))||path.file_name().and_then(|s|s.to_str()).is_none_or(|s|s.contains(':')){return Err("Выбери обычный локальный файл .hdbak.".into())}path.parent().ok_or("Папка не найдена.".into())}
fn read(path:&Path)->Result<Vec<u8>,String>{let parent=local_path(path)?;let _locks=crate::update_winfile::lock_dirs(parent).map_err(|_|"Небезопасный путь.")?;let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|_|"Файл недоступен.")?;let m=f.metadata().map_err(|_|"Проверка файла не удалась.")?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||m.len()>((MAX+HEAD+TAG)as u64){return Err("Файл слишком большой либо является ссылкой.".into())}let mut b=Vec::new();f.take((MAX+HEAD+TAG+1)as u64).read_to_end(&mut b).map_err(|_|"Файл не прочитан.")?;Ok(b)}
fn write(path:&Path,b:&[u8])->Result<(),String>{let parent=local_path(path)?;let _locks=crate::update_winfile::lock_dirs(parent).map_err(|_|"Небезопасный путь.")?;match fs::symlink_metadata(path){Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},_=>return Err("Файл уже существует или недоступен. Выбери новое имя.".into())}let temp=parent.join(format!(".hadal-backup-{}.tmp",profiles::mcp_nonce()?));let mut f=OpenOptions::new().write(true).create_new(true).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&temp).map_err(|_|"Не удалось создать временный файл.")?;let stored=f.write_all(b).and_then(|_|f.sync_all());drop(f);let wide=|p:&Path|p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();if stored.is_err()||unsafe{MoveFileExW(wide(&temp).as_ptr(),wide(path).as_ptr(),MOVEFILE_WRITE_THROUGH)}==0{let _=fs::remove_file(&temp);return Err("Не удалось сохранить копию. Существующие файлы не изменены.".into())}Ok(())}
#[derive(Default)]struct Data{account:i64,notes:Vec<(i64,Row)>,drafts:Vec<(i64,i32,String)>,tabs:Tabs}
impl Drop for Data{fn drop(&mut self){for (_,row)in &mut self.notes{config::wipe(&mut row.note)}for (_,_,text)in &mut self.drafts{config::wipe(text)}}}
impl Data{
 fn packet(&self)->Value{json!({"version":1,"account":self.account,"notes":self.notes.iter().map(|(chat,r)|json!([chat,r.note,r.label.map(|l|match l{Label::Waiting=>"waiting",Label::Project=>"project",Label::Later=>"later"})])).collect::<Vec<_>>(),"drafts":self.drafts.iter().map(|(chat,topic,text)|json!([chat,topic,text])).collect::<Vec<_>>(),"tabs":self.tabs.packet()})}
 fn load(v:&Value)->Option<Self>{if v["version"]!=1||v.as_object()?.len()!=5{return None}let account=v["account"].as_i64().filter(|id|*id>0)?;let mut d=Self::default();d.account=account;let notes=v["notes"].as_array()?;if notes.len()>512{return None}for row in notes{if row.as_array()?.len()!=3{return None}let k=ud::key(&json!([row[0],0]))?;let note=row[1].as_str().filter(|s|crate::local_extras_data::valid_note(s)&&ud::portable_safe(k.chat,account,s))?;let label=if row[2].is_null(){None}else{Some(match row[2].as_str()?{"waiting"=>Label::Waiting,"project"=>Label::Project,"later"=>Label::Later,_=>return None})};if d.notes.iter().any(|(id,_)|*id==k.chat)||note.is_empty()&&label.is_none(){return None}d.notes.push((k.chat,Row{note:note.into(),label}));}
  let drafts=v["drafts"].as_array()?;if drafts.len()>256{return None}for row in drafts{if row.as_array()?.len()!=3{return None}let k=ud::key(&json!([row[0],row[1]]))?;let t=row[2].as_str().filter(|s|k.topic>=0&&ud::text(k.chat,s)&&ud::portable_safe(k.chat,account,s))?;if d.drafts.iter().any(|(id,tp,_)|(*id,*tp)==(k.chat,k.topic)){return None}d.drafts.push((k.chat,k.topic,t.into()));}
  let tabs=v["tabs"].as_array()?;if tabs.len()>crate::chat_tabs_data::LIMIT{return None}for row in tabs{let k=ud::key(row)?;if k.topic<0||crate::preview_privacy::service(k.chat)||d.tabs.rows.contains(&k)||!d.tabs.add(k){return None}}
  Some(d)
 }
 fn summary(&self)->String{format!("Проверенный формат: заметок {}, plain-text черновиков {}, вкладок {}.\n\nНи сеансов авторизации, ни кодов, ни сообщений, ни вложений. Импорт только после входа в исходный Telegram-аккаунт, без замены локальных данных.",self.notes.len(),self.drafts.len(),self.tabs.rows.len())}
}
impl App{
 unsafe fn backup_password(&self,title:&str)->Option<Password>{let old=self.busy.replace(true);let p=modal::prompt(self.hwnd,title,"Пароль резервной копии (не Telegram): минимум 12 символов, максимум 256. Пароль не сохраняется.",true,256);self.busy.set(old||self.locked.get());let p=Password(p?);if self.locked.get()||self.banner.session_locked.get()||p.0.encode_utf16().count()<12{self.alert("Пароль должен содержать не менее 12 символов.");return None}Some(p)}
 pub unsafe fn portable_backup_menu(&self){if self.locked.get()||self.banner.session_locked.get(){return}match self.unique_choice(&[(1,"Экспортировать выбранные локальные данные".into()),(2,"Открыть файл: офлайн-предпросмотр и импорт".into())]){1=>if let Err(e)=self.backup_export(){self.alert(&e)},2=>if let Err(e)=self.backup_import(){self.alert(&e)},_=>{}}}
 unsafe fn backup_export(&self)->Result<(),String>{
  let s=self.unique_scope().ok_or("Сначала войди в личный аккаунт.")?;let mut select=[true,true,true];
  loop{let rows=vec![(10,format!("{} Локальные заметки и метки",if select[0]{"✓"}else{"□"})),(11,format!("{} Обычные текстовые черновики",if select[1]{"✓"}else{"□"})),(12,format!("{} Вкладки чатов и форумов",if select[2]{"✓"}else{"□"})),(1,"Создать зашифрованный файл…".into())];let n=self.unique_choice(&rows);if !self.unique_same(&s)||n==0{return Ok(())}if (10..13).contains(&n){select[n-10]=!select[n-10];continue}if n==1&&select.iter().any(|v|*v){break}}
  let mut d=Data::default();d.account=s.1;if select[0]{d.notes=self.portable_notes();}
  if select[1]{d.drafts=self.resume.borrow().portable_draft_rows().into_iter().filter(|(id,topic,text)|self.unique_key_valid(Key{chat:*id,topic:*topic})&&ud::portable_safe(*id,s.1,text)).collect();
   if let Some(k)=self.unique_key_now(){d.drafts.retain(|(id,tp,_)|(*id,*tp)!=(k.chat,k.topic));let ui=self.ui.borrow();let text=get_text(self.editor);if d.drafts.len()<256&&k.topic>=0&&self.unique_key_valid(k)&&ui.edit.is_none()&&ui.reply.is_none()&&ui.forward.is_empty()&&ui.uploads.is_empty()&&ui.recording.is_none()&&self.resume.borrow().missing_count()==0&&ud::text(k.chat,&text)&&ud::portable_safe(k.chat,s.1,&text)&&ud::portable_plain_format(&ui.format,&text){d.drafts.push((k.chat,k.topic,text))}}}
  if select[2]{d.tabs.rows=self.resume.borrow().tabs.rows.iter().copied().filter(|k|k.topic>=0&&!crate::preview_privacy::service(k.chat)&&self.unique_key_valid(*k)).collect();}
  let mut packet=d.packet();if Data::load(&packet).is_none(){config::clear_value(&mut packet);return Err("Проверка безопасной схемы не пройдена.".into())}let encoded=serde_json::to_vec(&packet).map_err(|_|"Не удалось сформировать копию.")?;config::clear_value(&mut packet);let plain=Secret(encoded);
  if !self.approve("Резервная копия",&format!("{}\nФорматированный текст, ссылки на комментарии, вложения и недоступные чаты исключаются. Храни пароль отдельно.",d.summary()),"Продолжить")||!self.unique_same(&s){return Ok(())}
  let Some(p)=self.backup_password("Пароль копии")else{return Ok(())};let Some(confirm)=self.backup_password("Повтори пароль")else{return Ok(())};if p.0!=confirm.0{return Err("Пароли не совпадают.".into())}drop(confirm);
  let old=self.busy.replace(true);let target=pick_backup(self.hwnd,true);self.busy.set(old||self.locked.get());let Some(target)=target?else{return Ok(())};if !self.unique_same(&s){return Ok(())}
  // Recheck every route after modal UI, not just the original account.
  if d.notes.iter().any(|(id,_)|!self.unique_key_valid(Key{chat:*id,topic:0}))||d.drafts.iter().any(|(id,tp,_)|!self.unique_key_valid(Key{chat:*id,topic:*tp}))||d.tabs.rows.iter().any(|k|!self.unique_key_valid(*k)){return Err("Доступ к одному из чатов изменился; экспорт отменён.".into())}
  let encrypted=seal(&p.0,&plain.0)?;drop(p);drop(plain);write(Path::new(&target),&encrypted)?;self.alert("Зашифрованная локальная копия сохранена. Авторизация Telegram в неё не включалась.");Ok(())
 }
 unsafe fn backup_import(&self)->Result<(),String>{
  let old=self.busy.replace(true);let path=pick_backup(self.hwnd,false);self.busy.set(old||self.locked.get());let Some(path)=path?else{return Ok(())};if self.locked.get()||self.banner.session_locked.get(){return Ok(())}
  let data=read(Path::new(&path))?;let Some(p)=self.backup_password("Пароль файла")else{return Ok(())};let plain=open(&p.0,&data)?;drop(p);let mut v:Value=serde_json::from_slice(&plain.0).map_err(|_|ERROR)?;drop(plain);let parsed=Data::load(&v);config::clear_value(&mut v);let d=parsed.ok_or(ERROR)?;if self.locked.get()||self.banner.session_locked.get(){return Ok(())}
  let Some(s)=self.unique_scope().filter(|s|s.1==d.account)else{self.alert(&format!("{}\n\nЭто только офлайн-предпросмотр. Для импорта войди в исходный аккаунт и снова открой файл.",d.summary()));return Ok(())};
  let mut select=[true,true,true];loop{let n=self.unique_choice(&[(10,format!("{} Заметки: {}",if select[0]{"✓"}else{"□"},d.notes.len())),(11,format!("{} Черновики: {}",if select[1]{"✓"}else{"□"},d.drafts.len())),(12,format!("{} Вкладки: {}",if select[2]{"✓"}else{"□"},d.tabs.rows.len())),(1,"Добавить без замены…".into())]);if n==0||!self.unique_same(&s){return Ok(())}if (10..13).contains(&n){select[n-10]=!select[n-10];continue}if n==1&&select.iter().any(|v|*v){break}}
  if !self.approve("Импорт локальной копии",&format!("{}\n\nПропускаются недоступные чаты, существующие записи, действующий черновик и превышение лимитов. Telegram не открывает чаты автоматически.",d.summary()),"Добавить")||!self.unique_same(&s){return Ok(())}
  let mut added=vec![];let mut failures=vec![];let active=self.unique_key_now();let old_tabs=self.resume.borrow().tabs.clone();let mut tabs=old_tabs.clone();
  if select[1]{for (chat,topic,text)in &d.drafts{let k=Key{chat:*chat,topic:*topic};if Some(k)==active||!self.unique_key_valid(k){continue}if self.resume.borrow_mut().portable_insert_draft(*chat,*topic,text){added.push((*chat,*topic));}}}
  if select[2]{for k in &d.tabs.rows{if self.unique_key_valid(*k){tabs.add(*k);}}}
  let tab_count=tabs.rows.len().saturating_sub(old_tabs.rows.len());self.resume.borrow_mut().tabs=tabs;
  let (draft_count,tab_count)=if !added.is_empty()||tab_count>0{match self.checkpoint(){Ok(())=>(added.len(),tab_count),Err(e)=>{self.resume.borrow_mut().portable_rollback_drafts(&added);self.resume.borrow_mut().tabs=old_tabs;failures.push(e);(0,0)}}}else{(0,0)};
  let notes=if select[0]&&self.unique_same(&s){match self.portable_merge_notes(&s.0,s.1,&d.notes){Ok(n)=>n,Err(e)=>{failures.push(e);0}}}else{0};
  self.redraw();self.alert(&format!("Добавлено: заметок {notes}/{}, черновиков {draft_count}/{}, вкладок {tab_count}/{}.\n{}",if select[0]{d.notes.len()}else{0},if select[1]{d.drafts.len()}else{0},if select[2]{d.tabs.rows.len()}else{0},failures.join("\n")));Ok(())
 }
}
#[cfg(test)]mod tests{use super::*;#[test]fn cipher_tamper_and_wrong_password(){let p="synthetic test password";let data=b"synthetic backup";let encrypted=seal(p,data).unwrap();assert_eq!(open(p,&encrypted).unwrap().0,data);assert!(open("another password",&encrypted).is_err());let mut bad=encrypted.clone();bad[24]^=1;assert!(open(p,&bad).is_err());let mut bad=encrypted;bad[HEAD]^=1;assert!(open(p,&bad).is_err());}#[test]fn strict_schema_denies_auth_and_ephemeral(){let v=json!({"version":1,"account":9,"notes":[],"drafts":[[2,1,"draft text"]],"tabs":[[2,1]]});assert!(Data::load(&v).is_some());let mut bad=v.clone();bad["session"]=json!("secret");assert!(Data::load(&bad).is_none());let mut bad=v.clone();bad["drafts"][0][2]=json!("Login code 123456");assert!(Data::load(&bad).is_none());let mut bad=v;bad["tabs"][0][1]=json!(-2);assert!(Data::load(&bad).is_none());}}

#[cfg(test)]#[test]fn encrypted_file_publish_refuses_replacement(){
 let dir=std::env::temp_dir().join(format!("Hadal-backup-fixture-{}",profiles::mcp_nonce().unwrap()));std::fs::create_dir(&dir).unwrap();
 let path=dir.join("fixture.hdbak");let bytes=seal("test passphrase 2026",b"fixture only").unwrap();write(&path,&bytes).unwrap();assert_eq!(read(&path).unwrap(),bytes);assert!(write(&path,b"substitution").is_err());assert_eq!(open("test passphrase 2026",&read(&path).unwrap()).unwrap().0,b"fixture only");std::fs::remove_file(path).unwrap();std::fs::remove_dir(dir).unwrap();
}
