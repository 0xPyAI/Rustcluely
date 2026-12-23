use super::integrity::{Pin, SILERO};
use crate::config::settings::WhisperModelId;
use crate::stt::nemotron;
use crate::stt::vad::{SILERO_VAD_MODEL_URL, is_whisper_hallucination};
use futures_util::StreamExt;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperModelSpec {
    pub id: WhisperModelId,
    pub filename: &'static str,
    pub url: &'static str,
    pub approx_mb: u32,
    pub installed: bool,
    pub repair_files: Vec<&'static str>,
    /// Extra facts shown under the model, for example its language and license.
    pub note: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: WhisperModelId,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub done: bool,
    pub status: String,
    pub error: Option<String>,
}

/// Shared pause/resume/cancel state for an offline voice model download.
#[derive(Clone, Default)]
pub struct DownloadControl {
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
}

impl DownloadControl {
    pub fn reset_for_start(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.cancelled.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
    }

    pub fn pause(&self) {
        if self.active.load(Ordering::Acquire) {
            self.paused.store(true, Ordering::SeqCst);
        }
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.active.store(false, Ordering::SeqCst);
    }

    pub fn finish(&self) {
        self.paused.store(false, Ordering::SeqCst);
        self.active.store(false, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// The language to give whisper.cpp: any code or name it knows ("it", "italian"),
/// or None to auto-detect ("auto", empty, or a value whisper.cpp does not know).
pub(crate) fn whisper_language(language: &str) -> Option<String> {
    let lang = language.trim().to_ascii_lowercase();
    (lang != "auto" && !lang.contains('\0') && whisper_rs::get_lang_id(&lang).is_some())
        .then_some(lang)
}

fn whisper_pin(id: WhisperModelId) -> Pin {
    use WhisperModelId::*;
    match id {
        BaseEnQ5 => Pin {
            name: "ggml-base.en-q5_1.bin",
            bytes: 59721011,
            sha256: "4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f",
        },
        SmallQ5 => Pin {
            name: "ggml-small-q5_1.bin",
            bytes: 190085487,
            sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        },
        LargeV3TurboQ5 => Pin {
            name: "ggml-large-v3-turbo-q5_0.bin",
            bytes: 574041195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        },
        NemotronStreamingEn => unreachable!("Nemotron has a multi-file manifest"),
    }
}

pub fn model_metadata(id: WhisperModelId) -> (&'static str, &'static str, u32) {
    match id {
        WhisperModelId::BaseEnQ5 => (
            "ggml-base.en-q5_1.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.en-q5_1.bin",
            60,
        ),
        WhisperModelId::SmallQ5 => (
            "ggml-small-q5_1.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin",
            190,
        ),
        WhisperModelId::LargeV3TurboQ5 => (
            "ggml-large-v3-turbo-q5_0.bin",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
            574,
        ),
        // A folder of 4 files below the base URL, run by sherpa-onnx (see `stt::nemotron`).
        WhisperModelId::NemotronStreamingEn => (
            nemotron::MODEL_FOLDER,
            nemotron::MODEL_BASE_URL,
            nemotron::MODEL_APPROX_MB,
        ),
    }
}

fn should_unload_after_idle(elapsed: Duration, threshold: Duration) -> bool {
    elapsed >= threshold
}

/// Whole percent of `downloaded` in `total`; 0 when the total is not known.
fn progress_percent(downloaded: u64, total: Option<u64>) -> u8 {
    total
        .filter(|t| *t > 0)
        .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8)
        .unwrap_or(0)
}

struct LoadedWhisper {
    model_id: WhisperModelId,
    ctx: WhisperContext,
    last_used: Instant,
}

/// Embedded `whisper.cpp` transcription engine with lazy load + idle RAM reclamation.
pub struct WhisperEngine {
    models_dir: PathBuf,
    loaded: Mutex<Option<LoadedWhisper>>,
    idle_unload_after: Duration,
}

impl WhisperEngine {
    pub fn new(models_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&models_dir);
        Self {
            models_dir,
            loaded: Mutex::new(None),
            idle_unload_after: Duration::from_secs(180),
        }
    }

    pub fn model_path(&self, id: WhisperModelId) -> PathBuf {
        let (filename, _, _) = model_metadata(id);
        self.models_dir.join(filename)
    }

    /// True when all files of the model are on disk.
    pub fn is_installed(&self, id: WhisperModelId) -> bool {
        if id.is_nemotron() {
            nemotron::files_complete(&self.model_path(id), &nemotron::MODEL_FILES)
        } else {
            whisper_pin(id).matches(&self.model_path(id))
        }
    }

    pub fn list_models(&self) -> Vec<WhisperModelSpec> {
        [
            WhisperModelId::NemotronStreamingEn,
            WhisperModelId::BaseEnQ5,
            WhisperModelId::SmallQ5,
            WhisperModelId::LargeV3TurboQ5,
        ]
        .into_iter()
        .map(|id| {
            let (filename, url, approx_mb) = model_metadata(id);
            let path = self.model_path(id);
            let installed = self.is_installed(id);
            let mut repair_files: Vec<&'static str> = if !path.exists() {
                Vec::new()
            } else if id.is_nemotron() {
                nemotron::MODEL_FILES
                    .iter()
                    .filter(|file| !file.matches(&path.join(file.name)))
                    .map(|file| file.name)
                    .collect()
            } else if !installed {
                vec![filename]
            } else {
                Vec::new()
            };
            // Report a damaged on-disk Silero VAD so Repair can re-fetch it too.
            let vad_path = self.models_dir.join(SILERO.name);
            if vad_path.exists() && !SILERO.matches(&vad_path) {
                repair_files.push(SILERO.name);
            }
            WhisperModelSpec {
                id,
                filename,
                url,
                approx_mb,
                installed,
                repair_files,
                note: id.is_nemotron().then_some(nemotron::MODEL_NOTE),
            }
        })
        .collect()
    }

    pub fn unload_if_idle(&self) {
        if let Ok(mut guard) = self.loaded.try_lock()
            && let Some(active) = guard.as_ref()
            && should_unload_after_idle(active.last_used.elapsed(), self.idle_unload_after)
        {
            tracing::info!(model = ?active.model_id, "unloaded idle Whisper GGML model from RAM");
            *guard = None;
        }
    }

    pub fn unload(&self) {
        if let Ok(mut guard) = self.loaded.lock() {
            if let Some(active) = guard.as_ref() {
                tracing::info!(model = ?active.model_id, "unloaded Whisper GGML model from RAM");
            }
            *guard = None;
        }
    }

    pub fn transcribe_pcm(
        &self,
        model_id: WhisperModelId,
        language: &str,
        samples_16khz: &[f32],
    ) -> Result<String, String> {
        if samples_16khz.is_empty() {
            return Ok(String::new());
        }

        let path = self.model_path(model_id);
        if model_id.is_nemotron() || !self.is_installed(model_id) {
            return Err(format!(
                "Whisper model `{}` is missing or damaged. Download or repair it in Settings ({})",
                model_metadata(model_id).0,
                path.display()
            ));
        }

        let mut guard = self
            .loaded
            .lock()
            .map_err(|_| "whisper context lock poisoned".to_string())?;

        let needs_reload = guard.as_ref().is_none_or(|m| m.model_id != model_id);
        if needs_reload {
            let params = WhisperContextParameters::default();
            let ctx = WhisperContext::new_with_params(&path, params)
                .map_err(|e| format!("failed loading whisper GGML model: {e}"))?;
            *guard = Some(LoadedWhisper {
                model_id,
                ctx,
                last_used: Instant::now(),
            });
        }

        let active = guard
            .as_mut()
            .ok_or_else(|| "whisper context missing".to_string())?;
        active.last_used = Instant::now();

        let mut state = active
            .ctx
            .create_state()
            .map_err(|e| format!("failed creating whisper state: {e}"))?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 8) as i32)
            .unwrap_or(4);
        params.set_n_threads(threads);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_context(true);
        params.set_suppress_blank(true);

        let language = whisper_language(language);
        // detect_language must stay false: when true, whisper.cpp stops right after
        // detecting the language and returns no text. A None language alone makes
        // whisper.cpp detect the language and then transcribe.
        params.set_detect_language(false);
        params.set_language(language.as_deref());

        state
            .full(params, samples_16khz)
            .map_err(|e| format!("whisper transcription failed: {e}"))?;

        let mut out = String::new();
        for seg in state.as_iter() {
            if let Ok(text) = seg.to_str() {
                let piece = text.trim();
                if !piece.is_empty() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(piece);
                }
            }
        }
        drop(state);
        active.last_used = Instant::now();

        if is_whisper_hallucination(&out) {
            return Ok(String::new());
        }
        Ok(out.trim().to_string())
    }

    pub async fn download_model<F>(
        &self,
        client: &reqwest::Client,
        model_id: WhisperModelId,
        control: &DownloadControl,
        mut on_progress: F,
    ) -> Result<PathBuf, String>
    where
        F: FnMut(ModelDownloadProgress),
    {
        control.reset_for_start();
        // The optional voice detector is fetched first. Honor Pause and Cancel throughout,
        // including when the user acts before the first model file starts transferring.
        let initial = |status: &str| ModelDownloadProgress {
            model_id,
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 0,
            done: false,
            status: status.to_string(),
            error: None,
        };
        on_progress(initial("downloading"));
        let vad = self.models_dir.join(SILERO.name);
        if !SILERO.matches(&vad)
            && let Err(err) = download_file_resumable(
                client,
                SILERO_VAD_MODEL_URL,
                &vad,
                SILERO,
                control,
                |_, _, status| {
                    on_progress(initial(status));
                },
            )
            .await
            && !control.is_cancelled()
        {
            // Non-cancel VAD failure must not abort model download (RMS fallback exists),
            // but never fail silently either.
            tracing::warn!(error = %err, "Silero VAD download failed; RMS voice detection fallback will be used");
        }
        if model_id.is_nemotron() {
            return self
                .download_nemotron(client, nemotron::MODEL_BASE_URL, control, on_progress)
                .await;
        }
        let (_, url, _) = model_metadata(model_id);
        let dest = self.model_path(model_id);
        let res = download_file_resumable(
            client,
            url,
            &dest,
            whisper_pin(model_id),
            control,
            |downloaded_bytes, total_bytes, status| {
                on_progress(ModelDownloadProgress {
                    model_id,
                    downloaded_bytes,
                    total_bytes,
                    percent: progress_percent(downloaded_bytes, total_bytes),
                    done: false,
                    status: status.to_string(),
                    error: None,
                });
            },
        )
        .await;
        control.finish();

        if let Err(err) = res {
            let status = if control.is_cancelled() {
                "cancelled"
            } else {
                "error"
            };
            on_progress(ModelDownloadProgress {
                model_id,
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 0,
                done: true,
                status: status.to_string(),
                error: Some(err.clone()),
            });
            return Err(err);
        }

        let size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        on_progress(ModelDownloadProgress {
            model_id,
            downloaded_bytes: size,
            total_bytes: Some(size),
            percent: 100,
            done: true,
            status: "done".to_string(),
            error: None,
        });
        Ok(dest)
    }

    /// Downloads the Nemotron files one after another into the model folder, with one progress
    /// bar and the same pause, resume and cancel as a Whisper file. Files that are already
    /// verified are preserved across cancellation, pause and repair.
    async fn download_nemotron<F>(
        &self,
        client: &reqwest::Client,
        base_url: &str,
        control: &DownloadControl,
        mut on_progress: F,
    ) -> Result<PathBuf, String>
    where
        F: FnMut(ModelDownloadProgress),
    {
        let model_id = WhisperModelId::NemotronStreamingEn;
        let dir = self.model_path(model_id);
        let files = &nemotron::MODEL_FILES;
        let total = nemotron::total_bytes(files);
        let mut result = Ok(());
        for (index, file) in files.iter().enumerate() {
            let dest = dir.join(file.name);
            if file.matches(&dest) {
                continue;
            }
            let url = format!("{base_url}/{}", file.name);
            result =
                download_file_resumable(client, &url, &dest, *file, control, |done, _, status| {
                    let downloaded_bytes = nemotron::overall_bytes(files, index, done);
                    on_progress(ModelDownloadProgress {
                        model_id,
                        downloaded_bytes,
                        total_bytes: Some(total),
                        percent: progress_percent(downloaded_bytes, Some(total)),
                        done: false,
                        status: status.to_string(),
                        error: None,
                    });
                })
                .await;
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = nemotron::write_notice(&dir)
                .map_err(|e| format!("could not save `{}`: {e}", nemotron::NOTICE_FILE));
        }
        control.finish();

        if let Err(err) = result {
            let status = if control.is_cancelled() {
                "cancelled"
            } else {
                "error"
            };
            on_progress(ModelDownloadProgress {
                model_id,
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 0,
                done: true,
                status: status.to_string(),
                error: Some(err.clone()),
            });
            return Err(err);
        }

        on_progress(ModelDownloadProgress {
            model_id,
            downloaded_bytes: total,
            total_bytes: Some(total),
            percent: 100,
            done: true,
            status: "done".to_string(),
            error: None,
        });
        Ok(dir)
    }
}

/// Resumable download with pause/resume (HTTP Range) and clean cancellation.
pub async fn download_file_resumable<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    pin: Pin,
    control: &DownloadControl,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, Option<u64>, &'static str),
{
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed creating model dir: {e}"))?;
    }

    if pin.matches(dest) && !control.is_cancelled() {
        return Ok(());
    }
    let tmp_path = dest.with_extension("part");
    let mut downloaded: u64 = tokio::fs::metadata(&tmp_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let mut total_bytes: Option<u64> = None;
    let mut transient_retries: u8 = 0;

    loop {
        if control.is_cancelled() {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err("Download cancelled by user".to_string());
        }
        if control.is_paused() {
            on_progress(downloaded, total_bytes, "paused");
            while control.is_paused() {
                if control.is_cancelled() {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return Err("Download cancelled by user".to_string());
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            if control.is_cancelled() {
                continue;
            }
            on_progress(downloaded, total_bytes, "downloading");
        }

        let mut req = client.get(url);
        if downloaded > 0 {
            req = req.header("Range", format!("bytes={downloaded}-"));
        }

        let res = match req.send().await {
            Ok(r) => r,
            Err(_e) if transient_retries < 3 => {
                transient_retries += 1;
                tokio::time::sleep(Duration::from_millis(1200)).await;
                continue;
            }
            Err(e) => return Err(format!("model download request failed: {e}")),
        };
        let status = res.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && downloaded > 0 {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            downloaded = 0;
            continue;
        }
        if !status.is_success() {
            return Err(format!("model download HTTP {status}"));
        }

        let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
        let mut file = if partial && downloaded > 0 {
            total_bytes = res
                .content_length()
                .map(|len| downloaded.saturating_add(len));
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&tmp_path)
                .await
                .map_err(|e| format!("failed opening partial model file: {e}"))?;
            f.seek(std::io::SeekFrom::End(0))
                .await
                .map_err(|e| format!("failed seeking partial model file: {e}"))?;
            f
        } else {
            downloaded = 0;
            total_bytes = res.content_length();
            tokio::fs::File::create(&tmp_path)
                .await
                .map_err(|e| format!("failed creating partial model file: {e}"))?
        };

        on_progress(downloaded, total_bytes, "downloading");
        let mut paused_mid_stream = false;
        let mut retry_mid_stream = false;
        let mut stream = res.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            if control.is_cancelled() {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err("Download cancelled by user".to_string());
            }
            if control.is_paused() {
                paused_mid_stream = true;
                break;
            }
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(_e) if transient_retries < 3 => {
                    transient_retries += 1;
                    retry_mid_stream = true;
                    break;
                }
                Err(e) => return Err(format!("download stream error: {e}")),
            };
            if downloaded.saturating_add(chunk.len() as u64) > pin.bytes {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(format!(
                    "{} exceeds the pinned file size. Retry the download.",
                    pin.name
                ));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("failed writing model file: {e}"))?;
            downloaded += chunk.len() as u64;
            on_progress(downloaded, total_bytes, "downloading");
        }

        file.flush()
            .await
            .map_err(|e| format!("failed flushing model file: {e}"))?;
        if !paused_mid_stream && !retry_mid_stream {
            file.sync_all()
                .await
                .map_err(|e| format!("Could not flush {}. {e}", pin.name))?;
        }
        drop(file);

        if paused_mid_stream {
            continue;
        }
        if retry_mid_stream {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            continue;
        }
        break;
    }

    on_progress(downloaded, Some(pin.bytes), "verifying");
    let staged = tmp_path.clone();
    let valid = tokio::task::spawn_blocking(move || pin.hash_matches(&staged))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Cannot check {}. {e}", pin.name))?;
    if !valid || control.is_cancelled() {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(if control.is_cancelled() {
            "Download cancelled by user".to_string()
        } else {
            format!(
                "{} failed SHA-256 verification. Retry the download.",
                pin.name
            )
        });
    }
    fs::rename(&tmp_path, dest).map_err(|e| format!("failed finalizing model file: {e}"))?;
    pin.invalidate(dest);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Bind one loopback response. Closing the listener after one connection
    // makes an unexpected second download fail instead of reaching the internet.
    async fn fixture(body: Vec<u8>) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", socket.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut connection, _) = socket.accept().await.unwrap();
            drop(socket);
            let mut raw = [0u8; 2048];
            let n = connection.read(&mut raw).await.unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            connection.write_all(header.as_bytes()).await.unwrap();
            connection.write_all(&body).await.unwrap();
            String::from_utf8_lossy(&raw[..n])
                .lines()
                .next()
                .unwrap()
                .to_owned()
        });
        (base, task)
    }

    #[tokio::test]
    async fn bad_digest_never_replaces_an_installed_file() {
        let path = std::env::temp_dir().join(format!("rustcluely-hash-{}.bin", std::process::id()));
        fs::write(&path, b"previous").unwrap();
        let (url, server) = fixture(b"abd".to_vec()).await;
        let expected = Pin {
            name: "abc",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let client = crate::pipeline::local_client(Duration::from_secs(5)).unwrap();
        let err = download_file_resumable(
            &client,
            &url,
            &path,
            expected,
            &DownloadControl::default(),
            |_, _, _| {},
        )
        .await
        .unwrap_err();
        assert!(err.contains("SHA-256"));
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert!(!path.with_extension("part").exists());
        server.await.unwrap();
        fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    #[ignore = "Requires RUSTCLUELY_BENCHMARK_DIR. Runs only on disposable copies."]
    async fn verified_repair_fetches_only_the_corrupt_component() {
        let source = PathBuf::from(std::env::var_os("RUSTCLUELY_BENCHMARK_DIR").unwrap());
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-check-{}-{}",
            std::process::id(),
            crate::config::chats::now_ms()
        ));
        fs::create_dir(&dir).unwrap();
        let engine = WhisperEngine::new(dir.clone());
        let nemo = WhisperModelId::NemotronStreamingEn;
        let target = engine.model_path(nemo);
        fs::create_dir(&target).unwrap();
        for file in &nemotron::MODEL_FILES {
            fs::copy(
                nemotron::model_dir(&source).join(file.name),
                target.join(file.name),
            )
            .unwrap();
        }
        let base = WhisperModelId::BaseEnQ5;
        let whisper = engine.model_path(base);
        fs::copy(source.join(model_metadata(base).0), &whisper).unwrap();
        assert!(engine.is_installed(nemo) && engine.is_installed(base));
        let tokens = target.join("tokens.txt");
        let original = fs::read(&tokens).unwrap();
        let mut corrupted = original.clone();
        corrupted[17] ^= 1;
        fs::write(&tokens, &corrupted).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&whisper)
            .unwrap()
            .set_len(500)
            .unwrap();
        let list = engine.list_models();
        assert_eq!(list[0].repair_files, ["tokens.txt"]);
        assert_eq!(list[1].repair_files, [model_metadata(base).0]);
        assert!(!list[0].installed && !list[1].installed);
        let (url, server) = fixture(original).await;
        let client = crate::pipeline::local_client(Duration::from_secs(5)).unwrap();
        let control = DownloadControl::default();
        control.reset_for_start();
        engine
            .download_nemotron(&client, &url, &control, |_| {})
            .await
            .unwrap();
        assert_eq!(server.await.unwrap(), "GET /tokens.txt HTTP/1.1");
        assert!(engine.is_installed(nemo));
        assert!(engine.list_models()[0].repair_files.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn download_control_pause_resume_and_cancel_state_transitions() {
        let ctrl = DownloadControl::default();
        ctrl.reset_for_start();
        assert!(!ctrl.is_paused());
        assert!(!ctrl.is_cancelled());

        ctrl.pause();
        assert!(ctrl.is_paused());

        ctrl.resume();
        assert!(!ctrl.is_paused());

        ctrl.cancel();
        assert!(ctrl.is_cancelled());
        assert!(!ctrl.is_paused());
    }

    #[tokio::test]
    async fn cancel_before_first_file_stops_both_offline_engines() {
        let dir = std::env::temp_dir().join(format!("rustcluely-cancel-{}", std::process::id()));
        let engine = WhisperEngine::new(dir.clone());
        let client = reqwest::Client::new();
        let control = DownloadControl::default();
        for id in [
            WhisperModelId::NemotronStreamingEn,
            WhisperModelId::BaseEnQ5,
        ] {
            let mut states = Vec::new();
            let result = engine
                .download_model(&client, id, &control, |progress| {
                    assert_eq!(progress.model_id, id);
                    if states.is_empty() {
                        control.cancel();
                    }
                    states.push(progress.status);
                })
                .await;
            assert!(result.unwrap_err().contains("cancelled"));
            assert_eq!(states, ["downloading", "cancelled"]);
            assert!(!engine.is_installed(id));
            assert!(!dir.join("ggml-silero-v5.1.2.bin").exists());
        }
        let _ = fs::remove_dir(&dir);
    }

    #[tokio::test]
    async fn cancelling_a_paused_download_does_not_resume_it() {
        let temp =
            std::env::temp_dir().join(format!("rustcluely-paused-{}.bin", std::process::id()));
        let part = temp.with_extension("part");
        fs::write(&part, b"partial").unwrap();
        let control = DownloadControl::default();
        control.reset_for_start();
        control.pause();
        let result = download_file_resumable(
            &reqwest::Client::new(),
            "http://127.0.0.1:0/unused",
            &temp,
            SILERO,
            &control,
            |bytes, _, status| {
                assert_eq!((bytes, status), (7, "paused"));
                control.cancel();
            },
        )
        .await;
        assert!(result.unwrap_err().contains("cancelled"));
        assert!(!part.exists());
        assert!(!temp.exists());
    }

    #[test]
    fn idle_unload_policy_respects_threshold() {
        let threshold = Duration::from_secs(180);
        assert!(!should_unload_after_idle(
            Duration::from_secs(179),
            threshold
        ));
        assert!(should_unload_after_idle(threshold, threshold));
        assert!(should_unload_after_idle(
            Duration::from_secs(240),
            threshold
        ));
    }

    #[test]
    fn unload_is_safe_and_non_blocking_when_idle_or_locked() {
        let dir = std::env::temp_dir().join("rustcluely-whisper-unload-test");
        let engine = WhisperEngine::new(dir.clone());
        engine.unload_if_idle();
        engine.unload();

        // Simulate active transcription holding the mutex: unload_if_idle must not block.
        let guard = engine.loaded.lock().expect("lock loaded mutex");
        engine.unload_if_idle();
        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn whisper_language_keeps_known_languages_and_auto_detects_the_rest() {
        assert_eq!(whisper_language(" IT "), Some("it".to_string()));
        assert_eq!(whisper_language("italian"), Some("italian".to_string()));
        assert_eq!(whisper_language("en"), Some("en".to_string()));
        assert_eq!(whisper_language("auto"), None);
        assert_eq!(whisper_language(""), None);
        assert_eq!(whisper_language("klingon"), None);
    }

    #[test]
    fn progress_percent_is_whole_and_capped() {
        assert_eq!(progress_percent(0, None), 0);
        assert_eq!(progress_percent(5, Some(0)), 0);
        assert_eq!(progress_percent(1, Some(3)), 33);
        assert_eq!(progress_percent(9, Some(3)), 100);
    }

    #[test]
    fn model_list_has_nemotron_as_a_folder_with_its_note() {
        let dir =
            std::env::temp_dir().join(format!("rustcluely-model-list-{}", std::process::id()));
        let engine = WhisperEngine::new(dir.clone());
        let models = engine.list_models();
        assert_eq!(models.len(), 4);
        let nemo = models
            .iter()
            .find(|m| m.id == WhisperModelId::NemotronStreamingEn)
            .unwrap();
        assert_eq!(nemo.approx_mb, 662);
        assert!(!nemo.installed);
        assert!(nemo.note.is_some_and(|n| n.contains("English only")));
        assert_eq!(
            engine.model_path(WhisperModelId::NemotronStreamingEn),
            nemotron::model_dir(&dir)
        );
        assert!(
            models
                .iter()
                .filter(|m| m.id != nemo.id)
                .all(|m| m.note.is_none())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
