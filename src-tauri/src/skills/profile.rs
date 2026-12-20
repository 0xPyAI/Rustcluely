use crate::config::chats::replace_file;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;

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

impl CandidateProfile {
    pub fn selected(&self, fields: ProfileSelection) -> Self {
        Self {
            resume_summary: if fields.resume_summary {
                self.resume_summary.clone()
            } else {
                String::new()
            },
            target_role: if fields.target_role {
                self.target_role.clone()
            } else {
                String::new()
            },
            job_description: if fields.job_description {
                self.job_description.clone()
            } else {
                String::new()
            },
        }
    }

    pub fn to_prompt_context(&self) -> String {
        let mut parts = Vec::new();
        if !self.target_role.trim().is_empty() {
            parts.push(format!("Target Role: {}", self.target_role.trim()));
        }
        if !self.resume_summary.trim().is_empty() {
            parts.push(format!(
                "Resume Highlights:\n{}",
                self.resume_summary.trim()
            ));
        }
        if !self.job_description.trim().is_empty() {
            parts.push(format!("Job Description:\n{}", self.job_description.trim()));
        }
        parts.join("\n\n")
    }
}

fn profile_path(_app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::config::paths::config_dir();
    Ok(dir.join("profile.json"))
}

pub fn load_profile(app: &AppHandle) -> CandidateProfile {
    let Ok(path) = profile_path(app) else {
        return CandidateProfile::default();
    };
    let Ok(stored) = fs::read(path) else {
        return CandidateProfile::default();
    };
    let plain = crate::config::at_rest::decode_record(&stored);
    serde_json::from_slice(&plain).unwrap_or_default()
}

pub fn save_profile(app: &AppHandle, profile: &CandidateProfile) -> Result<(), String> {
    let path = profile_path(app)?;
    let mut raw = serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?;
    let sealed = match crate::config::at_rest::seal(&raw) {
        Ok(sealed) => sealed,
        Err(error) => {
            crate::config::secrets::zeroize_bytes(&mut raw);
            return Err(error);
        }
    };
    crate::config::secrets::zeroize_bytes(&mut raw);
    replace_file(&path, &sealed).map_err(|e| format!("failed saving profile: {e}"))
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
}
