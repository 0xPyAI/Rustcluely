use std::slice;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

const CREDENTIAL_PREFIX: &str = "HostRuntime:KEY:";
/// Legacy prefix "Rustcluely:BYOK:" stored as XOR bytes so the brand text is
/// not a plain literal in the executable. Keys saved by earlier versions stay
/// readable after the shadow copy scrub.
const LEGACY_PREFIX_XOR: [u8; 17] = [
    b'R' ^ 0x5a,
    b'u' ^ 0x5a,
    b's' ^ 0x5a,
    b't' ^ 0x5a,
    b'c' ^ 0x5a,
    b'l' ^ 0x5a,
    b'u' ^ 0x5a,
    b'e' ^ 0x5a,
    b'l' ^ 0x5a,
    b'y' ^ 0x5a,
    b':' ^ 0x5a,
    b'B' ^ 0x5a,
    b'Y' ^ 0x5a,
    b'O' ^ 0x5a,
    b'K' ^ 0x5a,
    b':' ^ 0x5a,
    0,
];
const LEGACY_PREFIX_LEN: usize = 16;
const CREDENTIAL_USER: &str = "local-user";

fn target_name(provider: &str) -> String {
    format!(
        "{CREDENTIAL_PREFIX}{}",
        provider.trim().to_ascii_lowercase()
    )
}

fn legacy_credential_prefix() -> String {
    LEGACY_PREFIX_XOR[..LEGACY_PREFIX_LEN]
        .iter()
        .map(|byte| (byte ^ 0x5a) as char)
        .collect()
}

fn legacy_target_name(provider: &str) -> String {
    format!(
        "{}{}",
        legacy_credential_prefix(),
        provider.trim().to_ascii_lowercase()
    )
}

/// Overwrites secret bytes with volatile writes so the compiler cannot remove
/// the clearing when the buffer is dropped.
pub(crate) fn zeroize_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: `byte` is a valid, aligned, exclusive reference for the loop body.
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Overwrites a String's bytes with volatile zeros and clears it.
pub fn zeroize_string(value: &mut String) {
    // SAFETY: every byte is overwritten with NUL, which keeps the buffer valid
    // UTF-8 while the borrow is active, then the string is cleared.
    unsafe {
        for byte in value.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    value.clear();
}

/// Builds a header value marked sensitive for a raw provider key.
pub fn sensitive_header_value(secret: &str) -> Option<reqwest::header::HeaderValue> {
    let mut value = reqwest::header::HeaderValue::from_str(secret).ok()?;
    value.set_sensitive(true);
    Some(value)
}

/// Builds a `Bearer <secret>` header value marked sensitive. The temporary
/// concatenation is zeroized before returning; the header copy belongs to the
/// HTTP client and stays sensitive-flagged.
pub fn bearer_header_value(secret: &str) -> Option<reqwest::header::HeaderValue> {
    let mut buffer = Vec::with_capacity(7 + secret.len());
    buffer.extend_from_slice(b"Bearer ");
    buffer.extend_from_slice(secret.as_bytes());
    let header = reqwest::header::HeaderValue::from_bytes(&buffer).ok();
    zeroize_bytes(&mut buffer);
    let mut header = header?;
    header.set_sensitive(true);
    Some(header)
}

/// Returns whether a provider key is stored without leaving a long-lived copy.
pub fn has_api_key(provider: &str) -> bool {
    let mut key = load_api_key(provider);
    let present = key.is_some();
    if let Some(value) = key.as_mut() {
        zeroize_string(value);
    }
    present
}

/// Persists a provider API key inside Windows Credential Manager (`CRED_TYPE_GENERIC`).
pub fn store_api_key(provider: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return delete_api_key(provider);
    }
    if provider == "azure_region" && !crate::stt::cloud_stt::is_valid_azure_region(trimmed) {
        return Err("Invalid Azure region. Use a lowercase region name such as eastus.".into());
    }

    let target = HSTRING::from(target_name(provider));
    let legacy = HSTRING::from(legacy_target_name(provider));
    let mut secret_bytes = trimmed.as_bytes().to_vec();
    let user = HSTRING::from(CREDENTIAL_USER);

    let cred = CREDENTIALW {
        Flags: Default::default(),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr().cast_mut()),
        Comment: PWSTR::null(),
        LastWritten: Default::default(),
        CredentialBlobSize: secret_bytes.len() as u32,
        CredentialBlob: secret_bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(user.as_ptr().cast_mut()),
    };

    let stored = unsafe { CredWriteW(&cred, 0) };
    zeroize_bytes(&mut secret_bytes);
    match stored {
        Ok(()) => {
            // Remove the old product-named entry when a key is re-saved.
            let _ = delete_credential(&legacy);
            Ok(())
        }
        Err(e) => Err(format!("CredWriteW failed for provider `{provider}`: {e}")),
    }
}

fn zeroize_cred_blob(cred_ptr: *mut CREDENTIALW) {
    unsafe {
        let cred = &*cred_ptr;
        if !cred.CredentialBlob.is_null() && cred.CredentialBlobSize > 0 {
            let blob =
                slice::from_raw_parts_mut(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            zeroize_bytes(blob);
        }
        CredFree(cred_ptr.cast());
    }
}

fn read_credential(target: &HSTRING) -> Option<String> {
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();

    let ok = unsafe { CredReadW(target, CRED_TYPE_GENERIC, None, &mut cred_ptr) };
    if ok.is_err() || cred_ptr.is_null() {
        return None;
    }

    let extracted = unsafe {
        let cred = &*cred_ptr;
        if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            None
        } else {
            let size = cred.CredentialBlobSize as usize;
            let bytes = slice::from_raw_parts(cred.CredentialBlob, size);
            match String::from_utf8(bytes.to_vec()) {
                Ok(value) => Some(value),
                Err(error) => {
                    zeroize_bytes(&mut error.into_bytes());
                    None
                }
            }
        }
    };
    zeroize_cred_blob(cred_ptr);
    extracted.filter(|s| !s.is_empty())
}

/// Retrieves a provider API key from Windows Credential Manager if stored.
/// Keys saved by earlier versions under the product-named target are moved to
/// the neutral target on first read.
pub fn load_api_key(provider: &str) -> Option<String> {
    let target = HSTRING::from(target_name(provider));
    if let Some(secret) = read_credential(&target) {
        return Some(secret);
    }
    let legacy = HSTRING::from(legacy_target_name(provider));
    let secret = read_credential(&legacy)?;
    if store_api_key(provider, &secret).is_ok() {
        let _ = delete_credential(&legacy);
    }
    Some(secret)
}

fn delete_credential(target: &HSTRING) -> Result<(), String> {
    confirm_delete(
        unsafe { CredDeleteW(target, CRED_TYPE_GENERIC, None) },
        || {
            let mut credential = std::ptr::null_mut();
            match unsafe { CredReadW(target, CRED_TYPE_GENERIC, None, &mut credential) } {
                Ok(()) => {
                    if !credential.is_null() {
                        zeroize_cred_blob(credential);
                    }
                    Ok(true)
                }
                Err(err)
                    if err.code() == windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult() =>
                {
                    Ok(false)
                }
                Err(err) => Err(format!("Windows could not confirm removal. {err}")),
            }
        },
    )
}

/// Removes a stored provider API key from Windows Credential Manager,
/// including any entry left under the old product-named target.
pub fn delete_api_key(provider: &str) -> Result<(), String> {
    let target = HSTRING::from(target_name(provider));
    let first = delete_credential(&target);
    let legacy = HSTRING::from(legacy_target_name(provider));
    let second = delete_credential(&legacy);
    first.and(second)
}

fn confirm_delete(
    result: windows::core::Result<()>,
    still_present: impl FnOnce() -> Result<bool, String>,
) -> Result<(), String> {
    if let Err(err) = result
        && err.code() != windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult()
    {
        return Err(format!("Windows could not remove the saved key. {err}"));
    }
    if still_present()? {
        Err("The saved key is still present.".into())
    } else {
        Ok(())
    }
}

/// Key names whose values never belong in a diagnostic message, compared after
/// removing `-` and `_` and lower-casing.
fn is_sensitive_key(normalized: &str) -> bool {
    matches!(
        normalized,
        "key"
            | "apikey"
            | "xapikey"
            | "xgoogapikey"
            | "authorization"
            | "auth"
            | "bearer"
            | "token"
            | "accesstoken"
            | "refreshtoken"
            | "idtoken"
            | "sessiontoken"
            | "secret"
            | "clientsecret"
            | "password"
            | "passwd"
            | "pwd"
            | "credential"
            | "credentials"
            | "awssecretaccesskey"
    )
}

/// Prefixes of provider keys and access tokens that can appear without a key name.
const SECRET_PREFIXES: &[&str] = &[
    "AIza",
    "sk-",
    "gsk_",
    "xai-",
    "hf_",
    "github_pat_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "AKIA",
    "ya29.",
    "sk_live_",
    "rk_live_",
    "glpat-",
];

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=' | b'~')
}

fn is_value_delim(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b',' | b';'
                | b'&'
                | b'#'
                | b'"'
                | b'\''
                | b')'
                | b']'
                | b'}'
                | b'<'
                | b'>'
                | b'|'
                | b'\\'
                | b'`'
        )
}

/// True at a word start: the previous byte is not part of an identifier.
fn is_boundary(bytes: &[u8], i: usize) -> bool {
    i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')
}

fn secret_token_len(text: &str, i: usize) -> Option<usize> {
    let rest = &text[i..];
    let bytes = text.as_bytes();
    let mut len = None;
    for prefix in SECRET_PREFIXES {
        if rest.starts_with(prefix) {
            let mut end = prefix.len();
            while i + end < bytes.len() && is_token_char(bytes[i + end]) {
                end += 1;
            }
            // Reject the bare prefix or a tiny fragment in ordinary prose.
            if end >= prefix.len() + 2 && end >= 6 {
                len = Some(end);
            }
            break;
        }
    }
    if len.is_none() && rest.starts_with("eyJ") {
        // A JSON Web Token has three dot-separated parts.
        let mut end = 0;
        while end < rest.len() && is_token_char(rest.as_bytes()[end]) {
            end += 1;
        }
        let token = &rest[..end];
        if end >= 20 && token.bytes().filter(|b| *b == b'.').count() >= 2 {
            len = Some(end);
        }
    }
    len
}

/// Detects `Bearer <token>` or `Basic <token>` at `i`, keeping the scheme word.
fn standalone_scheme(text: &str, i: usize) -> Option<(usize, String)> {
    let rest = &text[i..];
    let bytes = text.as_bytes();
    for scheme in ["Bearer", "Basic"] {
        if rest.len() > scheme.len()
            && rest.as_bytes()[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes())
        {
            let mut j = i + scheme.len();
            if bytes.get(j) != Some(&b' ') {
                continue;
            }
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            let token_start = j;
            while j < bytes.len() && !is_value_delim(bytes[j]) {
                j += 1;
            }
            let token = &text[token_start..j];
            if token.len() >= 4 && (token.len() >= 8 || token.bytes().any(|b| b.is_ascii_digit())) {
                return Some((j, format!("{} [REDACTED]", &text[i..i + scheme.len()])));
            }
        }
    }
    None
}

/// Parses `key: value`, `key=value`, `"key": "value"` when the key names a secret.
/// Returns the next byte to scan and the redacted replacement text.
fn sensitive_assignment(text: &str, start: usize) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    let quote = match bytes.get(start) {
        Some(b'"') => Some(b'"'),
        Some(b'\'') => Some(b'\''),
        _ => None,
    };
    let key_start = start + usize::from(quote.is_some());
    let mut pos = key_start;
    while pos < bytes.len()
        && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'-' | b'_'))
    {
        pos += 1;
    }
    if pos == key_start || pos - key_start > 32 {
        return None;
    }
    let key = &text[key_start..pos];
    if let Some(q) = quote {
        if bytes.get(pos) != Some(&q) {
            return None;
        }
        pos += 1;
    }
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if !matches!(bytes.get(pos), Some(b':' | b'=')) {
        return None;
    }
    pos += 1;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    let normalized: String = key
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if !is_sensitive_key(&normalized) {
        return None;
    }
    let prefix = &text[start..pos];
    let scheme_key = matches!(normalized.as_str(), "authorization" | "auth" | "bearer");

    match bytes.get(pos).copied() {
        None => None,
        Some(b'"') | Some(b'\'') => {
            let q = bytes[pos];
            let inner_start = pos + 1;
            let mut j = inner_start;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == q {
                    break;
                }
                if bytes[j] == b'\n' || bytes[j] == b'\r' {
                    return None;
                }
                j += 1;
            }
            if j >= bytes.len() || j == inner_start {
                return None;
            }
            let inner = text[inner_start..j].trim();
            if inner.is_empty() || inner.eq_ignore_ascii_case("null") {
                return None;
            }
            Some((
                j + 1,
                format!("{prefix}{}[REDACTED]{}", q as char, q as char),
            ))
        }
        Some(_) => {
            if scheme_key {
                let rest = &text[pos..];
                for scheme in ["Bearer", "Basic", "Token"] {
                    if rest.len() > scheme.len()
                        && rest.as_bytes()[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes())
                        && matches!(rest.as_bytes().get(scheme.len()), Some(b' ' | b'\t'))
                    {
                        let mut j = pos + scheme.len();
                        while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                            j += 1;
                        }
                        let token_start = j;
                        while j < bytes.len() && !is_value_delim(bytes[j]) {
                            j += 1;
                        }
                        if j > token_start {
                            return Some((j, format!("{prefix}{scheme} [REDACTED]")));
                        }
                    }
                }
            }
            let mut j = pos;
            while j < bytes.len() && !is_value_delim(bytes[j]) {
                j += 1;
            }
            if j == pos {
                return None;
            }
            let value = &text[pos..j];
            if value.eq_ignore_ascii_case("null")
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("false")
            {
                return None;
            }
            Some((j, format!("{prefix}[REDACTED]")))
        }
    }
}

/// Redacts API keys, bearer tokens, URL credentials and sensitive key/value pairs
/// before writing diagnostics or logs. Whitespace outside secrets is preserved.
pub fn redact_sensitive_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if is_boundary(bytes, i) {
            if let Some((next, replacement)) = standalone_scheme(text, i) {
                out.push_str(&replacement);
                i = next;
                continue;
            }
            if let Some(len) = secret_token_len(text, i) {
                out.push_str("[REDACTED]");
                i += len;
                continue;
            }
            if let Some((next, replacement)) = sensitive_assignment(text, i) {
                out.push_str(&replacement);
                i = next;
                continue;
            }
        }
        if text[i..].starts_with("://") {
            let authority_start = i + 3;
            let mut end = authority_start;
            while end < bytes.len()
                && !matches!(
                    bytes[end],
                    b'/' | b'?'
                        | b'#'
                        | b' '
                        | b'\t'
                        | b'\r'
                        | b'\n'
                        | b'"'
                        | b'\''
                        | b')'
                        | b']'
                        | b'}'
                )
            {
                end += 1;
            }
            if let Some(at) = text[authority_start..end].rfind('@') {
                out.push_str("://[REDACTED]@");
                i = authority_start + at + 1;
                continue;
            }
            out.push_str("://");
            i += 3;
            continue;
        }
        let ch = text[i..].chars().next().expect("boundary at char start");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeroize_bytes_clears_the_whole_buffer() {
        let mut buffer = b"secret-key-value".to_vec();
        zeroize_bytes(&mut buffer);
        assert!(buffer.iter().all(|byte| *byte == 0));
        assert_eq!(buffer.len(), 16);
        let mut text = "sk-secret".to_string();
        zeroize_string(&mut text);
        assert!(text.is_empty());
    }

    #[test]
    fn sensitive_header_values_are_flagged_and_reject_line_breaks() {
        let bearer = bearer_header_value("key-123").unwrap();
        assert_eq!(bearer, "Bearer key-123");
        assert!(bearer.is_sensitive());
        let raw = sensitive_header_value("key-123").unwrap();
        assert_eq!(raw, "key-123");
        assert!(raw.is_sensitive());
        assert!(bearer_header_value("key\r\nbad").is_none());
        assert!(sensitive_header_value("key\r\nbad").is_none());
    }

    #[test]
    fn deleting_missing_key_is_idempotent_and_access_denied_is_visible() {
        use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NOT_FOUND};
        let missing = windows::core::Error::from_hresult(ERROR_NOT_FOUND.to_hresult());
        assert!(confirm_delete(Err(missing), || Ok(false)).is_ok());
        let denied = windows::core::Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult());
        assert!(confirm_delete(Err(denied), || panic!("verification after denial")).is_err());
        assert!(confirm_delete(Ok(()), || Ok(true)).is_err());
        assert!(confirm_delete(Ok(()), || Err("unavailable".into())).is_err());
    }

    #[test]
    #[ignore = "Uses a uniquely named disposable Windows generic credential"]
    fn windows_disposable_credential_round_trip() {
        let name = format!(
            "test-only-{}-{}",
            std::process::id(),
            crate::config::chats::now_ms()
        );
        assert!(load_api_key(&name).is_none());
        store_api_key(&name, "local-test-sentinel").unwrap();
        let present = has_api_key(&name);
        delete_api_key(&name).unwrap();
        delete_api_key(&name).unwrap();
        assert!(present);
        assert!(load_api_key(&name).is_none());
    }

    #[test]
    fn credentials_use_neutral_targets_and_legacy_entries_stay_discoverable() {
        assert_eq!(target_name(" Gemini "), "HostRuntime:KEY:gemini");
        assert_eq!(legacy_target_name(" Gemini "), "Rustcluely:BYOK:gemini");
        assert_ne!(target_name("gemini"), target_name("groq"));
        assert_ne!(target_name("gemini"), legacy_target_name("gemini"));
        assert!(!CREDENTIAL_USER.to_ascii_lowercase().contains("rustcluely"));
        assert!(
            !CREDENTIAL_PREFIX
                .to_ascii_lowercase()
                .contains("rustcluely")
        );
    }

    #[test]
    fn redact_sensitive_tokens_masks_provider_secrets() {
        let msg = "Authorization failed using AIzaSyTest123456 and sk-proj-abc123 on endpoint";
        let sanitized = redact_sensitive_tokens(msg);
        assert!(!sanitized.contains("AIzaSyTest123456"));
        assert!(!sanitized.contains("sk-proj-abc123"));
        assert!(sanitized.contains("[REDACTED]"));
    }

    #[test]
    fn redact_masks_json_headers_urls_and_prefixed_keys() {
        let json = r#"{"error":"bad key","api_key":"plain-secret-value","model":"gemini"}"#;
        let sanitized = redact_sensitive_tokens(json);
        assert!(!sanitized.contains("plain-secret-value"));
        assert!(sanitized.contains(r#""api_key":"[REDACTED]""#));
        assert!(sanitized.contains(r#""model":"gemini""#));

        let headers = "x-api-key: abc123secret\nAuthorization: Bearer tok_987654321";
        let sanitized = redact_sensitive_tokens(headers);
        assert!(!sanitized.contains("abc123secret"));
        assert!(!sanitized.contains("tok_987654321"));
        assert!(sanitized.contains("Authorization: Bearer [REDACTED]"));

        let url = "https://alice:hunter2@example.com/v1?key=AIzaSyQuerySecret123&model=x&access_token=tok123456";
        let sanitized = redact_sensitive_tokens(url);
        assert!(!sanitized.contains("alice"));
        assert!(!sanitized.contains("hunter2"));
        assert_eq!(
            sanitized,
            "https://[REDACTED]@example.com/v1?key=[REDACTED]&model=x&access_token=[REDACTED]"
        );

        let keys =
            "used gsk_live_abcdef123456, xai-testkey987654, hf_abcdefghij and AKIAIOSFODNN7EXAMPLE";
        let sanitized = redact_sensitive_tokens(keys);
        for key in [
            "gsk_live_abcdef123456",
            "xai-testkey987654",
            "hf_abcdefghij",
            "AKIAIOSFODNN7EXAMPLE",
        ] {
            assert!(!sanitized.contains(key), "leaked {key}");
        }
        assert!(sanitized.contains("and [REDACTED]"));

        assert_eq!(
            redact_sensitive_tokens("plain message with  two spaces"),
            "plain message with  two spaces"
        );
        assert_eq!(
            redact_sensitive_tokens("Authorization failed using Bearer abcdef123456"),
            "Authorization failed using Bearer [REDACTED]"
        );
        assert_eq!(
            redact_sensitive_tokens("Basic example stays readable"),
            "Basic example stays readable"
        );
    }
}
