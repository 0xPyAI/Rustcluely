use crate::*;

#[tauri::command]
pub fn quit_app(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["settings"])?;
    let _ = state.pipeline.stop_listening();
    platform::windows::evasion::schedule_run_dir_cleanup();
    // Fallback so an event-loop shutdown delay cannot leave the app running.
    static QUIT_SPAWNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !QUIT_SPAWNED.swap(true, Ordering::SeqCst) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(2));
            std::process::exit(0);
        });
    }
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn get_update_state(
    window: WebviewWindow,
    state: State<AppState>,
) -> Result<AppUpdateState, String> {
    require_window(&window, &["pill", "settings"])?;
    Ok(state.updater.snapshot())
}

#[tauri::command]
pub async fn check_for_update(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateState, String> {
    require_window(&window, &["settings"])?;
    let job = state.network()?;
    job.run(async { Ok(state.updater.check_for_update(&app, false).await) })
        .await
}

#[tauri::command]
pub async fn install_app_update(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateState, String> {
    require_window(&window, &["settings"])?;
    let pipeline = Arc::clone(&state.pipeline);
    let _job = state.network()?;
    let install_attempted = AtomicBool::new(false);
    let result = state
        .updater
        .install_update(&app, || {
            install_attempted.store(true, Ordering::SeqCst);
            let _ = pipeline.stop_listening();
            let _ = app.emit("hud:listening-changed", false);
        })
        .await;
    // Once the installer starts, the plugin exits the app. Back here after `before_install`
    // means the installer did not start, but the plugin had already hidden every window.
    if install_attempted.load(Ordering::SeqCst) {
        let stealth = state
            .settings
            .lock()
            .map(|s| s.stealth.clone())
            .unwrap_or_default();
        let _ = state.coordinator.reshow_after_external_hide(&app, &stealth);
    }
    result
}

#[tauri::command]
pub fn cancel_app_update(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<AppUpdateState, String> {
    require_window(&window, &["settings"])?;
    Ok(state.updater.cancel_download(&app))
}
