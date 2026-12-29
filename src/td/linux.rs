use super::{Api, Create, Destroy, Execute, Receive, Send};
use std::{
    ffi::{c_char, c_int, c_void, CStr, CString},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr::NonNull,
};

const RTLD_NOW: c_int = 2;

#[link(name = "dl")]
extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
}

struct Module(NonNull<c_void>);

impl Drop for Module {
    fn drop(&mut self) {
        unsafe { dlclose(self.0.as_ptr()) };
    }
}

fn loader_error() -> String {
    let error = unsafe { dlerror() };
    if error.is_null() {
        return "Неизвестная ошибка динамического загрузчика".into();
    }
    unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned()
}

pub(super) fn load(path: &Path) -> Result<Api, String> {
    if !path.is_absolute() {
        return Err("Для TDLib нужен абсолютный путь к libtdjson.so.".into());
    }
    let file = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| "Недопустимый путь к libtdjson.so.")?;
    // The client uses a library explicitly selected by the caller.
    let module = Module(NonNull::new(unsafe { dlopen(file.as_ptr(), RTLD_NOW) })
        .ok_or_else(|| format!("Не удалось открыть {}: {}", path.display(), loader_error()))?);
    macro_rules! function {
        ($name:literal, $ty:ty) => {{
            let raw = unsafe { dlsym(module.0.as_ptr(), $name.as_ptr()) };
            if raw.is_null() {
                return Err(format!("В TDLib отсутствует {}: {}", $name.to_string_lossy(), loader_error()));
            }
            // The symbol's C signature comes from td_json_client.h.
            unsafe { std::mem::transmute::<*mut c_void, $ty>(raw) }
        }};
    }
    let api = Api {
        create: function!(c"td_json_client_create", Create),
        send: function!(c"td_json_client_send", Send),
        receive: function!(c"td_json_client_receive", Receive),
        destroy: function!(c"td_json_client_destroy", Destroy),
    };
    let execute = function!(c"td_json_client_execute", Execute);
    unsafe { super::disable_logging(execute)? };
    // Api is cached for the process lifetime, so its function pointers stay valid.
    std::mem::forget(module);
    Ok(api)
}
