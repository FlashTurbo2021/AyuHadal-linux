use super::{Api, Create, Destroy, Execute, Receive, Send};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Security::Cryptography::{
            BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
            BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
        System::LibraryLoader::{
            GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
    },
};

// @prebuilt-tdlib/win32-x64 0.1008072.0, tdlib/td ba53e6aefe05047ca11c476bfad519c5d580e7d5
const SIZE: u64 = 34_597_376;
const DIGEST: [u8; 32] = [
    0x32, 0xa0, 0x8a, 0x95, 0x42, 0x23, 0x15, 0x25, 0x96, 0x54, 0xef, 0x88, 0x57, 0xc2, 0xce, 0xbc,
    0x41, 0x9d, 0x8a, 0xfa, 0x37, 0x95, 0xaf, 0x10, 0x5c, 0x84, 0xdc, 0xf7, 0x78, 0xbf, 0x25, 0x01,
];
const INVALID: &str = "Проверка tdjson.dll не пройдена. Нужна оригинальная DLL из комплекта Hadal.";
const HASH_ERR: &str = "Windows не удалось проверить tdjson.dll.";

struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.0) };
    }
}

fn check_file(file: &mut File) -> Result<(), String> {
    let meta = file.metadata().map_err(|_| INVALID)?;
    if !meta.is_file()
        || meta.len() != SIZE
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(INVALID.into());
    }
    let mut handle = null_mut();
    // Windows 10+ supplies a SHA-256 pseudo-handle. CNG owns the hash state.
    unsafe {
        if BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut handle,
            null_mut(),
            0,
            null(),
            0,
            0,
        ) < 0
        {
            return Err(HASH_ERR.into());
        }
    }
    let state = Hash(handle);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|_| INVALID)?;
        if n == 0 {
            break;
        }
        if unsafe { BCryptHashData(state.0, buf.as_ptr(), n as u32, 0) } < 0 {
            return Err(HASH_ERR.into());
        }
    }
    let mut result = [0u8; 32];
    if unsafe { BCryptFinishHash(state.0, result.as_mut_ptr(), result.len() as u32, 0) } < 0 {
        return Err(HASH_ERR.into());
    }
    if result != DIGEST {
        return Err(INVALID.into());
    }
    Ok(())
}

// Hold the containing directories against rename, and the DLL against both
// write and delete, through the hash check and LoadLibraryExW. Reject links.
fn lock_directories(dir: &Path) -> Result<Vec<File>, String> {
    let mut locks = Vec::new();
    let mut prefix = PathBuf::new();
    for component in dir.components() {
        prefix.push(component);
        if !matches!(component, std::path::Component::Normal(_)) {
            continue;
        }
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(&prefix)
            .map_err(|_| "Не удалось защитить путь к tdjson.dll на время загрузки.")?;
        let meta = handle.metadata().map_err(|_| INVALID)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(INVALID.into());
        }
        locks.push(handle);
    }
    Ok(locks)
}

pub(super) fn load(path: &Path) -> Result<Api, String> {
    let parent = path.parent().ok_or(INVALID)?;
    let dirs = lock_directories(parent)?;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| "Не удалось открыть tdjson.dll рядом с Hadal.exe.")?;
    check_file(&mut file)?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: pinned binary and declarations from td/telegram/td_json_client.h.
    // Keep the module reference for the process lifetime, including shutdown.
    unsafe {
        if !GetModuleHandleW(w!("tdjson.dll")).is_null() {
            return Err(INVALID.into());
        }
        let module = LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            let e=std::io::Error::last_os_error();if e.raw_os_error()==Some(126){return Err(format!("Не найдена зависимость TDLib ({e}). Запусти HadalInstaller для проверки и установки Microsoft VC++ x64."))}return Err(format!("Ошибка загрузки tdjson.dll ({e})"));
        }
        drop(file);
        drop(dirs);
        macro_rules! function {
            ($name:literal,$ty:ty) => {{
                let raw = GetProcAddress(module, concat!($name, "\0").as_ptr()).ok_or(INVALID)?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(raw)
            }};
        }
        let api = Api {
            create: function!("td_json_client_create", Create),
            send: function!("td_json_client_send", Send),
            receive: function!("td_json_client_receive", Receive),
            destroy: function!("td_json_client_destroy", Destroy),
        };
        let execute = function!("td_json_client_execute", Execute);
        super::disable_logging(execute)?;
        Ok(api)
    }
}

