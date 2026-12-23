use crate::*;

const MAX_TYPER_CHARS: usize = 50_000;

fn check_typer_text(text: &str) -> Result<(), String> {
    if text.len() > MAX_TYPER_CHARS * 4 || text.chars().count() > MAX_TYPER_CHARS {
        return Err("Snippet is too long to auto-type (maximum 50,000 characters).".into());
    }
    if platform::windows::typer::build_typer_steps(text).is_empty() {
        return Err("Code snippet is empty: nothing to type.".to_string());
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TyperStateEvent {
    state: &'static str,
    typed_chars: usize,
    total_chars: usize,
    remaining_secs: Option<u8>,
}

#[tauri::command]
pub async fn auto_type_text(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    require_window(&window, &["answer"])?;
    check_typer_text(&text)?;
    let (wpm, trim_indent, delay_secs) = state
        .settings
        .lock()
        .map(|s| (s.typer_wpm, s.typer_trim_indent, s.typer_delay_secs.min(15)))
        .unwrap_or((88, true, 5));

    {
        let total_chars = platform::windows::typer::build_typer_steps(&text).len();
        let typer = state.typer.clone();
        let app_handle = app.clone();
        let text_for_fallback = text.clone();
        let expected_gen = {
            let _guard = state
                .lifecycle
                .lock()
                .map_err(|_| "Controls unavailable.")?;
            state.work.ready()?;
            if state.typer.is_active() {
                return Err("Auto-typer is already active.".to_string());
            }
            typer.reset()
        };

        if delay_secs > 0 {
            let mut aborted = false;
            for rem in (1..=delay_secs).rev() {
                let _ = app.emit(
                    "hud:typer-state",
                    TyperStateEvent {
                        state: "countdown",
                        typed_chars: 0,
                        total_chars,
                        remaining_secs: Some(rem),
                    },
                );
                // Check Esc every 10 ms, so a short tap during the countdown is not missed.
                for _ in 0..100 {
                    if typer.current_generation() != expected_gen || typer.is_aborted() {
                        aborted = true;
                        break;
                    }
                    if typer.should_skip_countdown() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                if aborted || typer.should_skip_countdown() {
                    break;
                }
            }
            if aborted || typer.current_generation() != expected_gen || typer.is_aborted() {
                typer.finish_if_gen(expected_gen);
                if typer.current_generation() == expected_gen {
                    let _ = app.emit(
                        "hud:typer-state",
                        TyperStateEvent {
                            state: "cancelled",
                            typed_chars: 0,
                            total_chars,
                            remaining_secs: None,
                        },
                    );
                }
                return Err("Auto-typing stopped".to_string());
            }
        }

        let res = tokio::task::spawn_blocking(move || {
            let mut last_state = "";
            let mut last_emit_chars = 0usize;
            typer.type_armed_with_gen(
                &text,
                &TyperOptions {
                    wpm,
                    trim_auto_indent: trim_indent,
                },
                expected_gen,
                |state_str, typed_chars, total_chars| {
                    // Emit on every state transition and periodically during typing to keep UI snappy.
                    if state_str != last_state
                        || typed_chars == total_chars
                        || typed_chars.saturating_sub(last_emit_chars) >= 8
                    {
                        last_state = state_str;
                        last_emit_chars = typed_chars;
                        let _ = app_handle.emit(
                            "hud:typer-state",
                            TyperStateEvent {
                                state: state_str,
                                typed_chars,
                                total_chars,
                                remaining_secs: None,
                            },
                        );
                    }
                },
            )
        })
        .await
        .map_err(|e| format!("typer task error: {e}"))?;

        if let Err(err) = res {
            return handle_typer_result(&app, err, &text_for_fallback);
        }
        Ok(())
    }
}

fn handle_typer_result(app: &AppHandle, err: String, fallback_text: &str) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if err.contains("Administrator") {
        let _ = app.clipboard().write_text(fallback_text);
        return Err(
            "Target window is running as Administrator (Windows UIPI blocks typing from standard apps). Snippet copied to clipboard: press Ctrl+V to paste, or run Rustcluely as Administrator."
                .to_string(),
        );
    }
    Err(err)
}

#[tauri::command]
pub async fn start_tap_type(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    require_window(&window, &["answer"])?;
    check_typer_text(&text)?;
    let trim_indent = state
        .settings
        .lock()
        .map(|s| s.typer_trim_indent)
        .unwrap_or(true);

    {
        let typer = state.typer.clone();
        let app_handle = app.clone();
        let text_for_fallback = text.clone();
        let expected_gen = {
            let _guard = state
                .lifecycle
                .lock()
                .map_err(|_| "Controls unavailable.")?;
            state.work.ready()?;
            if state.typer.is_active() {
                return Err(
                    "Auto-typer is already active. Stop it before starting another.".into(),
                );
            }
            typer.reset()
        };
        let res = tokio::task::spawn_blocking(move || {
            typer.run_tap_session(
                &text,
                trim_indent,
                expected_gen,
                |state_str, typed_chars, total_chars| {
                    let _ = app_handle.emit(
                        "hud:typer-state",
                        TyperStateEvent {
                            state: state_str,
                            typed_chars,
                            total_chars,
                            remaining_secs: None,
                        },
                    );
                },
            )
        })
        .await
        .map_err(|e| format!("tap-typer task error: {e}"))?;

        if let Err(err) = res {
            return handle_typer_result(&app, err, &text_for_fallback);
        }
        Ok(())
    }
}

#[tauri::command]
pub fn pause_auto_type(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["answer"])?;
    state.typer.pause();
    if state.typer.is_active() {
        let _ = app.emit(
            "hud:typer-state",
            TyperStateEvent {
                state: "paused",
                typed_chars: 0,
                total_chars: 0,
                remaining_secs: None,
            },
        );
    }
    Ok(())
}

#[tauri::command]
pub fn resume_auto_type(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["answer"])?;
    let was_paused = state.typer.is_paused();
    state.typer.skip_countdown();
    state.typer.resume();
    if was_paused && state.typer.is_active() {
        let _ = app.emit(
            "hud:typer-state",
            TyperStateEvent {
                state: "typing",
                typed_chars: 0,
                total_chars: 0,
                remaining_secs: None,
            },
        );
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_auto_type(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<(), String> {
    require_window(&window, &["answer"])?;
    state.typer.cancel();
    let _ = app.emit(
        "hud:typer-state",
        TyperStateEvent {
            state: "cancelled",
            typed_chars: 0,
            total_chars: 0,
            remaining_secs: None,
        },
    );
    Ok(())
}
