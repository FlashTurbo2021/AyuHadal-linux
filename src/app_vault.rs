//! The publisher and developer builds share this Windows vault reader.
//! A packaged client reads its embedded record without opening this vault.
use super::record::{wipe, Secret, MAX_LEN, TARGET};
use windows_sys::{
    core::w,
    Win32::{Foundation::*, Security::Credentials::*},
};

const LEGACY: *const u16 = w!("Ferrum/TelegramApi/v1");

pub fn local() -> Result<(Secret, usize), u32> {
    let mut raw = std::ptr::null_mut();
    let mut data = Secret(Box::new([0; MAX_LEN + 3]));
    unsafe {
        if CredReadW(TARGET, CRED_TYPE_GENERIC, 0, &mut raw) == 0
            && (GetLastError() != ERROR_NOT_FOUND
                || CredReadW(LEGACY, CRED_TYPE_GENERIC, 0, &mut raw) == 0)
        {
            return Err(GetLastError());
        }
        let entry = &*raw;
        let len = entry.CredentialBlobSize as usize;
        let valid = !entry.CredentialBlob.is_null() && (34..=MAX_LEN).contains(&len);
        if !entry.CredentialBlob.is_null() && len != 0 {
            let bytes = std::slice::from_raw_parts_mut(entry.CredentialBlob, len);
            if valid {
                data.0[..len].copy_from_slice(bytes);
            }
            wipe(bytes);
        }
        CredFree(raw.cast());
        if !valid {
            return Err(ERROR_INVALID_DATA);
        }
        Ok((data, len))
    }
}
