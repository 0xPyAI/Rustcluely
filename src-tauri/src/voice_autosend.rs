//! Backend voice auto-send: turns final speech-to-text transcripts into AI prompts
//! without a mouse click or Enter. Runs in one native worker per app instance so
//! the five WebViews never submit duplicate prompts, and serializes AI answers.

use crate::config::chats::now_ms;
use crate::stt::vad::is_whisper_hallucination;
use std::collections::HashSet;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// Same per-prompt character limit enforced by `ask_ai_prompt`.
pub(crate) const MAX_VOICE_AUTO_PROMPT_CHARS: usize = 32_000;

/// Short merge window so mic + loopback echo and split utterances become one turn.
const VOICE_AUTO_DEBOUNCE: Duration = Duration::from_millis(250);

static NEXT_AUTO_REQUEST: AtomicU64 = AtomicU64::new(1);

pub(crate) struct VoiceAutoItem {
    pub generation: u64,
    pub text: String,
}

/// Unique ASCII request id accepted by `begin_answer` (<= 128 bytes, never reused).
pub(crate) fn next_auto_request_id() -> String {
    let seq = NEXT_AUTO_REQUEST.fetch_add(1, Ordering::Relaxed);
    format!("voice-auto-{}-{}-{seq}", std::process::id(), now_ms())
}

fn tail_chars(text: &str, max: usize) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    if chars.len() > max {
        chars = chars.split_off(chars.len() - max);
    }
    chars.into_iter().collect()
}

/// Trims turns, drops blank/known hallucination lines, dedups near-identical finals
/// in the same batch, and bounds the combined prompt to `MAX_VOICE_AUTO_PROMPT_CHARS`.
pub(crate) fn build_batch_prompt(texts: impl IntoIterator<Item = String>) -> String {
    let mut seen = HashSet::new();
    let mut lines: Vec<String> = Vec::new();
    for raw in texts {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_whisper_hallucination(trimmed) {
            continue;
        }
        let key = trimmed
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        lines.push(trimmed.to_string());
    }
    if lines.is_empty() {
        return String::new();
    }

    let mut budget = MAX_VOICE_AUTO_PROMPT_CHARS;
    let mut kept: Vec<String> = Vec::new();
    for line in lines.iter().rev() {
        let len = line.chars().count();
        if len > budget {
            break;
        }
        budget -= len;
        kept.push(line.clone());
        budget = budget.saturating_sub(1);
    }
    if kept.is_empty() {
        return tail_chars(&lines[lines.len() - 1], MAX_VOICE_AUTO_PROMPT_CHARS);
    }
    kept.reverse();
    kept.join("\n")
}

/// Consumes queued final turns one batch at a time and awaits each AI answer before
/// starting the next. Utterances spoken during a slow answer merge into the next turn.
/// Items from an invalidated `voice_generation` (panic stop or new listener) are dropped.
pub(crate) async fn run_voice_auto_loop<F, Fut>(
    mut rx: mpsc::UnboundedReceiver<VoiceAutoItem>,
    generation: Arc<Mutex<u64>>,
    mut dispatch: F,
) where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = ()>,
{
    let mut pending: Vec<VoiceAutoItem> = Vec::new();
    loop {
        if pending.is_empty() {
            match rx.recv().await {
                Some(item) => pending.push(item),
                None => break,
            }
        }
        let deadline = tokio::time::Instant::now() + VOICE_AUTO_DEBOUNCE;
        while let Ok(Some(item)) = tokio::time::timeout_at(deadline, rx.recv()).await {
            pending.push(item);
        }
        while let Ok(item) = rx.try_recv() {
            pending.push(item);
        }

        let current_gen = *generation.lock().unwrap_or_else(|e| e.into_inner());
        let texts: Vec<String> = pending
            .drain(..)
            .filter(|item| item.generation == current_gen)
            .map(|item| item.text)
            .collect();
        let prompt = build_batch_prompt(texts);
        if prompt.is_empty() {
            continue;
        }
        dispatch(prompt).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(generation: u64, text: &str) -> VoiceAutoItem {
        VoiceAutoItem {
            generation,
            text: text.to_string(),
        }
    }

    #[test]
    fn batch_prompt_trims_dedups_and_skips_hallucinations() {
        let prompt = build_batch_prompt(vec![
            "  What is a   hash map? ".to_string(),
            "what is a hash map?".to_string(),
            "".to_string(),
            "   ".to_string(),
            "Thanks for watching.".to_string(),
            "How does hashing work?".to_string(),
        ]);
        assert_eq!(prompt, "What is a   hash map?\nHow does hashing work?");
    }

    #[test]
    fn batch_prompt_keeps_newest_complete_lines_under_cap() {
        let oldest = format!("{} oldest-marker", "a".repeat(20_000));
        let middle = format!("{} middle-marker", "b".repeat(20_000));
        let newest = "what is the newest question?".to_string();
        let prompt = build_batch_prompt(vec![oldest, middle, newest.clone()]);
        assert!(prompt.chars().count() <= MAX_VOICE_AUTO_PROMPT_CHARS);
        assert!(!prompt.contains("oldest-marker"));
        assert!(prompt.contains("middle-marker"));
        assert!(prompt.ends_with(&newest));

        // A single oversized line is bounded on a UTF-8 character boundary by its tail.
        let huge = format!("{}{}", "b".repeat(MAX_VOICE_AUTO_PROMPT_CHARS + 50), "🦀");
        let single = build_batch_prompt(vec![huge]);
        assert_eq!(single.chars().count(), MAX_VOICE_AUTO_PROMPT_CHARS);
        assert!(single.ends_with('🦀'));
    }

    #[test]
    fn auto_request_ids_are_unique_ascii_and_bounded() {
        let a = next_auto_request_id();
        let b = next_auto_request_id();
        assert_ne!(a, b);
        assert!(a.is_ascii() && a.len() <= 128);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn loop_merges_bursts_serializes_busy_turns_and_drops_stale_generations() {
        let (item_tx, item_rx) = mpsc::unbounded_channel::<VoiceAutoItem>();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let generation = Arc::new(Mutex::new(7u64));

        // Preload a burst before the loop starts so merging does not depend on timer luck.
        item_tx.send(item(7, "First part.")).unwrap();
        item_tx.send(item(7, "Second part.")).unwrap();

        let (gate_tx, gate_rx) = tokio::sync::oneshot::channel::<()>();
        let gate = Arc::new(Mutex::new(Some(gate_rx)));
        let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_active = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let task = tokio::spawn({
            let generation = Arc::clone(&generation);
            let active = Arc::clone(&active);
            let max_active = Arc::clone(&max_active);
            run_voice_auto_loop(item_rx, generation, move |prompt| {
                let out_tx = out_tx.clone();
                let active = Arc::clone(&active);
                let max_active = Arc::clone(&max_active);
                let gate = Arc::clone(&gate);
                async move {
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(current, Ordering::SeqCst);
                    out_tx.send(prompt).unwrap();
                    let release = gate.lock().unwrap().take();
                    if let Some(rx) = release {
                        let _ = rx.await;
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                }
            })
        });

        let first = tokio::time::timeout(Duration::from_secs(10), out_rx.recv())
            .await
            .expect("first batch timed out")
            .expect("out channel closed");
        assert_eq!(first, "First part.\nSecond part.");

        // Speak two more turns while the first AI answer is still streaming: no overlap.
        item_tx.send(item(7, "Third question?")).unwrap();
        item_tx.send(item(7, "Fourth detail")).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(600), out_rx.recv())
                .await
                .is_err(),
            "a second AI request started before the first finished"
        );

        gate_tx.send(()).unwrap();
        let second = tokio::time::timeout(Duration::from_secs(10), out_rx.recv())
            .await
            .expect("coalesced follow-up timed out")
            .expect("out channel closed");
        assert_eq!(second, "Third question?\nFourth detail");
        assert_eq!(max_active.load(Ordering::SeqCst), 1);

        // Old-generation turns (panic stop) are discarded; current turns still go through.
        *generation.lock().unwrap() = 8;
        item_tx.send(item(7, "stale words")).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(700), out_rx.recv())
                .await
                .is_err(),
            "stale-generation speech was sent"
        );
        item_tx.send(item(8, "Fresh after panic?")).unwrap();
        let third = tokio::time::timeout(Duration::from_secs(10), out_rx.recv())
            .await
            .expect("post-panic turn timed out")
            .expect("out channel closed");
        assert_eq!(third, "Fresh after panic?");

        drop(item_tx);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("loop did not exit after channel close")
            .unwrap();
    }
}
