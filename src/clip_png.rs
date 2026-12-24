//! Packed CF_DIB / CF_DIBV5 to PNG. Only validated pixel rows reach GDI+.
use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::{w, GUID},
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    },
};

struct Pixels {
    width: i32,
    height: i32,
    bgra: Vec<u8>,
}

fn pixels(data: &[u8]) -> Option<Pixels> {
    let dword = |i: usize| Some(u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?));
    let word = |i: usize| Some(u16::from_le_bytes(data.get(i..i + 2)?.try_into().ok()?));
    let header = dword(0)? as usize;
    if !matches!(header, 40 | 52 | 56 | 108 | 124) || data.len() < header || word(12)? != 1 {
        return None;
    }
    let width = dword(4)? as i32;
    let signed = dword(8)? as i32;
    let height = signed.checked_abs()?;
    if !(1..=32768).contains(&width)
        || !(1..=32768).contains(&height)
        || width.checked_mul(height)? > 32 * 1024 * 1024
    {
        return None;
    }
    let bpp = match word(14)? {
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let mut offset = header;
    let alpha = match dword(16)? {
        0 => false,
        3 | 6 => {
            if dword(40)? != 0xff0000 || dword(44)? != 0xff00 || dword(48)? != 0xff {
                return None;
            }
            let required = dword(16)? == 6;
            if header == 40 {
                offset += if required { 16 } else { 12 };
            }
            let mask = if offset >= 56 { dword(52)? } else { 0 };
            if (mask != 0 && (bpp != 4 || mask != 0xff000000)) || (required && mask == 0) {
                return None;
            }
            mask != 0
        }
        _ => return None,
    };
    offset = offset.checked_add((dword(32)? as usize).checked_mul(4)?)?;
    let stride = (width as usize * bpp + 3) & !3;
    let end = offset.checked_add(stride.checked_mul(height as usize)?)?;
    if header == 124 && dword(116)? != 0 && (dword(112)? as usize) < end {
        return None;
    }
    let rows = data.get(offset..end)?;
    let mut bgra = Vec::new();
    bgra.try_reserve_exact(width as usize * height as usize * 4)
        .ok()?;
    for y in 0..height as usize {
        let row = if signed < 0 {
            y
        } else {
            height as usize - 1 - y
        };
        let start = row * stride;
        for px in rows[start..start + width as usize * bpp].chunks_exact(bpp) {
            bgra.extend_from_slice(&[px[0], px[1], px[2], if alpha { px[3] } else { 255 }]);
        }
    }
    Some(Pixels {
        width,
        height,
        bgra,
    })
}

#[repr(C)]
struct Startup {
    version: u32,
    callback: *mut c_void,
    no_thread: i32,
    internal_only: i32,
}
struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

pub fn save_dib(bytes: &[u8], path: &Path) -> Result<(), String> {
    let pixels =
        pixels(bytes).ok_or("Неподдерживаемое или слишком большое изображение в буфере обмена.")?;
    let mut dest: Vec<u16> = path.as_os_str().encode_wide().collect();
    if dest.contains(&0) || path.exists() {
        return Err("Не удалось создать временный файл PNG.".into());
    }
    dest.push(0);
    const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
    const ARGB: i32 = 0x26200a;
    const ERROR: &str = "Не удалось сохранить изображение из буфера обмена.";
    type Raw = *mut c_void;
    unsafe {
        let handle = LoadLibraryExW(w!("gdiplus.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if handle.is_null() {
            return Err(ERROR.into());
        }
        let lib = Library(handle);
        macro_rules! function {
            ($name:literal,$ty:ty) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(
                    GetProcAddress(lib.0, concat!($name, "\0").as_ptr()).ok_or(ERROR)?,
                )
            };
        }
        let start = function!(
            "GdiplusStartup",
            unsafe extern "system" fn(*mut usize, *const Startup, Raw) -> i32
        );
        let stop = function!("GdiplusShutdown", unsafe extern "system" fn(usize));
        let create = function!(
            "GdipCreateBitmapFromScan0",
            unsafe extern "system" fn(i32, i32, i32, i32, *const u8, *mut Raw) -> i32
        );
        let save = function!(
            "GdipSaveImageToFile",
            unsafe extern "system" fn(Raw, *const u16, *const GUID, *const c_void) -> i32
        );
        let dispose = function!("GdipDisposeImage", unsafe extern "system" fn(Raw) -> i32);
        let config = Startup {
            version: 1,
            callback: null_mut(),
            no_thread: 0,
            internal_only: 1,
        };
        let mut token = 0;
        if start(&mut token, &config, null_mut()) != 0 {
            return Err(ERROR.into());
        }
        let mut image = null_mut();
        let mut ok = false;
        if create(
            pixels.width,
            pixels.height,
            pixels.width * 4,
            ARGB,
            pixels.bgra.as_ptr(),
            &mut image,
        ) == 0
            && !image.is_null()
        {
            ok = save(image, dest.as_ptr(), &PNG, null()) == 0;
            dispose(image);
        }
        stop(token);
        if ok {
            Ok(())
        } else {
            Err(ERROR.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn padded_dib_to_png() {
        let mut dib = vec![0u8; 40];
        dib[..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4] = 1;
        dib[8] = 2;
        dib[12] = 1;
        dib[14] = 24;
        dib.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(pixels(&dib).unwrap().bgra, [4, 5, 6, 255, 1, 2, 3, 255]);
        assert!(pixels(&dib[..47]).is_none());
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        assert_eq!(pixels(&dib).unwrap().bgra, [1, 2, 3, 255, 4, 5, 6, 255]);
        let path = std::env::temp_dir().join(format!(
            "hadal-paste-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_dib(&dib, &path).unwrap();
        let png = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[16..24], &[0, 0, 0, 1, 0, 0, 0, 2]);
    }
    #[test]
    fn v5_masks_and_bounds() {
        let mut dib = vec![0u8; 124];
        dib[0] = 124;
        dib[4] = 1;
        dib[8] = 1;
        dib[12] = 1;
        dib[14] = 32;
        dib[16] = 3;
        dib[42] = 255;
        dib[45] = 255;
        dib[48] = 255;
        dib[55] = 255;
        dib.extend_from_slice(&[9, 8, 7, 6]);
        assert_eq!(pixels(&dib).unwrap().bgra, [9, 8, 7, 6]);
        dib[42] = 0;
        assert!(pixels(&dib).is_none());
        dib[16] = 0;
        assert_eq!(pixels(&dib).unwrap().bgra, [9, 8, 7, 255]);
        dib[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
        assert!(pixels(&dib).is_none());
    }
}
