use crate::ai::providers::ChatMessage;
use crate::skills::profile::ProfileSelection;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::AppHandle;

pub const MAX_HISTORY_MESSAGES: usize = 30;
/// Bounds on stored session and per-session entry counts keep disk and IPC payloads finite.
pub const MAX_SESSIONS: usize = 100;
pub const MAX_ENTRIES_PER_SESSION: usize = 1_000;
/// Replay history stays inside this character budget, so small local models do not
/// reject requests that carry fifteen long turns.
pub const MAX_HISTORY_CHARS: usize = 24_000;
const MAX_TITLE_CHARS: usize = 42;
/// Longest user text kept for history replay. A screen OCR or a problem statement fits; a big
/// dropped file keeps only its start, so follow-up requests stay small.
pub const MAX_REPLAY_PROMPT_CHARS: usize = 6_000;
const SCREENSHOT_NOTE: &str =
    "[A screenshot was attached to this message. It is not kept in the chat history.]";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAnswerEntry {
    pub id: String,
    /// Short preview shown in the deck.
    pub prompt: String,
    /// The user text sent to the model, replayed as history in follow-ups. Empty in old files.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_prompt: String,
    pub source: String,
    pub skill_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_elapsed_ms: Option<u64>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSession {
    #[serde(default)]
    pub profile_fields: ProfileSelection,
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub entries: Vec<StoredAnswerEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatStore {
    /// Session-local ordering for snapshots sent to multiple WebViews. Old
    /// replies to get_app_state must never resurrect an already deleted chat.
    #[serde(skip_deserializing)]
    pub revision: u64,
    pub sessions: Vec<ChatSession>,
    pub active_session_id: String,
}

impl Default for ChatStore {
    fn default() -> Self {
        let initial = new_blank_session(1, now_ms());
        let id = initial.id.clone();
        Self {
            revision: 0,
            sessions: vec![initial],
            active_session_id: id,
        }
    }
}

impl ChatStore {
    pub fn ensure_valid(&mut self) {
        if self.sessions.is_empty() {
            let fresh = new_blank_session(1, now_ms());
            self.active_session_id = fresh.id.clone();
            self.sessions.push(fresh);
            return;
        }
        if !self.sessions.iter().any(|s| s.id == self.active_session_id) {
            self.active_session_id = self.sessions[self.sessions.len() - 1].id.clone();
        }
    }

    pub fn create_session(&mut self) -> &ChatSession {
        self.revision += 1;
        let ts = now_ms();
        let next_num = self.next_chat_number();
        let session = new_blank_session(next_num, ts);
        self.active_session_id = session.id.clone();
        self.sessions.push(session);
        if self.sessions.len() > MAX_SESSIONS {
            self.sessions.remove(0);
        }
        self.sessions.last().expect("just pushed session")
    }

    pub fn select_session(&mut self, session_id: &str) -> Result<(), String> {
        if self.sessions.iter().any(|s| s.id == session_id) {
            self.revision += 1;
            self.active_session_id = session_id.to_string();
            Ok(())
        } else {
            Err(format!("Chat session `{session_id}` not found"))
        }
    }

    pub fn delete_session(&mut self, session_id: &str) -> Result<(), String> {
        let idx = self
            .sessions
            .iter()
            .position(|s| s.id == session_id)
            .ok_or_else(|| format!("Chat session `{session_id}` not found"))?;
        self.revision += 1;
        self.sessions.remove(idx);

        if self.sessions.is_empty() {
            let fresh = new_blank_session(1, now_ms());
            self.active_session_id = fresh.id.clone();
            self.sessions.push(fresh);
        } else if self.active_session_id == session_id {
            let next_idx = idx.min(self.sessions.len() - 1);
            self.active_session_id = self.sessions[next_idx].id.clone();
        }
        Ok(())
    }

    pub fn upsert_entry_init(&mut self, session_id: &str, entry: StoredAnswerEntry) -> bool {
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == session_id) {
            self.revision += 1;
            session.updated_at = now_ms();
            let prompt_trimmed = entry.prompt.trim();
            let is_loading_placeholder = prompt_trimmed.starts_with("Capturing ")
                || prompt_trimmed.starts_with("Reading dropped file");
            let has_default_title = session.title.starts_with("Chat ") || session.title == "Chat";
            if !prompt_trimmed.is_empty()
                && !is_loading_placeholder
                && (session.entries.is_empty() || has_default_title)
            {
                session.title = derive_title(&entry.prompt, &session.title);
            }
            if let Some(existing) = session.entries.iter_mut().find(|e| e.id == entry.id) {
                existing.prompt = entry.prompt;
                existing.model_prompt = entry.model_prompt;
                existing.source = entry.source;
                existing.skill_id = entry.skill_id;
                existing.ocr_elapsed_ms = entry.ocr_elapsed_ms.or(existing.ocr_elapsed_ms);
                existing.streaming = true;
                existing.error = None;
            } else {
                session.entries.push(entry);
                if session.entries.len() > MAX_ENTRIES_PER_SESSION {
                    session.entries.remove(0);
                }
            }
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn finalize_entry(
        &mut self,
        session_id: &str,
        request_id: &str,
        provider: Option<String>,
        model: Option<String>,
        latency_ms: Option<u64>,
        content: Option<String>,
        error: Option<String>,
    ) {
        let Some(session) = self.sessions.iter_mut().find(|s| s.id == session_id) else {
            return;
        };
        if let Some(entry) = session.entries.iter_mut().find(|e| e.id == request_id) {
            self.revision += 1;
            session.updated_at = now_ms();
            if provider.is_some() {
                entry.provider = provider;
            }
            if model.is_some() {
                entry.model = model;
            }
            if latency_ms.is_some() {
                entry.latency_ms = latency_ms;
            }
            if let Some(text) = content {
                entry.content = text;
            }
            entry.error = error;
            entry.streaming = false;
        }
    }

    /// Stores partial streamed text, so a crash or a later failure keeps what already arrived.
    /// Returns true when the stored text changed.
    pub fn checkpoint_entry(&mut self, session_id: &str, request_id: &str, content: &str) -> bool {
        let mut changed = false;
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == session_id)
            && let Some(entry) = session.entries.iter_mut().find(|e| e.id == request_id)
            && entry.content != content
        {
            entry.content = content.to_string();
            entry.streaming = true;
            session.updated_at = now_ms();
            changed = true;
        }
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub fn history_messages_for(&self, session_id: &str) -> Vec<ChatMessage> {
        let Some(session) = self.sessions.iter().find(|s| s.id == session_id) else {
            return Vec::new();
        };
        // `trim_history` only removes from the front and keeps at most
        // `MAX_HISTORY_MESSAGES` messages, so only the newest `MAX_HISTORY_MESSAGES`
        // valid messages can survive. Collect those zero-copy first, then clone at
        // most 30 strings instead of cloning and shifting an unbounded history.
        let mut refs: Vec<(&'static str, &str)> = Vec::with_capacity(MAX_HISTORY_MESSAGES);
        for entry in session.entries.iter().rev() {
            let user_text = if entry.model_prompt.trim().is_empty() {
                entry.prompt.trim()
            } else {
                entry.model_prompt.trim()
            };
            if entry.error.is_some() || entry.content.trim().is_empty() || user_text.is_empty() {
                continue;
            }
            refs.push(("assistant", entry.content.as_str()));
            refs.push(("user", user_text));
            if refs.len() >= MAX_HISTORY_MESSAGES {
                break;
            }
        }
        if refs.len() > MAX_HISTORY_MESSAGES {
            refs.truncate(MAX_HISTORY_MESSAGES);
        }
        refs.reverse();
        let mut msgs: Vec<ChatMessage> = refs
            .into_iter()
            .map(|(role, text)| ChatMessage {
                role: role.to_string(),
                text: text.to_string(),
            })
            .collect();
        trim_history(&mut msgs);
        msgs
    }

    pub fn active_history_messages(&self) -> Vec<ChatMessage> {
        self.history_messages_for(&self.active_session_id)
    }

    pub fn reset_all_sessions(&mut self) {
        self.revision += 1;
        self.sessions.clear();
        let fresh = new_blank_session(1, now_ms());
        self.active_session_id = fresh.id.clone();
        self.sessions.push(fresh);
    }

    fn next_chat_number(&self) -> usize {
        let max_num = self
            .sessions
            .iter()
            .filter_map(|s| {
                s.title
                    .strip_prefix("Chat ")
                    .and_then(|n| n.parse::<usize>().ok())
            })
            .max()
            .unwrap_or(0);
        max_num.max(self.sessions.len()) + 1
    }
}

/// Drops the oldest complete turns until the replay history fits the message and
/// character budgets. The newest turn always stays, and a request never starts with
/// an assistant message.
pub fn trim_history(messages: &mut Vec<ChatMessage>) {
    let chars = |text: &str| text.chars().count();
    while messages.len() > MAX_HISTORY_MESSAGES {
        messages.remove(0);
    }
    let mut total: usize = messages.iter().map(|m| chars(&m.text)).sum();
    while total > MAX_HISTORY_CHARS && messages.len() > 2 {
        let first = messages.remove(0);
        total = total.saturating_sub(chars(&first.text));
        if messages.len() > 2 && messages[0].role != "user" {
            let second = messages.remove(0);
            total = total.saturating_sub(chars(&second.text));
        }
    }
    while messages.first().is_some_and(|m| m.role != "user") {
        messages.remove(0);
    }
}

/// Builds the history text of a request: the prompt sent to the model, with a note when a
/// screenshot went with it (the image itself is not kept), cut to MAX_REPLAY_PROMPT_CHARS.
pub fn replay_prompt_text(prompt: &str, had_image: bool) -> String {
    let prompt = prompt.trim();
    let mut text = String::new();
    if had_image {
        text.push_str(SCREENSHOT_NOTE);
        if !prompt.is_empty() {
            text.push_str("\n\n");
        }
    }
    let total = prompt.chars().count();
    if total > MAX_REPLAY_PROMPT_CHARS {
        text.extend(prompt.chars().take(MAX_REPLAY_PROMPT_CHARS));
        text.push_str(&format!(
            "\n[... {} more characters are not kept in the chat history]",
            total - MAX_REPLAY_PROMPT_CHARS
        ));
    } else {
        text.push_str(prompt);
    }
    text
}

fn new_blank_session(index: usize, ts: u64) -> ChatSession {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    ChatSession {
        profile_fields: ProfileSelection::default(),
        id: format!("chat-{ts}-{index}-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        title: format!("Chat {index}"),
        created_at: ts,
        updated_at: ts,
        entries: Vec::new(),
    }
}

fn derive_title(prompt: &str, fallback: &str) -> String {
    let clean: String = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = clean.to_ascii_lowercase();
    if clean.is_empty()
        || lower.starts_with("capturing ")
        || lower.starts_with("reading dropped file")
    {
        return fallback.to_string();
    }
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() <= MAX_TITLE_CHARS {
        clean
    } else {
        let mut cut: String = chars[..MAX_TITLE_CHARS.saturating_sub(1)].iter().collect();
        cut.push('…');
        cut
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn chats_file_path(_app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::config::paths::config_dir();
    Ok(dir.join("chats.json"))
}

pub fn load_chats(app: &AppHandle) -> (ChatStore, Option<String>) {
    match chats_file_path(app) {
        Ok(path) => load_from(&path),
        Err(error) => (ChatStore::default(), Some(error)),
    }
}

const MAX_CHATS_FILE_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn read_capped_bytes(path: &Path, max_bytes: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "stored file exceeds size limit",
        ));
    }
    Ok(bytes)
}

fn decode(raw: &[u8]) -> Result<ChatStore, serde_json::Error> {
    let plain = crate::config::at_rest::decode_record(raw);
    let mut store: ChatStore = serde_json::from_slice(&plain)?;
    for session in &mut store.sessions {
        for entry in &mut session.entries {
            // An interrupted turn cannot resume after restart.
            if entry.streaming {
                entry.streaming = false;
                entry.error = Some("Interrupted before completion".into());
            }
        }
    }
    store.ensure_valid();
    Ok(store)
}

fn load_from(path: &Path) -> (ChatStore, Option<String>) {
    let backup = path.with_added_extension("bak");
    let primary = read_capped_bytes(path, MAX_CHATS_FILE_BYTES);
    if let Ok(bytes) = &primary
        && let Ok(store) = decode(bytes)
    {
        if !crate::config::at_rest::is_sealed(bytes) {
            // Legacy plain file: seal it on disk right away (and seal any rotated backup).
            let _ = save_to(path, &store, false);
        }
        return (store, None);
    }
    let previous = read_capped_bytes(&backup, MAX_CHATS_FILE_BYTES);
    if let Ok(bytes) = &previous
        && let Ok(store) = decode(bytes)
    {
        return (
            store,
            Some("Recovered the last good backup in memory. Save to restore it on disk.".into()),
        );
    }
    let missing = |r: &std::io::Result<Vec<u8>>| matches!(r, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    let warning = if missing(&primary) && missing(&previous) {
        None
    } else {
        Some(
            "Chat history could not be read. Changes are in memory until a successful save.".into(),
        )
    };
    (ChatStore::default(), warning)
}

fn discard(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

// Serialized by AppState.chats (or the settings writer lock for settings.json).
// Same-directory replacement keeps a complete version visible if writing,
// flushing or renaming the new version fails.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    replace_with(path, |file| file.write_all(bytes))
}

fn replace_with(
    path: &Path,
    write_contents: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let staging = path.with_added_extension("writing");
    discard(&staging)?;
    let write = || {
        let mut file = fs::File::create_new(&staging)?;
        write_contents(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, path)
    };
    let result = write();
    if result.is_err() {
        let _ = discard(&staging);
    }
    result
}

fn seal_store(store: &ChatStore) -> std::io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(store)?;
    let sealed = crate::config::at_rest::seal(&bytes);
    crate::config::secrets::zeroize_bytes(&mut bytes);
    sealed.map_err(std::io::Error::other)
}

fn save_to(path: &Path, store: &ChatStore, purge: bool) -> std::io::Result<()> {
    let sealed = seal_store(store)?;
    let backup = path.with_added_extension("bak");
    let damaged = path.with_added_extension("damaged");
    if purge {
        // Never rotate a deleted conversation back into recovery storage.
        for copy in [&backup, &damaged] {
            discard(&copy.with_added_extension("writing"))?;
            discard(copy)?;
        }
    } else {
        match read_capped_bytes(path, MAX_CHATS_FILE_BYTES) {
            Ok(raw) => {
                if let Ok(previous) = decode(&raw) {
                    // Always seal rotated backups so plaintext never lands in `.bak`.
                    let sealed_prev = seal_store(&previous)?;
                    replace_file(&backup, &sealed_prev)?;
                } else {
                    // Keep a sealed copy of unreadable bytes for diagnostics, never plain text.
                    if let Ok(sealed_raw) = crate::config::at_rest::seal(&raw) {
                        let _ = replace_file(&damaged, &sealed_raw);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !backup.try_exists()? {
                    replace_file(&backup, &sealed)?;
                }
            }
            Err(e) => return Err(e),
        }
    }
    replace_file(path, &sealed)
}

pub fn save_chats(app: &AppHandle, store: &ChatStore, purge: bool) -> Result<(), String> {
    save_to(&chats_file_path(app)?, store, purge)
        .map_err(|e| format!("Chat changes are unsaved. {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_store_routes_entries_per_selected_session_until_deleted() {
        let mut store = ChatStore::default();
        let first_id = store.active_session_id.clone();

        store.upsert_entry_init(
            &first_id,
            StoredAnswerEntry {
                id: "req-1".into(),
                prompt: "Two Sum in C++".into(),
                model_prompt: String::new(),
                source: "screen".into(),
                skill_id: "dsa".into(),
                provider: Some("gemini".into()),
                model: Some("gemini-2.5-flash".into()),
                latency_ms: Some(410),
                ocr_elapsed_ms: None,
                content: "Use a hash map.".into(),
                streaming: false,
                error: None,
                created_at: 10,
            },
        );
        assert_eq!(store.sessions[0].title, "Two Sum in C++");

        let second_id = store.create_session().id.clone();
        assert_ne!(first_id, second_id);
        assert_eq!(store.active_session_id, second_id);
        assert!(store.active_history_messages().is_empty());

        store.upsert_entry_init(
            &second_id,
            StoredAnswerEntry {
                id: "req-2".into(),
                prompt: "Capturing screen and analyzing...".into(),
                model_prompt: String::new(),
                source: "snip".into(),
                skill_id: "general".into(),
                provider: None,
                model: None,
                latency_ms: None,
                ocr_elapsed_ms: None,
                content: String::new(),
                streaming: true,
                error: None,
                created_at: 20,
            },
        );
        assert_eq!(store.sessions[1].title, "Chat 2");
        store.upsert_entry_init(
            &second_id,
            StoredAnswerEntry {
                id: "req-2".into(),
                prompt: "Explain React hydration".into(),
                model_prompt: String::new(),
                source: "snip".into(),
                skill_id: "general".into(),
                provider: None,
                model: None,
                latency_ms: None,
                ocr_elapsed_ms: None,
                content: String::new(),
                streaming: true,
                error: None,
                created_at: 20,
            },
        );
        assert_eq!(store.sessions[1].title, "Explain React hydration");
        store.finalize_entry(
            &second_id,
            "req-2",
            Some("groq".into()),
            Some("llama-3.3-70b".into()),
            Some(320),
            Some("Hydration attaches event handlers.".into()),
            None,
        );

        // Switching back to Chat 1 keeps Chat 1's history isolated from Chat 2.
        store.select_session(&first_id).unwrap();
        let h1 = store.active_history_messages();
        assert_eq!(h1.len(), 2);
        assert_eq!(h1[0].text, "Two Sum in C++");

        // Deleting Chat 2 removes only Chat 2; deleting Chat 1 leaves a clean fresh chat.
        store.delete_session(&second_id).unwrap();
        assert_eq!(store.sessions.len(), 1);
        store.delete_session(&first_id).unwrap();
        assert_eq!(store.sessions.len(), 1);
        assert!(store.sessions[0].entries.is_empty());
    }

    fn answered(id: &str, prompt: &str, model_prompt: &str, content: &str) -> StoredAnswerEntry {
        StoredAnswerEntry {
            id: id.into(),
            prompt: prompt.into(),
            model_prompt: model_prompt.into(),
            source: "screen".into(),
            skill_id: "dsa".into(),
            provider: None,
            model: None,
            latency_ms: None,
            ocr_elapsed_ms: None,
            content: content.into(),
            streaming: false,
            error: None,
            created_at: 1,
        }
    }

    #[test]
    fn history_replays_the_sent_prompt_and_skips_empty_user_turns() {
        let mut store = ChatStore::default();
        let id = store.active_session_id.clone();
        let full_ocr = "Analyze this extracted captured screen content: Given an array of integers nums and an integer target, return indices of the two numbers that add up to target.";
        // OCR fast path: the deck shows a preview, follow-ups replay the full prompt.
        store.upsert_entry_init(
            &id,
            answered("a", "Given an array", full_ocr, "Use a hash map."),
        );
        // Image path with no OCR text: an empty preview must not become an empty message.
        store.upsert_entry_init(&id, answered("b", "", "", "It is a binary tree."));
        // An old entry from before model_prompt existed still replays its preview.
        store.upsert_entry_init(
            &id,
            answered("c", "Explain BFS", "", "BFS visits by level."),
        );

        let history = store.active_history_messages();
        let texts: Vec<&str> = history.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                full_ocr,
                "Use a hash map.",
                "Explain BFS",
                "BFS visits by level."
            ]
        );
        assert!(history.iter().all(|m| !m.text.trim().is_empty()));
        assert_eq!(history[0].role, "user");
        assert_eq!(history[1].role, "assistant");
    }

    #[test]
    fn replay_prompt_text_notes_screenshots_and_cuts_long_prompts() {
        let with_image = replay_prompt_text("Analyze this captured screen.", true);
        assert!(with_image.starts_with(SCREENSHOT_NOTE));
        assert!(with_image.ends_with("Analyze this captured screen."));
        assert_eq!(replay_prompt_text("  ", true), SCREENSHOT_NOTE);
        assert_eq!(replay_prompt_text("  ", false), "");

        let long = "x".repeat(MAX_REPLAY_PROMPT_CHARS + 25);
        let cut = replay_prompt_text(&long, false);
        assert!(cut.starts_with(&"x".repeat(MAX_REPLAY_PROMPT_CHARS)));
        assert!(cut.ends_with("[... 25 more characters are not kept in the chat history]"));
    }

    #[test]
    fn old_chat_files_without_model_prompt_still_load() {
        let raw = r#"{"sessions":[{"id":"chat-1-1","title":"Chat 1","createdAt":1,"updatedAt":1,"entries":[{"id":"r1","prompt":"Two Sum","source":"screen","skillId":"dsa","content":"Use a hash map.","streaming":false,"createdAt":1}]}],"activeSessionId":"chat-1-1"}"#;
        let store: ChatStore = serde_json::from_str(raw).expect("old file");
        assert_eq!(store.sessions[0].entries[0].model_prompt, "");
        assert_eq!(store.active_history_messages()[0].text, "Two Sum");
        // An empty model_prompt is not written back, so the file format stays the same.
        let saved = serde_json::to_string(&store).unwrap();
        assert!(!saved.contains("modelPrompt"));
    }

    fn temp_history() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-{}-{}",
            std::process::id(),
            ChatStore::default().active_session_id
        ));
        fs::create_dir(&dir).unwrap();
        dir.join("chats.json")
    }

    #[test]
    fn disk_full_after_partial_write_preserves_chat_and_removes_staging_file() {
        use std::io::{ErrorKind, Write};
        let path = temp_history();
        let saved = ChatStore::default();
        save_to(&path, &saved, false).unwrap();
        let failed = replace_with(&path, |file| {
            file.write_all(b"{partial")?;
            Err(ErrorKind::StorageFull.into())
        });
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::StorageFull);
        assert!(!path.with_added_extension("writing").exists());
        let (reopened, warning) = load_from(&path);
        assert_eq!(reopened.active_session_id, saved.active_session_id);
        assert!(warning.is_none());
        fs::remove_file(path.with_added_extension("bak")).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn interrupted_save_preserves_previous_file_and_recovers_on_corruption() {
        let path = temp_history();
        assert!(load_from(&path).1.is_none());
        let mut store = ChatStore::default();
        store.sessions[0].title = "Saved".into();
        save_to(&path, &store, false).unwrap();
        let staging = path.with_added_extension("writing");
        fs::create_dir(&staging).unwrap();
        store.sessions[0].title = "Later".into();
        assert!(save_to(&path, &store, false).is_err());
        assert_eq!(load_from(&path).0.sessions[0].title, "Saved");
        fs::remove_dir(&staging).unwrap();
        fs::write(&staging, b"partial").unwrap();
        save_to(&path, &store, false).unwrap();
        assert_eq!(load_from(&path).0.sessions[0].title, "Later");
        fs::write(&path, b"{corrupt").unwrap();
        let (restored, notice) = load_from(&path);
        assert!(notice.is_some());
        assert_eq!(restored.sessions[0].title, "Saved");
        save_to(&path, &restored, false).unwrap();
        let damaged_bytes = fs::read(path.with_added_extension("damaged")).unwrap();
        assert!(crate::config::at_rest::is_sealed(&damaged_bytes));
        assert_eq!(
            crate::config::at_rest::decode_record(&damaged_bytes),
            b"{corrupt"
        );
        assert!(load_from(&path).1.is_none());
        save_to(&path, &ChatStore::default(), true).unwrap();
        assert!(!path.with_added_extension("damaged").exists());
        assert!(!path.with_added_extension("bak").exists());
        fs::remove_file(&path).unwrap();
        assert_ne!(load_from(&path).0.sessions[0].title, "Saved");
        fs::remove_dir(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn chat_store_caps_sessions_and_entries_per_session() {
        let mut store = ChatStore::default();
        for _ in 0..(MAX_SESSIONS + 5) {
            store.create_session();
        }
        assert_eq!(store.sessions.len(), MAX_SESSIONS);
        assert_eq!(store.active_session_id, store.sessions.last().unwrap().id);

        let session_id = store.active_session_id.clone();
        for idx in 0..(MAX_ENTRIES_PER_SESSION + 10) {
            assert!(
                store.upsert_entry_init(&session_id, answered(&format!("cap-{idx}"), "q", "q", ""))
            );
        }
        let session = store.sessions.iter().find(|s| s.id == session_id).unwrap();
        assert_eq!(session.entries.len(), MAX_ENTRIES_PER_SESSION);
        assert_eq!(
            session.entries.last().unwrap().id,
            format!("cap-{}", MAX_ENTRIES_PER_SESSION + 9)
        );
    }

    #[test]
    fn snapshots_advance_and_stale_work_cannot_change_the_revision() {
        let mut store = ChatStore::default();
        let first = store.active_session_id.clone();
        let second = store.create_session().id.clone();
        store.select_session(&first).unwrap();
        assert!(store.upsert_entry_init(&first, answered("r", "test", "", "a")));
        store.finalize_entry(&first, "r", None, None, None, Some("answer".into()), None);
        let old = store.clone();
        store.delete_session(&first).unwrap();
        assert_eq!(store.active_session_id, second);
        assert!(store.revision > old.revision);
        let deleted = store.revision;
        store.finalize_entry(&first, "r", None, None, None, None, None);
        assert_eq!(store.revision, deleted);
        store.reset_all_sessions();
        assert!(store.revision > deleted);
        let json = serde_json::to_string(&store).unwrap();
        assert_eq!(
            serde_json::from_str::<ChatStore>(&json).unwrap().revision,
            0
        );
    }

    #[test]
    fn deleted_session_never_accepts_a_delayed_answer() {
        let mut store = ChatStore::default();
        let id = store.active_session_id.clone();
        store.sessions[0].profile_fields.target_role = true;
        store.delete_session(&id).unwrap();
        assert_ne!(id, store.active_session_id);
        assert!(!store.sessions[0].profile_fields.target_role);
        assert!(!store.upsert_entry_init(&id, answered("late", "private", "", "a")));
        store.finalize_entry(&id, "late", None, None, None, Some("late".into()), None);
        assert!(store.sessions[0].entries.is_empty());
    }

    #[test]
    fn history_budget_keeps_newest_complete_turns_within_limit() {
        let mut store = ChatStore::default();
        let id = store.active_session_id.clone();
        let long_answer = "a".repeat(3_000);
        for idx in 0..12 {
            let prompt = format!("question {idx} {}", "q".repeat(2_000));
            store.upsert_entry_init(
                &id,
                answered(&format!("r{idx}"), &prompt, &prompt, &long_answer),
            );
            store.finalize_entry(&id, &format!("r{idx}"), None, None, None, None, None);
        }
        let history = store.active_history_messages();
        let total: usize = history.iter().map(|m| m.text.chars().count()).sum();
        assert!(total <= MAX_HISTORY_CHARS, "history kept {total} chars");
        assert!(history.len() <= MAX_HISTORY_MESSAGES);
        assert_eq!(history[0].role, "user");
        assert!(history[history.len() - 2].text.contains("question 11"));
        assert!(!history.iter().any(|m| m.text.contains("question 0")));
    }

    #[test]
    fn trim_history_keeps_the_newest_oversized_turn_and_starts_with_user() {
        let mut messages = vec![
            ChatMessage {
                role: "assistant".into(),
                text: "orphan".into(),
            },
            ChatMessage {
                role: "user".into(),
                text: "q".repeat(MAX_HISTORY_CHARS + 10),
            },
            ChatMessage {
                role: "assistant".into(),
                text: "a".repeat(MAX_HISTORY_CHARS + 10),
            },
        ];
        trim_history(&mut messages);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[1].role, "assistant");
    }

    #[test]
    fn checkpoint_keeps_partial_text_across_an_interrupted_save() {
        let mut store = ChatStore::default();
        let id = store.active_session_id.clone();
        store.upsert_entry_init(&id, answered("r", "question", "question", ""));
        assert!(store.checkpoint_entry(&id, "r", "partial answer"));
        assert!(!store.checkpoint_entry(&id, "r", "partial answer"));
        let entry = &store.sessions[0].entries[0];
        assert_eq!(entry.content, "partial answer");
        assert!(entry.streaming);

        let raw = serde_json::to_vec(&store).unwrap();
        let mut restored: ChatStore = serde_json::from_slice(&raw).unwrap();
        for session in &mut restored.sessions {
            for entry in &mut session.entries {
                if entry.streaming {
                    entry.streaming = false;
                    entry.error = Some("Interrupted before completion".into());
                }
            }
        }
        assert_eq!(restored.sessions[0].entries[0].content, "partial answer");
    }
}
