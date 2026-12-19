use crate::config::secrets::redact_sensitive_tokens;
use serde::Serialize;
use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

const MAX_LOG_ENTRIES: usize = 400;
const MAX_LOG_FILE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: u64,
    pub timestamp_ms: u64,
    pub level: String,
    pub source: String,
    pub message: String,
}

static LOG_ID_SEQ: AtomicU64 = AtomicU64::new(1);
static LOG_RING: OnceLock<Mutex<VecDeque<LogEntry>>> = OnceLock::new();
static LOG_FILE_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn log_ring() -> &'static Mutex<VecDeque<LogEntry>> {
    LOG_RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)))
}

fn log_file_slot() -> &'static Mutex<Option<PathBuf>> {
    LOG_FILE_PATH.get_or_init(|| Mutex::new(None))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Configures persistent log file output inside the local app data directory.
pub fn init_log_file(path: PathBuf) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut guard) = log_file_slot().lock() {
        *guard = Some(path);
    }
}

fn rotated_log_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

/// Moves an oversized log to `<name>.1`, keeping one previous file. A failed
/// rename leaves the active log in place instead of destroying its contents.
fn rotate_log_if_needed(path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() <= MAX_LOG_FILE_BYTES {
        return;
    }
    let rotated = rotated_log_path(path);
    let _ = fs::remove_file(&rotated);
    let _ = fs::rename(path, &rotated);
}

/// Replaces product names with a neutral word for log output, ignoring ASCII case.
fn neutralize_brand(text: &str) -> String {
    let mut out = text.to_string();
    for (needle, replacement) in [
        ("rustcluely", "HostApp"),
        ("0xpyai", "Vendor"),
        ("utilityapp", "HostApp"),
    ] {
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(position) = lower.find(needle) else {
                break;
            };
            out.replace_range(position..position + needle.len(), replacement);
        }
    }
    out
}

/// Appends a sanitized log entry to the in-memory ring buffer and optional log file.
pub fn record(level: &str, source: &str, message: &str) {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    let safe_msg = neutralize_brand(&redact_sensitive_tokens(trimmed));
    let source = neutralize_brand(source);
    let normalized_level = match level.to_ascii_uppercase().as_str() {
        "ERROR" => "ERROR",
        "WARN" | "WARNING" => "WARN",
        "DEBUG" => "DEBUG",
        _ => "INFO",
    };

    let entry = LogEntry {
        id: LOG_ID_SEQ.fetch_add(1, Ordering::Relaxed),
        timestamp_ms: now_ms(),
        level: normalized_level.to_string(),
        source: source.to_string(),
        message: safe_msg.clone(),
    };

    if let Ok(mut ring) = log_ring().lock() {
        while ring.len() >= MAX_LOG_ENTRIES {
            ring.pop_front();
        }
        ring.push_back(entry.clone());
    }

    if let Ok(file_guard) = log_file_slot().lock()
        && let Some(path) = file_guard.as_ref()
    {
        rotate_log_if_needed(path);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(
                f,
                "[{}] [{}] [{}] {}",
                entry.timestamp_ms, entry.level, entry.source, safe_msg
            );
        }
    }
}

pub fn list_entries() -> Vec<LogEntry> {
    log_ring()
        .lock()
        .map(|ring| ring.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn clear_entries() {
    if let Ok(mut ring) = log_ring().lock() {
        ring.clear();
    }
    if let Ok(file_guard) = log_file_slot().lock()
        && let Some(path) = file_guard.as_ref()
    {
        let _ = fs::write(path, b"");
    }
}

struct EventFieldVisitor {
    message: Option<String>,
    extras: Vec<String>,
}

impl Visit for EventFieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let formatted = format!("{value:?}");
        let cleaned = formatted.trim_matches('"').to_string();
        if field.name() == "message" {
            self.message = Some(cleaned);
        } else {
            self.extras.push(format!("{}={}", field.name(), cleaned));
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_string());
        } else {
            self.extras.push(format!("{}={}", field.name(), value));
        }
    }
}

/// Targets recorded in the in-app log. Framework crates are skipped by name;
/// this avoids a product-name literal that the shadow copy scrub would change
/// while dependency names stay unchanged.
fn is_app_target(target: &str) -> bool {
    const SKIPPED: [&str; 15] = [
        "tauri",
        "tao",
        "wry",
        "tokio",
        "hyper",
        "reqwest",
        "rustls",
        "tungstenite",
        "tracing",
        "h2",
        "http",
        "windows",
        "wasapi",
        "whisper",
        "sherpa",
    ];
    !SKIPPED.iter().any(|prefix| target.starts_with(prefix))
}

/// Captures `tracing` events directly into the in-app diagnostics logger.
pub struct CaptureLogLayer;

impl<S: Subscriber> Layer<S> for CaptureLogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let target = meta.target();
        if !is_app_target(target) {
            return;
        }
        let mut visitor = EventFieldVisitor {
            message: None,
            extras: Vec::new(),
        };
        event.record(&mut visitor);

        let mut full = visitor.message.unwrap_or_default();
        if !visitor.extras.is_empty() {
            if !full.is_empty() {
                full.push_str(" · ");
            }
            full.push_str(&visitor.extras.join(" "));
        }
        record(meta.level().as_str(), target, &full);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_filter_keeps_app_targets_and_skips_framework_crates() {
        assert!(is_app_target("rustcluely_lib"));
        assert!(is_app_target("rustcluely_lib::pipeline::speech"));
        assert!(!is_app_target("tauri::window"));
        assert!(!is_app_target("tao::event_loop"));
        assert!(!is_app_target("wry::webview"));
        assert!(!is_app_target("tokio::runtime"));
        assert!(!is_app_target("reqwest::async_impl"));
        assert_eq!(
            neutralize_brand("Rustcluely rustcluely_lib 0xPyAI"),
            "HostApp HostApp_lib Vendor"
        );
    }

    #[test]
    fn ring_buffer_redacts_secrets_and_caps_entries() {
        clear_entries();
        record(
            "ERROR",
            "test::auth",
            "Gemini failed using key AIzaSySecret123456",
        );
        let list = list_entries();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].level, "ERROR");
        assert!(!list[0].message.contains("AIzaSySecret123456"));
        assert!(list[0].message.contains("[REDACTED]"));

        for idx in 0..420 {
            record("INFO", "test::burst", &format!("entry {idx}"));
        }
        assert_eq!(list_entries().len(), MAX_LOG_ENTRIES);
        clear_entries();
        assert!(list_entries().is_empty());
    }

    #[test]
    fn oversized_log_rotates_to_one_backup() {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-log-rotation-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rustcluely.log");
        let rotated = rotated_log_path(&path);
        let oversized = vec![b'a'; MAX_LOG_FILE_BYTES as usize + 1];

        fs::write(&path, &oversized).unwrap();
        rotate_log_if_needed(&path);
        assert!(!path.exists());
        assert_eq!(
            fs::metadata(&rotated).unwrap().len(),
            oversized.len() as u64
        );

        fs::write(&path, b"small").unwrap();
        rotate_log_if_needed(&path);
        assert_eq!(fs::read(&path).unwrap(), b"small");

        let second = vec![b'b'; MAX_LOG_FILE_BYTES as usize + 1];
        fs::write(&path, &second).unwrap();
        rotate_log_if_needed(&path);
        assert!(!path.exists());
        assert_eq!(fs::read(&rotated).unwrap(), second);

        let _ = fs::remove_dir_all(&dir);
    }
}
