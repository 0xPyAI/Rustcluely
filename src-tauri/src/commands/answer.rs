use crate::*;

struct StreamDispatchRequest {
    session_id: String,
    request_id: String,
    preview_prompt: String,
    prompt: String,
    source: String,
    ocr_elapsed_ms: Option<u64>,
    image_jpeg: Option<Vec<u8>>,
}

#[tauri::command]
pub fn preview_chat_context(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    session_id: String,
) -> Result<serde_json::Value, String> {
    require_window(&window, &["answer", "pill"])?;
    let settings = state.effective()?;
    let (fields, history) = {
        let chats = state.chats.lock().map_err(|_| "Chat unavailable.")?;
        let chat = chats
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .ok_or("Chat no longer exists.")?;
        (chat.profile_fields, chats.history_messages_for(&session_id))
    };
    let profile = state
        .profile
        .lock()
        .map_err(|_| "Profile unavailable.")?
        .selected(fields);
    let system = skills::loader::resolve_system_prompt(
        Some(&app),
        &settings.active_skill,
        &settings.coding_language,
        Some(&profile.to_prompt_context()),
    );
    let history: Vec<_> = history
        .iter()
        .map(|m| serde_json::json!({"role":m.role,"text":m.text}))
        .collect();
    Ok(
        serde_json::json!({"system":system,"history":history,"destinations":ai::router::destinations(&settings.routes)}),
    )
}

async fn approve_image(
    app: &AppHandle,
    job: &Job,
    req: &StreamDispatchRequest,
    settings: &AppSettings,
    profile: &CandidateProfile,
) -> Result<(), String> {
    use base64::Engine;
    let Some(jpeg) = &req.image_jpeg else {
        return Ok(());
    };
    match settings.image_policy {
        ImagePolicy::TextOnly => return Err("Text only is on. No image was sent.".into()),
        ImagePolicy::Allow => return job.check(),
        ImagePolicy::Ask => {}
    }
    let (response, review_token) = job.review()?;
    let payload = serde_json::json!({
        "sessionId":req.session_id,"requestId":req.request_id,"reviewToken":review_token,"profile":profile,"prompt":req.prompt,
        "image":format!("data:image/jpeg;base64,{}",base64::engine::general_purpose::STANDARD.encode(jpeg)),
        "destinations":ai::router::destinations(&settings.routes),
    });
    app.emit_to("answer", "hud:image-review", payload)
        .map_err(|_| "Image preview unavailable. Nothing sent.")?;
    let result = job
        .run(async {
            match tokio::time::timeout(std::time::Duration::from_secs(90), response).await {
                Ok(Ok(true)) => Ok(()),
                Ok(Ok(false)) => Err("Image declined. Nothing sent.".into()),
                _ => Err("Image approval expired. Nothing sent.".into()),
            }
        })
        .await;
    let _ = app.emit_to("answer", "hud:image-review-closed", &req.request_id);
    result
}

async fn dispatch_answer_prompt(
    app: &AppHandle,
    state: &AppState,
    job: &Job,
    req: StreamDispatchRequest,
) -> Result<(), String> {
    // Routes are already normalized and `local_only`-filtered by `effective()`; let the
    // router filter enabled/usable routes and load each key once per attempt.
    let settings = state.effective()?;
    let (history_for_session, fields) = {
        let mut chats = state.chats.lock().map_err(|_| "Chat unavailable.")?;
        let fields = chats
            .sessions
            .iter()
            .find(|s| s.id == req.session_id)
            .ok_or("Chat no longer exists.")?
            .profile_fields;
        let hist = chats.history_messages_for(&req.session_id);
        chats.upsert_entry_init(
            &req.session_id,
            StoredAnswerEntry {
                id: req.request_id.clone(),
                prompt: req.preview_prompt.clone(),
                // Follow-ups replay this, not the short preview (and never an empty message).
                model_prompt: replay_prompt_text(&req.prompt, req.image_jpeg.is_some()),
                source: req.source.clone(),
                skill_id: settings.active_skill.clone(),
                provider: None,
                model: None,
                latency_ms: None,
                ocr_elapsed_ms: req.ocr_elapsed_ms,
                content: String::new(),
                streaming: true,
                error: None,
                created_at: now_ms(),
            },
        );
        let _ = app.emit("hud:chats-updated", &*chats);
        (hist, fields)
    };
    let profile = state
        .profile
        .lock()
        .map_err(|_| "Profile unavailable.")?
        .selected(fields);
    if job.check().is_ok() {
        let _ = state
            .coordinator
            .open_answer_deck_if_visible(app, settings.window_gap_px);
    }

    let mut init_payload = serde_json::json!({
        "sessionId": req.session_id,
        "requestId": req.request_id,
        "prompt": req.preview_prompt,
        "source": req.source,
        "skillId": settings.active_skill,
    });
    if let Some(ms) = req.ocr_elapsed_ms {
        init_payload["ocrElapsedMs"] = serde_json::json!(ms);
    }
    let _ = app.emit_to("answer", "hud:answer-init", init_payload);

    let target_session_id = req.session_id.clone();
    let request_id_copy = req.request_id.clone();
    let mut last_provider: Option<String> = None;
    let mut last_model: Option<String> = None;
    let mut last_latency: Option<u64> = None;
    let mut last_error: Option<String> = None;
    let mut partial_answer = String::new();
    let mut last_checkpoint = std::time::Instant::now();
    let mut checkpointed_len = 0usize;

    let stream_res = async {
        job.check()?;
        approve_image(app, job, &req, &settings, &profile).await?;
        job.run(state.pipeline.run_prompt_with_stream(
            app,
            &settings,
            &profile,
            PromptRunInput {
                request_id: req.request_id,
                prompt: req.prompt,
                image_jpeg: req.image_jpeg,
                history_override: Some(history_for_session),
            },
            job,
            |delta| {
                if job.check().is_err() {
                    return;
                }
                if delta.provider.is_some() {
                    last_provider = delta.provider.clone();
                }
                if delta.model.is_some() {
                    last_model = delta.model.clone();
                }
                if delta.latency_ms.is_some() {
                    last_latency = delta.latency_ms;
                }
                if let Some(err) = &delta.error {
                    last_error = Some(err.clone());
                }
                if delta.kind == "chunk"
                    && let Some(text) = &delta.text
                {
                    partial_answer.push_str(text);
                    // Save streamed text at a limited pace, so a crash keeps most of the answer.
                    if partial_answer.len().saturating_sub(checkpointed_len) >= 2_048
                        || last_checkpoint.elapsed() >= std::time::Duration::from_millis(1_500)
                    {
                        if let Ok(mut chats) = state.chats.lock()
                            && chats.checkpoint_entry(
                                &target_session_id,
                                &request_id_copy,
                                &partial_answer,
                            )
                        {
                            let _ = persist_chats(app, state, &chats, false);
                        }
                        last_checkpoint = std::time::Instant::now();
                        checkpointed_len = partial_answer.len();
                    }
                }
                let _ = app.emit_to(
                    "answer",
                    "hud:answer-delta",
                    SessionDeltaEvent {
                        session_id: &target_session_id,
                        delta: &delta,
                    },
                );
            },
        ))
        .await
    }
    .await;

    let (final_content, final_error) = match &stream_res {
        Ok(answer) => (Some(answer.clone()), None),
        // Keep the text that already streamed; a stream cut mid-answer used to blank the entry.
        Err(err) => (
            (!partial_answer.is_empty()).then_some(partial_answer),
            last_error.or_else(|| Some(err.clone())),
        ),
    };

    if let Ok(mut chats) = state.chats.lock() {
        if !chats.sessions.iter().any(|c| c.id == target_session_id) {
            return Err(work::STOPPED.into());
        }
        chats.finalize_entry(
            &target_session_id,
            &request_id_copy,
            last_provider,
            last_model,
            last_latency,
            final_content,
            final_error,
        );
        let _ = persist_chats(app, state, &chats, false);
        sync_active_chat_history(state, &chats);
        let _ = app.emit("hud:chats-updated", &*chats);
    }

    stream_res.map(|_| ())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn capture_and_solve(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    session_id: Option<String>,
    rect: Option<CaptureRect>,
    custom_prompt: Option<String>,
    skip_if_unchanged: bool,
) -> Result<CaptureSummary, String> {
    require_window(&window, &["pill", "answer", "snipper"])?;
    if let Some(custom) = custom_prompt.as_deref()
        && custom.chars().count() > 8_000
    {
        return Err("Custom instruction is too long (maximum 8,000 characters).".into());
    }
    // Serialize begin + snip geometry snapshot + hide with Panic Wipe. No `.await` while
    // holding `lifecycle`; inner continuation runs after the guard is dropped.
    let (job, target_session_id, settings, scale, origin_override) = {
        let lifecycle = state
            .lifecycle
            .lock()
            .map_err(|_| "Controls unavailable.")?;
        let (job, target_session_id, settings) = state.begin_answer(&request_id, session_id)?;
        if skip_if_unchanged && !settings.live_watch_enabled {
            return Err("Auto-Watch is off.".into());
        }
        let (scale, origin_override) = if rect.is_some() {
            let measured = app.get_webview_window("snipper").map(|w| {
                let s = w.scale_factor().unwrap_or(1.0);
                let pos = w.inner_position().ok().map(|p| (p.x, p.y));
                (s, pos)
            });
            // Hide synchronously on owning thread AFTER position snapshot, before BitBlt.
            // No fixed 90 ms sleep and no post-hide stale position read.
            let _ = state.coordinator.close_snipper(&app, &settings.stealth);
            measured.unwrap_or_else(|| {
                let s = app
                    .get_webview_window("pill")
                    .and_then(|w| w.scale_factor().ok())
                    .unwrap_or(1.0);
                (s, None)
            })
        } else {
            let s = app
                .get_webview_window("pill")
                .and_then(|w| w.scale_factor().ok())
                .unwrap_or(1.0);
            (s, None)
        };
        drop(lifecycle);
        (job, target_session_id, settings, scale, origin_override)
    };

    let source_kind = if rect.is_some() { "snip" } else { "screen" };
    if !skip_if_unchanged {
        let initial_preview = if rect.is_some() {
            "Capturing selected region and analyzing..."
        } else {
            "Capturing screen and analyzing..."
        };
        emit_loading_answer_card(
            &app,
            &state,
            &settings,
            &target_session_id,
            &request_id,
            source_kind,
            initial_preview,
        );
    }

    let pipeline = Arc::clone(&state.pipeline);
    let settings_for_cap = settings.clone();
    let stop = job.signal();
    let capture_res = job
        .run(async {
            tokio::task::spawn_blocking(move || {
                if *stop.borrow() {
                    return Err(work::STOPPED.into());
                }
                pipeline.capture_screen_for_solve(
                    scale,
                    rect,
                    origin_override,
                    &settings_for_cap,
                    skip_if_unchanged,
                )
            })
            .await
            .map_err(|e| format!("capture worker panicked: {e}"))
            .and_then(|r| r)
        })
        .await;

    let (summary, base_prompt, jpeg) = match capture_res {
        Ok(val) => val,
        Err(err) => {
            error!(source = source_kind, error = %err, "screen capture/OCR failed");
            if !skip_if_unchanged {
                emit_answer_error_delta(&app, &state, &target_session_id, &request_id, &err);
            }
            return Err(err);
        }
    };

    if skip_if_unchanged && jpeg.is_some() && settings.image_policy != ImagePolicy::Allow {
        let _ = app.emit("hud:watch-image-skipped", ());
        return Ok(CaptureSummary {
            skipped_unchanged: true,
            ..summary
        });
    }
    if summary.skipped_unchanged {
        return Ok(summary);
    }

    let final_prompt = match custom_prompt.filter(|p| !p.trim().is_empty()) {
        Some(custom) => format!("{custom}\n\n{base_prompt}"),
        None => base_prompt,
    };

    if let Err(err) = dispatch_answer_prompt(
        &app,
        &state,
        &job,
        StreamDispatchRequest {
            session_id: target_session_id,
            request_id: request_id.clone(),
            preview_prompt: summary.ocr_preview.clone(),
            prompt: final_prompt,
            source: source_kind.to_string(),
            ocr_elapsed_ms: summary.ocr_elapsed_ms,
            image_jpeg: jpeg,
        },
    )
    .await
    {
        error!(source = source_kind, error = %err, "AI solve dispatch failed");
        return Err(err);
    }

    Ok(summary)
}

/// Shared text-to-AI submission used by the interactive command and by backend
/// voice auto-send. Both use the normal answer session card, streaming and history.
pub(crate) async fn dispatch_text_prompt(
    app: &AppHandle,
    state: &AppState,
    request_id: String,
    session_id: Option<String>,
    prompt: String,
    source: String,
) -> Result<(), String> {
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("Prompt is empty.".into());
    }
    if prompt.chars().count() > crate::voice_autosend::MAX_VOICE_AUTO_PROMPT_CHARS {
        return Err("Prompt is too long (maximum 32,000 characters).".into());
    }
    let (job, target_session_id, _) = state.begin_answer(&request_id, session_id)?;
    let source_label: String = source.chars().take(32).collect();
    dispatch_answer_prompt(
        app,
        state,
        &job,
        StreamDispatchRequest {
            session_id: target_session_id,
            request_id,
            preview_prompt: prompt.clone(),
            prompt,
            source: source_label,
            ocr_elapsed_ms: None,
            image_jpeg: None,
        },
    )
    .await
}

#[tauri::command]
pub async fn ask_ai_prompt(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    session_id: Option<String>,
    prompt: String,
    source: Option<String>,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    dispatch_text_prompt(
        &app,
        &state,
        request_id,
        session_id,
        prompt,
        source.unwrap_or_else(|| "chat".to_string()),
    )
    .await
}

#[tauri::command]
pub async fn solve_dropped_file(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    request_id: String,
    session_id: Option<String>,
    path: String,
) -> Result<(), String> {
    require_window(&window, &["pill", "answer"])?;
    let (job, target_session_id, settings) = state.begin_answer(&request_id, session_id)?;
    emit_loading_answer_card(
        &app,
        &state,
        &settings,
        &target_session_id,
        &request_id,
        "screen",
        "Reading dropped file...",
    );
    let pipeline = Arc::clone(&state.pipeline);
    let drop_path = PathBuf::from(path);
    let stop = job.signal();
    let prepared = job
        .run(async {
            tokio::task::spawn_blocking(move || {
                if *stop.borrow() {
                    return Err(work::STOPPED.into());
                }
                pipeline.prepare_dropped_file_for_solve(&drop_path, &settings)
            })
            .await
            .map_err(|e| format!("drop worker panicked: {e}"))
            .and_then(|r| r)
        })
        .await;

    let prepared = match prepared {
        Ok(p) => p,
        Err(err) => {
            error!(error = %err, "dropped file solve failed");
            emit_answer_error_delta(&app, &state, &target_session_id, &request_id, &err);
            return Err(err);
        }
    };

    dispatch_answer_prompt(
        &app,
        &state,
        &job,
        StreamDispatchRequest {
            session_id: target_session_id,
            request_id,
            preview_prompt: prepared.preview,
            prompt: prepared.prompt,
            source: "screen".to_string(),
            ocr_elapsed_ms: prepared.ocr_elapsed_ms,
            image_jpeg: prepared.image_jpeg,
        },
    )
    .await
}
