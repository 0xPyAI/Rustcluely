use crate::*;

/// Called while the chat lock is held. A failed deletion must still purge old
/// backup copies when the next save succeeds.
pub(crate) fn persist_chats(app: &AppHandle, state: &AppState, chats: &ChatStore, purge: bool) {
    let purge = purge || state.purge_pending.load(Ordering::Acquire);
    let warning = save_chats(app, chats, purge).err();
    state
        .purge_pending
        .store(purge && warning.is_some(), Ordering::Release);
    let mut current = state
        .storage_warning
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if *current != warning {
        *current = warning;
        let _ = app.emit("hud:storage-warning", &*current);
    }
}

#[tauri::command(async)]
pub fn retry_chat_save(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let chats = state
        .chats
        .lock()
        .map_err(|_| "Chat storage is unavailable.")?;
    persist_chats(&app, &state, &chats, false);
    match state
        .storage_warning
        .lock()
        .map_err(|_| "Chat storage is unavailable.")?
        .clone()
    {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

#[tauri::command(async)]
pub fn set_chat_profile(
    app: AppHandle,
    state: State<AppState>,
    session_id: String,
    fields: ProfileSelection,
) -> Result<ChatStore, String> {
    let mut chats = state
        .chats
        .lock()
        .map_err(|_| "Chat storage is unavailable.")?;
    let chat = chats
        .sessions
        .iter_mut()
        .find(|c| c.id == session_id)
        .ok_or("Chat no longer exists.")?;
    if chat.profile_fields != fields {
        state.work.cancel_chat(&session_id);
        chat.profile_fields = fields;
        chats.revision += 1;
        persist_chats(&app, &state, &chats, false);
        let _ = app.emit("hud:chats-updated", &*chats);
    }
    Ok(chats.clone())
}

#[tauri::command]
pub fn stop_answer(state: State<AppState>, request_id: String) {
    state.work.cancel(&request_id);
}

#[tauri::command]
pub fn review_image(state: State<AppState>, request_id: String, allow: bool) -> Result<(), String> {
    state.work.decide(&request_id, allow)
}

pub(crate) fn sync_active_chat_history(state: &AppState, store: &ChatStore) {
    state.pipeline.set_history(store.active_history_messages());
}

/// After the active chat changes, Auto-Watch may send the current screen to that chat once.
pub(crate) fn switch_active_chat_history(state: &AppState, store: &ChatStore) {
    sync_active_chat_history(state, store);
    state.pipeline.reset_watch_baseline();
}

#[tauri::command(async)]
pub fn create_chat_session(app: AppHandle, state: State<AppState>) -> Result<ChatStore, String> {
    let snapshot = {
        let mut guard = state
            .chats
            .lock()
            .map_err(|_| "chats lock poisoned".to_string())?;
        guard.create_session();
        persist_chats(&app, &state, &guard, false);
        switch_active_chat_history(&state, &guard);
        guard.clone()
    };
    let _ = app.emit("hud:chats-updated", &snapshot);
    info!(session_id = %snapshot.active_session_id, "created new chat session");
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn select_chat_session(
    app: AppHandle,
    state: State<AppState>,
    session_id: String,
) -> Result<ChatStore, String> {
    let snapshot = {
        let mut guard = state
            .chats
            .lock()
            .map_err(|_| "chats lock poisoned".to_string())?;
        guard.select_session(&session_id)?;
        persist_chats(&app, &state, &guard, false);
        switch_active_chat_history(&state, &guard);
        guard.clone()
    };
    let _ = app.emit("hud:chats-updated", &snapshot);
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn delete_chat_session(
    app: AppHandle,
    state: State<AppState>,
    session_id: String,
) -> Result<ChatStore, String> {
    let snapshot = {
        let mut guard = state
            .chats
            .lock()
            .map_err(|_| "chats lock poisoned".to_string())?;
        guard.delete_session(&session_id)?;
        state.work.cancel_chat(&session_id);
        persist_chats(&app, &state, &guard, true);
        switch_active_chat_history(&state, &guard);
        guard.clone()
    };
    let _ = app.emit("hud:chats-updated", &snapshot);
    info!(deleted = %session_id, active = %snapshot.active_session_id, "deleted chat session");
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn clear_session_history(app: AppHandle, state: State<AppState>) {
    // Starts a fresh active chat while keeping previous stored chats accessible via < >.
    if let Ok(mut guard) = state.chats.lock() {
        guard.create_session();
        persist_chats(&app, &state, &guard, false);
        switch_active_chat_history(&state, &guard);
        let _ = app.emit("hud:chats-updated", &*guard);
    } else {
        state.pipeline.clear_history();
        let _ = app.emit("hud:history-cleared", ());
    }
    info!("started new chat session");
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionDeltaEvent<'a> {
    pub(crate) session_id: &'a str,
    #[serde(flatten)]
    pub(crate) delta: &'a StreamDelta,
}

pub(crate) fn emit_loading_answer_card(
    app: &AppHandle,
    state: &AppState,
    settings: &AppSettings,
    session_id: &str,
    request_id: &str,
    source: &str,
    preview_prompt: &str,
) {
    if let Ok(mut chats) = state.chats.lock() {
        if !chats.upsert_entry_init(
            session_id,
            StoredAnswerEntry {
                id: request_id.to_string(),
                prompt: preview_prompt.to_string(),
                model_prompt: String::new(),
                source: source.to_string(),
                skill_id: settings.active_skill.clone(),
                provider: None,
                model: None,
                latency_ms: None,
                ocr_elapsed_ms: None,
                content: String::new(),
                streaming: true,
                error: None,
                created_at: now_ms(),
            },
        ) {
            return;
        }
        let _ = app.emit("hud:chats-updated", &*chats);
    }
    let _ = state
        .coordinator
        .open_answer_deck(app, settings.window_gap_px);
    let payload = serde_json::json!({
        "sessionId": session_id,
        "requestId": request_id,
        "prompt": preview_prompt,
        "source": source,
        "skillId": settings.active_skill,
    });
    let _ = app.emit_to("answer", "hud:answer-init", payload);
}

pub(crate) fn emit_answer_error_delta(
    app: &AppHandle,
    state: &AppState,
    session_id: &str,
    request_id: &str,
    err: &str,
) {
    if let Ok(mut chats) = state.chats.lock() {
        if !chats.sessions.iter().any(|s| s.id == session_id) {
            return;
        }
        chats.finalize_entry(
            session_id,
            request_id,
            None,
            None,
            None,
            None,
            Some(err.to_string()),
        );
        persist_chats(app, state, &chats, false);
        let _ = app.emit("hud:chats-updated", &*chats);
    }
    let delta = StreamDelta {
        request_id: request_id.to_string(),
        kind: "error",
        provider: None,
        model: None,
        text: None,
        error: Some(err.to_string()),
        latency_ms: None,
    };
    let _ = app.emit_to(
        "answer",
        "hud:answer-delta",
        SessionDeltaEvent {
            session_id,
            delta: &delta,
        },
    );
}
