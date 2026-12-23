use crate::config::settings::save_settings;
use crate::*;

#[tauri::command]
pub fn get_app_state(
    window: WebviewWindow,
    _app: AppHandle,
    state: State<AppState>,
) -> Result<AppBootstrapPayload, String> {
    require_window(&window, ALL_WINDOWS)?;
    Ok(build_bootstrap_payload(&state))
}

const GITHUB_STATS_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Only release builds opt into GitHub metadata. A local build has no remote repository.
#[tauri::command]
pub async fn get_github_repo_stats(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<GitHubRepoStats>, String> {
    require_window(&window, &["settings", "onboarding"])?;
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<AppBootstrapPayload, String> {
    require_window(&window, &["settings"])?;
    let next = AppSettings {
        onboarding_completed: true,
        ..Default::default()
    };
    let saved = replace_settings(&app, &state, &next)?;
    let _ = state.coordinator.apply_stealth_to_all(&app, &saved.stealth);
    let _ = app.emit("hud:settings-updated", &saved);
    info!("all settings restored to defaults");
    Ok(build_bootstrap_payload(&state))
}

#[tauri::command(async)]
pub fn restart_onboarding(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["settings"])?;
    let saved = mutate_settings_locked(&app, &state, |s| {
        s.onboarding_completed = false;
    })?;
    let _ = state
        .coordinator
        .set_window_visible(&app, "settings", false, false, &saved.stealth);
    if let Some(onboarding) = app.get_webview_window("onboarding") {
        let _ = onboarding.center();
    }
    state
        .coordinator
        .set_window_visible(&app, "onboarding", true, true, &saved.stealth)?;
    let _ = app.emit_to("onboarding", "hud:onboarding-reset", ());
    info!("onboarding wizard restarted from preferences");
    Ok(())
}

fn next_settings_revision(state: &AppState) -> u64 {
    state
        .settings_revision
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        + 1
}

fn sanitize_and_validate(next: &AppSettings) -> Result<AppSettings, String> {
    if !skills::loader::is_valid_skill_id(&next.active_skill) {
        return Err("Invalid skill selection.".into());
    }
    let clean = config::settings::sanitize_settings_ranges(next.clone());
    ai::custom_request::check_routes(&clean.routes)?;
    Ok(clean)
}

/// Runs a settings mutation assuming `lifecycle` is ALREADY held by the caller.
/// Never lock `lifecycle` again inside (std::sync::Mutex is not reentrant).
/// Saves to disk first under the settings lock, then updates memory atomically.
pub(crate) fn mutate_settings_under_lifecycle(
    app: &AppHandle,
    state: &AppState,
    mutate: impl FnOnce(&mut AppSettings),
) -> Result<AppSettings, String> {
    let mut guard = state.settings.lock().map_err(|_| "Settings unavailable.")?;
    let mut next = guard.clone();
    mutate(&mut next);
    let next = sanitize_and_validate(&next)?;
    let mut next = next;
    next.settings_revision = next_settings_revision(state);
    save_settings(app, &next)?;
    *guard = next.clone();
    drop(guard);
    let _ = app.emit("hud:settings-updated", &next);
    Ok(next)
}

/// Locks `lifecycle` and applies a settings mutation atomically (memory + disk + revision).
pub(crate) fn mutate_settings_locked(
    app: &AppHandle,
    state: &AppState,
    mutate: impl FnOnce(&mut AppSettings),
) -> Result<AppSettings, String> {
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    mutate_settings_under_lifecycle(app, state, mutate)
}

/// Full settings replacement under `lifecycle`. Returns the SAVED settings (normalized,
/// with monotonic revision) so callers broadcast memory/disk-identical state.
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
    let mut next = sanitize_and_validate(next)?;
    next.settings_revision = next_settings_revision(state);

    let (prev, shortcuts_changed, listener_differs, restores_cloud, routes_changed, local_changed) = {
        let mut guard = state.settings.lock().map_err(|_| "Settings unavailable.")?;
        save_settings(app, &next)?;
        let local_changed = guard.local_only != next.local_only;
        let routes_changed = guard.image_policy != next.image_policy || guard.routes != next.routes;
        let shortcuts_changed = guard.shortcuts != next.shortcuts;
        let listener_differs = guard.listener_settings_differ(&next);
        let restores_cloud = guard.restores_cloud_voice(&next);
        let prev = std::mem::replace(&mut *guard, next.clone());
        (
            prev,
            shortcuts_changed,
            listener_differs,
            restores_cloud,
            routes_changed || local_changed,
            local_changed,
        )
    };

    if local_changed && next.local_only {
        state.work.cancel_all();
    } else if routes_changed {
        state.work.cancel_answers();
    }
    if local_changed && next.local_only {
        state.download_control.cancel();
        let _ = state.updater.cancel_download(app);
    }
    if shortcuts_changed {
        register_global_shortcuts(app);
    }
    if restores_cloud {
        // Lifting a network restriction is not consent to upload a running
        // microphone. Require a fresh start with the restored cloud engine.
        let _ = state.pipeline.abort_listening();
        let _ = app.emit("hud:listening-changed", false);
    } else if listener_differs {
        restart_listener_with(app, state, &next.effective());
    }
    let _ = prev;
    Ok(next)
}

#[tauri::command(async)]
pub fn update_settings(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    next: AppSettings,
) -> Result<StealthStatus, String> {
    // `pill` changes audio source, skill and language from its dropdowns.
    require_window(&window, &["settings", "pill"])?;
    let before_stealth = state
        .settings
        .lock()
        .map(|s| s.stealth.clone())
        .unwrap_or_default();
    let saved = replace_settings(&app, &state, &next)?;
    let stealth = if stealth_hw_changed(&before_stealth, &saved.stealth) {
        state
            .coordinator
            .apply_stealth_to_all(&app, &saved.stealth)?
    } else {
        state.coordinator.current_stealth_status(&saved.stealth)
    };
    let _ = app.emit("hud:settings-updated", &saved);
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    provider: String,
    mut api_key: String,
) -> Result<HashMap<String, bool>, String> {
    require_window(&window, &["settings", "onboarding"])?;
    if api_key.trim().is_empty() || !is_known_key_provider(&provider) {
        secrets::zeroize_string(&mut api_key);
        return Err("Enter a key for a known provider. Use Remove saved key to delete one.".into());
    }
    if provider == "azure_region" && !stt::cloud_stt::is_valid_azure_region(api_key.trim()) {
        secrets::zeroize_string(&mut api_key);
        return Err("Invalid Azure region. Use a lowercase region name such as eastus.".into());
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    provider: String,
) -> Result<HashMap<String, bool>, String> {
    require_window(&window, &["settings", "onboarding"])?;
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<HudVisibilitySnapshot, String> {
    require_window(&window, &["pill", "answer", "onboarding"])?;
    let stealth = state
        .settings
        .lock()
        .map(|s| s.stealth.clone())
        .unwrap_or_default();
    state.coordinator.toggle_all_visibility(&app, &stealth)
}

/// Called with `lifecycle` held. Turns Auto-Watch off through the locked settings
/// helper without re-locking `lifecycle`.
fn stop_auto_watch(app: &AppHandle, state: &AppState) {
    let enabled = state
        .settings
        .lock()
        .map(|s| s.live_watch_enabled)
        .unwrap_or(false);
    if enabled {
        let _ = mutate_settings_under_lifecycle(app, state, |s| {
            s.live_watch_enabled = false;
        });
    }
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    paused: bool,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer", "settings"])?;
    privacy_pause(&app, &state, paused)
}

pub(crate) fn execute_panic_wipe(
    app: &AppHandle,
    state: &AppState,
) -> Result<HudVisibilitySnapshot, String> {
    // Serialize with start_listening / open_snipper so an in-flight window open
    // cannot re-show overlays after panic finishes hiding them.
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.work.cancel_all();
    // Drop queued audio instead of the graceful drain, which can send speech to a cloud STT.
    let _ = state.pipeline.abort_listening();
    stop_auto_watch(app, state);
    state.pipeline.clear_history();
    let chats_snapshot = if let Ok(mut chats) = state.chats.lock() {
        chats.reset_all_sessions();
        let snapshot = chats.clone();
        drop(chats);
        Some(snapshot)
    } else {
        None
    };
    if let Some(snapshot) = chats_snapshot {
        let _ = persist_chats(app, state, &snapshot, true);
        let _ = app.emit("hud:chats-updated", &snapshot);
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<HudVisibilitySnapshot, String> {
    require_window(&window, &["pill", "answer", "settings"])?;
    execute_panic_wipe(&app, &state)
}

#[tauri::command(async)]
pub fn toggle_click_through(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<StealthStatus, String> {
    require_window(&window, &["pill", "answer", "onboarding"])?;
    let saved = mutate_settings_locked(&app, &state, |s| {
        s.stealth.click_through = !s.stealth.click_through;
    })?;
    state.coordinator.apply_stealth_to_all(&app, &saved.stealth)
}

#[tauri::command]
pub fn set_pill_popover(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    expanded: bool,
) -> Result<(), String> {
    require_window(&window, &["pill"])?;
    state.coordinator.set_pill_popover(&app, expanded)
}

#[tauri::command]
pub fn set_pill_banner(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    open: bool,
) -> Result<(), String> {
    require_window(&window, &["pill"])?;
    state.coordinator.set_pill_banner(&app, open)
}

#[tauri::command]
pub fn open_answer_deck(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    if state.work.paused() {
        return Err("Processing is paused. Resume before opening answers.".into());
    }
    let gap = state.settings.lock().map(|s| s.window_gap_px).unwrap_or(10);
    // Explicit user click on pill/answer opens the deck (and re-shows master HUD if needed).
    if !state.coordinator.snapshot().hud_visible {
        let stealth = state
            .settings
            .lock()
            .map(|s| s.stealth.clone())
            .unwrap_or_default();
        state.coordinator.toggle_all_visibility(&app, &stealth)?;
    }
    state.coordinator.open_answer_deck(&app, gap)
}

#[tauri::command]
pub fn close_answer_deck(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    state.coordinator.close_answer_deck(&app)
}

/// Shared implementation used by both IPC and the global Snip hotkey.
pub(crate) fn open_snipper_inner(app: AppHandle, state: &AppState) -> Result<(), String> {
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
pub fn open_snipper(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    open_snipper_inner(app, &state)
}

#[tauri::command]
pub fn close_snipper(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer", "snipper"])?;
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
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    open: Option<bool>,
    tab: Option<String>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer", "settings", "onboarding"])?;
    if open == Some(true) && state.work.paused() {
        return Err("Processing is paused. Resume before opening Preferences.".into());
    }
    if let Some(target_tab) = tab.filter(|t| !t.trim().is_empty()) {
        let _ = app.emit_to("settings", "hud:settings-tab", target_tab);
    }
    toggle_settings_surface(&app, &state, open)
}

#[tauri::command]
pub fn is_settings_shortcut_registered(window: WebviewWindow) -> Result<bool, String> {
    require_window(&window, ALL_WINDOWS)?;
    Ok(SETTINGS_HOTKEY_REGISTERED.load(Ordering::Acquire))
}

#[tauri::command]
pub fn set_input_focus_unlock(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    window_label: String,
    unlocked: bool,
) -> Result<StealthStatus, String> {
    require_window(&window, &["pill", "answer"])?;
    if window_label != window.label() {
        return Err("A window can only change focus unlock for itself.".into());
    }
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    state
        .coordinator
        .set_input_focus_unlock(&app, &window_label, &settings, unlocked)
}

#[tauri::command]
pub fn begin_window_drag(window: WebviewWindow, state: State<AppState>) -> Result<(), String> {
    require_window(&window, &["pill", "answer", "settings", "onboarding"])?;
    state.coordinator.begin_window_drag(&window)
}

#[tauri::command(async)]
pub fn complete_onboarding(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    next: AppSettings,
) -> Result<(), String> {
    require_window(&window, &["onboarding"])?;
    let mut final_settings = next;
    final_settings.onboarding_completed = true;
    let saved = replace_settings(&app, &state, &final_settings)?;
    state
        .coordinator
        .set_window_visible(&app, "onboarding", false, false, &saved.stealth)?;
    let _ = state.coordinator.apply_stealth_to_all(&app, &saved.stealth);
    let _ = app.emit("hud:settings-updated", &saved);
    Ok(())
}

#[tauri::command]
pub fn start_listening(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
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
pub fn stop_listening(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    let _guard = state
        .lifecycle
        .lock()
        .map_err(|_| "Controls unavailable.")?;
    state.pipeline.stop_listening()?;
    let _ = app.emit("hud:listening-changed", false);
    info!("live audio listening stopped");
    Ok(())
}
