//! Authenticated packaging of the Telegram *application* identity.
//! The client has to unlock it offline, so this prevents plaintext in the
//! files, not extraction by someone in control of the running client.
use super::record::{Secret, MAX_LEN};
use std::ptr::null_mut;
use windows_sys::Win32::Security::Cryptography::*;

pub const KEY: usize = 32;
const IV: usize = 12;
const TAG: usize = 16;
const HEAD: usize = IV + TAG;

// Only the approved publisher's record is eligible. A developer running the
// packaging script on another PC cannot inadvertently publish their own pair.
const APPROVED: [u8; 32] = [
    0xbf, 0x39, 0x5b, 0xc4, 0x58, 0xa3, 0xa8, 0x98, 0xb0, 0xd3, 0xb7, 0xb0, 0x81, 0x66, 0x31, 0x93,
    0x6a, 0x35, 0xe7, 0x55, 0x41, 0x81, 0x3f, 0xcc, 0x92, 0xac, 0x43, 0xaa, 0x22, 0x26, 0x5c, 0xb5,
];

pub fn approved(record: &[u8]) -> bool {
    if !(34..=MAX_LEN).contains(&record.len()) {
        return false;
    }
    let mut digest = [0; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            record.as_ptr(),
            record.len() as u32,
            digest.as_mut_ptr(),
            32,
        )
    };
    status >= 0 && digest == APPROVED
}

struct Key(BCRYPT_KEY_HANDLE);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyKey(self.0);
        }
    }
}

fn transform(
    secret: &[u8; KEY],
    head: &mut [u8],
    input: &[u8],
    output: &mut [u8],
    seal: bool,
) -> bool {
    if head.len() != HEAD || !(34..=MAX_LEN).contains(&input.len()) || output.len() != input.len() {
        return false;
    }
    let (iv, tag) = head.split_at_mut(IV);
    let mut raw = null_mut();
    unsafe {
        // Windows 10+ CNG pseudo-handle. Windows owns and frees the key object.
        if BCryptGenerateSymmetricKey(
            BCRYPT_AES_GCM_ALG_HANDLE,
            &mut raw,
            null_mut(),
            0,
            secret.as_ptr(),
            KEY as u32,
            0,
        ) < 0
        {
            return false;
        }
        let key = Key(raw);
        let mut info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: iv.as_mut_ptr(),
            cbNonce: IV as u32,
            pbTag: tag.as_mut_ptr(),
            cbTag: TAG as u32,
            ..std::mem::zeroed()
        };
        let mut written = 0;
        let op = if seal { BCryptEncrypt } else { BCryptDecrypt };
        let status = op(
            key.0,
            input.as_ptr(),
            input.len() as u32,
            (&mut info as *mut BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast(),
            null_mut(),
            0,
            output.as_mut_ptr(),
            output.len() as u32,
            &mut written,
            0,
        );
        status >= 0 && written as usize == input.len()
    }
}

#[allow(dead_code)] // called only in the publisher build script and unit tests
pub fn seal(input: &[u8]) -> Option<(Secret, Vec<u8>)> {
    if !(34..=MAX_LEN).contains(&input.len()) {
        return None;
    }
    let mut buf = vec![0; HEAD + input.len()];
    let (head, output) = buf.split_at_mut(HEAD);
    let mut key = Secret(Box::new([0; MAX_LEN + 3]));
    for dest in [&mut key.0[..KEY], &mut head[..IV]] {
        if unsafe {
            BCryptGenRandom(
                null_mut(),
                dest.as_mut_ptr(),
                dest.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } < 0
        {
            return None;
        }
    }
    transform(key.0[..KEY].try_into().ok()?, head, input, output, true).then_some((key, buf))
}

pub fn open(key: &[u8; KEY], buf: &[u8]) -> Option<(Secret, usize)> {
    if !(HEAD + 34..=HEAD + MAX_LEN).contains(&buf.len()) {
        return None;
    }
    let mut head = [0; HEAD];
    head.copy_from_slice(&buf[..HEAD]);
    let len = buf.len() - HEAD;
    let mut out = Secret(Box::new([0; MAX_LEN + 3]));
    transform(key, &mut head, &buf[HEAD..], &mut out.0[..len], false).then_some((out, len))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_identity_round_trip_and_rejection() {
        for id in ["1", "2147483647"] {
            let example = format!("{id}:{}", "ef".repeat(16));
            let bytes = example.as_bytes();
            let (material, blob) = seal(bytes).unwrap();
            let key: &[u8; KEY] = material.0[..KEY].try_into().unwrap();
            assert!(!approved(bytes));
            let (second, other) = seal(bytes).unwrap();
            assert_ne!(blob, other);
            assert!(open(second.0[..KEY].try_into().unwrap(), &blob).is_none());
            assert!(!blob.windows(32).any(|s| s == &bytes[bytes.len() - 32..]));
            let (copy, n) = open(key, &blob).unwrap();
            assert!(&copy.0[..n] == bytes);
            for k in [0, IV, IV + 1, HEAD, HEAD + 12] {
                let mut bad = blob.clone();
                bad[k] ^= 1;
                assert!(open(key, &bad).is_none());
            }
            assert!(open(key, &blob[1..]).is_none());
        }
    }
}
