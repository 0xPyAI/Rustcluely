use std::slice;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

const CREDENTIAL_PREFIX: &str = "Rustcluely:BYOK:";

fn target_name(provider: &str) -> String {
    format!(
        "{CREDENTIAL_PREFIX}{}",
        provider.trim().to_ascii_lowercase()
    )
}

/// Persists a provider API key inside Windows Credential Manager (`CRED_TYPE_GENERIC`).
pub fn store_api_key(provider: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return delete_api_key(provider);
    }

    let target = HSTRING::from(target_name(provider));
    let mut secret_bytes = trimmed.as_bytes().to_vec();
    let user = HSTRING::from("rustcluely-local-user");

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

    unsafe { CredWriteW(&cred, 0) }
        .map_err(|e| format!("CredWriteW failed for provider `{provider}`: {e}"))
}

/// Retrieves a provider API key from Windows Credential Manager if stored.
pub fn load_api_key(provider: &str) -> Option<String> {
    let target = HSTRING::from(target_name(provider));
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();

    let ok = unsafe { CredReadW(&target, CRED_TYPE_GENERIC, None, &mut cred_ptr) };
    if ok.is_err() || cred_ptr.is_null() {
        return None;
    }

    let extracted = unsafe {
        let cred = &*cred_ptr;
        if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            None
        } else {
            let bytes =
                slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            String::from_utf8(bytes.to_vec()).ok()
        }
    };
    unsafe {
        CredFree(cred_ptr.cast());
    }
    extracted.filter(|s| !s.is_empty())
}

/// Removes a stored provider API key from Windows Credential Manager.
pub fn delete_api_key(provider: &str) -> Result<(), String> {
    let target = HSTRING::from(target_name(provider));
    confirm_delete(
        unsafe { CredDeleteW(&target, CRED_TYPE_GENERIC, None) },
        || {
            let mut credential = std::ptr::null_mut();
            match unsafe { CredReadW(&target, CRED_TYPE_GENERIC, None, &mut credential) } {
                Ok(()) => {
                    if !credential.is_null() {
                        unsafe {
                            CredFree(credential.cast());
                        }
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

/// Redacts common API key prefixes and bearer secrets before writing diagnostics or logs.
pub fn redact_sensitive_tokens(text: &str) -> String {
    text.split_whitespace()
        .map(|token| {
            let lower = token.to_ascii_lowercase();
            if token.starts_with("AIza")
                || token.starts_with("sk-")
                || token.starts_with("gsk_")
                || lower.starts_with("bearer=")
            {
                "[REDACTED]".to_string()
            } else {
                token.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let present = load_api_key(&name).is_some();
        delete_api_key(&name).unwrap();
        delete_api_key(&name).unwrap();
        assert!(present);
        assert!(load_api_key(&name).is_none());
    }

    #[test]
    fn credentials_are_scoped_to_rustcluely() {
        assert_eq!(target_name(" Gemini "), "Rustcluely:BYOK:gemini");
        assert_ne!(target_name("gemini"), target_name("groq"));
    }

    #[test]
    fn redact_sensitive_tokens_masks_provider_secrets() {
        let msg = "Authorization failed using AIzaSyTest123456 and sk-proj-abc123 on endpoint";
        let sanitized = redact_sensitive_tokens(msg);
        assert!(!sanitized.contains("AIzaSyTest123456"));
        assert!(!sanitized.contains("sk-proj-abc123"));
        assert!(sanitized.contains("[REDACTED]"));
    }
}
