//! Windows DPAPI helpers for encrypting local secrets (e.g., OBS WebSocket password).
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};

const OBS_ENTROPY: &[u8] = b"IMC-SafeBrowse-obs-v1";
const VAULT_ENTROPY: &[u8] = b"IMC-SafeBrowse-vault-v1";

fn protect_with(plain: &str, entropy: &[u8]) -> String {
    if plain.is_empty() {
        return String::new();
    }
    let data = plain.as_bytes();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let ent_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let res = unsafe {
        CryptProtectData(&in_blob, None, Some(&ent_blob), None, None, 0, &mut out_blob)
    };
    if res.is_err() || out_blob.pbData.is_null() {
        return String::new();
    }
    let enc = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let b64 = B64.encode(enc);
    let _ = unsafe { LocalFree(Some(HLOCAL(out_blob.pbData as *mut _))) };
    b64
}

fn unprotect_with(enc_b64: &str, entropy: &[u8]) -> String {
    if enc_b64.is_empty() {
        return String::new();
    }
    let Ok(bytes) = B64.decode(enc_b64) else {
        return String::new();
    };
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let ent_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let res = unsafe {
        CryptUnprotectData(&in_blob, None, Some(&ent_blob), None, None, 0, &mut out_blob)
    };
    if res.is_err() || out_blob.pbData.is_null() {
        return String::new();
    }
    let plain = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let s = String::from_utf8_lossy(plain).into_owned();
    let _ = unsafe { LocalFree(Some(HLOCAL(out_blob.pbData as *mut _))) };
    s
}

pub fn protect_obs_password(plain: &str) -> String {
    protect_with(plain, OBS_ENTROPY)
}

pub fn unprotect_obs_password(enc_b64: &str) -> String {
    unprotect_with(enc_b64, OBS_ENTROPY)
}

pub fn protect_secret(plain: &str) -> String {
    protect_with(plain, VAULT_ENTROPY)
}

pub fn unprotect_secret(enc_b64: &str) -> String {
    unprotect_with(enc_b64, VAULT_ENTROPY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip() {
        let orig = "obs-super-secret-123!";
        let enc = protect_obs_password(orig);
        assert!(!enc.is_empty());
        assert_ne!(enc, orig);
        assert_eq!(unprotect_obs_password(&enc), orig);
    }
}
