use crate::*;

/// Uses a typed key when present, otherwise the stored key. The original typed
/// buffer is cleared before return so only the working copy remains.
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
    state: State<'_, AppState>,
    route: config::settings::ProviderRoute,
    api_key: Option<String>,
) -> Result<ai::route_test::RouteTestReport, String> {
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
    state: State<'_, AppState>,
    provider: LlmProviderId,
    api_key: Option<String>,
    base_url: Option<String>,
    advanced: Option<config::settings::CustomAdvanced>,
) -> Result<String, String> {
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
pub fn get_app_logs() -> Vec<LogEntry> {
    logger::list_entries()
}

#[tauri::command]
pub fn clear_app_logs() {
    logger::clear_entries();
}

#[tauri::command]
pub fn log_frontend_event(level: String, source: String, message: String) {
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
    Ok(parsed.into())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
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

/// Model ids that the provider lists, for the model picker of a route. A key typed in the
/// field is used before it is saved; otherwise the stored key. `advanced` holds the Custom
/// route's Advanced settings as the drawer shows them, also before they are saved.
#[tauri::command]
pub async fn list_provider_models(
    state: State<'_, AppState>,
    provider: LlmProviderId,
    api_key: Option<String>,
    base_url: Option<String>,
    advanced: Option<config::settings::CustomAdvanced>,
) -> Result<Vec<String>, String> {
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
pub fn get_candidate_profile(state: State<AppState>) -> CandidateProfile {
    state.profile.lock().map(|p| p.clone()).unwrap_or_default()
}

#[tauri::command(async)]
pub fn save_candidate_profile(
    app: AppHandle,
    state: State<AppState>,
    profile: CandidateProfile,
) -> Result<(), String> {
    save_profile(&app, &profile)?;
    if let Ok(chats) = state.chats.lock() {
        for chat in &chats.sessions {
            if chat.profile_fields != ProfileSelection::default() {
                state.work.cancel_chat(&chat.id);
            }
        }
    }
    if let Ok(mut guard) = state.profile.lock() {
        *guard = profile;
    }
    let _ = app.emit("hud:profile-changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn save_skill_prompt(
    app: AppHandle,
    skill_id: String,
    mut markdown: String,
) -> Result<String, String> {
    let result = save_custom_skill(&app, &skill_id, &markdown);
    secrets::zeroize_string(&mut markdown);
    result.map(|path| path.to_string_lossy().into_owned())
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
            "",
            "   ",
        ] {
            assert!(
                open_external_url(url.to_string()).is_err(),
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
