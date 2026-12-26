//! Load the bundled WebView2 loader only on explicit launch. Error messages
//! never contain the signed URL, app response, local paths or OS diagnostics.
use super::*;
use std::{
    fs::OpenOptions,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Client,
    Runtime,
    UpdateRuntime,
    Initialize,
}

impl Failure {
    pub(super) fn explanation(self) -> (&'static str, &'static str) {
        match self {
            Self::Client => ("Проверь комплект Hadal",
                "Не удалось загрузить проверенный файл WebView2Loader.dll рядом с Hadal. Распакуй весь комплект Hadal в одну папку и снова открой мини-приложение."),
            Self::Runtime => ("Не найдена среда WebView2",
                "Для мини-приложений нужна Microsoft Edge WebView2 Runtime. Установи её из официального источника Microsoft или восстанови установку, затем перезапусти Hadal."),
            Self::UpdateRuntime => ("Обнови среду WebView2",
                "В этой версии Microsoft Edge WebView2 Runtime недоступны функции защиты мини-приложений. Обнови среду через Microsoft и перезапусти Hadal."),
            Self::Initialize => ("Мини-приложение не запустилось",
                "Не удалось подготовить встроенное окно. Закрой другие мини-приложения и попробуй снова. Если ошибка повторится, перезапусти Hadal."),
        }
    }
}

type Version = unsafe extern "system" fn(PCWSTR, *mut PWSTR) -> windows::core::HRESULT;
type Create = unsafe extern "system" fn(
    PCWSTR,
    PCWSTR,
    *mut std::ffi::c_void,
    *mut std::ffi::c_void,
) -> windows::core::HRESULT;

// Query through the same verified DLL only when environment creation failed.
// In particular a permissions error is not evidence that the runtime is absent.
unsafe fn diagnose(version: Version) -> Failure {
    let mut value = PWSTR::null();
    let hr = version(PCWSTR::null(), &mut value);
    let missing = hr == windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND)
        || (hr.is_ok() && (value.is_null() || *value.0 == 0));
    if !value.is_null() {
        drop(CoTaskMemPWSTR::from(value));
    }
    if missing {
        Failure::Runtime
    } else {
        Failure::Initialize
    }
}

pub(super) struct Loader(HMODULE);
impl Drop for Loader {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

impl Loader {
    unsafe fn open(path: &Path) -> std::result::Result<Self, Failure> {
        // Keep every directory and the verified file locked through LoadLibrary.
        let _locks = crate::tgs_worker::lock_dirs(path.parent().ok_or(Failure::Client)?)
            .ok_or(Failure::Client)?;
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|_| Failure::Client)?;
        let meta = file.metadata().map_err(|_| Failure::Client)?;
        if !meta.is_file()
            || meta.len() != 165968
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(Failure::Client);
        }
        let digest = crate::tgs_worker::hash(&mut file)
            .ok_or(Failure::Client)?
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if digest != include_str!("../native/WebView2Loader.sha256").trim() {
            return Err(Failure::Client);
        }
        let module = LoadLibraryExW(
            accounts::wide(path.to_str().ok_or(Failure::Client)?).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return Err(Failure::Client);
        }
        Ok(Self(module))
    }

    unsafe fn diagnose(&self) -> Failure {
        let Some(symbol) = GetProcAddress(
            self.0,
            b"GetAvailableCoreWebView2BrowserVersionString\0".as_ptr(),
        ) else {
            return Failure::Client;
        };
        diagnose(std::mem::transmute::<_, Version>(symbol))
    }

    pub(super) unsafe fn environment(
        dir: &Path,
    ) -> std::result::Result<(Self, ICoreWebView2Environment), Failure> {
        let user = accounts::wide(dir.to_str().ok_or(Failure::Initialize)?);
        let path = std::env::current_exe()
            .map_err(|_| Failure::Client)?
            .with_file_name("WebView2Loader.dll");
        let loader = Self::open(&path)?;
        let symbol = GetProcAddress(
            loader.0,
            b"CreateCoreWebView2EnvironmentWithOptions\0".as_ptr(),
        )
        .ok_or(Failure::Client)?;
        let create: Create = std::mem::transmute(symbol);
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |h| {
                create(
                    PCWSTR::null(),
                    PCWSTR(user.as_ptr()),
                    null_mut(),
                    h.as_raw(),
                )
                .ok()
                .map_err(webview2_com::Error::from)
            }),
            Box::new(move |e, env| {
                e?;
                let _ = tx.send(env);
                Ok(())
            }),
        )
        .map_err(|_| loader.diagnose())?;
        let env = rx.recv().ok().flatten().ok_or_else(|| loader.diagnose())?;
        Ok((loader, env))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_package_and_unavailable_runtime_offer_distinct_recovery() {
        unsafe extern "system" fn missing(_: PCWSTR, _: *mut PWSTR) -> windows::core::HRESULT {
            windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND)
        }
        unsafe extern "system" fn blocked(_: PCWSTR, _: *mut PWSTR) -> windows::core::HRESULT {
            windows::core::HRESULT::from_win32(ERROR_ACCESS_DENIED)
        }
        unsafe {
            // The nonexistent child directory is deliberate. Neither test loads
            // a real DLL, invokes WebView2 or changes a Windows installation.
            let path = std::env::temp_dir()
                .join(format!("hadal-missing-loader-{}", std::process::id()))
                .join("WebView2Loader.dll");
            assert!(!path.exists());
            assert!(matches!(Loader::open(&path), Err(Failure::Client)));
            assert_eq!(diagnose(missing), Failure::Runtime);
            assert_eq!(diagnose(blocked), Failure::Initialize);
        }
        let (_, client) = Failure::Client.explanation();
        let (_, runtime) = Failure::Runtime.explanation();
        let (_, init) = Failure::Initialize.explanation();
        assert!(client.contains("WebView2Loader.dll") && !client.contains("Runtime"));
        assert!(runtime.contains("WebView2 Runtime") && !runtime.contains(".dll"));
        assert!(!init.contains("WebView2") && init.contains("попробуй снова"));
    }
}
