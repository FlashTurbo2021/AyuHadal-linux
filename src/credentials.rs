//! Official packages carry one app identity. Source builds can provision a local one.
#[path = "app_record.rs"]
mod record;
#[cfg(not(hadal_identity))]
#[path = "app_vault.rs"]
mod vault;
#[cfg(any(test, hadal_identity))]
#[path = "identity_cipher.rs"]
mod cipher;
pub const BUNDLED: bool = cfg!(hadal_identity);
use std::{
    fs::File,
    io::{IsTerminal, Read},
    os::windows::io::{AsRawHandle, BorrowedHandle},
    ptr::null,
};
use windows_sys::{
    core::w,
    Win32::{Foundation::*, Security::Credentials::*, System::Threading::CreateMutexW},
};

use record::{Secret, MAX_LEN, TARGET};

pub struct Credentials {
    pub api_id: i32,
    data: Secret,
    len: usize,
}

impl Credentials {
    pub fn api_hash(&self) -> &str {
        // The private constructor only accepts exactly 32 ASCII hex digits.
        std::str::from_utf8(&self.data.0[self.len - 32..self.len]).expect("invalid credentials")
    }
}

fn validate(bytes: &[u8]) -> Result<i32, u32> {
    if !(34..=MAX_LEN).contains(&bytes.len()) {
        return Err(ERROR_INVALID_DATA);
    }
    let (id, suffix) = bytes.split_at(bytes.len() - 33);
    if id[0] == b'0'
        || !id.iter().all(u8::is_ascii_digit)
        || suffix[0] != b':'
        || !suffix[1..].iter().all(u8::is_ascii_hexdigit)
    {
        return Err(ERROR_INVALID_DATA);
    }
    std::str::from_utf8(id)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or(ERROR_INVALID_DATA)
}

pub fn read() -> Result<Credentials, u32> {
    #[cfg(hadal_identity)]
    let (data, len) = {
        let key = include_bytes!(concat!(env!("OUT_DIR"), "/app.key"));
        let sealed = include_bytes!(concat!(env!("OUT_DIR"), "/app.bin"));
        let (data, len) = cipher::open(key,sealed).ok_or(ERROR_INVALID_DATA)?;
        if !cipher::approved(&data.0[..len]) { return Err(ERROR_INVALID_DATA); }
        (data, len)
    };
    #[cfg(not(hadal_identity))]
    let (data, len) = vault::local()?;
    let api_id = validate(&data.0[..len])?;
    Ok(Credentials { api_id, data, len })
}

pub fn exists() -> bool {
    BUNDLED || read().is_ok()
}

struct ProvisionLock(HANDLE);

impl Drop for ProvisionLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// One ASCII record on redirected stdin, optionally followed by LF or CRLF, then EOF.
/// A preexisting or unreadable record is never replaced by this provisioning path.
pub fn provision_from_stdin() -> Result<(), u32> {
    if BUNDLED { return Err(ERROR_ALREADY_EXISTS); }
    let stdin = std::io::stdin();
    let raw = stdin.as_raw_handle();
    if raw.is_null() || raw == INVALID_HANDLE_VALUE || stdin.is_terminal() {
        return Err(ERROR_READ_FAULT);
    }
    // Read the duplicated pipe directly, avoiding the process-global buffered Stdin.
    let fd = unsafe { BorrowedHandle::borrow_raw(raw) }
        .try_clone_to_owned()
        .map_err(|_| ERROR_READ_FAULT)?;
    let mut input = File::from(fd);
    let mut line = Secret(Box::new([0; MAX_LEN + 3]));
    let mut n = 0;
    loop {
        let count = input.read(&mut line.0[n..]).map_err(|_| ERROR_READ_FAULT)?;
        if count == 0 {
            break;
        }
        n += count;
        if n == line.0.len() {
            return Err(ERROR_INVALID_DATA);
        }
    }
    if line.0[..n].ends_with(b"\r\n") {
        n -= 2;
    } else if line.0[..n].ends_with(b"\n") {
        n -= 1;
    }
    save_record(&mut line,n)
}

/// GUI provisioning uses the same validated fixed-size secret and create-only
/// credential store as stdin provisioning. Contents are never command arguments.
pub fn provision_pair(id:&str, hash:&str)->Result<(),u32>{
    if BUNDLED { return Err(ERROR_ALREADY_EXISTS); }
    let id=id.trim();
    let hash=hash.trim();
    let n=id.len().checked_add(1).and_then(|n|n.checked_add(hash.len())).ok_or(ERROR_INVALID_DATA)?;
    if n>MAX_LEN{return Err(ERROR_INVALID_DATA);}
    let mut line=Secret(Box::new([0;MAX_LEN+3]));
    line.0[..id.len()].copy_from_slice(id.as_bytes());
    line.0[id.len()]=b':';
    line.0[id.len()+1..n].copy_from_slice(hash.as_bytes());
    save_record(&mut line,n)
}
fn save_record(line:&mut Secret,n:usize)->Result<(),u32>{
    validate(&line.0[..n])?;

    // CredWrite has no create-only flag. Only the first live Ferrum provisioner
    // may enter this section. The named object expires with its last handle.
    unsafe {
        SetLastError(0);
        let handle = CreateMutexW(null(), 0, w!("Global\\Ferrum.TelegramApi.v1.Provision"));
        let error = GetLastError();
        if handle.is_null() {
            return Err(error);
        }
        let _guard = ProvisionLock(handle);
        if error == ERROR_ALREADY_EXISTS {
            return Err(ERROR_BUSY);
        }
        match read() {
            Err(ERROR_NOT_FOUND) => {}
            Ok(_) | Err(ERROR_INVALID_DATA) => return Err(ERROR_ALREADY_EXISTS),
            Err(error) => return Err(error),
        }
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: TARGET.cast_mut(),
            UserName: w!("Hadal").cast_mut(),
            CredentialBlobSize: n as u32,
            CredentialBlob: line.0.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..std::mem::zeroed()
        };
        if CredWriteW(&entry, 0) == 0 {
            return Err(GetLastError());
        }
        let check = read()?;
        if check.data.0[..check.len] != line.0[..n] {
            return Err(ERROR_INVALID_DATA);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(hadal_identity)]
    fn publisher_build_uses_one_read_only_application() {
        let a = read().unwrap();
        let b = read().unwrap();
        assert!(a.api_id > 0 && a.api_id == b.api_id && a.api_hash() == b.api_hash());
        assert_eq!(provision_pair("1", &"ab".repeat(16)), Err(ERROR_ALREADY_EXISTS));
    }

    #[test]
    fn validates_synthetic_records_without_access_to_the_windows_store() {
        let suffix = "ab".repeat(16);
        assert_eq!(validate(format!("1:{suffix}").as_bytes()), Ok(1));
        for id in ["", "0", "01", "-1", "+1", " 1", "2147483648"] {
            assert!(validate(format!("{id}:{suffix}").as_bytes()).is_err());
        }
        for bad in [
            "z".repeat(32),
            "a".repeat(31),
            "a".repeat(33),
            format!("{suffix}\n"),
        ] {
            assert!(validate(format!("1:{bad}").as_bytes()).is_err());
        }
    }
}
