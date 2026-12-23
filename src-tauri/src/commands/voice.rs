use crate::*;

#[tauri::command]
pub async fn benchmark_voice_model(
    window: WebviewWindow,
    state: State<'_, AppState>,
    model_id: WhisperModelId,
) -> Result<stt::benchmark::Measurement, String> {
    require_window(&window, &["settings", "onboarding"])?;
    let job = state.work.background()?;
    let live = {
        let _guard = state
            .lifecycle
            .lock()
            .map_err(|_| "Voice controls unavailable.")?;
        if state.pipeline.is_listening() || state.pipeline.is_draining() {
            return Err(
                "Stop listening and wait for the last voice turn before trying a sample.".into(),
            );
        }
        let live = state.effective()?.live_captions;
        if state.active_benchmark.swap(true, Ordering::AcqRel) {
            return Err("A voice sample is already running.".into());
        }
        // Unload warm pipeline models BEFORE benchmarking so benchmark does not
        // load a second full copy of model weights on top of cached RAM usage.
        state.pipeline.whisper.unload();
        state.pipeline.nemotron.unload();
        live
    };
    let _flag = ActiveFlagGuard(&state.active_benchmark);
    let dir = state.pipeline.models_dir.clone();
    tokio::task::spawn_blocking(move || stt::benchmark::measure(&dir, model_id, live, &job))
        .await
        .map_err(|e| format!("Voice sample failed. {e}"))?
}

#[tauri::command]
pub async fn list_whisper_models(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<WhisperModelSpec>, String> {
    require_window(&window, &["pill", "answer", "settings", "onboarding"])?;
    let engine = state.pipeline.whisper.clone();
    tokio::task::spawn_blocking(move || engine.list_models())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_whisper_model(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: WhisperModelId,
) -> Result<String, String> {
    require_window(&window, &["settings", "onboarding"])?;
    let job = state.network()?;
    if state
        .active_download
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Another offline voice model download is already in progress.".to_string());
    }
    let _download_guard = ActiveFlagGuard(&state.active_download);

    // Both windows can control the same download, even after the user leaves Setup.
    // Send changes in whole percentages and state rather than an IPC event per network chunk.
    let mut last_progress: Option<ModelDownloadProgress> = None;
    info!(?model_id, "starting offline voice model download");
    let path = job
        .run(state.pipeline.whisper.download_model(
            &state.pipeline.download_client,
            model_id,
            &state.download_control,
            |prog| {
                if last_progress.as_ref().is_some_and(|last| {
                    last.percent == prog.percent
                        && last.status == prog.status
                        && last.total_bytes == prog.total_bytes
                }) {
                    return;
                }
                for window in ["settings", "onboarding"] {
                    let _ = app.emit_to(window, "hud:voice-model-progress", &prog);
                }
                last_progress = Some(prog);
            },
        ))
        .await;
    let emit_cancelled = |last: Option<ModelDownloadProgress>| {
        let mut progress = last.unwrap_or_else(|| ModelDownloadProgress {
            model_id,
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 0,
            done: false,
            status: "downloading".to_string(),
            error: None,
        });
        progress.done = true;
        progress.status = "cancelled".to_string();
        progress.error = None;
        for window in ["settings", "onboarding"] {
            let _ = app.emit_to(window, "hud:voice-model-progress", &progress);
        }
    };
    // A privacy cancellation drops the download future before its own final
    // event. Clear progress in both windows, including the one that did not
    // invoke this command, and refresh installed model flags on failure too.
    if matches!(&path, Err(err) if err == work::STOPPED) {
        state.download_control.cancel();
        emit_cancelled(last_progress);
        let _ = app.emit(
            "hud:whisper-models-updated",
            state.pipeline.whisper.list_models(),
        );
    }
    let path = match path {
        Ok(path) => path,
        Err(err) => {
            let _ = app.emit(
                "hud:whisper-models-updated",
                state.pipeline.whisper.list_models(),
            );
            return Err(err);
        }
    };
    info!(?model_id, path = %path.display(), "offline voice model download complete");
    let _ = app.emit(
        "hud:whisper-models-updated",
        state.pipeline.whisper.list_models(),
    );
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn pause_whisper_download(window: WebviewWindow, state: State<AppState>) -> Result<(), String> {
    require_window(&window, &["settings", "onboarding"])?;
    state.download_control.pause();
    info!("offline voice model download paused");
    Ok(())
}

#[tauri::command]
pub fn resume_whisper_download(
    window: WebviewWindow,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["settings", "onboarding"])?;
    state.download_control.resume();
    info!("offline voice model download resumed");
    Ok(())
}

#[tauri::command]
pub fn cancel_whisper_download(
    window: WebviewWindow,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["settings", "onboarding"])?;
    state.download_control.cancel();
    info!("offline voice model download cancelled");
    Ok(())
}
