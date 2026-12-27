//! Windows MFPlay, loaded only when opening a local video. The viewer owns
//! both the output window and the COM apartment for the player's lifetime.
use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut, sync::OnceLock};
use windows_sys::{
    core::{w, GUID},
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};

type Object = *mut *const Vtable;
type Create =
    unsafe extern "system" fn(*const u16, i32, u32, *mut c_void, HWND, *mut Object) -> i32;
type Action = unsafe extern "system" fn(Object) -> i32;
type ReadTime = unsafe extern "system" fn(Object, *const GUID, *mut Timestamp) -> i32;

// MFP_POSITIONTYPE_100NS is GUID_NULL. Only the integer arm of PROPVARIANT
// is used for positions. Its union occupies 16 bytes on Win64.
const HNS: GUID = GUID::from_u128(0);
const SECOND: f64 = 10_000_000.0;
#[repr(C)]
#[derive(Default)]
struct Timestamp {
    vt: u16,
    reserved: [u16; 3],
    ticks: i64,
    padding: i64,
}

// IMFPMediaPlayer in mfplay.h, including the three IUnknown slots.
#[repr(C)]
struct Vtable {
    _unknown: [usize; 2],
    release: unsafe extern "system" fn(Object) -> u32,
    play: Action,
    pause: Action,
    _stop_step: [usize; 2],
    set_position: unsafe extern "system" fn(Object, *const GUID, *const Timestamp) -> i32,
    position: ReadTime,
    duration: ReadTime,
    _rates: [usize; 3],
    state: unsafe extern "system" fn(Object, *mut i32) -> i32,
    _items: [usize; 5],
    get_volume: unsafe extern "system" fn(Object, *mut f32) -> i32,
    set_volume: unsafe extern "system" fn(Object, f32) -> i32,
    _balance_and_get_mute: [usize; 3],
    set_mute: unsafe extern "system" fn(Object, i32) -> i32,
    _video: [usize; 7],
    update: Action,
    _border_effects: [usize; 5],
    shutdown: Action,
}

pub struct Player(Object, crate::tgs::codec::Locked);

impl Player {
    /// # Safety
    /// Initialize COM on this thread and keep the video HWND alive through Drop.
    pub unsafe fn open(hwnd: HWND, path: &Path) -> Result<Self, String> {
        let invalid = "Медиафайл недоступен в кэше.";
        if hwnd.is_null() {
            return Err(invalid.into());
        }
        let locked = crate::tgs::codec::lock_local(path, u64::MAX).ok_or(invalid)?;
        let file: Vec<_> = locked.path.as_os_str().encode_wide().chain([0]).collect();
        // Keep one module reference for the process. Media Foundation may
        // finish background work after the last COM reference is released.
        static FACTORY: OnceLock<Option<Create>> = OnceLock::new();
        let create = FACTORY
            .get_or_init(|| {
                let lib =
                    LoadLibraryExW(w!("mfplay.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                if lib.is_null() {
                    return None;
                }
                let func = GetProcAddress(lib, c"MFPCreateMediaPlayer".as_ptr().cast())?;
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    Create,
                >(func))
            })
            .ok_or("В Windows недоступен компонент Media Foundation.")?;
        let mut obj = null_mut();
        let hr = create(file.as_ptr(), 1, 0, null_mut(), hwnd, &mut obj);
        if hr < 0 || obj.is_null() {
            return Err(format!(
                "Windows не удалось открыть медиафайл (0x{hr:08X})."
            ));
        }
        Ok(Self(obj, locked))
    }

    fn vt(&self) -> &Vtable {
        unsafe { &**self.0 }
    }

    pub fn playing(&self) -> bool {
        let mut state = 0;
        unsafe { (self.vt().state)(self.0, &mut state) >= 0 && state == 2 }
    }

    pub fn volume(&self) -> f32 {
        let mut v = 1.0;
        if unsafe { (self.vt().get_volume)(self.0, &mut v) } >= 0 && v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    pub fn set_volume(&self, volume: f32) -> bool {
        volume.is_finite() && unsafe { (self.vt().set_volume)(self.0, volume.clamp(0.0, 1.0)) >= 0 }
    }

    pub fn set_playing(&self, playing: bool) {
        let v = self.vt();
        unsafe {
            (if playing { v.play } else { v.pause })(self.0);
        }
    }

    pub fn toggle(&self) {
        let v = self.vt();
        unsafe {
            if self.playing() {
                (v.pause)(self.0);
            } else {
                let (now, length) = self.time();
                if length > 0.0 && now >= length {
                    self.seek(0.0);
                }
                (v.play)(self.0);
            }
        }
    }

    pub fn seek(&self, seconds: f64) {
        let at = Timestamp {
            vt: 20, // VT_I8
            ticks: (seconds.max(0.0) * SECOND) as i64,
            ..Default::default()
        };
        unsafe {
            (self.vt().set_position)(self.0, &HNS, &at);
        }
    }

    pub fn time(&self) -> (f64, f64) {
        let read = |f: ReadTime| {
            let mut t = Timestamp::default();
            if unsafe { f(self.0, &HNS, &mut t) } >= 0 && matches!(t.vt, 20 | 21) {
                t.ticks.max(0) as f64 / SECOND
            } else {
                0.0
            }
        };
        (read(self.vt().position), read(self.vt().duration))
    }

    pub fn update(&self) {
        unsafe {
            (self.vt().update)(self.0);
        }
    }

    pub fn mute(&self, muted: bool) {
        unsafe {
            (self.vt().set_mute)(self.0, muted.into());
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        unsafe {
            (self.vt().shutdown)(self.0);
            (self.vt().release)(self.0);
        }
    }
}
