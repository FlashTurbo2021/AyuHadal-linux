//! A bounded record shared by the publisher, developer and packaged client.
use std::sync::atomic::{compiler_fence, Ordering};
use windows_sys::core::w;

pub const TARGET: *const u16 = w!("Hadal/TelegramApi/v1");
pub const MAX_LEN: usize = 10 + 1 + 32;

pub(super) fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

pub struct Secret(pub Box<[u8; MAX_LEN + 3]>);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0[..]);
    }
}
