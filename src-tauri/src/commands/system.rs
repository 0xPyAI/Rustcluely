use crate::*;

#[tauri::command]
pub fn get_app_state(_app: AppHandle, state: State<AppState>) -> AppBootstrapPayload {
    build_bootstrap_payload(&state)
}

const GITHUB_STATS_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Only release builds opt into GitHub metadata. A local build has no remote repository.
#[tauri::command]
pub async fn get_github_repo_stats(
    state: State<'_, AppState>,
) -> Result<Option<GitHubRepoStats>, String> {
    let Some(repository) = option_env!("RUSTCLUELY_REPOSITORY").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let Ok(job) = state.network() else {
        return Ok(None);
    };
    let repo_api = format!("https://api.github.com/repos/{repository}");
    if let Ok(cache) = state.github_stats_cache.lock()
        && let Some((fetched_at, ref cached)) = *cache
        && fetched_at.elapsed() < GITHUB_STATS_TTL
    {
        return Ok(Some(cached.clone()));
    }

    let client = state.pipeline.http_client.clone();
    let repo_req = client
        .get(&repo_api)
        .header("User-Agent", "Rustcluely-App")
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(6))
        .send();
    let releases_req = client
        .get(format!("{repo_api}/releases?per_page=100"))
        .header("User-Agent", "Rustcluely-App")
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(6))
        .send();

    let (repo_res, releases_res) = job
        .run(async { Ok(tokio::join!(repo_req, releases_req)) })
        .await?;
    let repo_resp = repo_res.map_err(|e| format!("GitHub repo request failed: {e}"))?;
    if !repo_resp.status().is_success() {
        return Err(format!("GitHub repo HTTP {}", repo_resp.status()));
    }
    let repo_json: serde_json::Value = repo_resp
        .json()
        .await
        .map_err(|e| format!("GitHub repo JSON error: {e}"))?;

    let stars = repo_json["stargazers_count"].as_u64().unwrap_or(0);
    let forks = repo_json["forks_count"].as_u64().unwrap_or(0);

    let mut downloads = 0u64;
    if let Ok(rel_resp) = releases_res
        && rel_resp.status().is_success()
        && let Ok(rel_json) = rel_resp.json::<serde_json::Value>().await
        && let Some(arr) = rel_json.as_array()
    {
        for rel in arr {
            if let Some(assets) = rel["assets"].as_array() {
                for asset in assets {
                    downloads =
                        downloads.saturating_add(asset["download_count"].as_u64().unwrap_or(0));
                }
            }
        }
    }

    let stats = GitHubRepoStats {
        stars,
        downloads,
        forks,
        repo_url: format!("https://github.com/{repository}"),
    };
    if let Ok(mut cache) = state.github_stats_cache.lock() {
        *cache = Some((std::time::Instant::now(), stats.clone()));
    }
    Ok(Some(stats))
}

#[tauri::command(async)]
pub fn reset_settings_to_defaults(
    app: AppHandle,
    state: State<AppState>,
) -> Result<AppBootstrapPayload, String> {
    let next = AppSettings {
        onboarding_completed: true,
        ..Default::default()
    };
    replace_settings(&app, &state, &next)?;
    let _ = state
        .coordinator
        .apply_stealth_to_all(&app, &next.stealth)?;
    let _ = app.emit("hud:settings-updated", &next);
    info!("all settings restored to defaults");
    Ok(build_bootstrap_payload(&state))
}

#[tauri::command(async)]
pub fn restart_onboarding(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let next = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        guard.onboarding_completed = false;
        guard.clone()
    };
    save_settings(&app, &next)?;
    let _ = app.emit("hud:settings-updated", &next);
    let _ = state
        .coordinator
        .set_window_visible(&app, "settings", false, false, &next.stealth);
    if let Some(onboarding) = app.get_webview_window("onboarding") {
        let _ = onboarding.center();
    }
    state
        .coordinator
        .set_window_visible(&app, "onboarding", true, true, &next.stealth)?;
    let _ = app.emit_to("onboarding", "hud:onboarding-reset", ());
    info!("onboarding wizard restarted from preferences");
    Ok(())
}

fn replace_settings(
    app: &AppHandle,
    state: &AppState,
    next: &AppSettings,
) -> Result<AppSettings, String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    if next.live_watch_enabled {
        state.work.ready()?;
    }
    ai::custom_request::check_routes(&next.routes)?;
    let prev = {
        let mut guard = state.settings.lock().map_err(|_| "Settings unavailable.")?;
        save_settings(app, next)?;
        if guard.local_only != next.local_only
            || guard.image_policy != next.image_policy
            || guard.routes != next.routes
        {
            if next.local_only && !guard.local_only {
                state.work.cancel_all();
            } else {
                state.work.cancel_answers();
            }
        }
        if next.local_only && !guard.local_only {
            state.download_control.cancel();
            let _ = state.updater.cancel_download(app);
        }
        std::mem::replace(&mut *guard, next.clone())
    };
    if prev.shortcuts != next.shortcuts {
        register_global_shortcuts(app);
    }
    if prev.restores_cloud_voice(next) {
        // Lifting a network restriction is not consent to upload a running
        // microphone. Require a fresh start with the restored cloud engine.
        let _ = state.pipeline.abort_listening();
        let _ = app.emit("hud:listening-changed", false);
    } else if prev.listener_settings_differ(next) {
        restart_listener_with(app, state, &next.effective());
    }
    Ok(prev)
}

#[tauri::command(async)]
pub fn update_settings(
    app: AppHandle,
    state: State<AppState>,
    next: AppSettings,
) -> Result<StealthStatus, String> {
    let prev = replace_settings(&app, &state, &next)?;
    let stealth = if stealth_hw_changed(&prev.stealth, &next.stealth) {
        state
            .coordinator
            .apply_stealth_to_all(&app, &next.stealth)?
    } else {
        state.coordinator.current_stealth_status(&next.stealth)
    };
    let _ = app.emit("hud:settings-updated", &next);
    Ok(stealth)
}

/// A running listener reads its voice settings once at start, so a change made in any window
/// (engine, model, language, audio source, pause time, live captions) restarts it with the new
/// settings.
fn restart_listener_with(app: &AppHandle, state: &AppState, next: &AppSettings) {
    let restart = state.pipeline.is_listening() && !state.work.paused();
    // A graceful Stop may still be draining queued speech on a previous engine.
    let _ = state.pipeline.abort_listening();
    if !restart {
        return;
    }
    match state.pipeline.start_listening(app.clone(), next.clone()) {
        Ok(()) => info!("live audio listening restarted with new voice settings"),
        Err(err) => {
            warn!(error = %err, "voice listener restart failed");
            let _ = state.pipeline.stop_listening();
            let _ = app.emit("hud:audio-error", &err);
            let _ = app.emit("hud:listening-changed", false);
        }
    }
}

#[tauri::command(async)]
pub fn set_provider_api_key(
    app: AppHandle,
    state: State<AppState>,
    provider: String,
    mut api_key: String,
) -> Result<HashMap<String, bool>, String> {
    if api_key.trim().is_empty() || !is_known_key_provider(&provider) {
        secrets::zeroize_string(&mut api_key);
        return Err("Enter a key for a known provider. Use Remove saved key to delete one.".into());
    }
    let local_only = state
        .settings
        .lock()
        .map(|settings| settings.local_only)
        .unwrap_or(true);
    if local_only {
        secrets::zeroize_string(&mut api_key);
        return Err("Local only is on. Turn it off before saving a provider key.".into());
    }
    let stored = secrets::store_api_key(&provider, &api_key);
    secrets::zeroize_string(&mut api_key);
    stored?;
    let status = key_presence_map(false);
    let _ = app.emit("hud:keys-updated", &status);
    Ok(status)
}

#[tauri::command(async)]
pub fn remove_provider_api_key(
    app: AppHandle,
    state: State<AppState>,
    provider: String,
) -> Result<HashMap<String, bool>, String> {
    if !is_known_key_provider(&provider) {
        return Err("Unknown provider.".into());
    }
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    secrets::delete_api_key(&provider)?;
    state.work.cancel_answers();
    let settings = state.effective()?;
    let voice_key = match settings.stt_engine {
        config::settings::SttEngineMode::LocalWhisper => false,
        mode => match provider.as_str() {
            "gemini" => matches!(mode, config::settings::SttEngineMode::GeminiLive),
            "groq" => matches!(mode, config::settings::SttEngineMode::GroqWhisper),
            "deepgram" => matches!(mode, config::settings::SttEngineMode::Deepgram),
            "azure_speech" | "azure_region" => {
                matches!(mode, config::settings::SttEngineMode::AzureRest)
            }
            _ => false,
        },
    };
    if voice_key {
        let _ = state.pipeline.abort_listening();
        let _ = app.emit("hud:listening-changed", false);
    }
    let local_only = state
        .settings
        .lock()
        .map(|settings| settings.local_only)
        .unwrap_or(true);
    let status = key_presence_map(local_only);
    let _ = app.emit("hud:keys-updated", &status);
    Ok(status)
}

#[tauri::command]
pub fn toggle_hud_visibility(
    app: AppHandle,
    state: State<AppState>,
) -> Result<HudVisibilitySnapshot, String> {
    let stealth = state
        .settings
        .lock()
        .map(|s| s.stealth.clone())
        .unwrap_or_default();
    state.coordinator.toggle_all_visibility(&app, &stealth)
}

/// Panic turns Auto-Watch off, so the next tick does not capture the screen and show the deck.
fn stop_auto_watch(app: &AppHandle, state: &AppState) {
    let updated = match state.settings.lock() {
        Ok(mut settings) if settings.live_watch_enabled => {
            settings.live_watch_enabled = false;
            settings.clone()
        }
        _ => return,
    };
    let _ = save_settings(app, &updated);
    let _ = app.emit("hud:settings-updated", &updated);
}

/// Serialize start and pause so that an in-progress start cannot re-arm capture
/// after the user has paused it. Resume only clears the gate.
pub(crate) fn privacy_pause(app: &AppHandle, state: &AppState, paused: bool) -> Result<(), String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.work.set_paused(paused);
    if paused {
        let _ = state.pipeline.abort_listening();
        let _ = app.emit("hud:listening-changed", false);
        stop_auto_watch(app, state);
        if let Ok(settings) = state.effective() {
            let _ = state.coordinator.close_snipper(app, &settings.stealth);
        }
        state.typer.cancel();
        state.download_control.cancel();
        let _ = state.updater.cancel_download(app);
    }
    let _ = app.emit("hud:privacy-paused", paused);
    Ok(())
}

#[tauri::command(async)]
pub fn set_privacy_pause(
    app: AppHandle,
    state: State<AppState>,
    paused: bool,
) -> Result<(), String> {
    privacy_pause(&app, &state, paused)
}

pub(crate) fn execute_panic_wipe(
    app: &AppHandle,
    state: &AppState,
) -> Result<HudVisibilitySnapshot, String> {
    state.work.cancel_all();
    // Drop queued audio instead of the graceful drain, which can send speech to a cloud STT.
    let _ = state.pipeline.abort_listening();
    stop_auto_watch(app, state);
    state.pipeline.clear_history();
    if let Ok(mut chats) = state.chats.lock() {
        chats.reset_all_sessions();
        persist_chats(app, state, &chats, true);
        let _ = app.emit("hud:chats-updated", &*chats);
    }
    state.typer.cancel();
    // Panic also stops an update: a finished install would restart the app and show it again.
    let _ = state.updater.cancel_download(app);
    let result = state.coordinator.panic_wipe(app);
    let whisper = Arc::clone(&state.pipeline.whisper);
    let nemotron = Arc::clone(&state.pipeline.nemotron);
    tauri::async_runtime::spawn_blocking(move || {
        whisper.unload();
        nemotron.unload();
    });
    result
}

#[tauri::command(async)]
pub fn panic_wipe_hud(
    app: AppHandle,
    state: State<AppState>,
) -> Result<HudVisibilitySnapshot, String> {
    execute_panic_wipe(&app, &state)
}

#[tauri::command(async)]
pub fn toggle_click_through(
    app: AppHandle,
    state: State<AppState>,
) -> Result<StealthStatus, String> {
    let updated = {
        let mut guard = state
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?;
        guard.stealth.click_through = !guard.stealth.click_through;
        guard.clone()
    };
    save_settings(&app, &updated)?;
    let status = state
        .coordinator
        .apply_stealth_to_all(&app, &updated.stealth)?;
    let _ = app.emit("hud:settings-updated", &updated);
    Ok(status)
}

#[tauri::command]
pub fn set_pill_popover(
    app: AppHandle,
    state: State<AppState>,
    expanded: bool,
) -> Result<(), String> {
    state.coordinator.set_pill_popover(&app, expanded)
}

#[tauri::command]
pub fn set_pill_banner(app: AppHandle, state: State<AppState>, open: bool) -> Result<(), String> {
    state.coordinator.set_pill_banner(&app, open)
}

#[tauri::command]
pub fn open_answer_deck(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let gap = state.settings.lock().map(|s| s.window_gap_px).unwrap_or(10);
    state.coordinator.open_answer_deck(&app, gap)
}

#[tauri::command]
pub fn close_answer_deck(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    state.coordinator.close_answer_deck(&app)
}

#[tauri::command]
pub fn open_snipper(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.work.ready()?;
    let settings = state.effective()?;
    if let Some(err) = ai::router::ai_routes_readiness_error_with(&settings.routes, |provider| {
        !settings.local_only && secrets::has_api_key(ai::router::provider_name(provider))
    }) {
        return Err(err);
    }
    state.coordinator.open_snipper(&app, &settings.stealth)
}

#[tauri::command]
pub fn close_snipper(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let stealth = state
        .settings
        .lock()
        .map(|s| s.stealth.clone())
        .unwrap_or_default();
    state.coordinator.close_snipper(&app, &stealth)
}

pub(crate) static SETTINGS_HOTKEY_REGISTERED: AtomicBool = AtomicBool::new(false);

pub(crate) fn toggle_settings_surface(
    app: &AppHandle,
    state: &AppState,
    open: Option<bool>,
) -> Result<(), String> {
    let tracked_open = state.coordinator.snapshot().settings_open;
    let actually_visible = state
        .coordinator
        .is_window_actually_visible(app, "settings");
    let is_focused = app
        .get_webview_window("settings")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    // Only close on toggle when Settings is genuinely open, OS-visible, and focused.
    let currently_active = tracked_open && actually_visible && is_focused;
    let next_open = open.unwrap_or(!currently_active);
    let stealth = state
        .settings
        .lock()
        .map(|s| s.stealth.clone())
        .unwrap_or_default();
    state
        .coordinator
        .set_window_visible(app, "settings", next_open, next_open, &stealth)
}

#[tauri::command]
pub fn toggle_settings_window(
    app: AppHandle,
    state: State<AppState>,
    open: Option<bool>,
    tab: Option<String>,
) -> Result<(), String> {
    if let Some(target_tab) = tab.filter(|t| !t.trim().is_empty()) {
        let _ = app.emit_to("settings", "hud:settings-tab", target_tab);
    }
    toggle_settings_surface(&app, &state, open)
}

#[tauri::command]
pub fn is_settings_shortcut_registered() -> bool {
    SETTINGS_HOTKEY_REGISTERED.load(Ordering::Acquire)
}

#[tauri::command]
pub fn set_input_focus_unlock(
    app: AppHandle,
    state: State<AppState>,
    window_label: String,
    unlocked: bool,
) -> Result<StealthStatus, String> {
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    state
        .coordinator
        .set_input_focus_unlock(&app, &window_label, &settings, unlocked)
}

#[tauri::command]
pub fn begin_window_drag(window: WebviewWindow, state: State<AppState>) -> Result<(), String> {
    state.coordinator.begin_window_drag(&window)
}

#[tauri::command(async)]
pub fn complete_onboarding(
    app: AppHandle,
    state: State<AppState>,
    next: AppSettings,
) -> Result<(), String> {
    ai::custom_request::check_routes(&next.routes)?;
    let mut final_settings = next;
    final_settings.onboarding_completed = true;
    replace_settings(&app, &state, &final_settings)?;
    state.coordinator.set_window_visible(
        &app,
        "onboarding",
        false,
        false,
        &final_settings.stealth,
    )?;
    let _ = state
        .coordinator
        .apply_stealth_to_all(&app, &final_settings.stealth);
    let _ = app.emit("hud:settings-updated", &final_settings);
    Ok(())
}

#[tauri::command]
pub fn start_listening(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.work.ready()?;
    if state.active_benchmark.load(Ordering::Acquire) {
        return Err("Wait for the voice sample to finish.".into());
    }
    let settings = state.effective()?;
    state
        .pipeline
        .start_listening(app.clone(), settings.clone())?;
    if let Err(err) = state
        .coordinator
        .open_answer_deck(&app, settings.window_gap_px)
    {
        warn!(error = %err, "failed opening answer deck on voice capture start");
    }
    let _ = app.emit("hud:listening-changed", true);
    info!("live audio listening started");
    Ok(())
}

#[tauri::command]
pub fn stop_listening(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.pipeline.stop_listening()?;
    let _ = app.emit("hud:listening-changed", false);
    info!("live audio listening stopped");
    Ok(())
}
