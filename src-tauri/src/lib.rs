#[cfg(not(target_os = "windows"))]
compile_error!("Rustcluely supports Windows only.");

pub mod ai;
mod commands;
pub mod config;
pub mod logger;
pub mod pipeline;
pub mod platform;
mod shortcuts;
pub mod skills;
pub mod stt;
pub mod updater;
mod voice_autosend;
pub mod window_coordinator;
mod work;

use commands::answer::*;
use commands::chats::*;
use commands::integrations::*;
use commands::system::*;
use commands::typer::*;
use commands::updater::*;
use commands::voice::*;
use config::settings::ImagePolicy;
use skills::profile::ProfileSelection;
use work::{Job, Work};

use ai::providers::verify_provider_api_key;
use ai::router::StreamDelta;
use config::chats::{
    ChatSession, ChatStore, StoredAnswerEntry, load_chats, now_ms, replay_prompt_text, save_chats,
};
use config::secrets;
use config::settings::{AppSettings, LlmProviderId, WhisperModelId, load_settings};
use logger::LogEntry;
use pipeline::{CaptureSummary, PipelineRuntime, PromptRunInput};
use platform::traits::{CaptureRect, KeyTyper, StealthStatus, TyperOptions};
use serde::Serialize;
use skills::profile::{CandidateProfile, load_profile, save_profile};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use stt::whisper::{DownloadControl, ModelDownloadProgress, WhisperModelSpec};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tracing::{error, info, warn};
use tracing_subscriber::prelude::*;
use updater::{AppUpdateState, UpdaterRuntime};
use window_coordinator::{HudVisibilitySnapshot, WindowCoordinator, stealth_hw_changed};

use platform::windows::typer::WindowsKeyTyper;

/// Monotonic revision source for settings writes. Incremented under `lifecycle` lock.
pub struct AppState {
    pub settings: Mutex<AppSettings>,
    pub settings_revision: std::sync::atomic::AtomicU64,
    work: Work,
    lifecycle: Mutex<()>,
    storage_warning: Mutex<Option<String>>,
    purge_pending: AtomicBool,
    pub profile: Mutex<CandidateProfile>,
    pub chats: Mutex<ChatStore>,
    pub github_stats_cache: Mutex<Option<(std::time::Instant, GitHubRepoStats)>>,
    pub coordinator: WindowCoordinator,
    pub pipeline: Arc<PipelineRuntime>,
    pub download_control: DownloadControl,
    pub active_download: AtomicBool,
    active_benchmark: AtomicBool,
    pub updater: UpdaterRuntime,
    shortcuts: Mutex<Vec<shortcuts::Status>>,
    pub typer: WindowsKeyTyper,
}

impl AppState {
    fn effective(&self) -> Result<AppSettings, String> {
        Ok(self
            .settings
            .lock()
            .map_err(|_| "Settings unavailable.")?
            .effective())
    }

    fn network(&self) -> Result<Job, String> {
        let job = self.work.background()?;
        if self.effective()?.local_only {
            return Err("Local only is on. Network access is disabled.".into());
        }
        Ok(job)
    }

    fn provider_client(
        &self,
        provider: LlmProviderId,
        base: Option<&str>,
    ) -> Result<(Job, &reqwest::Client), String> {
        let job = self.work.background()?;
        let local = ai::router::local_endpoint(provider, base);
        if !local && self.effective()?.local_only {
            return Err("Local only is on. Choose a loopback endpoint.".into());
        }
        Ok((
            job,
            if local {
                &self.pipeline.local_client
            } else {
                &self.pipeline.http_client
            },
        ))
    }

    fn begin_answer(
        &self,
        id: &str,
        session: Option<String>,
    ) -> Result<(Job, String, AppSettings), String> {
        if id.is_empty() || id.len() > 128 || !id.is_ascii() {
            return Err("Invalid request id.".into());
        }
        let (job, target) = {
            let chats = self.chats.lock().map_err(|_| "Chat storage unavailable.")?;
            let target = session.unwrap_or_else(|| chats.active_session_id.clone());
            let chat = chats
                .sessions
                .iter()
                .find(|s| s.id == target)
                .ok_or("Chat no longer exists.")?;
            if chat.entries.iter().any(|e| e.id == id) {
                return Err("Duplicate request.".into());
            }
            (self.work.begin(id, Some(&target))?, target)
        };
        let settings = self.effective()?;
        if let Some(err) =
            ai::router::ai_routes_readiness_error_with(&settings.routes, |provider| {
                !settings.local_only && secrets::has_api_key(ai::router::provider_name(provider))
            })
        {
            return Err(if settings.local_only {
                "Local only is on. Enable Ollama or a Custom endpoint on this PC.".to_string()
            } else {
                err
            });
        }
        Ok((job, target, settings))
    }
}

struct ActiveFlagGuard<'a>(&'a AtomicBool);

impl Drop for ActiveFlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepoStats {
    pub stars: u64,
    pub downloads: u64,
    pub forks: u64,
    pub repo_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBootstrapPayload {
    pub paused: bool,
    pub storage_warning: Option<String>,
    pub os: &'static str,
    pub brand_name: String,
    pub brand_handle: String,
    pub voice_shortcut: Option<String>,
    pub shortcut_status: Vec<shortcuts::Status>,
    pub settings: AppSettings,
    pub stealth: StealthStatus,
    pub visibility: HudVisibilitySnapshot,
    pub api_keys_configured: HashMap<String, bool>,
    pub chats: Vec<ChatSession>,
    pub active_chat_id: String,
    pub chat_revision: u64,
}

pub(crate) const ALL_WINDOWS: &[&str] = &["pill", "answer", "settings", "onboarding", "snipper"];

const KEY_PROVIDERS: [&str; 9] = [
    "gemini",
    "groq",
    "openrouter",
    "openai",
    "anthropic",
    "custom",
    "deepgram",
    "azure_speech",
    "azure_region",
];

fn is_known_key_provider(provider: &str) -> bool {
    KEY_PROVIDERS.contains(&provider)
}

/// Pure check of allowed caller window labels for a Tauri command.
pub(crate) fn require_window_label(label: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&label) {
        Ok(())
    } else {
        Err("This action is not available from this window. Open the relevant panel in Preferences."
            .to_string())
    }
}

/// Enforces which overlay window may invoke a command. Tauri injects `WebviewWindow`
/// from the caller; capabilities only cover core/plugin commands, not custom ones.
pub(crate) fn require_window(window: &WebviewWindow, allowed: &[&str]) -> Result<(), String> {
    require_window_label(window.label(), allowed)
}

/// Returns configured-provider flags. When Local only is on, it does not read
/// Credential Manager at all and reports all provider keys as absent.
fn key_presence_map(local_only: bool) -> HashMap<String, bool> {
    KEY_PROVIDERS
        .into_iter()
        .map(|provider| {
            let present = !local_only && secrets::has_api_key(provider);
            (provider.to_string(), present)
        })
        .collect()
}

/// Display name and handle passed to the web UI. The frontend bundle contains
/// no product-name literal; the Rust payload supplies it in normal mode only.
fn brand_identity(evasion: bool) -> (&'static str, &'static str) {
    if evasion {
        ("Assistant", "Assistant")
    } else {
        ("Rustcluely", "0xPyAI")
    }
}

fn build_bootstrap_payload(state: &AppState) -> AppBootstrapPayload {
    let settings = state.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let stealth = state.coordinator.current_stealth_status(&settings.stealth);
    let (chats, active_chat_id, chat_revision) = state
        .chats
        .lock()
        .map(|c| (c.sessions.clone(), c.active_session_id.clone(), c.revision))
        .unwrap_or_else(|_| {
            let def = ChatStore::default();
            (def.sessions, def.active_session_id, def.revision)
        });
    let shortcut_status = state
        .shortcuts
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let (brand_name, brand_handle) = brand_identity(settings.stealth.evasion_mode);
    let keys_configured = key_presence_map(settings.local_only);
    // Bind lock guards into locals so no lock is held while later struct fields
    // acquire coordinator locks.
    let storage_warning = state
        .storage_warning
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let visibility = state.coordinator.snapshot();
    AppBootstrapPayload {
        paused: state.work.paused(),
        storage_warning,
        os: std::env::consts::OS,
        brand_name: brand_name.to_string(),
        brand_handle: brand_handle.to_string(),
        voice_shortcut: shortcut_status
            .iter()
            .find(|s| s.id == "voice")
            .and_then(|s| s.registered.clone()),
        shortcut_status,
        settings,
        stealth,
        visibility,
        api_keys_configured: keys_configured,
        chats,
        active_chat_id,
        chat_revision,
    }
}

fn register_global_shortcuts(app: &AppHandle) {
    let state = app.state::<AppState>();
    let keys = state
        .settings
        .lock()
        .map(|s| s.shortcuts.clone())
        .unwrap_or_default();
    let gs = app.global_shortcut();
    if let Err(err) = gs.unregister_all() {
        warn!(error=%err, "Windows could not release the old shortcuts");
    }
    let next = shortcuts::bind(&keys, |action, shortcut| {
        gs.on_shortcut(shortcut, move |app_handle, pressed, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            let state = app_handle.state::<AppState>();
            if state.work.paused() && matches!(action, "voice" | "snap" | "snip") {
                return;
            }
            match action {
                "voice" => {
                    let _ = app_handle.emit("hud:shortcut-mic", ());
                }
                "pause" => {
                    let _ = privacy_pause(app_handle, &state, !state.work.paused());
                }
                "visibility" => {
                    let stealth = state
                        .settings
                        .lock()
                        .map(|s| s.stealth.clone())
                        .unwrap_or_default();
                    let _ = state
                        .coordinator
                        .toggle_all_visibility(app_handle, &stealth);
                }
                "panic" => {
                    // Windows reports AltGr as Ctrl+Alt, and AltGr+Q types "@" on German
                    // layouts: type the character instead of wiping the session.
                    if pressed.key == tauri_plugin_global_shortcut::Code::KeyQ
                        && platform::windows::altgr::retype_altgr_q()
                    {
                        return;
                    }
                    let _ = execute_panic_wipe(app_handle, &state);
                }
                "click_through" => {
                    if let Ok(saved) = mutate_settings_locked(app_handle, &state, |s| {
                        s.stealth.click_through = !s.stealth.click_through;
                    }) {
                        let _ = state
                            .coordinator
                            .apply_stealth_to_all(app_handle, &saved.stealth);
                    }
                }
                "snap" => {
                    let _ = app_handle.emit("hud:shortcut-snap", ());
                }
                "snip" => {
                    if let Err(error) =
                        open_snipper_inner(app_handle.clone(), &app_handle.state::<AppState>())
                    {
                        let _ = app_handle.emit_to("pill", "hud:feature-error", &error);
                    }
                }
                "chat_focus" => {
                    if state.work.paused() {
                        return;
                    }
                    let gap = state.settings.lock().map(|s| s.window_gap_px).unwrap_or(10);
                    if !state.coordinator.snapshot().hud_visible {
                        let stealth = state
                            .settings
                            .lock()
                            .map(|s| s.stealth.clone())
                            .unwrap_or_default();
                        let _ = state
                            .coordinator
                            .toggle_all_visibility(app_handle, &stealth);
                    }
                    let _ = state.coordinator.open_answer_deck(app_handle, gap);
                    let _ = app_handle.emit("hud:focus-followup", ());
                }
                "settings" => {
                    let _ = toggle_settings_surface(app_handle, &state, None);
                }
                _ => {}
            }
        })
        .map_err(|_| {
            "Windows could not register this shortcut. Try another combination.".to_string()
        })
    });
    SETTINGS_HOTKEY_REGISTERED.store(
        next.iter()
            .any(|s| s.id == "settings" && s.registered.is_some()),
        Ordering::Release,
    );
    *state.shortcuts.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
    let _ = app.emit("hud:shortcuts-changed", &next);
}

fn show_existing_instance(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        let stealth = state
            .settings
            .lock()
            .map(|s| s.stealth.clone())
            .unwrap_or_default();
        let restored = state
            .coordinator
            .ensure_hud_visible_on_relaunch(app, &stealth)
            .unwrap_or(false);
        if restored {
            info!("second instance suppressed; restored hidden HUD cleanly");
            return;
        }
    }
    info!("second instance suppressed cleanly without stealing focus");
}

pub fn run() {
    platform::windows::evasion::suppress_error_ui();
    #[cfg(feature = "stealth-test-hook")]
    if config::settings::handle_settings_roundtrip_cli() {
        return;
    }
    #[cfg(feature = "stealth-test-hook")]
    if platform::windows::stealth_probe::handle_wgc_probe_cli() {
        return;
    }
    if platform::windows::evasion::handle_launcher_cli() {
        return;
    }
    config::paths::migrate_legacy_install();
    let Some(instance) = platform::windows::evasion::launch_handoff() else {
        std::process::exit(0);
    };
    let listener = instance.listener();
    let env_filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // Release builds use the Windows subsystem (no console), so skip console fmt layer.
    let fmt_layer = if cfg!(debug_assertions) {
        Some(tracing_subscriber::fmt::layer().with_target(false))
    } else {
        None
    };
    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .with(logger::CaptureLogLayer)
        .init();

    let run_result = tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(move |app| {
            app.manage(instance);
            let listener_handle = app.handle().clone();
            listener.listen(move || {
                let app = listener_handle.clone();
                let _ = app.clone().run_on_main_thread(move || {
                    show_existing_instance(&app);
                });
            });
            // The signing configuration exists only in builds prepared by this project's publisher.
            let updates_enabled = app.config().plugins.0.contains_key("updater");
            if updates_enabled {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            let loaded = load_settings(app.handle());
            let profile = load_profile(app.handle());
            let (chats, storage_warning) = load_chats(app.handle());
            let local_data = config::paths::local_data_dir();
            logger::init_log_file(config::paths::log_file_path());
            let models_dir = local_data.join("models");

            let coordinator = WindowCoordinator::default();
            if let Err(err) = coordinator.initialize_hud(app.handle(), &loaded) {
                warn!(error = %err, "HUD initialization warning");
            }

            let pipeline = Arc::new(PipelineRuntime::new(models_dir));
            pipeline.set_history(chats.active_history_messages());
            pipeline.set_app_handle(app.handle().clone());
            let initial_settings_revision = loaded.settings_revision.max(1);
            app.manage(AppState {
                settings: Mutex::new(loaded),
                settings_revision: std::sync::atomic::AtomicU64::new(initial_settings_revision),
                work: Work::default(),
                lifecycle: Mutex::new(()),
                storage_warning: Mutex::new(storage_warning),
                purge_pending: AtomicBool::new(false),
                profile: Mutex::new(profile),
                chats: Mutex::new(chats),
                github_stats_cache: Mutex::new(None),
                coordinator,
                pipeline,
                download_control: DownloadControl::default(),
                active_download: AtomicBool::new(false),
                active_benchmark: AtomicBool::new(false),
                updater: UpdaterRuntime::new(env!("CARGO_PKG_VERSION"), updates_enabled),
                shortcuts: Mutex::new(Vec::new()),
                typer: WindowsKeyTyper::default(),
            });
            app.state::<AppState>()
                .pipeline
                .start_voice_auto_sender(app.handle().clone());
            register_global_shortcuts(app.handle());
            let startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(220)).await;
                let st = startup_handle.state::<AppState>();
                let current = st.settings.lock().map(|s| s.clone()).unwrap_or_default();
                st.coordinator
                    .ensure_startup_surfaces(&startup_handle, &current);

                if updates_enabled {
                    tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
                    if let Ok(job) = st.network() {
                        let _ = job
                            .run(async {
                                Ok(st.updater.check_for_update(&startup_handle, true).await)
                            })
                            .await;
                    }
                }
            });
            let whisper_idle = Arc::clone(&app.state::<AppState>().pipeline.whisper);
            let nemotron_idle = Arc::clone(&app.state::<AppState>().pipeline.nemotron);
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                interval.tick().await;
                loop {
                    interval.tick().await;
                    whisper_idle.unload_if_idle();
                    nemotron_idle.unload_if_idle();
                }
            });
            // Window subclassing for the WebView2 children must run on the UI thread so
            // newly created browser windows receive the accessibility blocker promptly.
            let hardening_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_millis(250));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    interval.tick().await;
                    if !platform::windows::stealth::evasion_is_enabled() {
                        continue;
                    }
                    let handle = hardening_handle.clone();
                    let _ = handle.clone().run_on_main_thread(move || {
                        platform::windows::evasion::harden_process_windows();
                    });
                }
            });
            // Verification hook: when HOST_EXIT_WHEN_FILE names a path, exit
            // through the normal event loop once that file exists. This lets
            // scripts test graceful exit without opening a debug port. Built
            // only with the stealth-test-hook feature, never in release packages.
            #[cfg(feature = "stealth-test-hook")]
            if let Ok(trigger_path) = std::env::var("HOST_EXIT_WHEN_FILE") {
                let exit_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        if std::path::Path::new(&trigger_path).exists() {
                            platform::windows::evasion::schedule_run_dir_cleanup();
                            exit_handle.exit(0);
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    }
                });
            }
            info!("HUD & Native Core active");
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label();
                if matches!(label, "settings" | "answer" | "snipper" | "onboarding") {
                    api.prevent_close();
                    let app = window.app_handle();
                    let state = app.state::<AppState>();
                    let stealth = state
                        .settings
                        .lock()
                        .map(|s| s.stealth.clone())
                        .unwrap_or_default();
                    let _ = state
                        .coordinator
                        .set_window_visible(app, label, false, false, &stealth);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            retry_chat_save,
            remove_provider_api_key,
            set_chat_profile,
            preview_chat_context,
            stop_answer,
            review_image,
            set_privacy_pause,
            get_github_repo_stats,
            update_settings,
            reset_settings_to_defaults,
            restart_onboarding,
            set_provider_api_key,
            toggle_hud_visibility,
            panic_wipe_hud,
            toggle_click_through,
            set_pill_popover,
            set_pill_banner,
            open_answer_deck,
            close_answer_deck,
            open_snipper,
            close_snipper,
            toggle_settings_window,
            is_settings_shortcut_registered,
            set_input_focus_unlock,
            begin_window_drag,
            complete_onboarding,
            start_listening,
            stop_listening,
            create_chat_session,
            select_chat_session,
            delete_chat_session,
            clear_session_history,
            capture_and_solve,
            ask_ai_prompt,
            solve_dropped_file,
            list_whisper_models,
            benchmark_voice_model,
            download_whisper_model,
            pause_whisper_download,
            resume_whisper_download,
            cancel_whisper_download,
            verify_provider_key,
            get_app_logs,
            clear_app_logs,
            log_frontend_event,
            open_external_url,
            test_ai_route,
            import_resume,
            get_candidate_profile,
            save_candidate_profile,
            list_provider_models,
            auto_type_text,
            start_tap_type,
            pause_auto_type,
            resume_auto_type,
            cancel_auto_type,
            quit_app,
            get_update_state,
            check_for_update,
            install_app_update,
            cancel_app_update
        ])
        .run(tauri::generate_context!());
    platform::windows::evasion::schedule_run_dir_cleanup();
    run_result.expect("error while running Rustcluely");
}

#[cfg(test)]
mod brand_tests {
    use super::{brand_identity, is_known_key_provider, key_presence_map};

    #[test]
    fn brand_identity_is_neutral_under_evasion_and_keeps_the_product_name_otherwise() {
        assert_eq!(brand_identity(true), ("Assistant", "Assistant"));
        assert_eq!(brand_identity(false), ("Rustcluely", "0xPyAI"));
    }

    #[test]
    fn local_only_key_presence_is_all_false_and_provider_validation_uses_no_store_reads() {
        let map = key_presence_map(true);
        assert_eq!(map.len(), 9);
        assert!(map.values().all(|present| !*present));
        assert!(is_known_key_provider("gemini"));
        assert!(is_known_key_provider("azure_region"));
        assert!(!is_known_key_provider("ollama"));
        assert!(!is_known_key_provider("unknown"));
    }

    #[test]
    fn window_allowlist_guard_only_accepts_listed_labels() {
        assert!(super::require_window_label("settings", &["settings", "onboarding"]).is_ok());
        assert!(super::require_window_label("onboarding", &["settings", "onboarding"]).is_ok());
        for denied in ["snipper", "pill", "answer", "unknown"] {
            assert!(super::require_window_label(denied, &["settings", "onboarding"]).is_err());
        }
    }
}
