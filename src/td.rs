//! Pinned TDLib 1.8.72 C JSON API. Each client lives on exactly one worker.
//! The caller should send close and drain authorizationStateClosed before drop.
use serde_json::Value;
use std::{
    ffi::{c_char, c_void, CStr},
    path::Path,
    ptr::{null_mut, NonNull},
    sync::{Mutex, OnceLock},
};

#[cfg(windows)]
#[path = "td/windows.rs"]
mod windows;
#[cfg(windows)]
use self::windows::load;
#[cfg(target_os = "linux")]
#[path = "td/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
use self::linux::load;

const INVALID: &str = "Не удалось инициализировать TDLib.";

unsafe fn disable_logging(execute: Execute) -> Result<(), String> {
    for cmd in [
        c"{\"@type\":\"setLogStream\",\"log_stream\":{\"@type\":\"logStreamEmpty\"}}",
        c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}",
    ] {
        let reply = execute(null_mut(), cmd.as_ptr());
        if reply.is_null()
            || !serde_json::from_slice::<Value>(CStr::from_ptr(reply).to_bytes())
                .is_ok_and(|v| v["@type"] == "ok")
        {
            return Err("Не удалось отключить запись журналов TDLib.".into());
        }
    }
    Ok(())
}

type Create = unsafe extern "C" fn() -> *mut c_void;
type Send = unsafe extern "C" fn(*mut c_void, *const c_char);
type Receive = unsafe extern "C" fn(*mut c_void, f64) -> *const c_char;
type Execute = unsafe extern "C" fn(*mut c_void, *const c_char) -> *const c_char;
type Destroy = unsafe extern "C" fn(*mut c_void);

struct Api {
    create: Create,
    send: Send,
    receive: Receive,
    destroy: Destroy,
}

static API: OnceLock<Api> = OnceLock::new();
static LOAD: Mutex<()> = Mutex::new(());

// NonNull deliberately keeps Client !Send and !Sync.
pub struct Client {
    raw: NonNull<c_void>,
    api: &'static Api,
}

#[cfg(windows)]
pub fn probe(path: &Path) -> Result<(), String> {
    api(&windows_path(path)?).map(|_| ())
}
pub fn open(path: &Path) -> Result<Client, String> {
    #[cfg(windows)]
    let path = &windows_path(path)?;
    let api = api(path)?;
    let raw = NonNull::new(unsafe { (api.create)() }).ok_or("TDLib не создала клиент.")?;
    Ok(Client { raw, api })
}

#[cfg(windows)]
fn windows_path(path: &Path) -> Result<std::path::PathBuf, String> {
    let expected = std::env::current_exe()
        .map_err(|_| INVALID)?
        .with_file_name("tdjson.dll");
    if !path.is_absolute() || path != expected {
        return Err(INVALID.into());
    }
    Ok(expected)
}

fn api(path: &Path) -> Result<&'static Api, String> {
    let _guard = LOAD.lock().map_err(|_| INVALID)?;
    if API.get().is_none() {
        API.set(load(path)?).map_err(|_| INVALID)?;
    }
    API.get().ok_or_else(|| INVALID.into())
}

impl Client {
    pub fn open(path: &Path) -> Result<Self, String> {
        open(path)
    }

    pub fn send(&self, query: &Value) {
        // JSON string contents escape NUL. The C API parses the input immediately.
        let Ok(mut bytes) = serde_json::to_vec(query) else {
            return;
        };
        bytes.push(0);
        unsafe { (self.api.send)(self.raw.as_ptr(), bytes.as_ptr().cast()) };
        for b in &mut bytes {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }

    pub fn receive(&self, timeout: f64) -> Option<Value> {
        let timeout = if timeout.is_finite() {
            timeout.max(0.0)
        } else {
            0.0
        };
        // A subsequent receive/execute on this thread invalidates the C string.
        // Parse into an owned value before returning.
        unsafe {
            let p = (self.api.receive)(self.raw.as_ptr(), timeout);
            if p.is_null() {
                return None;
            }
            serde_json::from_slice(CStr::from_ptr(p).to_bytes()).ok()
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.raw.as_ptr()) };
    }
}
