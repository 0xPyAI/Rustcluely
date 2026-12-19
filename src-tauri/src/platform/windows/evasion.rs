//! Client-side stealth evasion: neutral window identity, hidden helper windows and
//! a randomized shadow launch for release builds.
//!
//! These measures lower local detection signals. They cannot hide the process from
//! kernel drivers, screen photography or server-side checks, and no client-side
//! technique guarantees that a determined proctoring service cannot detect it.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, SW_HIDE, SetWindowLongPtrW, SetWindowTextW,
    ShowWindowAsync, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PCWSTR};

const APP_IDENTIFIER: &str = "io.github.0xpyai.rustcluely";
const SINGLE_INSTANCE_WINDOW_CLASS: &str = "io.github.0xpyai.rustcluely-sic";
const TAURI_WINDOW_CLASS: &str = "Tauri Window";
const HELPER_WINDOW_CLASSES: [&str; 1] = ["global_hotkey_app"];
const EVENT_LOOP_TARGET_CLASS: &str = "Tao Thread Event Target";
const SHADOW_DIR_NAME: &str = "RuntimeHost";
const SHADOW_STATE_FILE: &str = "state.json";
const SHADOW_LOCK_FILE: &str = "launch.lock";
const SHADOW_EXE_PREFIX: &str = "HostRuntime-";
const SHADOW_EXE_SUFFIX: &str = ".exe";
const SHADOW_PADDING_LEN: usize = 32;
const SHADOW_HANDOFF_ENV: &str = "RUSTCLUELY_SHADOW_HANDOFF_PID";
const SHADOW_LOCK_TIMEOUT: Duration = Duration::from_secs(3);
const SHADOW_LOCK_STALE_AFTER: Duration = Duration::from_secs(30);
const SHADOW_HANDOFF_WAIT_MS: u32 = 5_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ShadowState {
    source_sha256: String,
    exe_name: String,
}

/// Reads the evasion preference before Tauri starts so the process can relaunch itself.
/// Missing, unreadable or malformed settings use the enabled default from `StealthConfig`.
pub fn evasion_enabled_in_settings_raw(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| value.get("stealth")?.get("evasionMode")?.as_bool())
        .unwrap_or(true)
}

fn configured_evasion_enabled() -> bool {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return true;
    };
    let path = PathBuf::from(appdata)
        .join(APP_IDENTIFIER)
        .join("settings.json");
    fs::read_to_string(path)
        .map(|raw| evasion_enabled_in_settings_raw(&raw))
        .unwrap_or(true)
}

fn shadow_base_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(SHADOW_DIR_NAME)
}

fn path_is_within_dir(path: &Path, dir: &Path) -> bool {
    let normalize = |candidate: &Path| {
        fs::canonicalize(candidate)
            .or_else(|_| std::path::absolute(candidate))
            .unwrap_or_else(|_| candidate.to_path_buf())
    };
    let exe = normalize(path);
    let Some(exe_parent) = exe.parent() else {
        return false;
    };
    let shadow = normalize(dir);
    let exe_parent = exe_parent.to_string_lossy();
    let shadow = shadow.to_string_lossy();
    exe_parent
        .trim_end_matches(['\\', '/'])
        .eq_ignore_ascii_case(shadow.trim_end_matches(['\\', '/']))
}

/// True when an enabled release launch should hand off to a copy outside the shadow folder.
fn should_relocate(current_exe: &Path, shadow_dir: &Path, enabled: bool) -> bool {
    enabled && !path_is_within_dir(current_exe, shadow_dir)
}

fn fill_random(buf: &mut [u8]) {
    if unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok() {
        return;
    }
    // Deterministic fallback keeps startup working on systems without a RNG provider.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut state = nanos ^ (u64::from(std::process::id()) << 32) | 1;
    for byte in buf {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn random_tag() -> String {
    let mut bytes = [0u8; 4];
    fill_random(&mut bytes);
    hex(&bytes)
}

fn shadow_exe_name(tag: &str) -> String {
    format!("{SHADOW_EXE_PREFIX}{tag}{SHADOW_EXE_SUFFIX}")
}

fn is_safe_shadow_name(name: &str) -> bool {
    let Some(tag) = name
        .strip_prefix(SHADOW_EXE_PREFIX)
        .and_then(|rest| rest.strip_suffix(SHADOW_EXE_SUFFIX))
    else {
        return false;
    };
    tag.len() == 8
        && tag
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(hex(&digest.finalize()))
}

fn append_random_padding(path: &Path) -> Result<(), String> {
    let mut padding = [0u8; SHADOW_PADDING_LEN];
    fill_random(&mut padding);
    let mut file = OpenOptions::new()
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open shadow copy {}: {e}", path.display()))?;
    file.write_all(&padding)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("cannot finish shadow copy {}: {e}", path.display()))
}

fn files_match(first: &Path, second: &Path) -> bool {
    let (Ok(first_meta), Ok(second_meta)) = (fs::metadata(first), fs::metadata(second)) else {
        return false;
    };
    first_meta.len() == second_meta.len()
        && matches!(
            (sha256_file(first), sha256_file(second)),
            (Ok(first_hash), Ok(second_hash)) if first_hash == second_hash
        )
}

fn copy_runtime_dlls(source_dir: &Path, shadow_dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(source_dir)
        .map_err(|e| format!("cannot list app folder {}: {e}", source_dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read app folder entry: {e}"))?;
        let path = entry.path();
        let is_dll = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
        if path.is_file() && is_dll {
            let destination = shadow_dir.join(entry.file_name());
            if files_match(&path, &destination) {
                continue;
            }
            fs::copy(&path, &destination).map_err(|e| {
                format!(
                    "cannot copy runtime library {} to {}: {e}",
                    path.display(),
                    destination.display()
                )
            })?;
        }
    }
    Ok(())
}

fn write_state(shadow_dir: &Path, state: &ShadowState) -> Result<(), String> {
    let path = shadow_dir.join(SHADOW_STATE_FILE);
    let temporary = shadow_dir.join(format!("{SHADOW_STATE_FILE}.tmp"));
    let raw = serde_json::to_vec(state).map_err(|e| format!("cannot encode shadow state: {e}"))?;
    fs::write(&temporary, raw)
        .map_err(|e| format!("cannot write shadow state {}: {e}", temporary.display()))?;
    fs::rename(&temporary, &path)
        .map_err(|e| format!("cannot replace shadow state {}: {e}", path.display()))
}

fn cleanup_stale_shadow_files(shadow_dir: &Path, keep_exe: &str) {
    let Ok(entries) = fs::read_dir(shadow_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stale_exe = name.starts_with(SHADOW_EXE_PREFIX)
            && name.ends_with(SHADOW_EXE_SUFFIX)
            && name != keep_exe;
        let stale_temp =
            name.starts_with(&format!(".{SHADOW_EXE_PREFIX}")) && name.ends_with(".tmp");
        if stale_exe || stale_temp {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Reuses a matching shadow copy or creates a renamed copy with random trailing bytes.
fn prepare_shadow_exe(source_exe: &Path, shadow_dir: &Path) -> Result<PathBuf, String> {
    let source_hash = sha256_file(source_exe)?;
    let state_path = shadow_dir.join(SHADOW_STATE_FILE);
    if let Ok(raw) = fs::read_to_string(&state_path)
        && let Ok(state) = serde_json::from_str::<ShadowState>(&raw)
        && state.source_sha256 == source_hash
        && is_safe_shadow_name(&state.exe_name)
    {
        let candidate = shadow_dir.join(&state.exe_name);
        if candidate.is_file() {
            cleanup_stale_shadow_files(shadow_dir, &state.exe_name);
            return Ok(candidate);
        }
    }

    fs::create_dir_all(shadow_dir)
        .map_err(|e| format!("cannot create shadow folder {}: {e}", shadow_dir.display()))?;
    let source_dir = source_exe
        .parent()
        .ok_or_else(|| "application folder unavailable".to_string())?;
    copy_runtime_dlls(source_dir, shadow_dir)?;

    let (exe_name, target) = (0..4)
        .find_map(|_| {
            let name = shadow_exe_name(&random_tag());
            let candidate = shadow_dir.join(&name);
            (!candidate.exists()).then_some((name, candidate))
        })
        .ok_or_else(|| "cannot allocate a unique shadow executable name".to_string())?;

    let temporary = shadow_dir.join(format!(".{exe_name}.tmp"));
    let staged = fs::copy(source_exe, &temporary)
        .map_err(|e| format!("cannot copy executable to {}: {e}", temporary.display()))
        .and_then(|_| append_random_padding(&temporary))
        .and_then(|_| {
            fs::rename(&temporary, &target)
                .map_err(|e| format!("cannot activate shadow copy {}: {e}", target.display()))
        });
    if let Err(error) = staged {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }

    write_state(
        shadow_dir,
        &ShadowState {
            source_sha256: source_hash,
            exe_name: exe_name.clone(),
        },
    )?;
    cleanup_stale_shadow_files(shadow_dir, &exe_name);
    Ok(target)
}

struct ShadowLock {
    path: PathBuf,
}

impl Drop for ShadowLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_shadow_lock(shadow_dir: &Path) -> Option<ShadowLock> {
    let path = shadow_dir.join(SHADOW_LOCK_FILE);
    let deadline = std::time::Instant::now() + SHADOW_LOCK_TIMEOUT;
    loop {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = write!(file, "{}", std::process::id());
                let _ = file.sync_all();
                return Some(ShadowLock { path });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .is_some_and(|age| age > SHADOW_LOCK_STALE_AFTER);
                if stale {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
}

/// Waits for the launching process to exit so the single-instance mutex is free.
fn wait_for_handoff_parent() {
    let Ok(raw) = std::env::var(SHADOW_HANDOFF_ENV) else {
        return;
    };
    let Ok(pid) = raw.trim().parse::<u32>() else {
        return;
    };
    if pid == 0 || pid == std::process::id() {
        return;
    }
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, SHADOW_HANDOFF_WAIT_MS);
            let _ = CloseHandle(handle);
        }
    }
}

/// Release entry point: when Stealth Evasion is enabled, start from a neutral shadow copy and exit.
pub fn relaunch_from_shadow() {
    if cfg!(debug_assertions) {
        return;
    }
    wait_for_handoff_parent();
    if !configured_evasion_enabled() {
        return;
    }
    let Ok(source_exe) = std::env::current_exe() else {
        return;
    };
    let shadow_dir = shadow_base_dir();
    if !should_relocate(&source_exe, &shadow_dir, true) {
        return;
    }
    let relocated = (|| -> Option<()> {
        fs::create_dir_all(&shadow_dir).ok()?;
        let _lock = acquire_shadow_lock(&shadow_dir)?;
        let shadow_exe = prepare_shadow_exe(&source_exe, &shadow_dir).ok()?;
        Command::new(&shadow_exe)
            .args(std::env::args_os().skip(1))
            .env(SHADOW_HANDOFF_ENV, std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(())
    })();
    if relocated.is_some() {
        std::process::exit(0);
    }
}

/// Neutral titles used while Stealth Evasion is enabled.
pub fn neutral_window_title(label: &str) -> &'static str {
    match label {
        "pill" | "answer" => "Notes",
        "snipper" => "Screen Capture",
        "settings" => "Preferences",
        "onboarding" => "Setup",
        _ => "Window",
    }
}

fn configured_window_title(label: &str) -> &'static str {
    match label {
        "pill" => "Rustcluely",
        "answer" => "Rustcluely · Answers",
        "snipper" => "Rustcluely · Capture",
        "settings" => "Rustcluely · Preferences",
        "onboarding" => "Rustcluely · Setup",
        _ => "Rustcluely",
    }
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_window_title(hwnd: HWND, title: &str) {
    let wide = wide_null(title);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

/// Switches an overlay window between neutral labels and the configured product titles.
pub fn apply_evasion_window_title(hwnd: HWND, label: &str, enabled: bool) {
    if enabled {
        set_window_title(hwnd, neutral_window_title(label));
    } else {
        set_window_title(hwnd, configured_window_title(label));
    }
}

fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if len > 0 {
        String::from_utf16_lossy(&buffer[..len as usize])
    } else {
        String::new()
    }
}

fn window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if copied > 0 {
        String::from_utf16_lossy(&buffer[..copied as usize])
    } else {
        String::new()
    }
}

fn title_mentions_product(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.contains("rustcluely") || lower.contains(APP_IDENTIFIER)
}

fn neutral_title_for_configured_title(title: &str) -> &'static str {
    if title.contains("Preferences") {
        "Preferences"
    } else if title.contains("Setup") {
        "Setup"
    } else if title.contains("Capture") {
        "Screen Capture"
    } else {
        "Notes"
    }
}

unsafe extern "system" fn harden_process_window(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let mut process_id = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    if process_id != unsafe { GetCurrentProcessId() } {
        return BOOL(1);
    }
    let class_name = window_class(hwnd);
    if class_name == TAURI_WINDOW_CLASS {
        let title = window_title(hwnd);
        if title_mentions_product(&title) {
            set_window_title(hwnd, neutral_title_for_configured_title(&title));
        }
    } else if class_name == SINGLE_INSTANCE_WINDOW_CLASS {
        // Keep the window text: tauri-plugin-single-instance finds this window
        // with FindWindowW(class, title). Hide it without changing that title.
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
    } else if class_name == EVENT_LOOP_TARGET_CLASS {
        // Tao needs this window visible: it receives WM_PAINT to finish event
        // handling and exit the loop. Keep it visible, but drop the overlay-style
        // bits that window scanners score.
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let clean_style = ex_style & !((WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize);
            if clean_style != ex_style {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, clean_style);
            }
        }
        set_window_title(hwnd, "");
    } else if HELPER_WINDOW_CLASSES.contains(&class_name.as_str()) {
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
        set_window_title(hwnd, "");
    } else if title_mentions_product(&window_title(hwnd)) {
        set_window_title(hwnd, "");
    }
    BOOL(1)
}

/// Hides process helper windows and removes product names from window titles.
pub fn harden_process_windows() {
    unsafe {
        let _ = EnumWindows(Some(harden_process_window), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_directory(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustcluely-evasion-{label}-{}-{}",
            std::process::id(),
            random_tag()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_or_invalid_evasion_setting_defaults_to_enabled() {
        assert!(evasion_enabled_in_settings_raw("{}"));
        assert!(evasion_enabled_in_settings_raw("not json"));
        assert!(evasion_enabled_in_settings_raw(
            r#"{"stealth":{"excludeFromCapture":true}}"#
        ));
        assert!(!evasion_enabled_in_settings_raw(
            r#"{"stealth":{"evasionMode":false}}"#
        ));
        assert!(evasion_enabled_in_settings_raw(
            r#"{"stealth":{"evasionMode":true}}"#
        ));
    }

    #[test]
    fn shadow_names_only_accept_the_generated_lowercase_format() {
        let name = shadow_exe_name("a1b2c3d4");
        assert_eq!(name, "HostRuntime-a1b2c3d4.exe");
        assert!(is_safe_shadow_name(&name));
        assert!(!is_safe_shadow_name("HostRuntime-A1B2C3D4.exe"));
        assert!(!is_safe_shadow_name("HostRuntime-../../x.exe"));
        assert!(!is_safe_shadow_name("HostRuntime-a1b2c3d4.tmp"));
        assert!(!is_safe_shadow_name("rustcluely.exe"));
    }

    #[test]
    fn relocation_runs_once_and_skips_disabled_mode_or_shadow_paths() {
        let root = test_directory("relocate");
        let source_dir = root.join("source");
        let shadow_dir = root.join("RuntimeHost");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&shadow_dir).unwrap();
        let source = source_dir.join("rustcluely.exe");
        let shadow = shadow_dir.join("HostRuntime-a1b2c3d4.exe");
        fs::write(&source, b"source").unwrap();
        fs::write(&shadow, b"shadow").unwrap();

        assert!(should_relocate(&source, &shadow_dir, true));
        assert!(!should_relocate(&source, &shadow_dir, false));
        assert!(!should_relocate(&shadow, &shadow_dir, true));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn shadow_copy_changes_hash_copies_dlls_and_reuses_state() {
        let root = test_directory("shadow");
        let source_dir = root.join("source");
        let shadow_dir = root.join("RuntimeHost");
        fs::create_dir_all(&source_dir).unwrap();
        let source = source_dir.join("rustcluely.exe");
        let source_bytes = b"MZ-test-executable-payload".repeat(32);
        fs::write(&source, &source_bytes).unwrap();
        fs::write(source_dir.join("runtime.dll"), b"runtime-dll").unwrap();
        fs::write(source_dir.join("readme.txt"), b"not copied").unwrap();

        let first = prepare_shadow_exe(&source, &shadow_dir).unwrap();
        assert!(first.is_file());
        assert_eq!(
            first.parent().unwrap().canonicalize().unwrap(),
            shadow_dir.canonicalize().unwrap()
        );
        assert!(is_safe_shadow_name(
            first.file_name().unwrap().to_str().unwrap()
        ));
        assert_ne!(sha256_file(&source).unwrap(), sha256_file(&first).unwrap());
        assert!(
            fs::read(&first).unwrap().starts_with(&source_bytes),
            "runtime reads the original image before the random overlay"
        );
        assert_eq!(
            fs::read(&first).unwrap().len(),
            source_bytes.len() + SHADOW_PADDING_LEN
        );
        assert_eq!(
            fs::read(shadow_dir.join("runtime.dll")).unwrap(),
            b"runtime-dll"
        );
        assert!(!shadow_dir.join("readme.txt").exists());

        assert_eq!(prepare_shadow_exe(&source, &shadow_dir).unwrap(), first);

        fs::write(&source, b"MZ-updated-executable-payload").unwrap();
        let second = prepare_shadow_exe(&source, &shadow_dir).unwrap();
        assert_ne!(second, first);
        assert!(second.is_file());
        assert_ne!(sha256_file(&source).unwrap(), sha256_file(&second).unwrap());
        assert!(!first.exists(), "stale shadow executable is removed");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn neutral_titles_do_not_contain_product_name() {
        for label in ["pill", "answer", "snipper", "settings", "onboarding"] {
            let neutral = neutral_window_title(label);
            let original = configured_window_title(label);
            assert!(original.contains("Rustcluely"));
            assert!(!neutral.to_ascii_lowercase().contains("rustcluely"));
            assert!(!neutral.is_empty());
            assert_eq!(neutral_title_for_configured_title(original), neutral);
        }
    }

    #[test]
    fn product_name_detection_ignores_case_and_handles_identifier_titles() {
        assert!(title_mentions_product("Rustcluely"));
        assert!(title_mentions_product("RUSTCLUELY · Preferences"));
        assert!(title_mentions_product("io.github.0xpyai.rustcluely-siw"));
        assert!(!title_mentions_product("Notes"));
        assert!(!title_mentions_product("Screen Capture"));
    }
}
