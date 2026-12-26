//! Explicit publisher opt-in. Cargo sees only a switch. Never pass an API
//! credential, local database key or account token to rustc or to the shell.
#[path = "../src/identity_cipher.rs"]
mod cipher;
#[path = "../src/app_record.rs"]
mod record;
#[path = "../src/app_vault.rs"]
mod vault;

pub fn prepare(dir: &std::path::Path) -> Result<(), &'static str> {
    let (source, n) = vault::local().map_err(|_| "Hadal publisher API record unavailable")?;
    let plain = &source.0[..n];
    if !cipher::approved(plain) {
        return Err("Not the approved Hadal application identity. Refusing to package it.");
    }
    let (material, bytes) = cipher::seal(plain).ok_or("Could not protect application identity")?;
    let key: &[u8; cipher::KEY] = material.0[..cipher::KEY].try_into().unwrap();
    let (verified, size) =
        cipher::open(key, &bytes).ok_or("Could not verify protected identity")?;
    if &verified.0[..size] != plain {
        return Err("Application identity verification failed");
    }
    // Never prepend the key to the protected record. Neither build input is
    // distributed as a sidecar or linked into the standalone installer.
    std::fs::write(dir.join("app.key"), key).map_err(|_| "Could not write build key")?;
    std::fs::write(dir.join("app.bin"), bytes).map_err(|_| "Could not write protected identity")
}
