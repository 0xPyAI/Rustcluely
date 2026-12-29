pub mod gemini_live_worker;
mod speech_queue;
use crate::AppState;
use crate::platform::audio_queue::audio_channel;
use crate::voice_autosend::{VoiceAutoItem, run_voice_auto_loop};
use speech_queue::SpeechQueue;

use crate::ai::providers::{ChatMessage, InferenceRequest};
use crate::ai::router::{StreamDelta, run_with_failover};
use crate::config::chats::trim_history;
use crate::config::secrets;
use crate::config::settings::{AppSettings, AudioSourceMode, SttEngineMode};
use crate::platform::traits::{
    AudioCapture, AudioChunk, AudioSourceKind, CaptureRect, CapturedFrame, OcrEngine, ScreenGrabber,
};
use crate::skills::loader::resolve_system_prompt;
use crate::skills::profile::CandidateProfile;
use crate::stt::cloud_stt;
use crate::stt::nemotron::{NemotronEngine, TurnPart};
use crate::stt::vad::{AdaptiveRmsVad, SileroVadGgml, TurnAction, TurnDetector, VadScorer};
use crate::stt::whisper::{WhisperEngine, model_metadata};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tracing::warn;

use crate::platform::windows::{
    audio::WindowsAudioCapture,
    capture::{WindowsScreenGrabber, encode_frame_jpeg, frame_fingerprint},
    ocr::WindowsOcrEngine,
};
use crate::stt::gemini_live::GeminiLiveConfig;
use gemini_live_worker::{VoiceUpdate, run_gemini_live_worker};

const MAX_DROPPED_TEXT_BYTES: u64 = 512 * 1024;
const MAX_DROPPED_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

static NEXT_TRANSCRIPT_TURN: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DroppedFileKind {
    Text,
    Image,
}

#[derive(Debug, Clone)]
pub struct PreparedDropPrompt {
    pub preview: String,
    pub prompt: String,
    pub ocr_elapsed_ms: Option<u64>,
    pub image_jpeg: Option<Vec<u8>>,
}

/// Validates and classifies an OS-dropped file path by canonical lowercase extension.
pub fn classify_dropped_file(path: &Path) -> Result<DroppedFileKind, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "txt" | "md" | "markdown" | "json" | "csv" | "log" | "rs" | "py" | "ts" | "js" | "jsx"
        | "tsx" | "cpp" | "cc" | "c" | "h" | "hpp" | "java" | "go" | "cs" | "sql" | "yaml"
        | "yml" | "toml" | "sh" => Ok(DroppedFileKind::Text),
        "png" | "jpg" | "jpeg" | "webp" => Ok(DroppedFileKind::Image),
        "" => Err(
            "Dropped file has no extension; drop a .txt/.md/code file or PNG/JPEG/WEBP screenshot"
                .to_string(),
        ),
        other => Err(format!(
            "Unsupported dropped file `.{other}` (supported: text/code files and PNG/JPEG/WEBP images)"
        )),
    }
}

/// Reads a bounded UTF-8 text/code/resume file after validating extension and size.
pub fn read_dropped_text_file(path: &Path) -> Result<String, String> {
    if classify_dropped_file(path)? != DroppedFileKind::Text {
        return Err("Drop a UTF-8 text or markdown file (.txt, .md, code)".to_string());
    }
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed inspecting dropped file {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err("Dropped item is not a regular file".to_string());
    }
    if meta.len() > MAX_DROPPED_TEXT_BYTES {
        return Err(format!(
            "Dropped text file exceeds {} KB limit",
            MAX_DROPPED_TEXT_BYTES / 1024
        ));
    }
    std::fs::read_to_string(path).map_err(|e| format!("Failed reading UTF-8 text file: {e}"))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEventPayload {
    pub id: String,
    pub speaker: &'static str,
    pub text: String,
    pub is_final: bool,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSummary {
    pub skipped_unchanged: bool,
    pub used_ocr_fast_path: bool,
    pub ocr_elapsed_ms: Option<u64>,
    pub ocr_preview: String,
}

pub struct PipelineRuntime {
    /// Short requests (cloud STT, key checks) with a 90 s total limit.
    pub http_client: reqwest::Client,
    pub local_client: reqwest::Client,
    /// Streamed AI answers: no total limit, only connect and idle limits.
    pub stream_client: reqwest::Client,
    pub download_client: reqwest::Client,
    pub whisper: Arc<WhisperEngine>,
    pub nemotron: Arc<NemotronEngine>,
    pub models_dir: PathBuf,
    pub history: Mutex<Vec<ChatMessage>>,
    pub last_watch_hash: Mutex<Option<[u8; 32]>>,
    audio_worker: Mutex<Option<ActiveAudioPipeline>>,
    drain: Mutex<Option<tokio::task::AbortHandle>>,
    voice_generation: Arc<Mutex<u64>>,
    app_handle: Mutex<Option<AppHandle>>,
    voice_auto_tx: mpsc::UnboundedSender<VoiceAutoItem>,
    voice_auto_rx: Mutex<Option<mpsc::UnboundedReceiver<VoiceAutoItem>>>,
}

#[derive(Clone)]
struct VoiceSession {
    generation: Arc<Mutex<u64>>,
    id: u64,
}
impl VoiceSession {
    fn new(generation: &Arc<Mutex<u64>>) -> Self {
        Self {
            generation: generation.clone(),
            id: *generation.lock().unwrap_or_else(|e| e.into_inner()),
        }
    }
    fn valid(&self) -> bool {
        *self.generation.lock().unwrap_or_else(|e| e.into_inner()) == self.id
    }
    fn emit<T: Serialize + Clone>(&self, app: &AppHandle, name: &str, payload: T) {
        let active = self.generation.lock().unwrap_or_else(|e| e.into_inner());
        if *active == self.id {
            let _ = app.emit(name, payload);
        }
    }
}

/// Queues a finished STT turn for backend auto-send only if its voice session is
/// still current (panic stop and listener restarts invalidate old sessions).
fn enqueue_voice_auto_turn(
    tx: &mpsc::UnboundedSender<VoiceAutoItem>,
    session: &VoiceSession,
    text: &str,
) {
    let trimmed = text.trim();
    if !session.valid() || trimmed.is_empty() {
        return;
    }
    let _ = tx.send(VoiceAutoItem {
        generation: session.id,
        text: trimmed.to_string(),
    });
}

struct ActiveAudioPipeline {
    /// Shared with the Gemini Live worker, which stops it when the service refuses the session.
    capture: Arc<WindowsAudioCapture>,
    stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
    task: tauri::async_runtime::JoinHandle<()>,
}

pub struct PromptRunInput {
    pub request_id: String,
    pub prompt: String,
    pub image_jpeg: Option<Vec<u8>>,
    pub history_override: Option<Vec<ChatMessage>>,
}

/// Never route loopback data through a system proxy, redirect, or DNS override.
pub(crate) fn local_client(read_timeout: std::time::Duration) -> Result<reqwest::Client, String> {
    let loopback = [
        std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 0)),
    ];
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs("localhost", &loopback)
        .connect_timeout(crate::ai::providers::STREAM_CONNECT_TIMEOUT)
        .read_timeout(read_timeout)
        .build()
        .map_err(|err| err.to_string())
}

impl PipelineRuntime {
    pub fn new(models_dir: PathBuf) -> Self {
        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(90))
            .build()
            .expect("failed building reqwest HTTPS client");

        // A total timeout also covers the streamed body, so it cut long answers at 90 s. Only
        // fail when the connection cannot open or the stream stays silent for too long.
        let stream_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(crate::ai::providers::STREAM_CONNECT_TIMEOUT)
            .read_timeout(crate::ai::providers::STREAM_READ_TIMEOUT)
            .build()
            .expect("failed building reqwest AI streaming client");

        // Large GGML model downloads must not hit a 90s whole-request cap mid-stream.
        let download_client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(60))
            .build()
            .expect("failed building reqwest model download client");

        let (voice_auto_tx, voice_auto_rx) = mpsc::unbounded_channel::<VoiceAutoItem>();
        Self {
            http_client,
            local_client: local_client(crate::ai::providers::STREAM_READ_TIMEOUT)
                .expect("loopback client"),
            stream_client,
            download_client,
            whisper: Arc::new(WhisperEngine::new(models_dir.clone())),
            nemotron: Arc::new(NemotronEngine::new(&models_dir)),
            models_dir,
            history: Mutex::new(Vec::new()),
            last_watch_hash: Mutex::new(None),
            audio_worker: Mutex::new(None),
            drain: Mutex::new(None),
            voice_generation: Arc::new(Mutex::new(0)),
            app_handle: Mutex::new(None),
            voice_auto_tx,
            voice_auto_rx: Mutex::new(Some(voice_auto_rx)),
        }
    }

    pub fn set_app_handle(&self, app: AppHandle) {
        if let Ok(mut slot) = self.app_handle.lock() {
            *slot = Some(app);
        }
    }

    /// Starts the single backend voice auto-send worker. Safe to call once per process;
    /// extra calls do nothing because the receiver is taken.
    pub fn start_voice_auto_sender(&self, app: AppHandle) {
        let rx = self
            .voice_auto_rx
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(rx) = rx else {
            return;
        };
        let generation = Arc::clone(&self.voice_generation);
        tauri::async_runtime::spawn(run_voice_auto_loop(rx, generation, move |prompt| {
            let app = app.clone();
            async move {
                let state = app.state::<AppState>();
                // Paused: drop queued speech prompts rather than delaying them past resume.
                if state.work.ready().is_err() {
                    return;
                }
                let enabled = state
                    .settings
                    .lock()
                    .map(|s| s.voice_auto_send)
                    .unwrap_or(false);
                if !enabled {
                    return;
                }
                let session_id = state.chats.lock().ok().map(|c| c.active_session_id.clone());
                let request_id = crate::voice_autosend::next_auto_request_id();
                let result = crate::commands::answer::dispatch_text_prompt(
                    &app,
                    &state,
                    request_id,
                    session_id,
                    prompt,
                    "voice".to_string(),
                )
                .await;
                match result {
                    Ok(()) => {}
                    // Stopped/Pause cancellation is expected and already handled on the card.
                    Err(err)
                        if err == crate::work::STOPPED
                            || err.starts_with("Processing is paused") => {}
                    Err(err) => {
                        warn!(error = %err, "voice auto-send failed");
                        let _ = app.emit("hud:feature-error", err);
                    }
                }
            }
        }));
    }

    /// Replaces the model history. This runs after every answer, so it must not touch the
    /// Auto-Watch baseline: clearing it here made Auto-Watch send the same screen forever.
    pub fn set_history(&self, messages: Vec<ChatMessage>) {
        if let Ok(mut guard) = self.history.lock() {
            *guard = messages;
            trim_history(&mut guard);
        }
    }

    /// Lets Auto-Watch send the current screen once more, for example to a newly selected chat.
    pub fn reset_watch_baseline(&self) {
        if let Ok(mut hash) = self.last_watch_hash.lock() {
            *hash = None;
        }
    }

    pub fn clear_history(&self) {
        self.set_history(Vec::new());
        self.reset_watch_baseline();
    }

    pub fn push_history_turn(&self, user: String, assistant: String) {
        if let Ok(mut guard) = self.history.lock() {
            guard.push(ChatMessage {
                role: "user".to_string(),
                text: user,
            });
            guard.push(ChatMessage {
                role: "assistant".to_string(),
                text: assistant,
            });
            trim_history(&mut guard);
        }
    }

    pub fn snapshot_history(&self) -> Vec<ChatMessage> {
        self.history.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn start_listening(&self, app: AppHandle, settings: AppSettings) -> Result<(), String> {
        self.abort_listening()?;
        if settings.local_only && !matches!(settings.stt_engine, SttEngineMode::LocalWhisper) {
            return Err("Local only is on. Cloud speech engines are disabled.".to_string());
        }
        let session = VoiceSession::new(&self.voice_generation);

        // Pre-flight check voice backend readiness so the user gets immediate actionable feedback instead of silent failure.
        match settings.stt_engine {
            SttEngineMode::LocalWhisper => {
                if !self.whisper.is_installed(settings.whisper_model) {
                    let (filename, _, _) = model_metadata(settings.whisper_model);
                    return Err(format!(
                        "Offline voice model `{filename}` is missing or failed verification. Open Settings → Voice to download or repair it."
                    ));
                }
                if settings.whisper_model.is_nemotron() {
                    self.nemotron.check_ready(&settings.whisper_language)?;
                }
            }
            SttEngineMode::GroqWhisper if !secrets::has_api_key("groq") => {
                return Err("Groq Whisper needs a Groq API key in Settings -> AI Models (or switch to Offline Voice).".to_string());
            }
            SttEngineMode::Deepgram if !secrets::has_api_key("deepgram") => {
                return Err(
                    "Deepgram STT needs a Deepgram key in Settings -> Audio & Whisper.".to_string(),
                );
            }
            SttEngineMode::AzureRest
                if !secrets::has_api_key("azure_speech")
                    || !secrets::has_api_key("azure_region") =>
            {
                return Err(
                    "Azure Speech STT needs both an Azure Speech key and region in Settings -> Audio & Whisper."
                        .to_string(),
                );
            }
            _ => {}
        }

        // Gemini Live streams with the same key as the Gemini AI route. Move the key into
        // the config before any later error path, so Drop clears it if capture start fails.
        let gemini_live_config = match settings.stt_engine {
            SttEngineMode::GeminiLive => Some(GeminiLiveConfig::from_settings(
                secrets::load_api_key("gemini").ok_or_else(|| {
                    "Gemini Live needs a Gemini API key in Settings -> AI Models (or switch to Offline Voice).".to_string()
                })?,
                &settings,
            )),
            _ => None,
        };

        {
            let warning_session = session.clone();
            let warning_app = app.clone();
            let last_was = AtomicU64::new(0);
            let (tx, mut rx) = audio_channel(move || {
                let now = now_ms();
                let last = last_was.load(Ordering::Relaxed);
                if now.saturating_sub(last) > 5000
                    && last_was
                        .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                        .is_ok()
                {
                    warning_session.emit(&warning_app,"hud:audio-overload","Voice processing fell behind and some audio was lost. Turn off live captions or choose a faster model.");
                }
            });
            let (err_tx, mut err_rx) = mpsc::unbounded_channel::<(AudioSourceKind, String)>();
            let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
            let capture = Arc::new(WindowsAudioCapture::with_error_channel(tx, err_tx));
            let (mic_on, loopback_on) = match settings.audio_source_mode {
                AudioSourceMode::Mic => (true, false),
                AudioSourceMode::Loopback => (false, true),
                AudioSourceMode::Dual => (true, true),
            };
            capture.start(mic_on, loopback_on)?;

            if let Some(config) = gemini_live_config {
                let sources = [
                    (mic_on, AudioSourceKind::Microphone),
                    (loopback_on, AudioSourceKind::Loopback),
                ]
                .into_iter()
                .filter_map(|(on, source)| on.then_some(source))
                .collect();
                let voice_auto_tx = self.voice_auto_tx.clone();
                let emit = move |update: VoiceUpdate| match update {
                    VoiceUpdate::Line(line) => {
                        if line.is_final {
                            enqueue_voice_auto_turn(&voice_auto_tx, &session, &line.text);
                        }
                        session.emit(&app, "hud:transcript-line", line);
                    }
                    VoiceUpdate::Error(message) => {
                        session.emit(&app, "hud:audio-error", message);
                    }
                    VoiceUpdate::Stopped => {
                        session.emit(&app, "hud:listening-changed", false);
                    }
                };
                let worker_capture = Arc::clone(&capture);
                let stop_capture = move || {
                    tauri::async_runtime::spawn_blocking(move || {
                        let _ = worker_capture.stop();
                    });
                };
                let task = tauri::async_runtime::spawn(run_gemini_live_worker(
                    config,
                    sources,
                    rx,
                    err_rx,
                    stop_rx,
                    emit,
                    stop_capture,
                ));
                let mut guard = self.audio_worker.lock().map_err(|_| {
                    let _ = capture.stop();
                    "audio worker lock poisoned".to_string()
                })?;
                *guard = Some(ActiveAudioPipeline {
                    capture,
                    stop_tx: Some(stop_tx),
                    task,
                });
                return Ok(());
            }

            let mut active_channels = usize::from(mic_on) + usize::from(loopback_on);
            let whisper = Arc::clone(&self.whisper);
            let nemotron = Arc::clone(&self.nemotron);
            let http = self.http_client.clone();
            let silero_path = self.models_dir.join("ggml-silero-v5.1.2.bin");
            let voice_auto_tx = self.voice_auto_tx.clone();
            let task = tauri::async_runtime::spawn(async move {
                let load_scorer = || -> Box<dyn VadScorer> {
                    match SileroVadGgml::try_load(&silero_path) {
                        Ok(vad) => Box::new(vad),
                        Err(_) => Box::new(AdaptiveRmsVad::default()),
                    }
                };
                let mut mic = VoiceChannel::new(load_scorer(), settings.vad_silence_ms);
                let mut loopback = VoiceChannel::new(load_scorer(), settings.vad_silence_ms);
                for channel in [&mut mic, &mut loopback] {
                    channel
                        .detector
                        .set_caption_interval(settings.live_captions.then_some(900));
                }
                let mut queue = SpeechQueue::default();
                let mut pending: Option<
                    futures_util::future::BoxFuture<'_, Result<String, String>>,
                > = None;
                let mut current = (
                    AudioSourceKind::Microphone,
                    TurnPart::Final,
                    0,
                    std::time::Instant::now(),
                );
                let mut stopped = false;
                let mut errors_open = true;
                let mut last_error = None::<std::time::Instant>;
                loop {
                    if !session.valid() {
                        break;
                    }
                    if pending.is_none() {
                        if let Some(turn) = queue.next() {
                            current = (
                                turn.source,
                                turn.part,
                                turn.sequence,
                                std::time::Instant::now(),
                            );
                            pending = Some(Box::pin(transcribe_turn(
                                &whisper,
                                &nemotron,
                                &http,
                                &settings,
                                turn.source,
                                turn.sequence,
                                turn.samples,
                                turn.part,
                            )));
                        } else if stopped {
                            break;
                        }
                    }
                    // Poll capture and inference independently. A slow HTTP or CPU
                    // future never prevents VAD from completing the next turn.
                    let finish = tokio::select! {
                        biased;
                        _ = &mut stop_rx, if !stopped => true,
                        result = async {pending.as_mut().expect("pending inference").await}, if pending.is_some() => {
                            pending=None;
                            let (source,part,seq,started) = current;
                            let is_final=part==TurnPart::Final;
                            if !is_final {
                                let channel=if source==AudioSourceKind::Microphone {&mut mic} else {&mut loopback};
                                channel.detector.set_caption_interval(Some(speech_queue::next_interval(started.elapsed())));
                                if stopped || !queue.is_current(source,seq) { continue; }
                            }
                            match result {
                                Ok(text) if !text.is_empty() => {
                                    let id=if is_final {
                                        let turn_seq=NEXT_TRANSCRIPT_TURN.fetch_add(1,Ordering::AcqRel)+1;
                                        format!("turn-{turn_seq}")
                                    } else {
                                        format!("live-{}-{seq}",speaker_label(source))
                                    };
                                    let payload=TranscriptEventPayload {
                                        id,speaker:speaker_label(source),text:text.clone(),is_final,timestamp:now_ms(),
                                    };
                                    if is_final {
                                        enqueue_voice_auto_turn(&voice_auto_tx, &session, &text);
                                    }
                                    session.emit(&app,"hud:transcript-line",payload);
                                }
                                Err(err) if is_final => {
                                    warn!(error=%err,"final transcription failed");
                                    if last_error.is_none_or(|t|t.elapsed().as_secs()>=5) {
                                        last_error=Some(std::time::Instant::now());
                                        session.emit(&app,"hud:audio-error",err);
                                    }
                                }
                                _=>{}
                            }
                            false
                        }
                        maybe_err = err_rx.recv(), if !stopped && errors_open => {
                            if let Some((source,err))=maybe_err {
                                active_channels=active_channels.saturating_sub(1);
                                session.emit(&app,"hud:audio-error",format!("{} audio unavailable. {err}",speaker_label(source)));
                                if active_channels==0 {session.emit(&app,"hud:listening-changed",false);}
                            } else { errors_open=false; }
                            active_channels==0
                        }
                        maybe_chunk = rx.recv(), if !stopped => {
                            if let Some(chunk)=maybe_chunk {
                                let channel=if chunk.source==AudioSourceKind::Microphone {&mut mic} else {&mut loopback};
                                let lagging=caption_backlog_too_long(rx.queued_samples(chunk.source));
                                for action in channel.push(chunk.source,&chunk.samples) {
                                    if !queue.push(action,lagging) {rx.warn();}
                                }
                                // Drop an obsolete cloud caption. CPU calls cannot be
                                // preempted safely, so their late output is ignored above.
                                if pending.is_some() && current.1==TurnPart::Caption && settings.stt_engine!=SttEngineMode::LocalWhisper && !queue.is_current(current.0,current.2) {
                                    pending=None;
                                }
                                false
                            } else { true }
                        }
                    };
                    if finish {
                        stopped = true;
                        queue.clear_previews();
                        if current.1 == TurnPart::Caption
                            && settings.stt_engine != SttEngineMode::LocalWhisper
                        {
                            pending = None;
                        }
                        let mut turns = drain_queued_audio(
                            std::iter::from_fn(|| rx.try_recv().ok()),
                            &mut mic,
                            &mut loopback,
                        );
                        turns.extend(flush_open_turns(&mut mic, &mut loopback));
                        for (source, samples) in turns {
                            if !queue.push(TurnAction::FinalizeTurn { source, samples }, true) {
                                rx.warn();
                            }
                        }
                    }
                }
            });

            let mut guard = self.audio_worker.lock().map_err(|_| {
                task.abort();
                let _ = capture.stop();
                "audio worker lock poisoned".to_string()
            })?;
            *guard = Some(ActiveAudioPipeline {
                capture,
                stop_tx: Some(stop_tx),
                task,
            });
            Ok(())
        }
    }

    pub fn stop_listening(&self) -> Result<(), String> {
        let taken = self
            .audio_worker
            .lock()
            .map_err(|_| "audio worker lock poisoned".to_string())?
            .take();
        if let Some(mut worker) = taken {
            let _ = worker.capture.stop();
            if let Some(stop_tx) = worker.stop_tx.take() {
                // Signal worker to drain buffered speech via TurnDetector::drain() and exit cleanly.
                let _ = stop_tx.send(());
                let handle = worker.task;
                let abort = handle.inner().abort_handle();
                *self.drain.lock().map_err(|_| "Voice drain unavailable.")? = Some(abort.clone());
                let app_for_drain = self.app_handle.lock().ok().and_then(|h| h.clone());
                tauri::async_runtime::spawn(async move {
                    if tokio::time::timeout(std::time::Duration::from_secs(30), handle)
                        .await
                        .is_err()
                    {
                        abort.abort();
                        warn!("voice drain timed out");
                        if let Some(app) = app_for_drain {
                            let _ = app.emit(
                                "hud:audio-error",
                                "Voice stopped after a 30s drain timeout. Some final words may not have been transcribed.",
                            );
                            let _ = app.emit("hud:listening-changed", false);
                        }
                    }
                });
            } else {
                worker.task.abort();
            }
        }
        Ok(())
    }

    /// Panic stop: ends capture at once and drops queued audio without transcribing it, so no
    /// speech goes to a cloud STT after a panic.
    pub fn abort_listening(&self) -> Result<(), String> {
        *self
            .voice_generation
            .lock()
            .map_err(|_| "Voice session unavailable.")? += 1;
        if let Some(drain) = self
            .drain
            .lock()
            .map_err(|_| "Voice drain unavailable.")?
            .take()
        {
            drain.abort();
        }
        let taken = self
            .audio_worker
            .lock()
            .map_err(|_| "audio worker lock poisoned".to_string())?
            .take();
        if let Some(worker) = taken {
            worker.task.abort();
            let _ = worker.capture.stop();
        }
        Ok(())
    }

    /// True while a voice listener runs (its worker has not ended on its own).
    pub fn is_draining(&self) -> bool {
        self.drain
            .lock()
            .is_ok_and(|handle| handle.as_ref().is_some_and(|h| !h.is_finished()))
    }

    pub fn is_listening(&self) -> bool {
        self.audio_worker
            .lock()
            .map(|guard| {
                guard
                    .as_ref()
                    .is_some_and(|worker| !worker.task.inner().is_finished())
            })
            .unwrap_or(false)
    }

    pub async fn run_prompt_with_stream<F>(
        &self,
        app: &AppHandle,
        settings: &AppSettings,
        profile: &CandidateProfile,
        input: PromptRunInput,
        job: &crate::work::Job,
        mut on_delta: F,
    ) -> Result<String, String>
    where
        F: FnMut(StreamDelta),
    {
        let sys_prompt = resolve_system_prompt(
            Some(app),
            &settings.active_skill,
            &settings.coding_language,
            Some(&profile.to_prompt_context()),
        );
        let using_override = input.history_override.is_some();
        let history = input
            .history_override
            .unwrap_or_else(|| self.snapshot_history());
        let req = InferenceRequest {
            system_prompt: sys_prompt,
            history,
            user_prompt: input.prompt.clone(),
            image_jpeg: input.image_jpeg,
        };

        let mut full_answer = String::new();
        run_with_failover(
            if settings.local_only {
                &self.local_client
            } else {
                &self.stream_client
            },
            &settings.routes,
            &input.request_id,
            &req,
            job,
            settings.local_only,
            |delta| {
                if delta.kind == "chunk"
                    && let Some(t) = &delta.text
                {
                    full_answer.push_str(t);
                }
                on_delta(delta);
            },
        )
        .await?;

        if !using_override && !full_answer.is_empty() {
            self.push_history_turn(input.prompt, full_answer.clone());
        }
        Ok(full_answer)
    }

    pub fn capture_screen_for_solve(
        &self,
        scale_factor: f64,
        rect: Option<CaptureRect>,
        origin_override: Option<(i32, i32)>,
        settings: &AppSettings,
        skip_if_unchanged: bool,
    ) -> Result<(CaptureSummary, String, Option<Vec<u8>>), String> {
        let frame = WindowsScreenGrabber::with_scale_and_origin(scale_factor, origin_override)
            .capture_screen(rect)?;
        let hash = frame_fingerprint(&frame.rgba);

        if skip_if_unchanged
            && let Ok(guard) = self.last_watch_hash.lock()
            && guard.as_ref() == Some(&hash)
        {
            return Ok((
                CaptureSummary {
                    skipped_unchanged: true,
                    used_ocr_fast_path: false,
                    ocr_elapsed_ms: None,
                    ocr_preview: String::new(),
                },
                String::new(),
                None,
            ));
        }

        let analyzed = analyze_captured_frame(&frame, settings, "captured screen")?;
        // Only an Auto-Watch frame that was analyzed sets the baseline. A normal
        // question or a failed OCR leaves the next Auto-Watch check untouched.
        if skip_if_unchanged && let Ok(mut guard) = self.last_watch_hash.lock() {
            *guard = Some(hash);
        }
        Ok(analyzed)
    }

    /// Reads an OS-dropped image or text file and converts it into a structured AI prompt payload.
    pub fn prepare_dropped_file_for_solve(
        &self,
        path: &Path,
        settings: &AppSettings,
    ) -> Result<PreparedDropPrompt, String> {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("dropped-file");

        match classify_dropped_file(path)? {
            DroppedFileKind::Text => {
                let text = read_dropped_text_file(path)?;
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return Err(format!("Dropped file `{file_name}` is empty"));
                }
                // Bound the immediate prompt too (not only replay history) so a large
                // dropped text file cannot blow up context windows or token cost.
                const MAX_DROP_PROMPT_CHARS: usize = 60_000;
                let bounded: String = trimmed.chars().take(MAX_DROP_PROMPT_CHARS).collect();
                let prompt_body = if trimmed.chars().count() > MAX_DROP_PROMPT_CHARS {
                    format!(
                        "{bounded}\n\n[Note: dropped text truncated to the first {MAX_DROP_PROMPT_CHARS} characters.]"
                    )
                } else {
                    bounded
                };
                let snippet: String = trimmed.chars().take(120).collect();
                Ok(PreparedDropPrompt {
                    preview: format!("[File: {file_name}] {snippet}"),
                    prompt: format!(
                        "Analyze this dropped file (`{file_name}`) and provide a concise, actionable answer:\n\n{prompt_body}"
                    ),
                    ocr_elapsed_ms: None,
                    image_jpeg: None,
                })
            }
            DroppedFileKind::Image => {
                let meta = std::fs::metadata(path)
                    .map_err(|e| format!("Failed inspecting dropped image `{file_name}`: {e}"))?;
                if !meta.is_file() {
                    return Err("Dropped item is not a regular file".to_string());
                }
                if meta.len() > MAX_DROPPED_IMAGE_BYTES {
                    return Err(format!(
                        "Dropped image `{file_name}` exceeds {} MB limit",
                        MAX_DROPPED_IMAGE_BYTES / (1024 * 1024)
                    ));
                }
                let bytes = std::fs::read(path)
                    .map_err(|e| format!("Failed reading dropped image `{file_name}`: {e}"))?;
                // Strict pixel/dimension and allocation limits before decode so a tiny
                // compressed decompression bomb cannot expand into gigabytes of RGBA.
                let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes[..]));
                reader.set_format(
                    image::guess_format(&bytes)
                        .map_err(|e| format!("Dropped image `{file_name}` format unknown: {e}"))?,
                );
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(6_000);
                limits.max_image_height = Some(6_000);
                limits.max_alloc = Some(256 * 1024 * 1024);
                reader.limits(limits);
                let decoded = reader
                    .decode()
                    .map_err(|e| format!("Failed decoding dropped image `{file_name}` (dimension or size limit): {e}"))?
                    .to_rgba8();
                let frame = CapturedFrame {
                    width: decoded.width(),
                    height: decoded.height(),
                    scale_factor: 1.0,
                    rgba: decoded.into_raw(),
                };
                let (summary, prompt, image_jpeg) = analyze_captured_frame(
                    &frame,
                    settings,
                    &format!("dropped image `{file_name}`"),
                )?;
                let preview = if summary.ocr_preview.trim().is_empty() {
                    format!("[Image: {file_name}]")
                } else {
                    summary.ocr_preview
                };
                Ok(PreparedDropPrompt {
                    preview,
                    prompt,
                    ocr_elapsed_ms: summary.ocr_elapsed_ms,
                    image_jpeg,
                })
            }
        }
    }
}

fn use_ocr_text(text: &str, text_only: bool) -> bool {
    !text.trim().is_empty() && (text_only || text.len() >= 24)
}

fn analyze_captured_frame(
    frame: &CapturedFrame,
    settings: &AppSettings,
    source_label: &str,
) -> Result<(CaptureSummary, String, Option<Vec<u8>>), String> {
    let text_only = settings.image_policy == crate::config::settings::ImagePolicy::TextOnly;
    if text_only || settings.ocr_prefer_text_fast_path {
        match WindowsOcrEngine.extract_text(frame) {
            Ok(ocr) if use_ocr_text(&ocr.text, text_only) => {
                let preview = ocr.text.chars().take(120).collect::<String>();
                let prompt = format!(
                    "Analyze this extracted {source_label} content ({} lines, {}ms local OCR) and provide the best solution:\n\n{}",
                    ocr.line_count, ocr.elapsed_ms, ocr.text
                );
                return Ok((
                    CaptureSummary {
                        skipped_unchanged: false,
                        used_ocr_fast_path: true,
                        ocr_elapsed_ms: Some(ocr.elapsed_ms),
                        ocr_preview: preview,
                    },
                    prompt,
                    None,
                ));
            }
            Ok(_) | Err(_) if text_only => {
                return Err(
                    "Text only is on and local OCR found no usable text. No image was sent.".into(),
                );
            }
            Ok(ocr) => {
                let jpeg = encode_frame_jpeg(frame, 1600, 84)?;
                return Ok((
                    CaptureSummary {
                        skipped_unchanged: false,
                        used_ocr_fast_path: false,
                        ocr_elapsed_ms: Some(ocr.elapsed_ms),
                        ocr_preview: ocr.text,
                    },
                    format!("Analyze this {source_label} and solve or explain clearly."),
                    Some(jpeg),
                ));
            }
            Err(err) => {
                warn!(error = %err, "Windows.Media.Ocr fallback to JPEG vision");
            }
        }
    }

    let jpeg = encode_frame_jpeg(frame, 1600, 84)?;
    Ok((
        CaptureSummary {
            skipped_unchanged: false,
            used_ocr_fast_path: false,
            ocr_elapsed_ms: None,
            ocr_preview: String::new(),
        },
        format!("Analyze this {source_label} and solve or explain clearly."),
        Some(jpeg),
    ))
}

#[allow(clippy::too_many_arguments)]
async fn transcribe_turn(
    whisper: &Arc<WhisperEngine>,
    nemotron: &Arc<NemotronEngine>,
    http: &reqwest::Client,
    settings: &AppSettings,
    source: AudioSourceKind,
    sequence: u64,
    samples: Vec<f32>,
    part: TurnPart,
) -> Result<String, String> {
    if settings.local_only && !matches!(settings.stt_engine, SttEngineMode::LocalWhisper) {
        return Err("Local only is on. Cloud speech engines are disabled.".to_string());
    }
    match settings.stt_engine {
        SttEngineMode::LocalWhisper if settings.whisper_model.is_nemotron() => {
            let engine = Arc::clone(nemotron);
            tokio::task::spawn_blocking(move || {
                engine.transcribe_for_source(source, sequence, &samples, part)
            })
            .await
            .map_err(|e| format!("nemotron task join error: {e}"))?
        }
        SttEngineMode::LocalWhisper => {
            let engine = Arc::clone(whisper);
            let model_id = settings.whisper_model;
            let lang = settings.whisper_language.clone();
            tokio::task::spawn_blocking(move || engine.transcribe_pcm(model_id, &lang, &samples))
                .await
                .map_err(|e| format!("whisper task join error: {e}"))?
        }
        SttEngineMode::GroqWhisper => {
            let mut key = secrets::load_api_key("groq")
                .ok_or_else(|| "Missing Groq API key in Credential Manager".to_string())?;
            let result = cloud_stt::transcribe_cloud(
                http,
                SttEngineMode::GroqWhisper,
                &key,
                None,
                &settings.whisper_language,
                &samples,
            )
            .await;
            secrets::zeroize_string(&mut key);
            result
        }
        SttEngineMode::Deepgram => {
            let mut key = secrets::load_api_key("deepgram")
                .ok_or_else(|| "Missing Deepgram API key in Credential Manager".to_string())?;
            let result = cloud_stt::transcribe_cloud(
                http,
                SttEngineMode::Deepgram,
                &key,
                None,
                &settings.whisper_language,
                &samples,
            )
            .await;
            secrets::zeroize_string(&mut key);
            result
        }
        SttEngineMode::AzureRest => {
            let mut key = secrets::load_api_key("azure_speech")
                .ok_or_else(|| "Missing Azure Speech key in Credential Manager".to_string())?;
            let mut region = secrets::load_api_key("azure_region");
            let result = cloud_stt::transcribe_cloud(
                http,
                SttEngineMode::AzureRest,
                &key,
                region.as_deref(),
                &settings.whisper_language,
                &samples,
            )
            .await;
            secrets::zeroize_string(&mut key);
            if let Some(value) = region.as_mut() {
                secrets::zeroize_string(value);
            }
            result
        }
        SttEngineMode::GeminiLive => Err(
            "Gemini Live streams audio in its own worker and does not transcribe single turns"
                .to_string(),
        ),
    }
}

/// VAD frame size in samples (32 ms at 16 kHz).
const VAD_FRAME_SAMPLES: usize = 512;
/// When more queued audio than this (300 ms) waits, live captions are skipped until the voice
/// worker catches up. Final turns are kept within `SpeechQueue`'s bounded per-source budget;
/// if a final cannot be buffered, `rx.warn()` emits an audio-overload warning to the UI.
const MAX_CAPTION_BACKLOG_SAMPLES: usize = 16_000 * 3 / 10;

/// True when the exact sample count still queued is too long to spend time on a live caption now.
fn caption_backlog_too_long(queued_samples: usize) -> bool {
    queued_samples > MAX_CAPTION_BACKLOG_SAMPLES
}

/// One audio source in the voice worker: its unread samples, its VAD and its turn detector.
struct VoiceChannel {
    buf: Vec<f32>,
    scorer: Box<dyn VadScorer>,
    detector: TurnDetector,
}

impl VoiceChannel {
    fn new(scorer: Box<dyn VadScorer>, vad_silence_ms: u32) -> Self {
        Self {
            buf: Vec::with_capacity(1024),
            scorer,
            detector: TurnDetector::new(16_000, vad_silence_ms),
        }
    }

    /// Feeds samples through the VAD in full frames and returns the turn actions they cause.
    fn push(&mut self, source: AudioSourceKind, samples: &[f32]) -> Vec<TurnAction> {
        self.buf.extend_from_slice(samples);
        let mut actions = Vec::new();
        while self.buf.len() >= VAD_FRAME_SAMPLES {
            let action = {
                let frame = &self.buf[..VAD_FRAME_SAMPLES];
                let prob = self.scorer.speech_probability(frame);
                self.detector.push_frame(source, frame, prob)
            };
            self.buf.drain(..VAD_FRAME_SAMPLES);
            match action {
                TurnAction::None => {}
                action => actions.push(action),
            }
        }
        actions
    }
}

/// Stop drain: feeds the audio still queued and returns every turn that ends inside it. The
/// old drain dropped these turns, and the detector reset then hid them from `drain()` too.
fn drain_queued_audio(
    queued: impl IntoIterator<Item = AudioChunk>,
    mic: &mut VoiceChannel,
    loopback: &mut VoiceChannel,
) -> Vec<(AudioSourceKind, Vec<f32>)> {
    let mut turns = Vec::new();
    for chunk in queued {
        let channel = match chunk.source {
            AudioSourceKind::Microphone => &mut *mic,
            AudioSourceKind::Loopback => &mut *loopback,
        };
        for action in channel.push(chunk.source, &chunk.samples) {
            if let TurnAction::FinalizeTurn { source, samples } = action {
                turns.push((source, samples));
            }
        }
    }
    turns
}

/// Ends the utterances that are still open on both channels.
fn flush_open_turns(
    mic: &mut VoiceChannel,
    loopback: &mut VoiceChannel,
) -> Vec<(AudioSourceKind, Vec<f32>)> {
    [mic, loopback]
        .into_iter()
        .filter_map(|channel| match channel.detector.drain() {
            TurnAction::FinalizeTurn { source, samples } => Some((source, samples)),
            _ => None,
        })
        .collect()
}

fn speaker_label(source: AudioSourceKind) -> &'static str {
    match source {
        AudioSourceKind::Microphone => "you",
        AudioSourceKind::Loopback => "interviewer",
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks a frame as speech when it is loud, so tests can draw speech and silence.
    struct LoudIsSpeech;

    impl VadScorer for LoudIsSpeech {
        fn speech_probability(&mut self, frame_16khz: &[f32]) -> f32 {
            let peak = frame_16khz.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            if peak > 0.1 { 0.95 } else { 0.02 }
        }
        fn reset(&mut self) {}
    }

    fn channel() -> VoiceChannel {
        VoiceChannel::new(Box::new(LoudIsSpeech), 1800)
    }

    fn chunk(source: AudioSourceKind, ms: usize, amplitude: f32) -> AudioChunk {
        AudioChunk {
            source,
            sample_rate: 16_000,
            samples: vec![amplitude; 16 * ms],
        }
    }

    #[test]
    fn voice_auto_enqueue_accepts_only_current_nonempty_turns() {
        let (tx, mut rx) = mpsc::unbounded_channel::<VoiceAutoItem>();
        let generation = Arc::new(Mutex::new(0u64));
        let session = VoiceSession::new(&generation);

        enqueue_voice_auto_turn(&tx, &session, "  Explain lifetimes  ");
        let first = rx.try_recv().expect("current turn should enqueue");
        assert_eq!(first.generation, 0);
        assert_eq!(first.text, "Explain lifetimes");

        enqueue_voice_auto_turn(&tx, &session, "   ");
        assert!(rx.try_recv().is_err(), "blank turn must not enqueue");

        *generation.lock().unwrap() += 1;
        enqueue_voice_auto_turn(&tx, &session, "stale after stop");
        assert!(
            rx.try_recv().is_err(),
            "stale session turn must not enqueue"
        );

        let next_session = VoiceSession::new(&generation);
        enqueue_voice_auto_turn(&tx, &next_session, "new session turn");
        let next = rx.try_recv().expect("new session turn should enqueue");
        assert_eq!(next.generation, 1);
        assert_eq!(next.text, "new session turn");
    }

    #[test]
    fn stop_drain_keeps_a_turn_that_ends_inside_the_queued_audio() {
        let (mut mic, mut loopback) = (channel(), channel());
        // The worker fell behind: one second of speech and the full pause wait time are still
        // queued when the user stops listening.
        let queued = [
            chunk(AudioSourceKind::Microphone, 1000, 0.3),
            chunk(AudioSourceKind::Microphone, 2000, 0.0),
        ];
        let mut turns = drain_queued_audio(queued, &mut mic, &mut loopback);
        turns.extend(flush_open_turns(&mut mic, &mut loopback));
        assert_eq!(turns.len(), 1, "the finished turn must not be dropped");
        assert_eq!(turns[0].0, AudioSourceKind::Microphone);
        assert!(turns[0].1.len() >= 16_000);
    }

    #[test]
    fn stop_drain_flushes_open_turns_on_both_sources() {
        let (mut mic, mut loopback) = (channel(), channel());
        let queued = [
            chunk(AudioSourceKind::Loopback, 800, 0.3),
            chunk(AudioSourceKind::Microphone, 600, 0.3),
        ];
        assert!(drain_queued_audio(queued, &mut mic, &mut loopback).is_empty());
        let open = flush_open_turns(&mut mic, &mut loopback);
        let sources: Vec<AudioSourceKind> = open.iter().map(|(s, _)| *s).collect();
        assert_eq!(
            sources,
            [AudioSourceKind::Microphone, AudioSourceKind::Loopback]
        );
    }

    #[tokio::test]
    async fn switching_voice_invalidates_draining_cloud_work_and_late_events() {
        let runtime = PipelineRuntime::new(std::env::temp_dir());
        let old = VoiceSession::new(&runtime.voice_generation);
        let (ready, started) = tokio::sync::oneshot::channel();
        let delayed = tokio::spawn(async move {
            ready.send(()).unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            panic!("a queued second cloud turn should never run");
        });
        started.await.unwrap();
        *runtime.drain.lock().unwrap() = Some(delayed.abort_handle());
        runtime.abort_listening().unwrap();
        assert!(!old.valid());
        assert!(VoiceSession::new(&runtime.voice_generation).valid());
        assert!(delayed.await.unwrap_err().is_cancelled());
    }

    #[test]
    fn text_only_keeps_short_snippets_and_refuses_empty_ocr() {
        assert!(use_ocr_text("i++", true));
        assert!(!use_ocr_text("i++", false));
        assert!(!use_ocr_text("  ", true));
    }

    #[test]
    fn captions_wait_while_older_audio_is_queued() {
        // About 10 ms chunks at 16 kHz.
        assert!(!caption_backlog_too_long(0));
        assert!(!caption_backlog_too_long(16_000 * 3 / 10));
        assert!(caption_backlog_too_long(16_000 * 3 / 10 + 1));
        // The speech that starts a caption still reaches the turn detector.
        let mut mic = channel();
        let actions = mic.push(AudioSourceKind::Microphone, &vec![0.3; 16 * 1000]);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, TurnAction::EmitPartial { .. }))
        );
    }

    #[test]
    fn history_updates_keep_the_auto_watch_baseline() {
        let runtime = PipelineRuntime::new(std::env::temp_dir().join("rustcluely-test-models"));
        let seen = Some([7u8; 32]);
        *runtime.last_watch_hash.lock().unwrap() = seen;

        // An answer finished: the history changes, but the unchanged screen must stay skipped.
        runtime.push_history_turn("question".into(), "answer".into());
        runtime.set_history(runtime.snapshot_history());
        assert_eq!(*runtime.last_watch_hash.lock().unwrap(), seen);

        // A chat switch or a clear lets the current screen go to the new chat once.
        runtime.reset_watch_baseline();
        assert_eq!(*runtime.last_watch_hash.lock().unwrap(), None);
        *runtime.last_watch_hash.lock().unwrap() = seen;
        runtime.clear_history();
        assert_eq!(*runtime.last_watch_hash.lock().unwrap(), None);
        assert!(runtime.snapshot_history().is_empty());
    }

    #[test]
    fn classify_dropped_file_accepts_text_and_images_case_insensitively() {
        assert_eq!(
            classify_dropped_file(Path::new("resume.MD")).unwrap(),
            DroppedFileKind::Text
        );
        assert_eq!(
            classify_dropped_file(Path::new("solution.rs")).unwrap(),
            DroppedFileKind::Text
        );
        assert_eq!(
            classify_dropped_file(Path::new("screenshot.PNG")).unwrap(),
            DroppedFileKind::Image
        );
        assert!(classify_dropped_file(Path::new("archive.zip")).is_err());
        assert!(classify_dropped_file(Path::new("README")).is_err());
    }

    #[test]
    fn read_dropped_text_file_reads_valid_utf8_and_rejects_images() {
        let dir = std::env::temp_dir();
        let file = dir.join("rustcluely_drag_drop_test.txt");
        std::fs::write(&file, "Senior Rust & TypeScript Engineer").expect("write test fixture");
        let loaded = read_dropped_text_file(&file).expect("read dropped text");
        assert_eq!(loaded, "Senior Rust & TypeScript Engineer");
        let _ = std::fs::remove_file(&file);

        assert!(read_dropped_text_file(Path::new("photo.png")).is_err());
    }
}
