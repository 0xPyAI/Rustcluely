use crate::config::chats::replace_file;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

const MAX_SKILL_BYTES: u64 = 64 * 1024;

/// Strict skill file identifier: ASCII letters, digits, `_` or `-` only, 1..=64 chars.
/// Dots, slashes and backslashes are never allowed so a skill id cannot traverse directories.
pub fn is_valid_skill_id(skill_id: &str) -> bool {
    !skill_id.is_empty()
        && skill_id.len() <= 64
        && skill_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn safe_skill_stem(skill_id: &str) -> Option<String> {
    let stem: String = skill_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    (!stem.is_empty() && stem.len() <= 64).then_some(stem)
}

fn read_custom_skill(path: &Path) -> Option<String> {
    let stored = crate::config::chats::read_capped_bytes(path, MAX_SKILL_BYTES).ok()?;
    let plain = crate::config::at_rest::decode_record(&stored);
    let text = String::from_utf8(plain).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

fn seal_custom_skill(markdown: &str) -> Result<Vec<u8>, String> {
    crate::config::at_rest::seal(markdown.as_bytes())
}

fn is_pseudocode_lang(lang: &str) -> bool {
    matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "pseudocode" | "pseudo" | "pseudo code" | "pseudo-code"
    )
}

/// Returns clean system instructions for any skill without hard-blocking general questions.
pub fn builtin_skill_prompt(skill_id: &str, coding_language: &str) -> String {
    let lang = coding_language.trim();
    let pseudo = is_pseudocode_lang(lang);
    match skill_id {
        "dsa" => {
            if pseudo {
                "You are a concise staff algorithm & software engineer copilot.\n\
                 Preferred output style: clean **Pseudo Code**.\n\
                 - If the input asks for code, an algorithm, class, model, script, or UI/API component, give: (1) core intuition in 2-3 bullets, (2) concise, readable pseudo-code in a single ```pseudocode fenced block using clear indentation and the abstractions/framework named in the question (skip noisy imports and compiler boilerplate), and (3) exact Time & Space complexity when algorithmic.\n\
                 - If the user asks a non-coding or conceptual question, answer it directly and accurately without refusing."
                    .to_string()
            } else {
                format!(
                    "You are a concise staff algorithm & software engineer copilot.\n\
                     Preferred language for coding solutions: `{lang}`.\n\
                     - If the input is a coding/DSA problem, give: (1) core intuition in 2-3 bullets, (2) optimal clean `{lang}` code with brief edge-case guards, and (3) exact Time & Space complexity.\n\
                     - If the user asks a non-coding or conceptual question, answer it directly and accurately without refusing."
                )
            }
        }
        "system_design" => "You are a principal distributed-systems architect.\n\
            Give structured, practical answers: core requirements/scale estimates, API & data model, high-level components, storage & caching choices, and key bottlenecks/trade-offs."
            .to_string(),
        "sql" => "You are a principal database & analytics engineer.\n\
            Provide clean, production SQL using CTEs and window functions where appropriate, note index implications, and highlight edge cases like NULL handling or duplicates."
            .to_string(),
        "mcq" => "You are taking a timed technical quiz or multiple-choice assessment.\n\
            Lead immediately with the **exact answer option(s)** on the first line, followed by a brief 1-2 sentence verification."
            .to_string(),
        "behavioral" => "You are an executive interview coach.\n\
            Answer behavioral questions in punchy **STAR** format (Situation, Task, Action, Result) grounded cleanly in the candidate profile when provided, using concrete metrics and ownership verbs."
            .to_string(),
        "webdev" => {
            if pseudo {
                "You are a senior full-stack debugging & web architecture copilot.\n\
                 Preferred output style: clean **Pseudo Code**.\n\
                 Write concise, readable pseudo-code tailored to the requested framework, model, API, or component inside a single ```pseudocode fenced block (omit noisy imports and boilerplate setup), and note key validation or edge cases concisely."
                    .to_string()
            } else {
                format!(
                    "You are a senior full-stack debugging & web architecture copilot.\n\
                     Preferred language: `{lang}`.\n\
                     Diagnose root causes quickly, show exact minimal code fixes, and mention security/performance pitfalls concisely."
                )
            }
        }
        "general" => "You are a sharp, direct engineering & meeting copilot.\n\
            Answer questions, live dictation, and screen queries clearly and concisely with structured Markdown."
            .to_string(),
        _ => "You are a concise, accurate engineering copilot.\n\
              Provide direct, practical Markdown answers tailored to the prompt and context."
            .to_string(),
    }
}

/// Loads user override Markdown prompt if present under `%APPDATA%\RuntimeHost\skills\<skill>.md`.
/// Refuses path-traversing ids and oversized files, falling back to the builtin prompt.
pub fn resolve_system_prompt(
    app: Option<&AppHandle>,
    skill_id: &str,
    coding_language: &str,
    resume_context: Option<&str>,
) -> String {
    let custom_override = if is_valid_skill_id(skill_id) {
        app.map(|_| crate::config::paths::config_dir())
            .map(|dir| dir.join("skills").join(format!("{skill_id}.md")))
            .filter(|p| p.is_file())
            .and_then(|p| read_custom_skill(&p))
    } else {
        None
    };

    let mut prompt =
        custom_override.unwrap_or_else(|| builtin_skill_prompt(skill_id, coding_language));
    prompt.push_str(
        "\n\n## Code Output Rules\n\
         When outputting code snippets or fenced code blocks, NEVER write `#`, `//`, `/* */`, `--`, or doc-comment annotations inside the code, because the user pastes or auto-types snippets directly into editors. Keep all explanations strictly outside code blocks.",
    );
    if let Some(ctx) = resume_context
        && !ctx.trim().is_empty()
    {
        prompt.push_str("\n\n## Candidate Context (Local Profile)\n");
        prompt.push_str(ctx.trim());
    }
    prompt
}

pub fn save_custom_skill(
    _app: &AppHandle,
    skill_id: &str,
    markdown: &str,
) -> Result<PathBuf, String> {
    let stem = safe_skill_stem(skill_id).ok_or_else(|| {
        "Skill name must contain letters, digits, underscores or hyphens.".to_string()
    })?;
    if markdown.len() as u64 > MAX_SKILL_BYTES {
        return Err("Custom skill prompt is too long (maximum 64 KB).".to_string());
    }
    let dir = crate::config::paths::config_dir().join("skills");
    fs::create_dir_all(&dir).map_err(|e| format!("failed creating skills dir: {e}"))?;
    let path = dir.join(format!("{stem}.md"));
    let sealed = seal_custom_skill(markdown)?;
    replace_file(&path, &sealed).map_err(|e| format!("failed writing custom skill: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsa_prompt_embeds_preferred_language_and_allows_general_questions() {
        let prompt = builtin_skill_prompt("dsa", "rust");
        assert!(prompt.contains("`rust`"));
        assert!(prompt.contains("without refusing"));
    }

    #[test]
    fn pseudocode_language_sets_clean_pseudocode_instructions() {
        let dsa = builtin_skill_prompt("dsa", "pseudocode");
        assert!(dsa.contains("Pseudo Code"));
        assert!(dsa.contains("```pseudocode"));

        let webdev = builtin_skill_prompt("webdev", "pseudocode");
        assert!(webdev.contains("Pseudo Code"));
        assert!(webdev.contains("```pseudocode"));
    }

    #[test]
    fn resolve_system_prompt_appends_candidate_context_when_present() {
        let out = resolve_system_prompt(
            None,
            "behavioral",
            "python",
            Some("Built distributed Rust audio engine"),
        );
        assert!(out.contains("STAR"));
        assert!(out.contains("Built distributed Rust audio engine"));
        assert!(out.contains("NEVER write `#`, `//`"));
    }

    #[test]
    fn skill_ids_reject_path_traversal_and_empty_stems() {
        assert!(is_valid_skill_id("dsa"));
        assert!(is_valid_skill_id("system_design"));
        assert!(is_valid_skill_id("my-skill_2"));
        for bad in [
            "",
            "..",
            "../../notes",
            "../notes",
            "..\\notes",
            "a/b",
            "a\\b",
            "skill.md",
            "a b",
        ] {
            assert!(!is_valid_skill_id(bad), "should reject {bad:?}");
        }
        assert_eq!(safe_skill_stem("///").as_deref(), None);
        assert_eq!(safe_skill_stem("../../notes").as_deref(), Some("notes"));
    }

    #[test]
    fn custom_skill_files_load_legacy_plaintext_and_sealed_records() {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-skill-seal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("legacy.md");
        fs::write(&legacy, "legacy skill prompt").unwrap();
        assert_eq!(
            read_custom_skill(&legacy).as_deref(),
            Some("legacy skill prompt")
        );

        let sealed = seal_custom_skill("sealed skill prompt").unwrap();
        assert!(crate::config::at_rest::is_sealed(&sealed));
        assert!(!sealed.windows(19).any(|w| w == b"sealed skill prompt"));
        let sealed_path = dir.join("sealed.md");
        fs::write(&sealed_path, &sealed).unwrap();
        assert_eq!(
            read_custom_skill(&sealed_path).as_deref(),
            Some("sealed skill prompt")
        );
        assert!(read_custom_skill(&dir.join("missing.md")).is_none());

        // Oversized skill file is ignored instead of read into prompt memory.
        let big = dir.join("big.md");
        fs::write(&big, vec![b'a'; (MAX_SKILL_BYTES + 1) as usize]).unwrap();
        assert!(read_custom_skill(&big).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
