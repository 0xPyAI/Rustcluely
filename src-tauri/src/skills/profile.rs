use crate::config::chats::replace_file;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tracing::warn;

pub const MAX_TARGET_ROLE_CHARS: usize = 200;
pub const MAX_RESUME_SUMMARY_CHARS: usize = 50_000;
pub const MAX_JOB_DESCRIPTION_CHARS: usize = 30_000;
const MAX_PROFILE_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CandidateProfile {
    pub resume_summary: String,
    pub target_role: String,
    pub job_description: String,
}

/// Only field choices are stored in a chat, never a copy of the profile.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileSelection {
    pub resume_summary: bool,
    pub target_role: bool,
    pub job_description: bool,
}

fn char_prefix(text: &str, max_chars: usize) -> &str {
    text.char_indices()
        .nth(max_chars)
        .map(|(idx, _)| &text[..idx])
        .unwrap_or(text)
}

fn bounded_chars(text: &str, max_chars: usize) -> String {
    char_prefix(text, max_chars).to_string()
}

fn bounded_profile(mut profile: CandidateProfile) -> CandidateProfile {
    profile.target_role = bounded_chars(&profile.target_role, MAX_TARGET_ROLE_CHARS);
    profile.resume_summary = bounded_chars(&profile.resume_summary, MAX_RESUME_SUMMARY_CHARS);
    profile.job_description = bounded_chars(&profile.job_description, MAX_JOB_DESCRIPTION_CHARS);
    profile
}

fn check_profile_lengths(profile: &CandidateProfile) -> Result<(), String> {
    if profile.target_role.chars().count() > MAX_TARGET_ROLE_CHARS {
        return Err(format!(
            "Target role is too long (maximum {MAX_TARGET_ROLE_CHARS} characters)."
        ));
    }
    if profile.resume_summary.chars().count() > MAX_RESUME_SUMMARY_CHARS {
        return Err("Resume summary is too long (maximum 50,000 characters).".into());
    }
    if profile.job_description.chars().count() > MAX_JOB_DESCRIPTION_CHARS {
        return Err(format!(
            "Job description is too long (maximum {MAX_JOB_DESCRIPTION_CHARS} characters)."
        ));
    }
    Ok(())
}

impl CandidateProfile {
    pub fn selected(&self, fields: ProfileSelection) -> Self {
        Self {
            resume_summary: if fields.resume_summary {
                bounded_chars(&self.resume_summary, MAX_RESUME_SUMMARY_CHARS)
            } else {
                String::new()
            },
            target_role: if fields.target_role {
                bounded_chars(&self.target_role, MAX_TARGET_ROLE_CHARS)
            } else {
                String::new()
            },
            job_description: if fields.job_description {
                bounded_chars(&self.job_description, MAX_JOB_DESCRIPTION_CHARS)
            } else {
                String::new()
            },
        }
    }

    pub fn to_prompt_context(&self) -> String {
        let mut parts = Vec::new();
        let role = char_prefix(self.target_role.trim(), MAX_TARGET_ROLE_CHARS);
        let resume = char_prefix(self.resume_summary.trim(), MAX_RESUME_SUMMARY_CHARS);
        let jd = char_prefix(self.job_description.trim(), MAX_JOB_DESCRIPTION_CHARS);
        if !role.is_empty() {
            parts.push(format!("Target Role: {role}"));
        }
        if !resume.is_empty() {
            parts.push(format!("Resume Highlights:\n{resume}"));
        }
        if !jd.is_empty() {
            parts.push(format!("Job Description:\n{jd}"));
        }
        parts.join("\n\n")
    }
}

fn profile_path(_app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::config::paths::config_dir();
    Ok(dir.join("profile.json"))
}

fn decode_profile(raw: &[u8]) -> Option<CandidateProfile> {
    let plain = crate::config::at_rest::decode_record(raw);
    if plain.is_empty() {
        return None;
    }
    serde_json::from_slice::<CandidateProfile>(&plain)
        .ok()
        .map(bounded_profile)
}

fn seal_profile(profile: &CandidateProfile) -> Result<Vec<u8>, String> {
    let mut raw = serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?;
    let sealed = match crate::config::at_rest::seal(&raw) {
        Ok(sealed) => sealed,
        Err(error) => {
            crate::config::secrets::zeroize_bytes(&mut raw);
            return Err(error);
        }
    };
    crate::config::secrets::zeroize_bytes(&mut raw);
    Ok(sealed)
}

fn load_profile_from_path(path: &Path) -> CandidateProfile {
    let primary = crate::config::chats::read_capped_bytes(path, MAX_PROFILE_FILE_BYTES);
    if let Ok(raw) = &primary
        && let Some(profile) = decode_profile(raw)
    {
        if !crate::config::at_rest::is_sealed(raw) {
            let _ = save_profile_to_path(path, &profile);
        }
        return profile;
    }
    let backup = path.with_added_extension("bak");
    if let Ok(raw) = crate::config::chats::read_capped_bytes(&backup, MAX_PROFILE_FILE_BYTES)
        && let Some(profile) = decode_profile(&raw)
    {
        warn!("profile file unreadable; recovered profile from profile.json.bak");
        return profile;
    }
    if primary.is_ok() || primary.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
        warn!("profile file could not be read and no backup is available; using defaults");
    }
    CandidateProfile::default()
}

pub fn load_profile(app: &AppHandle) -> CandidateProfile {
    let Ok(path) = profile_path(app) else {
        return CandidateProfile::default();
    };
    load_profile_from_path(&path)
}

fn save_profile_to_path(path: &Path, profile: &CandidateProfile) -> Result<(), String> {
    check_profile_lengths(profile)?;
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().map_err(|_| "Profile writer unavailable.")?;

    let sealed = seal_profile(profile)?;
    let backup = path.with_added_extension("bak");
    if let Ok(existing) = crate::config::chats::read_capped_bytes(path, MAX_PROFILE_FILE_BYTES)
        && let Some(previous) = decode_profile(&existing)
        && let Ok(sealed_prev) = seal_profile(&previous)
        && let Err(error) = replace_file(&backup, &sealed_prev)
    {
        warn!(error = %error, "could not rotate previous profile backup");
    }
    replace_file(path, &sealed).map_err(|e| format!("failed saving profile: {e}"))
}

pub fn save_profile(app: &AppHandle, profile: &CandidateProfile) -> Result<(), String> {
    save_profile_to_path(&profile_path(app)?, profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_context_defaults_off_and_only_uses_selected_fields() {
        let profile = CandidateProfile {
            resume_summary: "resume".into(),
            target_role: "role".into(),
            job_description: "job".into(),
        };
        assert!(
            profile
                .selected(ProfileSelection::default())
                .to_prompt_context()
                .is_empty()
        );
        let fields = ProfileSelection {
            target_role: true,
            ..Default::default()
        };
        assert_eq!(
            profile.selected(fields).to_prompt_context(),
            "Target Role: role"
        );
    }

    #[test]
    fn legacy_profile_json_without_job_description_loads_cleanly() {
        let legacy = r#"{"targetRole":"Staff Engineer","resumeSummary":"Rust and Go"}"#;
        let parsed: CandidateProfile = serde_json::from_str(legacy).expect("parse legacy profile");
        assert_eq!(parsed.target_role, "Staff Engineer");
        assert_eq!(parsed.resume_summary, "Rust and Go");
        assert_eq!(parsed.job_description, "");
    }

    #[test]
    fn profile_seals_plaintext_rotates_backup_and_recovers_from_bak() {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-profile-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.json");

        // Legacy plain text is sealed on first load.
        std::fs::write(
            &path,
            br#"{"targetRole":"Rust Engineer","resumeSummary":"Rust","jobDescription":"Build"}"#,
        )
        .unwrap();
        let loaded = load_profile_from_path(&path);
        assert_eq!(loaded.target_role, "Rust Engineer");
        let stored = std::fs::read(&path).unwrap();
        assert!(crate::config::at_rest::is_sealed(&stored));

        let updated = CandidateProfile {
            target_role: "Systems Lead".into(),
            ..loaded
        };
        save_profile_to_path(&path, &updated).unwrap();
        let backup_raw = std::fs::read(path.with_added_extension("bak")).unwrap();
        assert!(crate::config::at_rest::is_sealed(&backup_raw));

        // Corrupt primary recovers sealed backup rather than silently dropping resume.
        std::fs::write(&path, b"{broken").unwrap();
        let recovered = load_profile_from_path(&path);
        assert_eq!(recovered.target_role, "Rust Engineer");

        // Oversize fields refused on save and bounded on prompt build.
        let huge = CandidateProfile {
            target_role: "x".repeat(MAX_TARGET_ROLE_CHARS + 5),
            ..Default::default()
        };
        assert!(save_profile_to_path(&path, &huge).is_err());
        assert!(huge.to_prompt_context().chars().count() <= MAX_TARGET_ROLE_CHARS + 20);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
