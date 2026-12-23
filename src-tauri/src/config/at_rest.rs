//! Per-user DPAPI sealing for chat history and profile records at rest.
//!
//! The prefix is neutral so it does not identify the product. Plain files
//! written by earlier versions are still accepted; the next save seals them.
//! Any process running as the same Windows user can call DPAPI to unseal the
//! data, so this stops casual file scanning, not same-user attackers.

use std::slice;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

const SEALED_PREFIX: &[u8] = b"DPLOC1\0";

/// True when a stored file uses the DPAPI container format.
pub fn is_sealed(stored: &[u8]) -> bool {
    stored.starts_with(SEALED_PREFIX)
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    }
}

fn take_output(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if output.pbData.is_null() || output.cbData == 0 {
        return Vec::new();
    }
    let bytes = unsafe { slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    // SAFETY: CryptProtectData/CryptUnprotectData allocate with LocalAlloc.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut _)));
    }
    bytes
}

/// Seals plaintext bytes for the current Windows user.
pub fn seal(plain: &[u8]) -> Result<Vec<u8>, String> {
    let input = blob(plain);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input slice and output blob are valid for the duration of the call.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    }
    .map_err(|e| format!("Windows data protection failed: {e}"))?;
    let sealed = take_output(output);
    if sealed.is_empty() {
        return Err("Windows data protection returned no bytes".into());
    }
    let mut record = Vec::with_capacity(SEALED_PREFIX.len() + sealed.len());
    record.extend_from_slice(SEALED_PREFIX);
    record.extend_from_slice(&sealed);
    Ok(record)
}

/// Opens a sealed container for the current Windows user.
pub fn open(sealed: &[u8]) -> Option<Vec<u8>> {
    let payload = sealed.strip_prefix(SEALED_PREFIX)?;
    if payload.is_empty() {
        return None;
    }
    let input = blob(payload);
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input slice and output blob are valid for the duration of the call.
    let result = unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if result.is_err() {
        return None;
    }
    let plain = take_output(output);
    (!plain.is_empty()).then_some(plain)
}

/// Returns plaintext for either an unsealed legacy record or a sealed one.
/// A damaged sealed record returns an empty buffer so JSON parsing fails.
pub fn decode_record(stored: &[u8]) -> Vec<u8> {
    if is_sealed(stored) {
        open(stored).unwrap_or_default()
    } else {
        stored.to_vec()
    }
}

/// Reads a stored file up to `max_bytes`. Returns `Ok(None)` when the file is missing
/// or exceeds the cap so a hostile or corrupt file cannot force a huge allocation.
pub fn read_stored(path: &std::path::Path, max_bytes: u64) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Ok(None);
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_record_hides_plaintext_and_reopens_for_the_same_user() {
        let plain = br#"{"title":"private chat","answer":"secret answer"}"#;
        let sealed = seal(plain).unwrap();
        assert!(is_sealed(&sealed));
        assert!(!sealed.windows(13).any(|w| w == b"secret answer"));
        assert_eq!(open(&sealed).as_deref(), Some(&plain[..]));
        assert_eq!(decode_record(&sealed), plain);
        assert_eq!(decode_record(plain), plain);
        assert!(open(b"DPLOC1\0").is_none());
        assert!(open(b"other").is_none());
    }
}
