use crate::*;

/// Uses a typed key when present, otherwise the stored key. Never reads stored
/// keys when Local only is on.
fn allow_stored_key(state: &AppState) -> bool {
    state
        .settings
        .lock()
        .map(|settings| !settings.local_only)
        .unwrap_or(false)
}

/// Uses a typed key when present, otherwise the stored key (unless `read_stored`
/// is false, such as Local only mode). The original typed buffer is cleared
/// before return so only the working copy remains.
fn supplied_or_stored_key(
    api_key: Option<String>,
    provider: &str,
    read_stored: bool,
) -> Option<String> {
    let mut supplied = api_key.unwrap_or_default();
    let trimmed = supplied.trim().to_string();
    secrets::zeroize_string(&mut supplied);
    if trimmed.is_empty() {
        if read_stored {
            secrets::load_api_key(provider)
        } else {
            None
        }
    } else {
        Some(trimmed)
    }
}

/// Sends one short prompt through a route (Settings -> AI Models -> Test). A key typed in the
/// field is used before it is saved; otherwise the stored key.
#[tauri::command]
pub async fn test_ai_route(
    window: WebviewWindow,
    state: State<'_, AppState>,
    route: config::settings::ProviderRoute,
    api_key: Option<String>,
) -> Result<ai::route_test::RouteTestReport, String> {
    require_window(&window, &["settings"])?;
    if route.model.chars().count() > 256 {
        return Err("Model ID is too long (maximum 256 characters).".into());
    }
    let (job, client) = state.provider_client(route.provider, route.base_url.as_deref())?;
    let read_stored = allow_stored_key(&state);
    let mut key = supplied_or_stored_key(
        api_key,
        ai::router::provider_name(route.provider),
        read_stored,
    );
    let result = job
        .run(ai::route_test::test_route(client, &route, key.as_deref()))
        .await;
    if let Some(value) = key.as_mut() {
        secrets::zeroize_string(value);
    }
    result
}

#[tauri::command]
pub async fn verify_provider_key(
    window: WebviewWindow,
    state: State<'_, AppState>,
    provider: LlmProviderId,
    api_key: Option<String>,
    base_url: Option<String>,
    advanced: Option<config::settings::CustomAdvanced>,
) -> Result<String, String> {
    require_window(&window, &["settings", "onboarding"])?;
    let provider_str = match provider {
        LlmProviderId::Gemini => "gemini",
        LlmProviderId::Groq => "groq",
        LlmProviderId::Openrouter => "openrouter",
        LlmProviderId::Openai => "openai",
        LlmProviderId::Anthropic => "anthropic",
        LlmProviderId::Ollama => "ollama",
        LlmProviderId::Custom => "custom",
    };
    let mut effective_key =
        supplied_or_stored_key(api_key, provider_str, allow_stored_key(&state)).unwrap_or_default();
    let (job, client) = state.provider_client(provider, base_url.as_deref())?;
    let result = job
        .run(verify_provider_api_key(
            client,
            provider,
            base_url.as_deref(),
            &effective_key,
            &advanced.unwrap_or_default(),
        ))
        .await;
    secrets::zeroize_string(&mut effective_key);
    result
}

#[tauri::command]
pub fn get_app_logs(window: WebviewWindow) -> Result<Vec<LogEntry>, String> {
    require_window(&window, &["settings"])?;
    Ok(logger::list_entries())
}

#[tauri::command]
pub fn clear_app_logs(window: WebviewWindow) -> Result<(), String> {
    require_window(&window, &["settings"])?;
    logger::clear_entries();
    Ok(())
}

#[tauri::command]
pub fn log_frontend_event(window: WebviewWindow, level: String, source: String, message: String) {
    // Logger enforces source/message caps and redaction; drop logs from unknown callers.
    if require_window(&window, ALL_WINDOWS).is_err() {
        return;
    }
    logger::record(&level, &source, &message);
}

/// Accepts only valid `http(s)` URLs with a non-empty host and no control characters,
/// preventing local file, protocol, or shell-control injection.
fn checked_web_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("Only http/https URLs are permitted".to_string());
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "Only http/https URLs are permitted".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.has_host() {
        return Err("Only http/https URLs are permitted".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Only http/https URLs without embedded credentials are permitted".to_string());
    }
    Ok(parsed.into())
}

fn open_external_url_inner(url: String) -> Result<(), String> {
    let safe_url = checked_web_url(&url)?;
    // ShellExecuteW passes the URL directly to the default browser handler without invoking cmd.exe,
    // so `&`, `|`, and `^` in query strings cannot be interpreted as shell command separators.
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let link = HSTRING::from(safe_url.as_str());
    // SAFETY: `open` literal and `HSTRING` remain valid NUL-terminated UTF-16 strings across the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &link,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as usize;
    if code <= 32 {
        return Err(format!(
            "failed opening browser (ShellExecute error {code})"
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn open_external_url(window: WebviewWindow, url: String) -> Result<(), String> {
    require_window(&window, &["pill", "answer", "settings", "onboarding"])?;
    open_external_url_inner(url)
}

/// Model ids that the provider lists, for the model picker of a route. A key typed in the
/// field is used before it is saved; otherwise the stored key. `advanced` holds the Custom
/// route's Advanced settings as the drawer shows them, also before they are saved.
#[tauri::command]
pub async fn list_provider_models(
    window: WebviewWindow,
    state: State<'_, AppState>,
    provider: LlmProviderId,
    api_key: Option<String>,
    base_url: Option<String>,
    advanced: Option<config::settings::CustomAdvanced>,
) -> Result<Vec<String>, String> {
    require_window(&window, &["settings"])?;
    let (job, client) = state.provider_client(provider, base_url.as_deref())?;
    let read_stored = allow_stored_key(&state);
    let mut key = supplied_or_stored_key(api_key, ai::router::provider_name(provider), read_stored);
    let result = job
        .run(ai::model_list::list_provider_models(
            client,
            provider,
            base_url.as_deref(),
            key.as_deref(),
            &advanced.unwrap_or_default(),
        ))
        .await;
    if let Some(value) = key.as_mut() {
        secrets::zeroize_string(value);
    }
    result
}

/// Import only the supplied document contents, never a filesystem path.
#[tauri::command]
pub async fn import_resume(
    window: WebviewWindow,
    format: String,
    content: String,
) -> Result<String, &'static str> {
    if window.label() != "settings" {
        return Err("Open Skills & Profile to import a resume.");
    }
    tokio::task::spawn_blocking(move || skills::resume::extract_base64(&format, &content))
        .await
        .map_err(|_| "Could not read this file. Try another copy or paste the text.")?
}

#[tauri::command]
pub fn get_candidate_profile(
    window: WebviewWindow,
    state: State<AppState>,
) -> Result<CandidateProfile, String> {
    require_window(&window, &["answer", "settings"])?;
    state
        .profile
        .lock()
        .map(|p| p.clone())
        .map_err(|_| "Profile unavailable.".into())
}

#[tauri::command(async)]
pub fn save_candidate_profile(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    profile: CandidateProfile,
) -> Result<(), String> {
    require_window(&window, &["settings"])?;
    let _lifecycle = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    // Lock memory target before writing disk so a poisoned lock never leaves disk ahead of memory.
    let mut guard = state
        .profile
        .lock()
        .map_err(|_| "Profile unavailable.".to_string())?;
    save_profile(&app, &profile)?;
    {
        if let Ok(chats) = state.chats.lock() {
            for chat in &chats.sessions {
                if chat.profile_fields != ProfileSelection::default() {
                    state.work.cancel_chat(&chat.id);
                }
            }
        }
        *guard = profile;
    }
    let _ = app.emit("hud:profile-changed", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_must_be_web_links() {
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:privacy",
            "C:\\Windows\\notepad.exe",
            "https://",
            "http://",
            "https://example.com/\r\ncalc",
            "https://example.com/\0calc",
            "https://user:pass@example.com/path",
            "",
            "   ",
        ] {
            assert!(
                open_external_url_inner(url.to_string()).is_err(),
                "{url:?} was accepted"
            );
        }
    }

    #[test]
    fn web_links_keep_query_parameters_and_shell_metacharacters_intact() {
        assert_eq!(
            checked_web_url("  https://github.com/0xPyAI/Rustcluely/issues?q=is%3Aopen&page=2 ")
                .as_deref(),
            Ok("https://github.com/0xPyAI/Rustcluely/issues?q=is%3Aopen&page=2")
        );
        assert_eq!(
            checked_web_url("https://example.com/?a=1&calc").as_deref(),
            Ok("https://example.com/?a=1&calc")
        );
        assert_eq!(
            checked_web_url("http://127.0.0.1:1420/").as_deref(),
            Ok("http://127.0.0.1:1420/")
        );
    }
}
