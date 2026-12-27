//! Optional device-local UI lock. Credentials stay in Windows Credential
//! Manager; the PIN itself is never persisted. This is not a boundary against
//! the OS account owner or an administrator who can already access the device.
use super::*;
use std::time::{Duration,Instant};
use windows_sys::Win32::{
    Security::{Credentials::*,Cryptography::*},
    System::{RemoteDesktop::{WTSRegisterSessionNotification,WTSUnRegisterSessionNotification,NOTIFY_FOR_THIS_SESSION},Threading::GetCurrentThreadId},
};
const BACKOFF:*const u16=w!("Hadal/LocalLock/backoff/v1");
const TARGET:*const u16=w!("Hadal/LocalLock/v1");
const ITERATIONS:u64=240_000;
pub const SESSION_CHANGE:u32=0x02b1;
pub const SESSION_LOCK:usize=7;
fn wipe(b:&mut [u8]){for x in b{unsafe{std::ptr::write_volatile(x,0)}}}
fn valid(pin:&str)->bool{(6..=12).contains(&pin.len())&&pin.bytes().all(|c|c.is_ascii_digit())}

#[derive(Default)]
pub struct State {
    configured:Cell<bool>,
    registered:Cell<bool>,
    failures:Cell<u8>,
    until:Cell<Option<Instant>>,
}
impl State {
    pub fn enabled(&self)->bool{self.configured.get()}
    pub fn auto(&self)->bool{self.registered.get()}
}
struct Record([u8;49]);
impl Drop for Record{fn drop(&mut self){wipe(&mut self.0)}}
fn read()->Result<Option<Record>,String>{
    let mut raw=std::ptr::null_mut();
    unsafe{
        if CredReadW(TARGET,CRED_TYPE_GENERIC,0,&mut raw)==0{
            if GetLastError()==ERROR_NOT_FOUND{return Ok(None)}
            return Err("Не удалось прочитать локальную блокировку.".into())
        }
        let item=&*raw;
        let result=if item.CredentialBlobSize==49&&!item.CredentialBlob.is_null(){
            let mut r=Record([0;49]);
            r.0.copy_from_slice(std::slice::from_raw_parts(item.CredentialBlob,49));
            wipe(std::slice::from_raw_parts_mut(item.CredentialBlob,49));
            if r.0[0]==1{Ok(Some(r))}else{Err("Неизвестный формат локальной блокировки.".into())}
        }else{Err("Запись локальной блокировки повреждена.".into())};
        CredFree(raw.cast());
        result
    }
}
fn read_attempt_at(target:*const u16)->Result<crate::resume_data::PinAttempt,String>{
 let mut raw=std::ptr::null_mut();unsafe{if CredReadW(target,CRED_TYPE_GENERIC,0,&mut raw)==0{if GetLastError()==ERROR_NOT_FOUND{return Ok(Default::default())}return Err("Не удалось прочитать ограничитель PIN.".into())}let item=&*raw;let result=if item.CredentialBlobSize==18&&!item.CredentialBlob.is_null(){let b=std::slice::from_raw_parts(item.CredentialBlob,18);let v=crate::resume_data::PinAttempt{failures:b[1],at:i64::from_le_bytes(b[2..10].try_into().unwrap()),until:i64::from_le_bytes(b[10..18].try_into().unwrap())};if b[0]==1&&v.at>=0&&v.until>=v.at&&v.until-v.at<=30{Ok(v)}else{Err("Запись ограничителя PIN повреждена.".into())}}else{Err("Запись ограничителя PIN повреждена.".into())};CredFree(raw.cast());result}
}
fn save_attempt(v:crate::resume_data::PinAttempt)->Result<(),String>{save_attempt_at(BACKOFF,v)}
fn save_attempt_at(target:*const u16,v:crate::resume_data::PinAttempt)->Result<(),String>{
 let mut b=[0u8;18];b[0]=1;b[1]=v.failures;b[2..10].copy_from_slice(&v.at.to_le_bytes());b[10..18].copy_from_slice(&v.until.to_le_bytes());
 let cred=CREDENTIALW{Type:CRED_TYPE_GENERIC,TargetName:target.cast_mut(),UserName:w!("Hadal").cast_mut(),CredentialBlobSize:18,CredentialBlob:b.as_mut_ptr(),Persist:CRED_PERSIST_LOCAL_MACHINE,..unsafe{std::mem::zeroed()}};
 if unsafe{CredWriteW(&cred,0)}==0{Err("Не удалось сохранить ограничитель PIN.".into())}else{Ok(())}
}
fn normalized_attempt_at(target:*const u16,now:i64)->Result<crate::resume_data::PinAttempt,String>{
 let mut attempt=read_attempt_at(target)?;
 if now<attempt.at{let delay=attempt.delay();attempt.at=now;attempt.until=now.saturating_add(delay);save_attempt_at(target,attempt)?;}
 Ok(attempt)
}
fn charge_pin_at(target:*const u16,now:i64,pin:&str,record:&Record)->Result<(bool,crate::resume_data::PinAttempt),String>{
 let prior=normalized_attempt_at(target,now)?;
 if prior.wait(now)>0{return Err("Слишком много попыток. Подождите немного.".into())}
 let next=prior.charged(now);
 // Persist the attempt before doing any password verification.
 save_attempt_at(target,next)?;
 let result=verify(pin,record)?;
 if result{save_attempt_at(target,Default::default())?;}
 Ok((result,next))
}
fn derived(pin:&str,salt:&[u8])->Result<[u8;32],String>{
    let mut algorithm=std::ptr::null_mut();
    let mut out=[0u8;32];
    unsafe{
        if BCryptOpenAlgorithmProvider(&mut algorithm,BCRYPT_SHA256_ALGORITHM,null(),BCRYPT_ALG_HANDLE_HMAC_FLAG)<0 {
            return Err("Криптография Windows недоступна.".into())
        }
        let status=BCryptDeriveKeyPBKDF2(algorithm,pin.as_ptr(),pin.len() as u32,salt.as_ptr(),salt.len() as u32,ITERATIONS,out.as_mut_ptr(),32,0);
        BCryptCloseAlgorithmProvider(algorithm,0);
        if status<0{wipe(&mut out);return Err("Не удалось проверить PIN.".into())}
    }
    Ok(out)
}
fn verify(pin:&str,r:&Record)->Result<bool,String>{
    if !valid(pin){return Ok(false)}
    let mut got=derived(pin,&r.0[1..17])?;
    let diff=got.iter().zip(&r.0[17..]).fold(0u8,|a,(b,c)|a|(*b^*c));
    wipe(&mut got);
    Ok(diff==0)
}
fn save(pin:&str)->Result<(),String>{
    if !valid(pin){return Err("PIN должен содержать 6–12 цифр.".into())}
    let mut r=Record([0;49]);r.0[0]=1;
    unsafe{
        if BCryptGenRandom(null_mut(),r.0[1..17].as_mut_ptr(),16,BCRYPT_USE_SYSTEM_PREFERRED_RNG)<0 {
            return Err("Не удалось получить случайную соль.".into())
        }
    }
    let mut hash=derived(pin,&r.0[1..17])?;
    r.0[17..].copy_from_slice(&hash);wipe(&mut hash);
    let credential=CREDENTIALW{Type:CRED_TYPE_GENERIC,TargetName:TARGET.cast_mut(),UserName:w!("Hadal").cast_mut(),
        CredentialBlobSize:49,CredentialBlob:r.0.as_mut_ptr(),Persist:CRED_PERSIST_LOCAL_MACHINE,..unsafe{std::mem::zeroed()}};
    if unsafe{CredWriteW(&credential,0)}==0{return Err("Не удалось сохранить PIN в Windows.".into())}
    Ok(())
}
fn remove()->Result<(),String>{
    if unsafe{CredDeleteW(TARGET,CRED_TYPE_GENERIC,0)}==0 {
        return Err("Не удалось отключить блокировку.".into())
    }
    Ok(())
}
impl App {
    pub unsafe fn privacy_start(&self)->bool{
        self.privacy.registered.set(WTSRegisterSessionNotification(self.hwnd,NOTIFY_FOR_THIS_SESSION)!=0);
        self.privacy.configured.set(!matches!(read(),Ok(None)));
        if self.privacy.enabled(){self.lock_app();return true}
        false
    }
    pub unsafe fn privacy_stop(&self){
        if self.privacy.auto(){WTSUnRegisterSessionNotification(self.hwnd);}
    }
    unsafe fn ask_pin(&self,title:&str,hint:&str)->Option<String>{
        modal::prompt(self.hwnd,title,hint,true,12)
    }
    fn pin_wait(&self)->Result<(),String>{
        let now=crate::date_ui::now();let attempt=normalized_attempt_at(BACKOFF,now)?;
        let wait=attempt.wait(now);if wait>0||self.privacy.until.get().is_some_and(|t|t>Instant::now()){if wait>0{self.privacy.until.set(Some(Instant::now()+Duration::from_secs(wait as u64)));}return Err("Слишком много попыток. Подожди немного.".into())}
        Ok(())
    }
    fn charged_verify(&self,pin:&str,record:&Record)->Result<bool,String>{
        self.pin_wait()?;let (result,next)=charge_pin_at(BACKOFF,crate::date_ui::now(),pin,record)?;
        if result{self.privacy.until.set(None);self.privacy.failures.set(0);}else{self.privacy.until.set(Some(Instant::now()+Duration::from_secs(next.delay() as u64)));}
        Ok(result)
    }
    pub unsafe fn lock_configure(&self){
        if self.locked.get(){return}
        let old=self.busy.replace(true);
        let result=(||->Result<(),String>{
            let current=read()?;
            if let Some(record)=current.as_ref(){
                self.pin_wait()?;
                let Some(mut pin)=self.ask_pin("Локальная блокировка","Введи действующий PIN.")else{return Ok(())};
                let verified=self.charged_verify(&pin,record);config::wipe(&mut pin);
                if !verified?{return Err("Неверный PIN.".into())}
                if modal::confirm(self.hwnd,"Отключить блокировку?","При новом запуске и блокировке Windows Hadal больше не будет запрашивать PIN.","Отключить"){
                    remove()?;self.privacy.configured.set(false);save_attempt(Default::default())?;return Ok(())
                }
                // Cancel on disable confirmation means no change. Change PIN
                // separately by disabling and re-enabling, both explicit.
                return Ok(())
            }
            let Some(mut pin)=self.ask_pin("Установить PIN","Введи 6–12 цифр. Код хранится в виде солёного хэша, а не открытым текстом.")else{return Ok(())};
            if !valid(&pin){config::wipe(&mut pin);return Err("PIN должен содержать 6–12 цифр.".into())}
            let Some(mut confirmation)=self.ask_pin("Подтверди PIN","Введи тот же PIN ещё раз.")else{config::wipe(&mut pin);return Ok(())};
            let result=if pin==confirmation{save(&pin)}else{Err("PIN не совпадают.".into())};
            config::wipe(&mut pin);config::wipe(&mut confirmation);
            result?;self.privacy.configured.set(true);save_attempt(Default::default())?;
            Ok(())
        })();
        self.busy.set(old||self.locked.get());
        if let Err(e)=result{self.alert(&e)}
        self.redraw();
    }
    pub unsafe fn lock_app(&self){
        if !self.privacy.enabled()||self.locked.replace(true){return}
        crate::startup_timing::lock();
        self.record_devices_reset();
        crate::ui_bench::live_clear();
        self.attachment_cancel();
        self.reading_reset();
        if let Ok(mut mcp)=self.mcp_scope.try_borrow_mut(){mcp.help=None;mcp.work_link=None;}
        self.resume.borrow_mut().tab_pending=None;
        self.resume.borrow_mut().scheduled.hide();
        self.local_extras.borrow_mut().clear();
        // Pause interaction and retain the current editor/scroll position. Modal
        // windows are closed before the first unlock attempt.
        self.busy.set(true);
        self.nav_clear_read_cache();self.history_scroll_release();
        self.miniapp_stop();
        self.call_stop();self.story_reset();self.reader_media_reset();self.poll_voters_reset();self.checklist_reset();self.article_map_reset();
        self.live_location_stop();
        self.autoload_enforce();
        self.transfer_cancel_exports();self.file_tip_hide();self.settings_tip_hide();
        self.secret_lock_close();
        unsafe extern "system" fn close_owned(hwnd:HWND,owner:LPARAM)->BOOL{
            let owner=owner as HWND;
            if hwnd!=owner&&GetAncestor(hwnd,GA_ROOTOWNER)==owner{PostMessageW(hwnd,WM_CLOSE,0,0);}
            1
        }
        EnumThreadWindows(GetCurrentThreadId(),Some(close_owned),self.hwnd as LPARAM);
        ShowWindow(self.editor,SW_HIDE);ShowWindow(self.search,SW_HIDE);
        if self.stickers.try_borrow().is_ok(){self.picker_close();}
        if let Ok(mut r)=self.resume.try_borrow_mut(){r.dev_archive.pause_capture();}
        self.hide_notice();
        self.hide_gallery();
        if self.contact_ui.try_borrow().is_ok(){self.contact_lock_reset();}
        self.audio_stop();
        if let Ok(mut f)=self.files.try_borrow_mut(){f.speech.bind(None);}
        if self.ui.try_borrow().is_ok_and(|ui|ui.recording.is_some()){self.record_cancel();}
        if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();ui.day_token=0;ui.origin_token=0;ui.scheduled_token=0;ui.send_mode=crate::text_data::SendMode::Normal;ui.route=None;ui.batch=None;}
        if self.ui.try_borrow().is_ok()&&self.resume.try_borrow().is_ok()&&self.model.try_borrow().is_ok(){let _=self.checkpoint_later();}
        self.sync_notices();
        self.sync_motion();
        self.redraw();if !self.saving_ui.get(){UpdateWindow(self.hwnd);}
    }
    pub unsafe fn unlock_app(&self){
        if !self.locked.get(){return}
        if let Err(e)=self.pin_wait(){self.alert(&e);return}
        let Ok(Some(record))=read()else{
            modal::notice(self.hwnd,"Hadal","Не удалось прочитать запись локальной блокировки. Данные не удалены.");return
        };
        let Some(mut pin)=self.ask_pin("Разблокировать Hadal","Введи локальный PIN.")else{return};
        let verified=self.charged_verify(&pin,&record);config::wipe(&mut pin);
        match verified{Ok(true)=>{},Ok(false)=>{modal::notice(self.hwnd,"Hadal","Неверный PIN.");return},Err(e)=>{self.alert(&e);return}}
        self.locked.set(false);self.busy.set(false);
        self.sync_search_visibility();
        if self.profile().is_none(){
            if let Some(id)=profiles::active(){
                if let Ok(list)=profiles::list(){if let Some(p)=list.into_iter().find(|p|p.id==id){self.connect(p);}}
            }
        }
        self.input_visible();self.sync_notices();self.sync_motion();self.sync_draft_later();
        if !self.login.get().is_empty(){PostMessageW(self.hwnd,network::PROMPT,0,0);}
        self.redraw();
    }
    pub unsafe fn lock_hit(&self,x:i32,y:i32)->bool{
        let g=self.geo.get();let bx=(g.w-190)/2;let by=g.h/2+30;
        (bx..bx+190).contains(&x)&&(by..by+42).contains(&y)
    }
}
pub unsafe fn draw(p:&Pen){
    let g=p.g;let t=view::theme();
    p.fill(0,0,g.w+1,g.h+1,t.wall);
    p.text(g.w/2-50,g.h/2-108,100,64,"\u{e72e}",ICON,t.ink,DT_CENTER);
    p.text(0,g.h/2-41,g.w,36,"Hadal заблокирован",TITLE,t.ink,DT_CENTER);
    p.text(0,g.h/2-4,g.w,26,"Переписка и действия скрыты",SUB,t.soft,DT_CENTER);
    p.pill((g.w-190)/2,g.h/2+30,190,42,12,t.accent,t.wall);
    p.text((g.w-190)/2,g.h/2+30,190,42,"Разблокировать",BOLD,t.wall,DT_CENTER);
}
#[cfg(test)]
mod tests{
    #[test]fn pin_validation(){
        assert!(super::valid("012345"));
        for bad in ["","12345","1234567890123","12345a","１２３４５６","12 3456"]{assert!(!super::valid(bad));}
    }
}


#[cfg(test)]
mod credential_gate_tests {
 use super::*;
 const TEST_ENV:&str="HADAL_TEST_PIN_GATE_TARGET";
 fn fixture()->Record{
  let mut r=Record([0;49]);r.0[0]=1;r.0[1..17].copy_from_slice(&[42;16]);
  r.0[17..].copy_from_slice(&derived("012345",&[42;16]).unwrap());r
 }
 fn synthetic_target(name:&str)->Vec<u16>{
  let tail=name.strip_prefix("Hadal/Test/PinGate/").expect("synthetic target only");
  assert!(tail.len()<80&&tail.bytes().all(|c|c.is_ascii_digit()||c==b'-'));
  crate::accounts::wide(name)
 }
 struct Cleanup(Vec<u16>);
 impl Drop for Cleanup{fn drop(&mut self){unsafe{CredDeleteW(self.0.as_ptr(),CRED_TYPE_GENERIC,0);}}}
 #[test]
 fn persistent_pin_gate_reopens_in_child_process(){
  let name=format!("Hadal/Test/PinGate/{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
  let target=Cleanup(synthetic_target(&name));
  let now=crate::date_ui::now();let r=fixture();
  // Same actual CNG verifier and Credential Manager storage as the UI,
  // with only the clock injected to avoid sleeping for each test attempt.
  for i in 0..5{assert!(!charge_pin_at(target.0.as_ptr(),now+i,"654321",&r).unwrap().0);}
  let a=read_attempt_at(target.0.as_ptr()).unwrap();assert_eq!(a.failures,5);assert_eq!(a.wait(a.at),30);
  use std::os::windows::process::CommandExt;
  let mut child=std::process::Command::new(std::env::current_exe().unwrap())
   .args(["--exact","privacy::credential_gate_tests::persistent_pin_gate_child","--nocapture"])
   .env(TEST_ENV,&name).creation_flags(0x08000000).spawn().unwrap();
  let deadline=Instant::now()+Duration::from_secs(30);
  let status=loop{if let Some(s)=child.try_wait().unwrap(){break s}if Instant::now()>=deadline{let _=child.kill();let _=child.wait();panic!("isolated PIN test timed out")}std::thread::sleep(Duration::from_millis(50));};
  assert!(status.success());
  assert_eq!(read_attempt_at(target.0.as_ptr()).unwrap(),crate::resume_data::PinAttempt::default());
 }
 #[test]
 fn persistent_pin_gate_child(){
  let Ok(name)=std::env::var(TEST_ENV)else{return};
  let target=synthetic_target(&name);let p=target.as_ptr();let a=read_attempt_at(p).unwrap();
  assert_eq!(a.failures,5);let r=fixture();
  assert!(charge_pin_at(p,a.at+1,"012345",&r).is_err());
  assert_eq!(read_attempt_at(p).unwrap(),a);
  assert!(charge_pin_at(p,a.until,"012345",&r).unwrap().0);
 }
}
