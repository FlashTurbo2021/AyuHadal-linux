//! Optional device-local UI lock. Credentials stay in Windows Credential
//! Manager; the PIN itself is never persisted. This is not a boundary against
//! the OS account owner or an administrator who can already access the device.
use super::*;
use std::time::{Duration,Instant};
use windows_sys::Win32::{
    Security::{Credentials::*,Cryptography::*},
    System::{RemoteDesktop::{WTSRegisterSessionNotification,WTSUnRegisterSessionNotification,NOTIFY_FOR_THIS_SESSION},Threading::GetCurrentThreadId},
};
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
    pub unsafe fn lock_configure(&self){
        if self.locked.get(){return}
        let old=self.busy.replace(true);
        let result=(||->Result<(),String>{
            let current=read()?;
            if let Some(record)=current.as_ref(){
                let Some(mut pin)=self.ask_pin("Локальная блокировка","Введи действующий PIN.")else{return Ok(())};
                let verified=verify(&pin,record);config::wipe(&mut pin);
                if !verified?{return Err("Неверный PIN.".into())}
                if modal::confirm(self.hwnd,"Отключить блокировку?","При новом запуске и блокировке Windows Hadal больше не будет запрашивать PIN.","Отключить"){
                    remove()?;self.privacy.configured.set(false);return Ok(())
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
            result?;
            self.privacy.configured.set(true);
            Ok(())
        })();
        self.busy.set(old||self.locked.get());
        if let Err(e)=result{self.alert(&e)}
        self.redraw();
    }
    pub unsafe fn lock_app(&self){
        if !self.privacy.enabled()||self.locked.replace(true){return}
        self.reading_reset();
        self.resume.borrow_mut().tab_pending=None;
        self.local_extras.borrow_mut().clear();
        // Pause interaction and retain the current editor/scroll position. Modal
        // windows are closed before the first unlock attempt.
        self.busy.set(true);
        self.nav_clear_read_cache();self.history_scroll_release();
        self.miniapp_stop();
        self.call_stop();self.story_reset();self.reader_media_reset();self.poll_voters_reset();self.checklist_reset();self.article_map_reset();
        self.live_location_stop();
        self.autoload_enforce();
        self.secret_lock_close();
        unsafe extern "system" fn close_owned(hwnd:HWND,owner:LPARAM)->BOOL{
            let owner=owner as HWND;
            if hwnd!=owner&&GetAncestor(hwnd,GA_ROOTOWNER)==owner{PostMessageW(hwnd,WM_CLOSE,0,0);}
            1
        }
        EnumThreadWindows(GetCurrentThreadId(),Some(close_owned),self.hwnd as LPARAM);
        ShowWindow(self.editor,SW_HIDE);ShowWindow(self.search,SW_HIDE);
        if self.stickers.try_borrow().is_ok(){self.picker_close();}
        self.hide_notice();
        self.hide_gallery();
        if self.contact_ui.try_borrow().is_ok(){self.contact_lock_reset();}
        self.audio_stop();
        if self.ui.try_borrow().is_ok_and(|ui|ui.recording.is_some()){self.record_cancel();}
        if let Ok(mut ui)=self.ui.try_borrow_mut(){ui.revealed.clear();ui.media_revealed.clear();ui.day_token=0;ui.origin_token=0;ui.scheduled_token=0;ui.send_mode=crate::text_data::SendMode::Normal;ui.route=None;ui.batch=None;}
        if self.ui.try_borrow().is_ok()&&self.resume.try_borrow().is_ok()&&self.model.try_borrow().is_ok(){let _=self.checkpoint();}
        self.sync_notices();
        self.sync_motion();
        self.redraw();UpdateWindow(self.hwnd);
    }
    pub unsafe fn unlock_app(&self){
        if !self.locked.get(){return}
        if self.privacy.until.get().is_some_and(|t|t>Instant::now()){
            MessageBoxW(self.hwnd,w!("Слишком много попыток. Подожди немного."),w!("Hadal"),MB_OK|MB_ICONINFORMATION);return
        }
        let Ok(Some(record))=read()else{
            MessageBoxW(self.hwnd,w!("Не удалось прочитать запись локальной блокировки. Данные не удалены."),w!("Hadal"),MB_OK|MB_ICONERROR);return
        };
        let Some(mut pin)=self.ask_pin("Разблокировать Hadal","Введи локальный PIN.")else{return};
        let verified=verify(&pin,&record).unwrap_or(false);config::wipe(&mut pin);
        if !verified{
            let n=self.privacy.failures.get().saturating_add(1);self.privacy.failures.set(n);
            self.privacy.until.set(Some(Instant::now()+Duration::from_secs(if n>=5 {30} else {1})));
            MessageBoxW(self.hwnd,w!("Неверный PIN."),w!("Hadal"),MB_OK|MB_ICONWARNING);return
        }
        self.privacy.failures.set(0);self.privacy.until.set(None);
        self.locked.set(false);self.busy.set(false);
        ShowWindow(self.search,if self.panel.open(){SW_HIDE}else{SW_SHOWNA});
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
