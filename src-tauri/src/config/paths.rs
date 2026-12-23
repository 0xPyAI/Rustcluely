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

/// Moves one file to `destination`, or merges folders recursively. Never deletes
/// source data on collision: existing destination files win and conflicting legacy
/// files stay in `legacy` so nothing is silently lost. Returns true when `source`
/// no longer exists (fully moved).
fn move_entry(source: &Path, destination: &Path) -> bool {
    if !source.exists() {
        return true;
    }
    if source.is_dir() {
        if !destination.exists() && fs::rename(source, destination).is_ok() {
            return true;
        }
        if fs::create_dir_all(destination).is_err() {
            return false;
        }
        let mut all_moved = true;
        match fs::read_dir(source) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let src_child = entry.path();
                    let dst_child = destination.join(entry.file_name());
                    if !move_entry(&src_child, &dst_child) {
                        all_moved = false;
                    }
                }
            }
            Err(_) => return false,
        }
        if all_moved {
            let _ = fs::remove_dir(source);
        }
        return !source.exists();
    }

    if destination.exists() {
        // Never remove legacy data just because a destination file exists.
        return false;
    }
    if fs::rename(source, destination).is_ok() {
        return true;
    }
    if source.is_file() {
        let source_len = fs::metadata(source).map(|m| m.len()).unwrap_or(u64::MAX);
        if let Ok(copied) = fs::copy(source, destination)
            && copied == source_len
            && fs::remove_file(source).is_ok()
        {
            return true;
        }
        if source_len != u64::MAX
            && fs::metadata(destination).map(|m| m.len()).ok() == Some(source_len)
        {
            // Copy is intact even if removing source failed; keep both copies.
            return false;
        }
        let _ = fs::remove_file(destination);
        return false;
    }
    false
}

/// Moves the listed entries from `legacy` to `neutral` and removes the legacy
/// folder only when it is empty afterwards. Leftover colliding files are kept.
fn migrate_entries(legacy: &Path, neutral: &Path, entries: &[&str]) -> bool {
    if !legacy.is_dir() {
        return true;
    }
    if fs::create_dir_all(neutral).is_err() {
        return false;
    }
    let mut all_moved = true;
    for entry in entries {
        let moved = move_entry(&legacy.join(entry), &neutral.join(entry));
        all_moved &= moved;
    }
    // Only remove the legacy folder when it is empty; never delete leftover
    // colliding or unrelated files here (disposable caches are handled by caller).
    let _ = fs::remove_dir(legacy);
    all_moved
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
        // Non-recursive: remove only when every model and disposable folder is gone.
        let _ = fs::remove_dir(&legacy_local);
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
    fn migration_keeps_existing_neutral_files_and_preserves_conflicting_legacy_entries() {
        let root = temp_root("duplicate");
        let legacy = root.join("legacy");
        let neutral = root.join("neutral");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&neutral).unwrap();
        fs::write(legacy.join("settings.json"), b"old").unwrap();
        fs::write(neutral.join("settings.json"), b"new").unwrap();

        assert!(!migrate_entries(&legacy, &neutral, &ROAMING_ENTRIES));
        assert_eq!(fs::read(neutral.join("settings.json")).unwrap(), b"new");
        // Colliding legacy data is never deleted on upgrade.
        assert_eq!(fs::read(legacy.join("settings.json")).unwrap(), b"old");
        assert!(legacy.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn migration_merges_skill_and_model_folders_without_losing_files() {
        let root = temp_root("merge-dirs");
        let legacy = root.join("legacy");
        let neutral = root.join("neutral");
        fs::create_dir_all(legacy.join("skills")).unwrap();
        fs::create_dir_all(neutral.join("skills")).unwrap();
        fs::write(
            legacy.join("skills").join("only-legacy.md"),
            b"legacy skill",
        )
        .unwrap();
        fs::write(
            neutral.join("skills").join("only-neutral.md"),
            b"neutral skill",
        )
        .unwrap();
        fs::write(legacy.join("skills").join("shared.md"), b"legacy shared").unwrap();
        fs::write(neutral.join("skills").join("shared.md"), b"neutral shared").unwrap();

        assert!(!migrate_entries(&legacy, &neutral, &ROAMING_ENTRIES));
        assert_eq!(
            fs::read(neutral.join("skills").join("only-legacy.md")).unwrap(),
            b"legacy skill"
        );
        assert_eq!(
            fs::read(neutral.join("skills").join("only-neutral.md")).unwrap(),
            b"neutral skill"
        );
        assert_eq!(
            fs::read(neutral.join("skills").join("shared.md")).unwrap(),
            b"neutral shared"
        );
        assert_eq!(
            fs::read(legacy.join("skills").join("shared.md")).unwrap(),
            b"legacy shared"
        );
        let _ = fs::remove_dir_all(root);

        // Non-conflicting model folders merge into an existing models directory.
        let root2 = temp_root("merge-models");
        let l2 = root2.join("l");
        let n2 = root2.join("n");
        fs::create_dir_all(l2.join("models").join("m1")).unwrap();
        fs::create_dir_all(n2.join("models").join("m2")).unwrap();
        fs::write(l2.join("models").join("m1").join("weights.bin"), b"weights").unwrap();
        fs::write(n2.join("models").join("m2").join("weights.bin"), b"other").unwrap();
        assert!(migrate_entries(&l2, &n2, &["models"]));
        assert_eq!(
            fs::read(n2.join("models").join("m1").join("weights.bin")).unwrap(),
            b"weights"
        );
        assert_eq!(
            fs::read(n2.join("models").join("m2").join("weights.bin")).unwrap(),
            b"other"
        );
        assert!(!l2.exists());
        let _ = fs::remove_dir_all(root2);
    }
}
