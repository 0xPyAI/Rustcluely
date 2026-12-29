use crate::platform::traits::StealthConfig;
use crate::stt::gemini_live::DEFAULT_GEMINI_LIVE_MODEL;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
#[cfg(any(test, feature = "stealth-test-hook"))]
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tracing::warn;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioSourceMode {
    Mic,
    Loopback,
    Dual,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LlmProviderId {
    Gemini,
    Groq,
    Openrouter,
    Openai,
    Anthropic,
    Ollama,
    Custom,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SttEngineMode {
    LocalWhisper,
    GroqWhisper,
    Deepgram,
    AzureRest,
    /// Real-time streaming transcription through the Gemini Live API.
    GeminiLive,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum WhisperModelId {
    #[serde(rename = "base.en.q5_1")]
    BaseEnQ5,
    #[serde(rename = "small.q5_0")]
    SmallQ5,
    #[serde(rename = "large-v3-turbo-q5_0")]
    LargeV3TurboQ5,
    /// NVIDIA Nemotron Speech Streaming EN 0.6B. It is not a Whisper model: sherpa-onnx runs it
    /// (see `stt::nemotron`), but it is chosen in the same offline model list.
    #[serde(rename = "nemotron-streaming-en-0.6b")]
    NemotronStreamingEn,
}

impl WhisperModelId {
    /// True for the model that sherpa-onnx runs instead of whisper.cpp.
    pub fn is_nemotron(self) -> bool {
        matches!(self, Self::NemotronStreamingEn)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRoute {
    pub provider: LlmProviderId,
    pub model: String,
    #[serde(default)]
    pub base_url: Option<String>,
    pub enabled: bool,
    /// Used only by the Custom route. Not written while it has the defaults, so settings files
    /// stay as they were.
    #[serde(default, skip_serializing_if = "CustomAdvanced::is_default")]
    pub advanced: CustomAdvanced,
}

/// How the Custom route sends the stored API key.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CustomKeyHeader {
    /// `Authorization: Bearer <key>`, as before this setting existed.
    #[default]
    Bearer,
    /// `<key_header_name>: <key>`.
    Header,
    /// No key header, also when a key is stored.
    #[serde(rename = "none")]
    NoKey,
}

/// One extra header for the Custom Base URL.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CustomHeader {
    pub name: String,
    pub value: String,
}

/// Advanced request options of the Custom route. They change only the requests to the Custom
/// Base URL. They are stored in sealed settings.json; the API key stays in the credential store.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomAdvanced {
    /// The tool name that goes in the `User-Agent` header; empty sends no `User-Agent`.
    pub user_agent: String,
    pub key_header: CustomKeyHeader,
    /// Header name for the key when `key_header` is `Header`.
    pub key_header_name: String,
    pub extra_headers: Vec<CustomHeader>,
    /// A JSON object whose fields go at the top level of each chat request; empty for none.
    pub extra_body: String,
    /// Seconds to wait for the answer to start (chat) or for the whole reply (model list and
    /// key check). `None` keeps the default timeouts.
    pub timeout_secs: Option<u32>,
}

impl CustomAdvanced {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Moves `User-Agent` rows out of the extra headers, which refuse that name: the tool name has
    /// its own field. A file saved before that field existed, or changed by hand, can have such a
    /// row, and it would make every settings save fail. The first row's value fills an empty tool
    /// name; a tool name that is already set stays.
    pub fn move_user_agent_header(&mut self) {
        let mut moved: Option<String> = None;
        self.extra_headers.retain(|header| {
            let is_user_agent = header.name.trim().eq_ignore_ascii_case("user-agent");
            if is_user_agent && moved.is_none() {
                moved = Some(header.value.trim().to_string());
            }
            !is_user_agent
        });
        if let Some(value) = moved
            && self.user_agent.trim().is_empty()
        {
            self.user_agent = value;
        }
    }
}

// Header values and the body can hold secrets, so debug output shows only their size.
impl std::fmt::Debug for CustomHeader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomHeader")
            .field("name", &self.name)
            .field("value_chars", &self.value.chars().count())
            .finish()
    }
}

impl std::fmt::Debug for CustomAdvanced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomAdvanced")
            .field("user_agent_chars", &self.user_agent.chars().count())
            .field("key_header", &self.key_header)
            .field("key_header_name", &self.key_header_name)
            .field("extra_headers", &self.extra_headers)
            .field("extra_body_bytes", &self.extra_body.len())
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

fn default_typer_delay_secs() -> u8 {
    5
}

fn default_true() -> bool {
    true
}

fn default_gemini_live_model() -> String {
    DEFAULT_GEMINI_LIVE_MODEL.to_string()
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImagePolicy {
    #[default]
    Ask,
    TextOnly,
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub image_policy: ImagePolicy,
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    pub coding_language: String,
    pub active_skill: String,
    pub audio_source_mode: AudioSourceMode,
    pub stt_engine: SttEngineMode,
    pub whisper_model: WhisperModelId,
    /// Live API model for the Gemini Live voice engine.
    #[serde(default = "default_gemini_live_model")]
    pub gemini_live_model: String,
    pub whisper_language: String,
    pub vad_silence_ms: u32,
    /// Transcribe speech while it is spoken, for live captions. Off: each utterance is
    /// transcribed once, when it ends, which costs the speech engine (and GPU) far less.
    #[serde(default = "default_true")]
    pub live_captions: bool,
    /// Automatically send finished speech-to-text turns to AI and stream the reply
    /// without clicking Answer or pressing Enter. Applies immediately while listening.
    #[serde(default = "default_true")]
    pub voice_auto_send: bool,
    pub ocr_prefer_text_fast_path: bool,
    pub live_watch_enabled: bool,
    pub live_watch_interval_ms: u32,
    pub stealth: StealthConfig,
    pub window_gap_px: u32,
    pub routes: Vec<ProviderRoute>,
    pub typer_wpm: u16,
    pub typer_trim_indent: bool,
    #[serde(default = "default_typer_delay_secs")]
    pub typer_delay_secs: u8,
    #[serde(default)]
    pub typer_tap_enabled: bool,
    pub onboarding_completed: bool,
    /// Monotonic revision set by the native writer so WebViews can ignore stale broadcasts.
    #[serde(default)]
    pub settings_revision: u64,
}

impl AppSettings {
    /// Keep the user's preferred cloud configuration intact while enforcing the
    /// actual destinations and voice engine at each native entry point.
    pub fn effective(&self) -> Self {
        let mut out = self.clone();
        if out.local_only {
            out.stt_engine = SttEngineMode::LocalWhisper;
            out.routes
                .retain(|r| crate::ai::router::local_endpoint(r.provider, r.base_url.as_deref()));
        }
        out
    }

    pub fn restores_cloud_voice(&self, next: &AppSettings) -> bool {
        self.local_only && !next.local_only && next.stt_engine != SttEngineMode::LocalWhisper
    }

    /// True when a running voice listener must restart: it reads these settings once at start.
    pub fn listener_settings_differ(&self, other: &AppSettings) -> bool {
        self.local_only != other.local_only
            || self.stt_engine != other.stt_engine
            || self.gemini_live_model != other.gemini_live_model
            || self.whisper_model != other.whisper_model
            || self.whisper_language != other.whisper_language
            || self.audio_source_mode != other.audio_source_mode
            || self.vad_silence_ms != other.vad_silence_ms
            || self.live_captions != other.live_captions
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            local_only: false,
            image_policy: ImagePolicy::Ask,
            shortcuts: Default::default(),
            coding_language: "cpp".to_string(),
            active_skill: "dsa".to_string(),
            audio_source_mode: AudioSourceMode::Dual,
            stt_engine: SttEngineMode::LocalWhisper,
            whisper_model: WhisperModelId::SmallQ5,
            gemini_live_model: default_gemini_live_model(),
            whisper_language: "en".to_string(),
            vad_silence_ms: 1800,
            live_captions: true,
            voice_auto_send: true,
            ocr_prefer_text_fast_path: true,
            live_watch_enabled: false,
            live_watch_interval_ms: 2500,
            stealth: StealthConfig::default(),
            window_gap_px: 10,
            routes: vec![
                ProviderRoute {
                    provider: LlmProviderId::Gemini,
                    model: "gemini-2.5-flash".to_string(),
                    base_url: None,
                    enabled: true,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Groq,
                    model: DEFAULT_GROQ_MODEL.to_string(),
                    base_url: None,
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Openrouter,
                    model: "openrouter/auto".to_string(),
                    base_url: None,
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Openai,
                    model: "gpt-4.1-mini".to_string(),
                    base_url: None,
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Anthropic,
                    model: "claude-sonnet-4-20250514".to_string(),
                    base_url: None,
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Ollama,
                    model: "qwen2.5-coder:7b".to_string(),
                    base_url: Some("http://127.0.0.1:11434".to_string()),
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
                ProviderRoute {
                    provider: LlmProviderId::Custom,
                    model: "llama-3.3-70b-instruct".to_string(),
                    base_url: Some("https://api.example.com/v1".to_string()),
                    enabled: false,
                    advanced: CustomAdvanced::default(),
                },
            ],
            typer_wpm: 88,
            typer_trim_indent: true,
            typer_delay_secs: default_typer_delay_secs(),
            typer_tap_enabled: false,
            onboarding_completed: false,
            settings_revision: 0,
        }
    }
}

/// Groq model for new Groq routes. Groq names it as the replacement for the retired model.
const DEFAULT_GROQ_MODEL: &str = "openai/gpt-oss-120b";
/// Groq shut this model down on 2026-08-16, so a route that names it gets only errors.
const RETIRED_GROQ_MODEL: &str = "llama-3.3-70b-versatile";

/// Ensures missing default provider presets are present and never boots locked in click-through mode.
/// Clamps numeric ranges and bounds free-text lengths without changing user toggles
/// such as `click_through`. Runs on both load and save.
pub fn sanitize_settings_ranges(mut settings: AppSettings) -> AppSettings {
    settings.typer_wpm = settings.typer_wpm.clamp(30, 220);
    settings.typer_delay_secs = settings.typer_delay_secs.min(15);
    settings.live_watch_interval_ms = settings.live_watch_interval_ms.clamp(1200, 60_000);
    settings.vad_silence_ms = settings.vad_silence_ms.clamp(300, 10_000);
    settings.window_gap_px = settings.window_gap_px.min(400);
    if !settings.stealth.opacity.is_finite() {
        settings.stealth.opacity = 0.94;
    } else {
        settings.stealth.opacity = settings.stealth.opacity.clamp(0.2, 1.0);
    }
    if !crate::skills::loader::is_valid_skill_id(&settings.active_skill) {
        settings.active_skill = "dsa".to_string();
    }
    settings.coding_language = settings.coding_language.chars().take(64).collect();
    settings.whisper_language = settings.whisper_language.chars().take(32).collect();
    settings.gemini_live_model = settings.gemini_live_model.chars().take(128).collect();
    for route in &mut settings.routes {
        route.model = route.model.chars().take(256).collect();
    }
    settings
}

pub fn normalize_loaded_settings(settings: AppSettings) -> AppSettings {
    let mut settings = sanitize_settings_ranges(settings);
    for route in &mut settings.routes {
        if route.provider == LlmProviderId::Groq && route.model.trim() == RETIRED_GROQ_MODEL {
            route.model = DEFAULT_GROQ_MODEL.to_string();
        }
        route.advanced.move_user_agent_header();
    }
    settings.stealth.click_through = false;
    for preset in AppSettings::default().routes {
        if !settings
            .routes
            .iter()
            .any(|existing| existing.provider == preset.provider)
        {
            settings.routes.push(ProviderRoute {
                enabled: false,
                ..preset
            });
        }
    }
    settings
}

pub fn settings_file_path(_app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::config::paths::config_dir();
    Ok(dir.join("settings.json"))
}

// Recovering from a damaged or unreadable configuration must not implicitly
// enable a cloud provider just because a credential remains on the PC.
fn recovery_settings() -> AppSettings {
    let mut settings = AppSettings::default();
    for route in &mut settings.routes {
        route.enabled = false;
    }
    settings
}

/// Decodes a saved settings file. Plain legacy files are read as UTF-8; sealed
/// files are opened for the current Windows user first. Damaged content gives
/// recovery defaults with every provider route disabled.
fn decode_saved_settings(raw: &[u8]) -> AppSettings {
    let plain = crate::config::at_rest::decode_record(raw);
    match String::from_utf8(plain) {
        Ok(text) => normalize_loaded_settings(parse_saved_settings(&text)),
        Err(_) => recovery_settings(),
    }
}

/// Serializes and seals settings for the current Windows user. The plaintext
/// JSON buffer is cleared before returning.
fn encode_saved_settings(settings: &AppSettings) -> Result<Vec<u8>, String> {
    let mut serialized = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("failed serializing settings: {e}"))?;
    let sealed = match crate::config::at_rest::seal(serialized.as_bytes()) {
        Ok(sealed) => sealed,
        Err(error) => {
            crate::config::secrets::zeroize_string(&mut serialized);
            return Err(error);
        }
    };
    crate::config::secrets::zeroize_string(&mut serialized);
    Ok(sealed)
}

const MAX_SETTINGS_BYTES: u64 = 2 * 1024 * 1024;

/// Decodes saved settings only when the unsealed content is valid JSON. Returns
/// None for unreadable DPAPI blobs or non-JSON bytes so callers can try `.bak`.
fn try_decode_valid_settings(raw: &[u8]) -> Option<AppSettings> {
    let plain = crate::config::at_rest::decode_record(raw);
    if plain.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(&plain).ok()?;
    let value: Value = serde_json::from_str(text).ok()?;
    if !value.is_object() {
        return None;
    }
    Some(decode_saved_settings(raw))
}

/// Loads settings from `path`. Missing files give defaults. Legacy plain files are
/// re-sealed immediately on load. When the primary file is unreadable or corrupt,
/// a valid `settings.json.bak` is loaded; otherwise recovery defaults with every
/// provider route disabled.
pub fn load_settings_from_path(path: &Path) -> AppSettings {
    match super::chats::read_capped_bytes(path, MAX_SETTINGS_BYTES) {
        Ok(raw) => {
            if let Some(settings) = try_decode_valid_settings(&raw) {
                if !crate::config::at_rest::is_sealed(&raw) {
                    let _ = save_settings_to_path(path, &settings);
                }
                return settings;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return AppSettings::default();
        }
        Err(_) => {}
    }
    let backup = path.with_added_extension("bak");
    if let Ok(raw) = super::chats::read_capped_bytes(&backup, MAX_SETTINGS_BYTES)
        && let Some(settings) = try_decode_valid_settings(&raw)
    {
        warn!("settings file unreadable; recovered settings from settings.json.bak");
        return settings;
    }
    recovery_settings()
}

pub fn load_settings(app: &AppHandle) -> AppSettings {
    let Ok(path) = settings_file_path(app) else {
        return recovery_settings();
    };
    load_settings_from_path(&path)
}

/// Reads the text of a saved settings file.
///
/// A saved value that this version cannot read, such as a model id that only a newer
/// version knows, gets its default. All other saved values stay, and a list such as
/// `routes` keeps each item that this version can read. So a hand edit, or a return to
/// an older version, does not reset every setting.
pub fn parse_saved_settings(raw: &str) -> AppSettings {
    if let Ok(settings) = serde_json::from_str::<AppSettings>(raw) {
        return settings;
    }
    let (Ok(Value::Object(saved)), Ok(Value::Object(mut merged))) = (
        serde_json::from_str::<Value>(raw),
        serde_json::to_value(recovery_settings()),
    ) else {
        warn!("the settings file is not a JSON object; starting with providers disabled");
        return recovery_settings();
    };
    for (key, value) in saved {
        keep_readable_value(&mut merged, &key, value);
    }
    AppSettings::deserialize(&merged).unwrap_or_else(|_| recovery_settings())
}

fn settings_readable(fields: &Map<String, Value>) -> bool {
    AppSettings::deserialize(fields).is_ok()
}

/// Puts one saved value into `merged` if the settings can still be read. A list
/// keeps each item that can be read. Otherwise the default value stays.
fn keep_readable_value(merged: &mut Map<String, Value>, key: &str, value: Value) {
    let items = value.as_array().cloned();
    let default = merged.insert(key.to_owned(), value);
    if settings_readable(merged) {
        return;
    }
    if let Some(items) = items {
        merged.insert(key.to_owned(), Value::Array(Vec::new()));
        if settings_readable(merged) {
            for item in items {
                if let Some(Value::Array(arr)) = merged.get_mut(key) {
                    arr.push(item);
                }
                if !settings_readable(merged)
                    && let Some(Value::Array(arr)) = merged.get_mut(key)
                {
                    arr.pop();
                }
            }
            warn!(setting = %key, "dropped saved items that this version cannot read");
            return;
        }
    }
    match default {
        Some(default) => merged.insert(key.to_owned(), default),
        None => merged.remove(key),
    };
    warn!(setting = %key, "this version cannot read a saved setting; using its default");
}

/// Saves sealed settings to `path`. Toolbar, shortcut and settings windows can
/// save concurrently through the shared writer lock.
pub fn save_settings_to_path(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let sealed = encode_saved_settings(settings)?;
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().map_err(|_| "Settings writer unavailable.")?;
    // Rotate a sealed copy of the last valid primary settings into `.bak`. Never
    // overwrite a good backup with an unreadable or damaged primary file.
    let backup = path.with_added_extension("bak");
    if let Ok(existing) = super::chats::read_capped_bytes(path, MAX_SETTINGS_BYTES)
        && let Some(previous) = try_decode_valid_settings(&existing)
        && let Ok(sealed_prev) = encode_saved_settings(&previous)
        && let Err(error) = super::chats::replace_file(&backup, &sealed_prev)
    {
        warn!(error = %error, "could not rotate previous settings backup");
    }
    super::chats::replace_file(path, &sealed).map_err(|e| format!("failed saving settings: {e}"))
}

pub fn save_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    save_settings_to_path(&settings_file_path(app)?, settings)
}

#[cfg(feature = "stealth-test-hook")]
fn run_settings_roundtrip_check(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("create probe dir: {e}"))?;
    let path = dir.join("settings.json");
    let probe = AppSettings {
        coding_language: "rust".to_string(),
        typer_delay_secs: 9,
        typer_wpm: 77,
        ..Default::default()
    };
    let mut legacy =
        serde_json::to_vec_pretty(&probe).map_err(|e| format!("serialize legacy probe: {e}"))?;
    fs::write(&path, &legacy).map_err(|e| format!("write legacy probe: {e}"))?;
    crate::config::secrets::zeroize_bytes(&mut legacy);
    if crate::config::at_rest::is_sealed(
        &fs::read(&path).map_err(|e| format!("read legacy probe: {e}"))?,
    ) {
        return Err("legacy probe unexpectedly started sealed".to_string());
    }
    let loaded = load_settings_from_path(&path);
    if loaded.coding_language != "rust" || loaded.typer_delay_secs != 9 || loaded.typer_wpm != 77 {
        return Err("legacy plain-text settings did not load".to_string());
    }
    save_settings_to_path(&path, &loaded)?;
    let stored = fs::read(&path).map_err(|e| format!("read sealed probe: {e}"))?;
    if !crate::config::at_rest::is_sealed(&stored) {
        return Err("settings file was not sealed after save".to_string());
    }
    if stored
        .windows(b"codingLanguage".len())
        .any(|window| window == b"codingLanguage")
    {
        return Err("sealed settings file contains plaintext JSON".to_string());
    }
    let reloaded = load_settings_from_path(&path);
    if reloaded.coding_language != "rust"
        || reloaded.typer_delay_secs != 9
        || reloaded.typer_wpm != 77
    {
        return Err("sealed settings did not reload".to_string());
    }
    fs::write(
        dir.join("report.txt"),
        format!(
            "ok=true\nloaded_language={}\nloaded_delay={}\nloaded_wpm={}\nsealed=true\nreloaded=true\n",
            reloaded.coding_language, reloaded.typer_delay_secs, reloaded.typer_wpm
        ),
    )
    .map_err(|e| format!("write settings probe report: {e}"))?;
    Ok(())
}

/// Handles `--settings-roundtrip-check <dir>` in verification builds. It
/// writes a legacy plain-text settings file, loads it, saves it sealed, and
/// reloads it through the production path helpers without touching user data.
#[cfg(feature = "stealth-test-hook")]
pub fn handle_settings_roundtrip_cli() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--settings-roundtrip-check")) {
        return false;
    }
    let dir = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("rustcluely-settings-roundtrip"));
    if let Err(error) = run_settings_roundtrip_check(&dir) {
        let _ = fs::write(dir.join("report.txt"), format!("ok=false\nerror={error}\n"));
        std::process::exit(1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifting_local_only_requires_an_explicit_start_for_cloud_voice() {
        let restricted = AppSettings {
            local_only: true,
            stt_engine: SttEngineMode::Deepgram,
            ..Default::default()
        };
        let mut next = restricted.clone();
        assert!(!restricted.restores_cloud_voice(&next));
        next.local_only = false;
        assert!(restricted.restores_cloud_voice(&next));
        assert!(!next.restores_cloud_voice(&restricted));
        next.stt_engine = SttEngineMode::LocalWhisper;
        assert!(!restricted.restores_cloud_voice(&next));
    }

    #[test]
    fn missing_providers_stay_disabled_and_local_only_takes_precedence() {
        let mut settings = AppSettings {
            local_only: true,
            stt_engine: SttEngineMode::GeminiLive,
            ..Default::default()
        };
        settings
            .routes
            .retain(|r| r.provider != LlmProviderId::Gemini);
        for route in &mut settings.routes {
            route.enabled = true;
        }
        let settings = normalize_loaded_settings(settings);
        assert!(
            settings
                .routes
                .iter()
                .all(|r| r.provider != LlmProviderId::Gemini || !r.enabled)
        );
        let actual = settings.effective();
        assert_eq!(actual.stt_engine, SttEngineMode::LocalWhisper);
        assert_eq!(actual.routes.len(), 1);
        assert_eq!(actual.routes[0].provider, LlmProviderId::Ollama);
        assert_eq!(settings.stt_engine, SttEngineMode::GeminiLive);
    }

    #[test]
    fn listener_restarts_only_for_voice_settings() {
        let base = AppSettings::default();
        let voice_changes: [fn(&mut AppSettings); 7] = [
            |s| s.stt_engine = SttEngineMode::GroqWhisper,
            |s| s.whisper_model = WhisperModelId::BaseEnQ5,
            |s| s.gemini_live_model = "another-model".to_string(),
            |s| s.whisper_language = "hi".to_string(),
            |s| s.audio_source_mode = AudioSourceMode::Mic,
            |s| s.vad_silence_ms = 900,
            |s| s.live_captions = false,
        ];
        for change in voice_changes {
            let mut next = base.clone();
            change(&mut next);
            assert!(base.listener_settings_differ(&next), "{next:?}");
        }
        let mut other = base.clone();
        other.active_skill = "system_design".to_string();
        other.stealth.opacity = 0.5;
        other.live_watch_enabled = true;
        other.voice_auto_send = false;
        assert!(!base.listener_settings_differ(&other));
    }

    #[test]
    fn voice_auto_send_defaults_true_when_missing_and_persists_false() {
        assert!(AppSettings::default().voice_auto_send);
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("voiceAutoSend");
        let loaded: AppSettings = serde_json::from_value(value).unwrap();
        assert!(loaded.voice_auto_send);

        let disabled = AppSettings {
            voice_auto_send: false,
            ..Default::default()
        };
        let round_trip: AppSettings =
            serde_json::from_str(&serde_json::to_string(&disabled).unwrap()).unwrap();
        assert!(!round_trip.voice_auto_send);
    }

    #[test]
    fn settings_round_trip_preserves_stealth_and_routes() {
        let mut s = AppSettings {
            coding_language: "rust".to_string(),
            ..Default::default()
        };
        s.stealth.opaque_mode = true;
        s.stealth.opacity = 0.85;
        s.stealth.evasion_mode = false;

        let json = serde_json::to_string(&s).expect("serialize settings");
        let parsed: AppSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert_eq!(parsed.coding_language, "rust");
        assert!(parsed.stealth.opaque_mode);
        assert!((parsed.stealth.opacity - 0.85).abs() < f32::EPSILON);
        assert!(!parsed.stealth.evasion_mode);
    }

    #[test]
    fn nemotron_model_id_round_trips_and_only_it_uses_sherpa() {
        let json = serde_json::to_string(&WhisperModelId::NemotronStreamingEn).unwrap();
        assert_eq!(json, "\"nemotron-streaming-en-0.6b\"");
        let parsed: WhisperModelId = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, WhisperModelId::NemotronStreamingEn);
        assert!(parsed.is_nemotron());
        assert!(!WhisperModelId::BaseEnQ5.is_nemotron());
        assert!(!WhisperModelId::SmallQ5.is_nemotron());
        assert!(!WhisperModelId::LargeV3TurboQ5.is_nemotron());
    }

    #[test]
    fn normalize_loaded_settings_resets_click_through_and_backfills_providers() {
        let mut partial = AppSettings::default();
        partial.stealth.click_through = true;
        partial
            .routes
            .retain(|r| r.provider == LlmProviderId::Gemini);

        let normalized = normalize_loaded_settings(partial);
        assert!(!normalized.stealth.click_through);
        assert!(
            normalized
                .routes
                .iter()
                .any(|r| r.provider == LlmProviderId::Openai)
        );
        assert!(
            normalized
                .routes
                .iter()
                .any(|r| r.provider == LlmProviderId::Anthropic)
        );
        assert!(
            normalized
                .routes
                .iter()
                .any(|r| r.provider == LlmProviderId::Custom)
        );
    }

    #[test]
    fn a_saved_groq_route_with_the_retired_model_gets_the_replacement() {
        let mut saved = AppSettings::default();
        for route in &mut saved.routes {
            match route.provider {
                LlmProviderId::Groq => route.model = RETIRED_GROQ_MODEL.to_string(),
                LlmProviderId::Gemini => route.model = "gemini-3.8-flash".to_string(),
                _ => {}
            }
        }
        let normalized = normalize_loaded_settings(saved);
        let model_of = |provider: LlmProviderId| {
            normalized
                .routes
                .iter()
                .find(|r| r.provider == provider)
                .map(|r| r.model.clone())
        };
        assert_eq!(
            model_of(LlmProviderId::Groq).as_deref(),
            Some(DEFAULT_GROQ_MODEL)
        );
        // Other saved models stay as the user set them.
        assert_eq!(
            model_of(LlmProviderId::Gemini).as_deref(),
            Some("gemini-3.8-flash")
        );

        // A Groq model that the user picked is not changed.
        let mut own = AppSettings::default();
        for route in &mut own.routes {
            if route.provider == LlmProviderId::Groq {
                route.model = "qwen/qwen3.6-27b".to_string();
            }
        }
        let kept = normalize_loaded_settings(own);
        assert!(
            kept.routes
                .iter()
                .any(|r| r.provider == LlmProviderId::Groq && r.model == "qwen/qwen3.6-27b")
        );
    }

    /// A saved settings file with a few values that differ from the defaults, changed by `edit`.
    fn saved_settings_json(edit: impl FnOnce(&mut Value)) -> String {
        let mut saved = AppSettings {
            coding_language: "rust".to_string(),
            vad_silence_ms: 2400,
            ..Default::default()
        };
        for route in &mut saved.routes {
            match route.provider {
                LlmProviderId::Gemini => route.model = "gemini-3.8-flash".to_string(),
                LlmProviderId::Custom => route.model = "my-model".to_string(),
                _ => {}
            }
        }
        let mut json = serde_json::to_value(saved).expect("serialize settings");
        edit(&mut json);
        json.to_string()
    }

    fn model_of(settings: &AppSettings, provider: LlmProviderId) -> Option<&str> {
        settings
            .routes
            .iter()
            .find(|r| r.provider == provider)
            .map(|r| r.model.as_str())
    }

    fn assert_saved_values_kept(loaded: &AppSettings) {
        assert_eq!(loaded.coding_language, "rust");
        assert_eq!(loaded.vad_silence_ms, 2400);
        assert_eq!(
            model_of(loaded, LlmProviderId::Gemini),
            Some("gemini-3.8-flash")
        );
        assert_eq!(model_of(loaded, LlmProviderId::Custom), Some("my-model"));
    }

    #[test]
    fn a_readable_settings_file_loads_as_saved() {
        assert_saved_values_kept(&parse_saved_settings(&saved_settings_json(|_| {})));
    }

    #[test]
    fn a_value_this_version_cannot_read_gets_its_default_and_the_rest_stays() {
        let raw = saved_settings_json(|json| {
            json["whisperModel"] = "a-model-from-a-newer-version".into();
            json["typerWpm"] = "fast".into();
        });
        let loaded = parse_saved_settings(&raw);
        let defaults = AppSettings::default();
        assert_eq!(loaded.whisper_model, defaults.whisper_model);
        assert_eq!(loaded.typer_wpm, defaults.typer_wpm);
        assert_saved_values_kept(&loaded);
    }

    #[test]
    fn settings_are_sealed_at_rest_and_plain_text_legacy_settings_migrate() {
        let mut settings = AppSettings {
            coding_language: "rust".to_string(),
            ..Default::default()
        };
        let custom = settings
            .routes
            .iter_mut()
            .find(|r| r.provider == LlmProviderId::Custom)
            .unwrap();
        custom.advanced.extra_headers = vec![CustomHeader {
            name: "X-Secret".to_string(),
            value: "token-123".to_string(),
        }];
        let legacy = serde_json::to_string_pretty(&settings).unwrap();
        let from_legacy = decode_saved_settings(legacy.as_bytes());
        assert_eq!(from_legacy.coding_language, "rust");
        assert_eq!(
            from_legacy
                .routes
                .iter()
                .find(|r| r.provider == LlmProviderId::Custom)
                .unwrap()
                .advanced
                .extra_headers[0]
                .value,
            "token-123"
        );

        let sealed = encode_saved_settings(&settings).unwrap();
        assert!(crate::config::at_rest::is_sealed(&sealed));
        assert!(!sealed.windows(9).any(|w| w == b"token-123"));
        let reopened = decode_saved_settings(&sealed);
        assert_eq!(reopened.coding_language, "rust");
        assert_eq!(
            reopened
                .routes
                .iter()
                .find(|r| r.provider == LlmProviderId::Custom)
                .unwrap()
                .advanced
                .extra_headers[0]
                .value,
            "token-123"
        );

        let damaged = decode_saved_settings(b"DPLOC1\0not-a-valid-blob");
        assert!(damaged.routes.iter().all(|route| !route.enabled));
    }

    #[test]
    fn settings_save_loads_reseal_legacy_recover_backup_and_clamp_ranges() {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-settings-recovery-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");

        // Legacy plain file is re-sealed immediately on load.
        let plain_json = serde_json::to_string_pretty(&AppSettings {
            coding_language: "rust".into(),
            ..Default::default()
        })
        .unwrap();
        fs::write(&path, plain_json).unwrap();
        let loaded = load_settings_from_path(&path);
        assert_eq!(loaded.coding_language, "rust");
        assert!(crate::config::at_rest::is_sealed(&fs::read(&path).unwrap()));

        // Saving a newer version rotates a sealed `.bak` of the previous valid file.
        let mut newer = loaded.clone();
        newer.coding_language = "python".into();
        save_settings_to_path(&path, &newer).unwrap();
        let bak_raw = fs::read(path.with_added_extension("bak")).unwrap();
        assert!(crate::config::at_rest::is_sealed(&bak_raw));
        assert_eq!(
            try_decode_valid_settings(&bak_raw).unwrap().coding_language,
            "rust"
        );

        // Corrupt primary recovers `.bak` instead of resetting to disabled defaults.
        fs::write(&path, b"{not json").unwrap();
        let recovered = load_settings_from_path(&path);
        assert_eq!(recovered.coding_language, "rust");
        assert!(recovered.routes.iter().any(|r| r.enabled));

        // Range sanitization clamps numbers without resetting click_through.
        let mut extreme = AppSettings {
            typer_wpm: 0,
            live_watch_interval_ms: 1,
            vad_silence_ms: 99_999,
            window_gap_px: u32::MAX,
            active_skill: "../../outside".into(),
            ..Default::default()
        };
        extreme.stealth.click_through = true;
        extreme.stealth.opacity = f32::NAN;
        let clean = sanitize_settings_ranges(extreme);
        assert_eq!(clean.typer_wpm, 30);
        assert_eq!(clean.live_watch_interval_ms, 1200);
        assert_eq!(clean.vad_silence_ms, 10_000);
        assert_eq!(clean.window_gap_px, 400);
        assert_eq!(clean.active_skill, "dsa");
        assert!(clean.stealth.click_through);
        assert!(clean.stealth.opacity.is_finite());

        fs::remove_dir_all(dir).unwrap();
    }

    fn now_nanos() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    #[test]
    fn recovery_never_enables_missing_routes() {
        for raw in ["{", "{}", r#"{"routes":false}"#, r#"{"routes":[]}"#] {
            let settings = normalize_loaded_settings(parse_saved_settings(raw));
            assert!(settings.routes.iter().all(|r| !r.enabled));
        }
    }

    #[test]
    fn a_route_this_version_cannot_read_is_dropped_and_the_other_routes_stay() {
        let raw = saved_settings_json(|json| {
            let routes = json["routes"].as_array_mut().expect("routes");
            routes.insert(
                1,
                serde_json::json!({
                    "provider": "a-provider-from-a-newer-version",
                    "model": "m",
                    "baseUrl": null,
                    "enabled": true
                }),
            );
        });
        let loaded = normalize_loaded_settings(parse_saved_settings(&raw));
        assert_eq!(loaded.routes.len(), AppSettings::default().routes.len());
        assert_saved_values_kept(&loaded);
    }

    #[test]
    fn a_missing_setting_gets_its_default_and_the_rest_stays() {
        let raw = saved_settings_json(|json| {
            json.as_object_mut()
                .expect("settings object")
                .remove("windowGapPx");
        });
        let loaded = parse_saved_settings(&raw);
        assert_eq!(loaded.window_gap_px, AppSettings::default().window_gap_px);
        assert_saved_values_kept(&loaded);
    }

    #[test]
    fn text_that_is_not_a_settings_object_gives_the_defaults() {
        for raw in ["", "not json", "[]", "{\"codingLanguage\":"] {
            let loaded = parse_saved_settings(raw);
            assert_eq!(loaded.coding_language, "cpp", "{raw:?}");
        }
    }

    #[test]
    fn settings_saved_before_live_captions_keep_them_on() {
        let mut value = serde_json::to_value(AppSettings {
            live_captions: false,
            ..Default::default()
        })
        .expect("serialize settings");
        value.as_object_mut().unwrap().remove("liveCaptions");

        let parsed: AppSettings = serde_json::from_value(value).expect("deserialize old settings");
        assert!(parsed.live_captions);
    }

    #[test]
    fn settings_saved_before_evasion_mode_enable_it_and_keep_other_stealth_values() {
        let mut value = serde_json::to_value(AppSettings {
            ..Default::default()
        })
        .expect("serialize settings");
        let stealth = value["stealth"].as_object_mut().expect("stealth object");
        stealth.remove("evasionMode");
        stealth.insert("opaqueMode".to_string(), serde_json::Value::Bool(true));
        stealth.insert("opacity".to_string(), serde_json::json!(0.55));

        let parsed: AppSettings = serde_json::from_value(value).expect("deserialize old settings");
        assert!(parsed.stealth.evasion_mode);
        assert!(parsed.stealth.opaque_mode);
        assert!((parsed.stealth.opacity - 0.55).abs() < f32::EPSILON);
    }

    #[test]
    fn gemini_live_loads_and_a_file_without_its_model_gets_the_default_model() {
        let raw = saved_settings_json(|json| {
            json["sttEngine"] = "gemini_live".into();
            json.as_object_mut()
                .expect("settings object")
                .remove("geminiLiveModel");
        });
        let loaded = parse_saved_settings(&raw);
        assert_eq!(loaded.stt_engine, SttEngineMode::GeminiLive);
        assert_eq!(loaded.gemini_live_model, DEFAULT_GEMINI_LIVE_MODEL);
        assert_saved_values_kept(&loaded);
    }

    #[test]
    fn routes_of_an_older_settings_file_load_and_save_unchanged() {
        let old_routes = serde_json::json!([
            {"provider": "gemini", "model": "gemini-2.5-flash", "enabled": true},
            {"provider": "custom", "model": "my-model", "baseUrl": "https://llm.internal/v1", "enabled": false}
        ]);
        let routes: Vec<ProviderRoute> = serde_json::from_value(old_routes.clone()).unwrap();
        assert!(routes.iter().all(|r| r.advanced.is_default()));
        // Saved again, the routes have no new field, so the file stays as it was.
        let mut expected = old_routes;
        expected[0]["baseUrl"] = serde_json::Value::Null;
        assert_eq!(serde_json::to_value(&routes).unwrap(), expected);
    }

    #[test]
    fn custom_advanced_round_trips_in_camel_case() {
        let mut settings = AppSettings::default();
        let custom = settings
            .routes
            .iter_mut()
            .find(|r| r.provider == LlmProviderId::Custom)
            .unwrap();
        custom.advanced = CustomAdvanced {
            user_agent: "my-app/1.0".to_string(),
            key_header: CustomKeyHeader::Header,
            key_header_name: "Header-Name".to_string(),
            extra_headers: vec![CustomHeader {
                name: "X-Name".to_string(),
                value: "value".to_string(),
            }],
            extra_body: r#"{"key": "value"}"#.to_string(),
            timeout_secs: Some(30),
        };
        let json = serde_json::to_value(&settings).unwrap();
        let saved = json["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["provider"] == "custom")
            .unwrap();
        assert_eq!(saved["advanced"]["userAgent"], "my-app/1.0");
        assert_eq!(saved["advanced"]["keyHeader"], "header");
        assert_eq!(saved["advanced"]["keyHeaderName"], "Header-Name");
        assert_eq!(saved["advanced"]["extraHeaders"][0]["name"], "X-Name");
        assert_eq!(saved["advanced"]["timeoutSecs"], 30);
        let parsed: AppSettings = serde_json::from_value(json).unwrap();
        let parsed_custom = parsed
            .routes
            .iter()
            .find(|r| r.provider == LlmProviderId::Custom)
            .unwrap();
        assert_eq!(parsed_custom.advanced.timeout_secs, Some(30));
        assert_eq!(parsed_custom.advanced.extra_headers.len(), 1);
        assert_eq!(parsed_custom.advanced.user_agent, "my-app/1.0");
        // A tool name alone is not the default, so it is saved.
        assert!(
            !CustomAdvanced {
                user_agent: "my-app/1.0".to_string(),
                ..Default::default()
            }
            .is_default()
        );

        for (mode, text) in [
            (CustomKeyHeader::Bearer, "\"bearer\""),
            (CustomKeyHeader::Header, "\"header\""),
            (CustomKeyHeader::NoKey, "\"none\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), text);
            assert_eq!(serde_json::from_str::<CustomKeyHeader>(text).unwrap(), mode);
        }
        // Missing fields take their defaults.
        let partial: CustomAdvanced = serde_json::from_str(r#"{"keyHeader": "none"}"#).unwrap();
        assert_eq!(partial.key_header, CustomKeyHeader::NoKey);
        assert!(partial.extra_headers.is_empty() && partial.timeout_secs.is_none());
        assert!(partial.user_agent.is_empty());
    }

    #[test]
    fn debug_output_hides_header_values_the_tool_name_and_the_body() {
        let advanced = CustomAdvanced {
            user_agent: "secret-tool-name".to_string(),
            extra_headers: vec![CustomHeader {
                name: "X-Name".to_string(),
                value: "secret-header-value".to_string(),
            }],
            extra_body: r#"{"secret-body-field": 1}"#.to_string(),
            ..Default::default()
        };
        let text = format!("{advanced:?}");
        assert!(text.contains("X-Name"), "{text}");
        assert!(text.contains("user_agent_chars: 16"), "{text}");
        assert!(!text.contains("secret-tool-name"), "{text}");
        assert!(!text.contains("secret-header-value"), "{text}");
        assert!(!text.contains("secret-body-field"), "{text}");
    }

    fn header(name: &str, value: &str) -> CustomHeader {
        CustomHeader {
            name: name.to_string(),
            value: value.to_string(),
        }
    }

    /// Settings whose Custom route has these Advanced values, normalized as on load.
    fn loaded_with(advanced: CustomAdvanced) -> CustomAdvanced {
        let mut settings = AppSettings::default();
        for route in &mut settings.routes {
            if route.provider == LlmProviderId::Custom {
                route.advanced = advanced.clone();
            }
        }
        let json = serde_json::to_string(&settings).unwrap();
        let loaded = normalize_loaded_settings(serde_json::from_str(&json).unwrap());
        crate::ai::custom_request::check_routes(&loaded.routes)
            .expect("settings that were loaded can be saved again");
        loaded
            .routes
            .into_iter()
            .find(|r| r.provider == LlmProviderId::Custom)
            .unwrap()
            .advanced
    }

    #[test]
    fn a_user_agent_extra_header_moves_into_the_tool_name_on_load() {
        let loaded = loaded_with(CustomAdvanced {
            extra_headers: vec![
                header("X-Name", "value"),
                header(" user-agent ", " my-app/1.0 "),
            ],
            ..Default::default()
        });
        assert_eq!(loaded.user_agent, "my-app/1.0");
        assert_eq!(loaded.extra_headers, vec![header("X-Name", "value")]);
    }

    #[test]
    fn a_tool_name_that_is_set_stays_and_the_row_goes() {
        let loaded = loaded_with(CustomAdvanced {
            user_agent: "set-app/2.0".to_string(),
            extra_headers: vec![
                header("User-Agent", "row-app/1.0"),
                header("USER-AGENT", "other/1.0"),
            ],
            ..Default::default()
        });
        assert_eq!(loaded.user_agent, "set-app/2.0");
        assert!(loaded.extra_headers.is_empty());
        // Without such a row, nothing changes.
        let plain = CustomAdvanced {
            user_agent: "my-app/1.0".to_string(),
            extra_headers: vec![header("X-Name", "value")],
            ..Default::default()
        };
        assert_eq!(loaded_with(plain.clone()), plain);
    }
}
