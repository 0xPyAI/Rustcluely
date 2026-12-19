//! Neutral data, log and migration helpers for Rustcluely.
//!
//! User data lives under `%APPDATA%\RuntimeHost` and local data (logs, speech
//! models, WebView2 profile and per-launch shadow folders) under
//! `%LOCALAPPDATA%\RuntimeHost`. Earlier versions used the product identifier
//! folder names; `migrate_legacy_install` moves those files once and removes
//! the old folders when every move succeeds.

use std::fs;
use std::path::{Path, PathBuf};

/// Neutral folder names under the roaming and local app-data roots.
pub const DATA_DIR_NAME: &str = "RuntimeHost";
/// Log file name under `<local data>\logs`.
pub const LOG_FILE_NAME: &str = "host.log";
/// Earlier versions stored data under the product identifier. The name is held
/// as XOR bytes so the shadow copy scrub does not rewrite it inside the shadow
/// executable, where legacy migration must still find the old folders.
const fn xor_bytes<const N: usize>(input: &[u8; N], key: u8) -> [u8; N] {
    let mut output = [0u8; N];
    let mut index = 0;
    while index < N {
        output[index] = input[index] ^ key;
        index += 1;
    }
    output
}

const LEGACY_IDENTIFIER_BYTES: [u8; 27] = xor_bytes(b"io.github.0xpyai.rustcluely", 0x33);

fn legacy_identifier() -> String {
    LEGACY_IDENTIFIER_BYTES
        .iter()
        .map(|byte| (byte ^ 0x33) as char)
        .collect()
}
/// Roaming entries migrated to the neutral data folder.
const ROAMING_ENTRIES: [&str; 5] = [
    "settings.json",
    "chats.json",
    "chats.json.bak",
    "profile.json",
    "skills",
];
/// Local entries moved to the neutral local folder. Speech models are large
/// and move by rename; the cache and logs are deleted after the move.
const LOCAL_MOVE_ENTRIES: [&str; 1] = ["models"];

fn env_dir(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(fallback)
}

/// Persistent user configuration folder (`%APPDATA%\RuntimeHost`).
pub fn roaming_dir() -> PathBuf {
    env_dir("APPDATA", DATA_DIR_NAME)
}

/// Local data folder (`%LOCALAPPDATA%\RuntimeHost`). It also holds the
/// per-launch shadow copy, the WebView2 profile, the log and the speech models.
pub fn local_dir() -> PathBuf {
    env_dir("LOCALAPPDATA", DATA_DIR_NAME)
}

/// Configuration folder, created when missing.
pub fn config_dir() -> PathBuf {
    let dir = roaming_dir();
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Local data folder, created when missing.
pub fn local_data_dir() -> PathBuf {
    let dir = local_dir();
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Path of `settings.json` inside the neutral configuration folder.
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Path of the persistent log file inside the neutral local folder.
pub fn log_file_path() -> PathBuf {
    local_data_dir().join("logs").join(LOG_FILE_NAME)
}

/// Legacy roaming folder (`%APPDATA%\io.github.0xpyai.rustcluely`).
pub fn legacy_roaming_dir() -> PathBuf {
    env_dir("APPDATA", &legacy_identifier())
}

/// Legacy local folder (`%LOCALAPPDATA%\io.github.0xpyai.rustcluely`).
pub fn legacy_local_dir() -> PathBuf {
    env_dir("LOCALAPPDATA", &legacy_identifier())
}

/// Moves one file or folder to `destination` unless the destination already
/// exists. Returns true when the source entry no longer exists.
fn move_entry(source: &Path, destination: &Path) -> bool {
    if !source.exists() {
        return true;
    }
    if destination.exists() {
        let removed = if source.is_dir() {
            fs::remove_dir_all(source).is_ok()
        } else {
            fs::remove_file(source).is_ok()
        };
        return removed || !source.exists();
    }
    if fs::rename(source, destination).is_ok() {
        return true;
    }
    if source.is_file() {
        let copied = fs::copy(source, destination).is_ok();
        if copied && fs::remove_file(source).is_ok() {
            return true;
        }
        return false;
    }
    false
}

/// Moves the listed entries from `legacy` to `neutral` and removes the legacy
/// folder only when all entries were moved or already present at `neutral`.
fn migrate_entries(legacy: &Path, neutral: &Path, entries: &[&str]) -> bool {
    if !legacy.is_dir() {
        return true;
    }
    if fs::create_dir_all(neutral).is_err() {
        return false;
    }
    let mut complete = true;
    for entry in entries {
        let moved = move_entry(&legacy.join(entry), &neutral.join(entry));
        complete &= moved;
    }
    if complete {
        let _ = fs::remove_dir_all(legacy);
        if legacy.exists() {
            let _ = fs::remove_dir(legacy);
        }
    }
    complete && !legacy.exists()
}

/// Migrates files from the product-identifier folders to the neutral folders,
/// removes the old WebView2 cache and logs, and keeps working if a folder is
/// locked or already partly migrated.
pub fn migrate_legacy_install() {
    let _ = migrate_entries(&legacy_roaming_dir(), &roaming_dir(), &ROAMING_ENTRIES);
    let legacy_local = legacy_local_dir();
    if !legacy_local.is_dir() {
        return;
    }
    let neutral_local = local_dir();
    if fs::create_dir_all(&neutral_local).is_err() {
        return;
    }
    let mut complete = true;
    for entry in LOCAL_MOVE_ENTRIES {
        complete &= move_entry(&legacy_local.join(entry), &neutral_local.join(entry));
    }
    // The WebView2 cache and old logs are disposable; delete them even when a
    // speech model move did not finish.
    for disposable in ["EBWebView", "logs"] {
        let path = legacy_local.join(disposable);
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        }
    }
    if complete {
        let _ = fs::remove_dir_all(&legacy_local);
        if legacy_local.exists() {
            let _ = fs::remove_dir(legacy_local);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "rustcluely-paths-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn neutral_paths_use_the_runtime_host_folder_and_never_the_product_name() {
        for path in [roaming_dir(), local_dir(), settings_path(), log_file_path()] {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            assert!(!lower.contains("rustcluely"), "{}", path.display());
            assert!(!lower.contains("0xpyai"), "{}", path.display());
        }
        assert_eq!(
            roaming_dir().file_name().unwrap().to_string_lossy(),
            DATA_DIR_NAME
        );
        assert_eq!(
            local_dir().file_name().unwrap().to_string_lossy(),
            DATA_DIR_NAME
        );
        assert_eq!(
            log_file_path().file_name().unwrap().to_string_lossy(),
            LOG_FILE_NAME
        );
        assert_eq!(
            settings_path().file_name().unwrap().to_string_lossy(),
            "settings.json"
        );
        assert_eq!(legacy_identifier(), "io.github.0xpyai.rustcluely");
        assert_eq!(
            legacy_roaming_dir().file_name().unwrap().to_string_lossy(),
            "io.github.0xpyai.rustcluely"
        );
        assert_eq!(
            legacy_local_dir().file_name().unwrap().to_string_lossy(),
            "io.github.0xpyai.rustcluely"
        );
    }

    #[test]
    fn migration_moves_settings_chats_profile_skills_and_models() {
        let root = temp_root("migrate");
        let legacy = root.join("legacy-roaming");
        let neutral = root.join("neutral-roaming");
        fs::create_dir_all(legacy.join("skills")).unwrap();
        fs::write(legacy.join("settings.json"), b"{}").unwrap();
        fs::write(legacy.join("chats.json"), b"[]").unwrap();
        fs::write(legacy.join("profile.json"), b"{}").unwrap();
        fs::write(legacy.join("skills").join("dsa.md"), b"prompt").unwrap();

        assert!(migrate_entries(&legacy, &neutral, &ROAMING_ENTRIES));
        assert!(!legacy.exists(), "legacy roaming folder is removed");
        assert_eq!(fs::read(neutral.join("settings.json")).unwrap(), b"{}");
        assert_eq!(fs::read(neutral.join("chats.json")).unwrap(), b"[]");
        assert_eq!(fs::read(neutral.join("profile.json")).unwrap(), b"{}");
        assert_eq!(
            fs::read(neutral.join("skills").join("dsa.md")).unwrap(),
            b"prompt"
        );

        let legacy_local = root.join("legacy-local");
        let neutral_local = root.join("neutral-local");
        fs::create_dir_all(legacy_local.join("models")).unwrap();
        fs::create_dir_all(legacy_local.join("EBWebView")).unwrap();
        fs::create_dir_all(legacy_local.join("logs")).unwrap();
        fs::write(legacy_local.join("models").join("model.bin"), b"weights").unwrap();
        fs::write(legacy_local.join("logs").join("rustcluely.log"), b"log").unwrap();
        fs::write(legacy_local.join("EBWebView").join("cache.bin"), b"cache").unwrap();
        assert!(migrate_entries(
            &legacy_local,
            &neutral_local,
            &LOCAL_MOVE_ENTRIES
        ));
        // migrate_entries keeps extraneous folders; the install migration removes them.
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn migration_keeps_existing_neutral_files_and_removes_duplicate_legacy_entries() {
        let root = temp_root("duplicate");
        let legacy = root.join("legacy");
        let neutral = root.join("neutral");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&neutral).unwrap();
        fs::write(legacy.join("settings.json"), b"old").unwrap();
        fs::write(neutral.join("settings.json"), b"new").unwrap();

        assert!(migrate_entries(&legacy, &neutral, &ROAMING_ENTRIES));
        assert_eq!(fs::read(neutral.join("settings.json")).unwrap(), b"new");
        assert!(!legacy.exists());
        let _ = fs::remove_dir_all(root);
    }
}
