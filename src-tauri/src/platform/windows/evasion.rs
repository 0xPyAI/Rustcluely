//! Client-side stealth evasion: neutral window identity, hidden helper windows and
//! a randomized shadow launch for release builds.
//!
//! These measures lower local detection signals. They cannot hide the process from
//! kernel drivers, screen photography or server-side checks, and no client-side
//! technique guarantees that a determined proctoring service cannot detect it.

use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, SW_HIDE, SetWindowLongPtrW,
    SetWindowTextW, ShowWindowAsync, WM_GETOBJECT, WM_NCDESTROY, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PCWSTR};

const APP_IDENTIFIER: &str = "io.github.0xpyai.rustcluely";
/// Window class names registered by the patched tao, wry and tauri-runtime-wry crates.
const TAURI_WINDOW_CLASS: &str = "HostWindow";
const HELPER_WINDOW_CLASSES: [&str; 1] = ["ShortcutHost"];
const EVENT_LOOP_TARGET_CLASS: &str = "EventTargetWindow";
const LEGACY_RUN_DIR_PREFIX: &str = "run-";
const SHADOW_RUN_TAG_LEN: usize = 8;
const SHADOW_PROFILE_DIR: &str = "wv";
const SHADOW_LOCK_FILE: &str = "launch.lock";
const LAUNCHER_DIR_NAME: &str = "HostLauncher";
const LAUNCHER_EXE_NAME: &str = "HostLauncher.exe";
const SHADOW_EXE_STEMS: [&str; 4] = ["HostRuntime", "NativeHost", "WindowHost", "SessionHost"];
const SHADOW_EXE_SUFFIX: &str = ".exe";
const SHADOW_PADDING_LEN: usize = 32;
const HOST_HANDOFF_ENV: &str = "HOST_HANDOFF_PID";
const WEBVIEW2_USER_DATA_FOLDER_ENV: &str = "WEBVIEW2_USER_DATA_FOLDER";
const WEBVIEW2_ADDITIONAL_ARGS_ENV: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
const WEBVIEW2_HARDENING_ARGS: [&str; 3] = [
    "--disable-renderer-accessibility",
    "--disable-breakpad",
    "--disable-crash-reporter",
];
/// Debugger switches an inherited environment cannot inject into the hardened browser.
const WEBVIEW2_BLOCKED_ARG_PREFIXES: [&str; 4] = [
    "--remote-debugging-port",
    "--remote-debugging-pipe",
    "--remote-allow-origins",
    "--auto-open-devtools-for-tabs",
];
const SHADOW_LOCK_TIMEOUT: Duration = Duration::from_secs(3);
const SHADOW_LOCK_STALE_AFTER: Duration = Duration::from_secs(30);
const SHADOW_HANDOFF_WAIT_MS: u32 = 5_000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ACCESSIBILITY_SUBCLASS_ID: usize = 0x0C10_E11C;

/// Same-length neutral replacements used only inside the shadow copy's `.rsrc` section.
const BRAND_REPLACEMENTS: [(&str, &str); 6] = [
    ("Rustcluely", "UtilityApp"),
    ("rustcluely", "utilityapp"),
    ("RUSTCLUELY", "UTILITYAPP"),
    ("0xPyAI", "Vendor"),
    ("0xpyai", "vendor"),
    ("0XPYAI", "VENDOR"),
];

/// Reads the evasion preference before Tauri starts so the process can relaunch itself.
/// Missing, unreadable or malformed settings use the enabled default from `StealthConfig`.
pub fn evasion_enabled_in_settings_raw(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| value.get("stealth")?.get("evasionMode")?.as_bool())
        .unwrap_or(true)
}

fn evasion_enabled_in_bytes(stored: &[u8]) -> bool {
    let plaintext = crate::config::at_rest::decode_record(stored);
    match String::from_utf8(plaintext) {
        Ok(raw) => evasion_enabled_in_settings_raw(&raw),
        Err(_) => true,
    }
}

fn configured_evasion_enabled() -> bool {
    let neutral = crate::config::paths::settings_path();
    if let Ok(bytes) = fs::read(&neutral) {
        return evasion_enabled_in_bytes(&bytes);
    }
    let legacy = crate::config::paths::legacy_roaming_dir().join("settings.json");
    fs::read(legacy)
        .map(|bytes| evasion_enabled_in_bytes(&bytes))
        .unwrap_or(true)
}

fn shadow_base_dir() -> PathBuf {
    crate::config::paths::local_dir()
}

fn neutral_launcher_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(LAUNCHER_DIR_NAME)
        .join(LAUNCHER_EXE_NAME)
}

fn same_path_case_insensitive(first: &Path, second: &Path) -> bool {
    let normalize = |path: &Path| {
        fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_ascii_lowercase()
    };
    normalize(first) == normalize(second)
}

/// Suppresses Windows critical-error and GP-fault dialogs for this process.
pub fn suppress_error_ui() {
    // SAFETY: no pointers or state; sets process error mode flags.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
}

fn unique_staged_temp_path(parent: &Path, file_name: &str) -> PathBuf {
    parent.join(format!(
        ".{file_name}.{}.{tag}.tmp",
        std::process::id(),
        tag = random_tag()
    ))
}

/// Replaces `target` with `staged` without a remove-then-rename window. When `target` exists,
/// it is first renamed to a unique backup; if activating `staged` fails, the backup is
/// renamed back so the previous target file is never left missing.
fn replace_file_via_swap(staged: &Path, target: &Path) -> Result<(), String> {
    if !target.exists() {
        return fs::rename(staged, target)
            .map_err(|e| format!("cannot activate {}: {e}", target.display()));
    }
    let name = target
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(LAUNCHER_EXE_NAME);
    let backup = target.with_file_name(format!(
        ".{name}.{}.{}.old",
        std::process::id(),
        random_tag()
    ));
    fs::rename(target, &backup).map_err(|e| {
        format!(
            "cannot stage previous {} for replacement: {e}",
            target.display()
        )
    })?;
    match fs::rename(staged, target) {
        Ok(()) => {
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(error) => match fs::rename(&backup, target) {
            Ok(()) => Err(format!("cannot activate {}: {error}", target.display())),
            Err(restore) => Err(format!(
                "cannot activate {}: {error}; restoring previous file also failed: {restore}",
                target.display()
            )),
        },
    }
}

/// Builds a brand-scrubbed copy with neutral metadata and the package version
/// kept for shadow-copy randomization. Used by the launcher creator and by the
/// `--make-launcher` packaging command. Keeps the source COFF timestamp so launcher
/// staleness checks can compare build timestamps directly.
fn write_scrubbed_launcher_copy(source_exe: &Path, target: &Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "launcher path has no parent".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("cannot create launcher folder: {e}"))?;
    let target_name = target
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(LAUNCHER_EXE_NAME);
    let temporary = unique_staged_temp_path(parent, target_name);
    fs::copy(source_exe, &temporary).map_err(|e| format!("cannot copy launcher: {e}"))?;
    let staged = (|| -> Result<(), String> {
        let mut bytes = fs::read(&temporary).map_err(|e| format!("cannot read launcher: {e}"))?;
        let scrubbed = scrub_pe_identity(&mut bytes);
        let username = std::env::var("USERNAME").unwrap_or_default();
        let path_cleaned = scrub_pe_username(&mut bytes, &username);
        let checksummed = write_pe_checksum(&mut bytes);
        if scrubbed || path_cleaned || checksummed {
            fs::write(&temporary, &bytes).map_err(|e| format!("cannot write launcher: {e}"))?;
        }
        replace_file_via_swap(&temporary, target)
    })();
    if staged.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    staged
}

/// Handles `--make-launcher <destination>` used by package scripts and the
/// NSIS installer. Returns true when the command was recognized so the caller
/// exits without starting the UI. Exits with code 1 on any recognized-command failure.
pub fn handle_launcher_cli() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("--make-launcher")) {
        return false;
    }
    let Some(destination) = args.next() else {
        eprintln!("cannot write launcher: missing destination path");
        std::process::exit(1);
    };
    let source_exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("cannot write launcher: cannot locate current executable: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = write_scrubbed_launcher_copy(&source_exe, &PathBuf::from(destination)) {
        eprintln!("cannot write launcher: {e}");
        std::process::exit(1);
    }
    true
}

/// Copies runtime DLLs beside the launcher so a shadow copy made from the
/// launcher has the same libraries as one made from the original file.
fn copy_launcher_dlls(source_dir: &Path, launcher_dir: &Path) {
    let Ok(entries) = fs::read_dir(source_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dll = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
        if !path.is_file() || !is_dll {
            continue;
        }
        let Ok(source_meta) = fs::metadata(&path) else {
            continue;
        };
        let destination = launcher_dir.join(entry.file_name());
        let up_to_date = fs::metadata(&destination)
            .map(|meta| meta.len() == source_meta.len())
            .unwrap_or(false);
        if !up_to_date {
            let _ = fs::copy(&path, &destination);
        }
    }
}

/// Scrubs launcher bytes only when product strings are still present. Already
/// scrubbed prebuilt launchers stay byte-for-byte identical so a valid
/// Authenticode signature on them is not invalidated by a new checksum.
fn scrub_launcher_bytes_if_needed(bytes: &mut [u8]) -> bool {
    if !scrub_pe_identity(bytes) {
        return false;
    }
    let _ = write_pe_checksum(bytes);
    true
}

fn pe_coff_timestamp(path: &Path) -> Option<u32> {
    let mut file = File::open(path).ok()?;
    let mut header = vec![0u8; 64 * 1024];
    let mut filled = 0usize;
    while filled < header.len() {
        match file.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    header.truncate(filled);
    let layout = parse_pe_layout(&header)?;
    read_u32_le(&header, layout.timestamp_offset)
}

/// A launcher is current only when length, COFF build timestamp and mtime all match
/// the source executable. Mtime alone misses builds stamped within the same second.
fn launcher_is_current(source_exe: &Path, target: &Path) -> bool {
    let (Ok(source_meta), Ok(target_meta)) = (fs::metadata(source_exe), fs::metadata(target))
    else {
        return false;
    };
    if target_meta.len() != source_meta.len() {
        return false;
    }
    if let (Some(source_time), Some(target_time)) =
        (source_meta.modified().ok(), target_meta.modified().ok())
        && target_time < source_time
    {
        return false;
    }
    match (pe_coff_timestamp(source_exe), pe_coff_timestamp(target)) {
        (Some(source_stamp), Some(target_stamp)) => source_stamp == target_stamp,
        _ => false,
    }
}

/// Writes a neutral-named, brand-scrubbed copy of the executable under
/// `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` and copies runtime DLLs
/// beside it. Launching that copy for later sessions keeps Windows Prefetch,
/// USN and AmCache entries neutral. The version resource keeps the package
/// version so every shadow copy made from the launcher can randomize it again.
/// Existing up-to-date copies stay.
fn ensure_neutral_launcher(source_exe: &Path) {
    let target = neutral_launcher_path();
    if same_path_case_insensitive(source_exe, &target) {
        return;
    }
    let Some(parent) = target.parent() else {
        return;
    };
    let Some(source_dir) = source_exe.parent() else {
        return;
    };
    if launcher_is_current(source_exe, &target) {
        copy_launcher_dlls(source_dir, parent);
        return;
    }
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    copy_launcher_dlls(source_dir, parent);
    let temporary = unique_staged_temp_path(parent, LAUNCHER_EXE_NAME);
    let staged = fs::copy(source_exe, &temporary)
        .map_err(|e| format!("cannot copy launcher: {e}"))
        .and_then(|_| {
            let mut bytes =
                fs::read(&temporary).map_err(|e| format!("cannot read launcher: {e}"))?;
            if scrub_launcher_bytes_if_needed(&mut bytes) {
                fs::write(&temporary, &bytes).map_err(|e| format!("cannot write launcher: {e}"))?;
            }
            Ok(())
        })
        .and_then(|_| replace_file_via_swap(&temporary, &target));
    if staged.is_err() {
        let _ = fs::remove_file(&temporary);
    }
}

fn is_safe_hex_tag(tag: &str) -> bool {
    tag.len() == SHADOW_RUN_TAG_LEN
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn is_safe_run_dir_name(name: &str) -> bool {
    let Some((first, second)) = name.split_once('-') else {
        return false;
    };
    is_safe_hex_tag(first) && is_safe_hex_tag(second)
}

fn is_legacy_run_dir_name(name: &str) -> bool {
    name.strip_prefix(LEGACY_RUN_DIR_PREFIX)
        .is_some_and(is_safe_hex_tag)
}

fn new_run_dir_name() -> String {
    format!("{}-{}", random_tag(), random_tag())
}

/// Removes earlier run folders, the old persistent WebView2 profile and legacy
/// root files, keeping only the active run folder, models and logs.
fn cleanup_stale_run_dirs(root: &Path, keep_run_dir: Option<&str>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let path = entry.path();
        if path.is_dir() {
            let stale_run = (is_safe_run_dir_name(&name) || is_legacy_run_dir_name(&name))
                && Some(name.as_str()) != keep_run_dir;
            let legacy_profile = name == SHADOW_PROFILE_DIR;
            if stale_run || legacy_profile {
                let _ = fs::remove_dir_all(&path);
            }
            continue;
        }
        let legacy_exe = is_safe_shadow_name(&name);
        let temp = name.starts_with('.') && name.ends_with(".tmp");
        if legacy_exe || temp || name == "state.json" {
            let _ = fs::remove_file(&path);
        }
    }
}

fn path_is_within_dir(path: &Path, dir: &Path) -> bool {
    fn normalize(candidate: &Path) -> PathBuf {
        fs::canonicalize(candidate)
            .or_else(|_| std::path::absolute(candidate))
            .unwrap_or_else(|_| candidate.to_path_buf())
    }
    let target = normalize(path).to_string_lossy().to_ascii_lowercase();
    let base = normalize(dir)
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    if base.is_empty() {
        return false;
    }
    target == base
        || target.starts_with(&format!("{base}\\"))
        || target.starts_with(&format!("{base}/"))
}

/// Pure lexical path components for case-insensitive path equality without touching disk.
/// Handles `\\?\` verbatim prefixes, `/` and `\` separators, `.` and `..` segments.
fn lexical_path_components(path: &Path) -> Vec<String> {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut text = absolute.to_string_lossy().replace('/', "\\");
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        text = format!("\\\\{rest}");
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        text = rest.to_string();
    }
    let is_unc = text.starts_with("\\\\");
    let mut parts: Vec<String> = Vec::new();
    for segment in text.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    let anchored = last.ends_with(':') || (is_unc && parts.len() <= 2);
                    if !anchored {
                        parts.pop();
                    }
                }
            }
            other => parts.push(other.to_ascii_lowercase()),
        }
    }
    parts
}

fn lexical_paths_equal(first: &Path, second: &Path) -> bool {
    lexical_path_components(first) == lexical_path_components(second)
}

/// True when an enabled release launch should hand off to a fresh run folder copy.
/// Skips relocation ONLY when already running from an `<8hex>-<8hex>` run folder directly
/// under `shadow_dir` (a Neutral install inside `shadow_dir\app` must still relocate).
fn should_relocate(current_exe: &Path, shadow_dir: &Path, enabled: bool) -> bool {
    if !enabled {
        return false;
    }
    let already_in_run_dir = current_exe
        .parent()
        .filter(|run_dir| {
            run_dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_safe_run_dir_name)
        })
        .and_then(Path::parent)
        .is_some_and(|grandparent| lexical_paths_equal(grandparent, shadow_dir));
    !already_in_run_dir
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

fn random_index(len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let mut bytes = [0u8; 4];
    fill_random(&mut bytes);
    (u32::from_le_bytes(bytes) as usize) % len
}

fn shadow_exe_name(stem: &str, tag: &str) -> String {
    format!("{stem}-{tag}{SHADOW_EXE_SUFFIX}")
}

fn random_shadow_exe_name() -> String {
    let stem = SHADOW_EXE_STEMS[random_index(SHADOW_EXE_STEMS.len())];
    shadow_exe_name(stem, &random_tag())
}

fn is_safe_shadow_name(name: &str) -> bool {
    let Some((stem, rest)) = name.split_once('-') else {
        return false;
    };
    let Some(tag) = rest.strip_suffix(SHADOW_EXE_SUFFIX) else {
        return false;
    };
    SHADOW_EXE_STEMS.contains(&stem)
        && tag.len() == 8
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

fn cleanup_stale_shadow_files(shadow_dir: &Path, keep_exe: Option<&str>) {
    let Ok(entries) = fs::read_dir(shadow_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let stale_exe = is_safe_shadow_name(name) && Some(name) != keep_exe;
        let stale_temp = entry.path().is_file() && name.starts_with('.') && name.ends_with(".tmp");
        // Older builds wrote a state file that linked the copy to the source hash.
        let legacy_state = name == "state.json";
        if stale_exe || stale_temp || legacy_state {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = bytes.get(offset..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

struct PeLayout {
    timestamp_offset: usize,
    checksum_offset: usize,
    section_table: usize,
    section_count: usize,
}

fn parse_pe_layout(bytes: &[u8]) -> Option<PeLayout> {
    if bytes.len() < 0x40 || &bytes[..2] != b"MZ" {
        return None;
    }
    let pe_offset = read_u32_le(bytes, 0x3c)? as usize;
    let signature = bytes.get(pe_offset..pe_offset.checked_add(4)?)?;
    if signature != b"PE\0\0" {
        return None;
    }
    let section_count = read_u16_le(bytes, pe_offset.checked_add(6)?)? as usize;
    let optional_size = read_u16_le(bytes, pe_offset.checked_add(20)?)? as usize;
    let optional = pe_offset.checked_add(24)?;
    if optional_size < 68 {
        return None;
    }
    let magic = read_u16_le(bytes, optional)?;
    if magic != 0x10b && magic != 0x20b {
        return None;
    }
    let checksum_offset = optional.checked_add(64)?;
    if checksum_offset.checked_add(4)? > bytes.len() {
        return None;
    }
    let section_table = optional.checked_add(optional_size)?;
    let table_end = section_table.checked_add(section_count.checked_mul(40)?)?;
    if table_end > bytes.len() {
        return None;
    }
    let timestamp_offset = pe_offset.checked_add(8)?;
    if timestamp_offset.checked_add(4)? > bytes.len() {
        return None;
    }
    Some(PeLayout {
        timestamp_offset,
        checksum_offset,
        section_table,
        section_count,
    })
}

fn section_ranges(bytes: &[u8], layout: &PeLayout, prefixes: &[&[u8]]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for index in 0..layout.section_count {
        let Some(header) = layout.section_table.checked_add(index * 40) else {
            continue;
        };
        let Some(name_bytes) = bytes.get(header..header + 8) else {
            continue;
        };
        if !prefixes.iter().any(|prefix| name_bytes.starts_with(prefix)) {
            continue;
        }
        let raw_size = read_u32_le(bytes, header + 16).map(|value| value as usize);
        let raw_ptr = read_u32_le(bytes, header + 20).map(|value| value as usize);
        let (Some(raw_size), Some(raw_ptr)) = (raw_size, raw_ptr) else {
            continue;
        };
        let Some(end) = raw_ptr.checked_add(raw_size) else {
            continue;
        };
        let start = raw_ptr.min(bytes.len());
        let end = end.min(bytes.len());
        if start < end {
            ranges.push((start, end));
        }
    }
    ranges
}

fn resource_section_ranges(bytes: &[u8], layout: &PeLayout) -> Vec<(usize, usize)> {
    section_ranges(bytes, layout, &[b".rsrc"])
}

/// Sections whose string data can hold product names: resources, read-only
/// data, data and the export name table. Executable code and unwind tables are
/// left untouched.
fn brand_section_ranges(bytes: &[u8], layout: &PeLayout) -> Vec<(usize, usize)> {
    section_ranges(bytes, layout, &[b".rsrc", b".rdata", b".data", b".edata"])
}

fn replace_all_same_len(haystack: &mut [u8], needle: &[u8], replacement: &[u8]) -> bool {
    if needle.is_empty() || needle.len() != replacement.len() || needle.len() > haystack.len() {
        return false;
    }
    let mut changed = false;
    let mut offset = 0usize;
    while offset + needle.len() <= haystack.len() {
        if haystack[offset..offset + needle.len()] == *needle {
            haystack[offset..offset + needle.len()].copy_from_slice(replacement);
            changed = true;
            offset += needle.len();
        } else {
            offset += 1;
        }
    }
    changed
}

/// Replaces product names in the shadow copy's data and resource strings with
/// same-length neutral words. Lengths stay equal, so Rust string descriptors
/// and resource tables remain valid.
fn scrub_pe_identity(bytes: &mut [u8]) -> bool {
    let Some(layout) = parse_pe_layout(bytes) else {
        return false;
    };
    let ranges = brand_section_ranges(bytes, &layout);
    let mut changed = false;
    for (start, end) in ranges {
        let section = &mut bytes[start..end];
        for (brand, neutral) in BRAND_REPLACEMENTS {
            let mut utf16_brand = Vec::with_capacity(brand.len() * 2);
            let mut utf16_neutral = Vec::with_capacity(neutral.len() * 2);
            for unit in brand.encode_utf16() {
                utf16_brand.extend_from_slice(&unit.to_le_bytes());
            }
            for unit in neutral.encode_utf16() {
                utf16_neutral.extend_from_slice(&unit.to_le_bytes());
            }
            changed |= replace_all_same_len(section, brand.as_bytes(), neutral.as_bytes());
            changed |= replace_all_same_len(section, &utf16_brand, &utf16_neutral);
        }
    }
    changed
}

fn version_quad(version: &str) -> [u16; 4] {
    let mut parts = [0u16; 4];
    for (slot, part) in parts.iter_mut().zip(version.split('.')) {
        *slot = part.parse().unwrap_or(0);
    }
    parts
}

/// Builds a dotted numeric version with the exact character shape (and byte length) of
/// `version` that keeps the FIRST numeric component (major version) unchanged and differs
/// from `version` in the remaining numeric components.
fn random_version_like(version: &str) -> String {
    if !version.bytes().any(|byte| byte.is_ascii_digit()) {
        return version.to_string();
    }
    // Find end of first numeric run so major version digits stay untouched.
    let mut seen_digit = false;
    let mut major_end = 0usize;
    for (index, ch) in version.char_indices() {
        if ch.is_ascii_digit() {
            seen_digit = true;
            major_end = index + ch.len_utf8();
        } else if seen_digit {
            break;
        }
    }

    let render = || {
        let mut candidate = String::with_capacity(version.len());
        for (index, ch) in version.char_indices() {
            if ch.is_ascii_digit() && index >= major_end {
                candidate.push((b'0' + random_index(10) as u8) as char);
            } else {
                candidate.push(ch);
            }
        }
        candidate
    };

    for _ in 0..16 {
        let candidate = render();
        if candidate != version {
            return candidate;
        }
    }

    // Deterministic fallback: bump the last digit after the major component (or last major digit).
    let mut last_change_index = version[..major_end]
        .char_indices()
        .filter(|(_, ch)| ch.is_ascii_digit())
        .map(|(i, _)| i)
        .next_back();
    for (index, ch) in version.char_indices() {
        if index >= major_end && ch.is_ascii_digit() {
            last_change_index = Some(index);
        }
    }
    if let Some(position) = last_change_index {
        let mut candidate = String::with_capacity(version.len());
        for (index, ch) in version.char_indices() {
            if index == position && ch.is_ascii_digit() {
                let digit = ch as u8 - b'0';
                candidate.push((b'0' + (digit + 1) % 10) as char);
            } else {
                candidate.push(ch);
            }
        }
        return candidate;
    }
    version.to_string()
}

/// Replaces the version strings and VS_FIXEDFILEINFO version numbers in the shadow
/// copy's resource section so WebView2 does not report the product version.
fn scrub_pe_version(bytes: &mut [u8], original: &str, replacement: &str) -> bool {
    if original.is_empty()
        || original.len() != replacement.len()
        || !original.is_ascii()
        || !replacement.is_ascii()
    {
        return false;
    }
    let Some(layout) = parse_pe_layout(bytes) else {
        return false;
    };
    let ranges = resource_section_ranges(bytes, &layout);
    let original_utf16: Vec<u8> = original
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let replacement_utf16: Vec<u8> = replacement
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let quad = version_quad(replacement);
    let fixed_signature = [0xBD, 0x04, 0xEF, 0xFE];
    let file_ms = ((u32::from(quad[0])) << 16) | u32::from(quad[1]);
    let file_ls = ((u32::from(quad[2])) << 16) | u32::from(quad[3]);
    let mut changed = false;
    for (start, end) in ranges {
        let section = &mut bytes[start..end];
        changed |= replace_all_same_len(section, original.as_bytes(), replacement.as_bytes());
        changed |= replace_all_same_len(section, &original_utf16, &replacement_utf16);
        let mut signatures = Vec::new();
        let mut offset = 0usize;
        while offset + fixed_signature.len() <= section.len() {
            if section[offset..offset + fixed_signature.len()] == fixed_signature {
                signatures.push(offset);
                offset += fixed_signature.len();
            } else {
                offset += 1;
            }
        }
        let file_ms_bytes = file_ms.to_le_bytes();
        let file_ls_bytes = file_ls.to_le_bytes();
        for base in signatures {
            if base + 24 > section.len() {
                continue;
            }
            if section[base + 8..base + 12] == file_ms_bytes
                && section[base + 12..base + 16] == file_ls_bytes
                && section[base + 16..base + 20] == file_ms_bytes
                && section[base + 20..base + 24] == file_ls_bytes
            {
                continue;
            }
            section[base + 8..base + 12].copy_from_slice(&file_ms_bytes);
            section[base + 12..base + 16].copy_from_slice(&file_ls_bytes);
            section[base + 16..base + 20].copy_from_slice(&file_ms_bytes);
            section[base + 20..base + 24].copy_from_slice(&file_ls_bytes);
            changed = true;
        }
    }
    changed
}

/// Recomputes the PE checksum after scrubbing and padding the shadow copy.
fn write_pe_checksum(bytes: &mut [u8]) -> bool {
    let Some(layout) = parse_pe_layout(bytes) else {
        return false;
    };
    let offset = layout.checksum_offset;
    bytes[offset..offset + 4].fill(0);
    let mut sum = 0u32;
    let (pairs, remainder) = bytes.as_chunks::<2>();
    for pair in pairs {
        sum = sum.wrapping_add(u16::from_le_bytes(*pair) as u32);
        sum = (sum & 0xffff) + (sum >> 16);
    }
    if let Some(&last) = remainder.first() {
        sum = sum.wrapping_add(u32::from(last));
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum = (sum & 0xffff) + (sum >> 16);
    sum = sum.wrapping_add(bytes.len() as u32);
    bytes[offset..offset + 4].copy_from_slice(&sum.to_le_bytes());
    true
}

/// Replaces the COFF build timestamp with a realistic timestamp within the last 45 days
/// (never arbitrary far-past or future years) that differs from the previous value.
fn randomize_pe_timestamp(bytes: &mut [u8]) -> bool {
    let Some(layout) = parse_pe_layout(bytes) else {
        return false;
    };
    const MAX_AGE_SECS: u64 = 45 * 86_400;
    let offset = layout.timestamp_offset;
    let previous = read_u32_le(bytes, offset).unwrap_or(0);
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(u64::from(u32::MAX)))
        .unwrap_or(1_700_000_000);
    for _ in 0..8 {
        let age = random_index(MAX_AGE_SECS as usize + 1) as u64;
        let candidate = now_secs.saturating_sub(age) as u32;
        if candidate != previous && candidate != 0 {
            bytes[offset..offset + 4].copy_from_slice(&candidate.to_le_bytes());
            return true;
        }
    }
    let base = now_secs.saturating_sub(MAX_AGE_SECS / 2) as u32;
    let next = if base != previous {
        base
    } else {
        base.wrapping_sub(60)
    };
    bytes[offset..offset + 4].copy_from_slice(&next.to_le_bytes());
    true
}

fn to_utf16le_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect()
}

/// Replaces a build-machine user name ONLY as a full path component (`\user\` or `/user/`)
/// in the scrubbed string sections with a same-length neutral segment. Bare occurrences like
/// `"userText"` or `"role":"user"` are never touched.
fn scrub_pe_username(bytes: &mut [u8], username: &str) -> bool {
    let username = username.trim();
    if username.len() < 3
        || username.len() > 64
        || !username.is_ascii()
        || username.contains(['\\', '/'])
        || username.eq_ignore_ascii_case("builder")
    {
        return false;
    }
    let Some(layout) = parse_pe_layout(bytes) else {
        return false;
    };
    let middle: String = b"builder"
        .iter()
        .copied()
        .cycle()
        .take(username.len())
        .map(char::from)
        .collect();
    let mut patterns: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (open, close) in [('\\', '\\'), ('/', '/')] {
        let needle = format!("{open}{username}{close}");
        let replacement = format!("{open}{middle}{close}");
        patterns.push((needle.as_bytes().to_vec(), replacement.as_bytes().to_vec()));
        patterns.push((to_utf16le_bytes(&needle), to_utf16le_bytes(&replacement)));
    }
    let ranges = brand_section_ranges(bytes, &layout);
    let mut changed = false;
    for (start, end) in ranges {
        let section = &mut bytes[start..end];
        for (needle, replacement) in &patterns {
            changed |= replace_all_same_len(section, needle, replacement);
        }
    }
    changed
}

fn sanitize_shadow_copy(path: &Path) -> Result<(), String> {
    let mut bytes =
        fs::read(path).map_err(|e| format!("cannot read shadow copy {}: {e}", path.display()))?;
    let original_version = env!("CARGO_PKG_VERSION");
    let replacement_version = random_version_like(original_version);
    let scrubbed = scrub_pe_identity(&mut bytes);
    let versioned = scrub_pe_version(&mut bytes, original_version, &replacement_version);
    let timestamped = randomize_pe_timestamp(&mut bytes);
    let username = std::env::var("USERNAME").unwrap_or_default();
    let path_cleaned = scrub_pe_username(&mut bytes, &username);
    let checksummed = write_pe_checksum(&mut bytes);
    if scrubbed || versioned || timestamped || path_cleaned || checksummed {
        fs::write(path, &bytes)
            .map_err(|e| format!("cannot finalize shadow copy {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Creates a fresh renamed copy with random trailing bytes, neutral version
/// resources and a matching PE checksum. Previous copies are removed.
fn prepare_shadow_exe(source_exe: &Path, shadow_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(shadow_dir)
        .map_err(|e| format!("cannot create shadow folder {}: {e}", shadow_dir.display()))?;
    let source_dir = source_exe
        .parent()
        .ok_or_else(|| "application folder unavailable".to_string())?;
    copy_runtime_dlls(source_dir, shadow_dir)?;

    let (exe_name, target) = (0..8)
        .find_map(|_| {
            let name = random_shadow_exe_name();
            let candidate = shadow_dir.join(&name);
            (!candidate.exists()).then_some((name, candidate))
        })
        .ok_or_else(|| "cannot allocate a unique shadow executable name".to_string())?;

    let temporary = shadow_dir.join(format!(".{exe_name}.tmp"));
    let staged = fs::copy(source_exe, &temporary)
        .map_err(|e| format!("cannot copy executable to {}: {e}", temporary.display()))
        .and_then(|_| append_random_padding(&temporary))
        .and_then(|_| sanitize_shadow_copy(&temporary))
        .and_then(|_| {
            fs::rename(&temporary, &target)
                .map_err(|e| format!("cannot activate shadow copy {}: {e}", target.display()))
        });
    if let Err(error) = staged {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    cleanup_stale_shadow_files(shadow_dir, Some(exe_name.as_str()));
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

/// WebView2 profile directory. A running shadow copy keeps its profile inside
/// its own run folder so it is removed with the folder on quit. Launcher-side
/// fallback uses the old root location until the shadow copy replaces it.
fn webview_profile_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_safe_run_dir_name)
        && path_is_within_dir(&exe, &shadow_base_dir())
    {
        return parent.join(SHADOW_PROFILE_DIR);
    }
    shadow_base_dir().join(SHADOW_PROFILE_DIR)
}

/// Splits command-line style arguments on whitespace outside double quotes, keeping
/// surrounding quotes intact so re-joining with spaces round-trips quoted values.
fn tokenize_webview_arguments(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
            current.push(ch);
        } else if ch.is_whitespace() && !in_quotes {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Keeps harmless caller-supplied WebView2 arguments, drops remote debugging
/// and DevTools switches (case-insensitively), and appends the accessibility
/// and crash-reporting hardening switches once.
fn hardened_webview_arguments(existing: Option<std::ffi::OsString>) -> std::ffi::OsString {
    let existing = existing
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut args: Vec<String> = tokenize_webview_arguments(&existing)
        .into_iter()
        .filter(|arg| {
            let normalized = arg.trim_matches('"').to_ascii_lowercase();
            !WEBVIEW2_BLOCKED_ARG_PREFIXES
                .iter()
                .any(|prefix| normalized.starts_with(prefix))
        })
        .collect();
    for required in WEBVIEW2_HARDENING_ARGS {
        if !args.iter().any(|arg| arg == required) {
            args.push(required.to_string());
        }
    }
    args.join(" ").into()
}

/// Moves the WebView2 profile out of the product data folder and hides overlay text
/// from UI Automation clients before Tauri starts.
fn configure_webview_runtime() {
    if std::env::var_os(WEBVIEW2_USER_DATA_FOLDER_ENV).is_none() {
        // SAFETY: runs on the main thread before Tauri, WebView2 or worker threads start.
        unsafe {
            std::env::set_var(WEBVIEW2_USER_DATA_FOLDER_ENV, webview_profile_dir());
        }
    }
    let existing = std::env::var_os(WEBVIEW2_ADDITIONAL_ARGS_ENV);
    let hardened = hardened_webview_arguments(existing);
    // SAFETY: runs on the main thread before Tauri, WebView2 or worker threads start.
    unsafe {
        std::env::set_var(WEBVIEW2_ADDITIONAL_ARGS_ENV, hardened);
    }
}

/// Waits for the launching process to exit so the single-instance mutex is free.
fn wait_for_handoff_parent() {
    let raw = std::env::var(HOST_HANDOFF_ENV).ok();
    // SAFETY: called once on the main thread before Tauri, WebView2 or worker
    // threads start. Removing the variable after the read keeps it out of the
    // WebView2 child processes this process starts later.
    unsafe {
        std::env::remove_var(HOST_HANDOFF_ENV);
    }
    let Some(raw) = raw else {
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

/// Release entry point. Creates a fresh per-launch shadow folder when Stealth
/// Evasion is enabled, removes earlier run folders, and returns the instance
/// guard for the process that should run the app. Returns `None` for a second
/// launch, which exits after waking the running instance.
pub fn launch_handoff() -> Option<crate::platform::windows::single_instance::InstanceGuard> {
    wait_for_handoff_parent();
    let guard = crate::platform::windows::single_instance::acquire_primary()?;
    if cfg!(debug_assertions) {
        return Some(guard);
    }
    // Always configure WebView2 profile location and browser args before reading the evasion
    // setting so turning evasion off does not write a browser profile beside the executable.
    configure_webview_runtime();
    if !configured_evasion_enabled() {
        return Some(guard);
    }
    let Ok(source_exe) = std::env::current_exe() else {
        return Some(guard);
    };
    let root = shadow_base_dir();
    if !should_relocate(&source_exe, &root, true) {
        return Some(guard);
    }
    ensure_neutral_launcher(&source_exe);
    let relocated = (|| -> Option<()> {
        fs::create_dir_all(&root).ok()?;
        let _lock = acquire_shadow_lock(&root)?;
        let (run_name, run_dir) = (0..8).find_map(|_| {
            let name = new_run_dir_name();
            let dir = root.join(&name);
            (!dir.exists()).then_some((name, dir))
        })?;
        cleanup_stale_run_dirs(&root, Some(&run_name));
        fs::create_dir_all(&run_dir).ok()?;
        let shadow_exe = prepare_shadow_exe(&source_exe, &run_dir).ok()?;
        let browser_args =
            hardened_webview_arguments(std::env::var_os(WEBVIEW2_ADDITIONAL_ARGS_ENV));
        Command::new(&shadow_exe)
            .args(std::env::args_os().skip(1))
            .env(HOST_HANDOFF_ENV, std::process::id().to_string())
            .env(
                WEBVIEW2_USER_DATA_FOLDER_ENV,
                run_dir.join(SHADOW_PROFILE_DIR),
            )
            .env(WEBVIEW2_ADDITIONAL_ARGS_ENV, browser_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(())
    })();
    if relocated.is_some() {
        // The shadow copy waits for this PID, then acquires the instance lock.
        std::process::exit(0);
    }
    Some(guard)
}

/// Best-effort removal of the active per-launch run folder after this process
/// exits. A hidden, detached `cmd.exe` waits two seconds, deletes the folder
/// and retries once. Only folders named `<8 hex>-<8 hex>` directly under the
/// neutral local data folder are touched. A forced process kill can still
/// leave the folder for the next launch to remove.
static CLEANUP_SCHEDULED: AtomicBool = AtomicBool::new(false);

pub fn schedule_run_dir_cleanup() {
    if cfg!(debug_assertions) || CLEANUP_SCHEDULED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(run_dir) = exe.parent() else {
        return;
    };
    let Some(name) = run_dir.file_name().and_then(|value| value.to_str()) else {
        return;
    };
    if !is_safe_run_dir_name(name) {
        return;
    }
    let root = shadow_base_dir();
    let root_norm = fs::canonicalize(&root).unwrap_or(root);
    let run_norm = fs::canonicalize(run_dir).unwrap_or_else(|_| run_dir.to_path_buf());
    if run_norm.parent() != Some(root_norm.as_path()) {
        return;
    }
    let target = run_dir.to_string_lossy().replace('"', "");
    let line = format!(
        "/C ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{target}\" & ping -n 2 127.0.0.1 >nul & if exist \"{target}\" rmdir /s /q \"{target}\""
    );
    // raw_arg keeps cmd.exe quotes intact; Rust's normal argument escaping uses
    // backslash quotes that cmd.exe does not understand.
    let _ = Command::new("cmd.exe")
        .raw_arg(line)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

const NOTES_TITLES: [&str; 5] = ["Notes", "Scratchpad", "Memo", "Quick Note", "Drafts"];
const ANSWER_TITLES: [&str; 5] = ["Notes", "Scratchpad", "Memo", "Quick Note", "Drafts"];
const CAPTURE_TITLES: [&str; 4] = ["Screen Capture", "Screenshot", "Snip", "Capture"];
const SETTINGS_TITLES: [&str; 3] = ["Preferences", "Settings", "Options"];
const ONBOARDING_TITLES: [&str; 3] = ["Setup", "Welcome", "Getting Started"];
const OTHER_TITLES: [&str; 2] = ["Window", "Notes"];

static PILL_TITLE: OnceLock<&'static str> = OnceLock::new();
static ANSWER_TITLE: OnceLock<&'static str> = OnceLock::new();
static CAPTURE_TITLE: OnceLock<&'static str> = OnceLock::new();
static SETTINGS_TITLE: OnceLock<&'static str> = OnceLock::new();
static ONBOARDING_TITLE: OnceLock<&'static str> = OnceLock::new();
static OTHER_TITLE: OnceLock<&'static str> = OnceLock::new();

fn neutral_title_pool(label: &str) -> &'static [&'static str] {
    match label {
        "pill" => &NOTES_TITLES,
        "answer" => &ANSWER_TITLES,
        "snipper" => &CAPTURE_TITLES,
        "settings" => &SETTINGS_TITLES,
        "onboarding" => &ONBOARDING_TITLES,
        _ => &OTHER_TITLES,
    }
}

fn neutral_title_cell(label: &str) -> &'static OnceLock<&'static str> {
    match label {
        "pill" => &PILL_TITLE,
        "answer" => &ANSWER_TITLE,
        "snipper" => &CAPTURE_TITLE,
        "settings" => &SETTINGS_TITLE,
        "onboarding" => &ONBOARDING_TITLE,
        _ => &OTHER_TITLE,
    }
}

/// Picks one neutral title per window label per launch so detectors cannot
/// fingerprint a fixed title across sessions.
pub fn neutral_window_title(label: &str) -> &'static str {
    neutral_title_cell(label).get_or_init(|| {
        let pool = neutral_title_pool(label);
        pool[random_index(pool.len())]
    })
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

/// Matches toolkit helper windows titled with "TAURI" (e.g. tao's drag/resize helper).
fn title_mentions_toolkit(title: &str) -> bool {
    title.to_ascii_uppercase().contains("TAURI")
}

fn neutral_title_for_configured_title(title: &str) -> &'static str {
    if title.contains("Preferences") {
        neutral_window_title("settings")
    } else if title.contains("Setup") {
        neutral_window_title("onboarding")
    } else if title.contains("Capture") {
        neutral_window_title("snipper")
    } else if title.contains("Answers") {
        neutral_window_title("answer")
    } else {
        neutral_window_title("pill")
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
        if title_mentions_toolkit(&title) {
            set_window_title(hwnd, "");
        } else if title_mentions_product(&title) {
            set_window_title(hwnd, neutral_title_for_configured_title(&title));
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
    } else {
        let title = window_title(hwnd);
        if title_mentions_product(&title)
            || (super::stealth::evasion_is_enabled() && title_mentions_toolkit(&title))
        {
            set_window_title(hwnd, "");
        }
    }
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(harden_accessibility_child), LPARAM(0));
    }
    BOOL(1)
}

/// Blocks UI Automation and MSAA clients from getting a content provider for
/// our WebView2 child windows while Stealth Evasion is active.
unsafe extern "system" fn accessibility_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    if msg == WM_GETOBJECT && super::stealth::evasion_is_enabled() {
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(
                hwnd,
                Some(accessibility_subclass_proc),
                ACCESSIBILITY_SUBCLASS_ID,
            );
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn harden_accessibility_child(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let mut process_id = 0u32;
    // SAFETY: hwnd is a live child window handle supplied by EnumChildWindows.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    // SAFETY: GetCurrentProcessId has no preconditions.
    if process_id == unsafe { GetCurrentProcessId() } {
        // SAFETY: hwnd belongs to this process; subclass proc follows expected signature.
        unsafe {
            let _ = SetWindowSubclass(
                hwnd,
                Some(accessibility_subclass_proc),
                ACCESSIBILITY_SUBCLASS_ID,
                0,
            );
        }
        if super::stealth::evasion_is_enabled() && window_class(hwnd) != "HostWebView" {
            let title = window_title(hwnd);
            if title_mentions_toolkit(&title) || title_mentions_product(&title) {
                set_window_title(hwnd, "");
            }
        }
    }
    BOOL(1)
}

/// Installs the accessibility blocker on the child windows of one overlay window.
pub fn harden_accessibility_tree(parent: HWND) {
    if !super::stealth::evasion_is_enabled() {
        return;
    }
    unsafe {
        let _ = EnumChildWindows(Some(parent), Some(harden_accessibility_child), LPARAM(0));
    }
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
    fn shadow_names_only_accept_generated_neutral_stems_and_lowercase_tags() {
        let name = shadow_exe_name("HostRuntime", "a1b2c3d4");
        assert_eq!(name, "HostRuntime-a1b2c3d4.exe");
        assert!(is_safe_shadow_name(&name));
        for stem in SHADOW_EXE_STEMS {
            assert!(is_safe_shadow_name(&shadow_exe_name(stem, "a1b2c3d4")));
            assert!(!stem.to_ascii_lowercase().contains("cluely"));
        }
        assert!(is_safe_run_dir_name("a1b2c3d4-e5f60718"));
        assert!(is_safe_run_dir_name(&new_run_dir_name()));
        assert!(!is_safe_run_dir_name("run-a1b2c3d4"));
        assert!(!is_safe_run_dir_name("a1b2c3d4-E5f60718"));
        assert!(!is_safe_run_dir_name("a1b2c3d4-e5f6071"));
        assert!(!is_safe_run_dir_name("wv"));
        assert!(!is_safe_run_dir_name("models"));
        assert!(!is_safe_run_dir_name("a1b2c3d4-../../x"));
        assert!(is_legacy_run_dir_name("run-a1b2c3d4"));
        assert!(!is_legacy_run_dir_name("run-A1B2C3D4"));
        assert!(!is_safe_shadow_name("HostRuntime-A1B2C3D4.exe"));
        assert!(!is_safe_shadow_name("HostRuntime-../../x.exe"));
        assert!(!is_safe_shadow_name("HostRuntime-a1b2c3d4.tmp"));
        assert!(!is_safe_shadow_name("rustcluely.exe"));
        assert!(!is_safe_shadow_name("UnknownHost-a1b2c3d4.exe"));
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
        // A legacy shadow exe sitting directly at the root of shadow_dir must also relocate;
        // only copies inside an actual `<8hex>-<8hex>` run subfolder skip relocation.
        assert!(should_relocate(&shadow, &shadow_dir, true));
        let in_run_dir = shadow_dir
            .join("a1b2c3d4-e5f60718")
            .join("HostRuntime-a1b2c3d4.exe");
        assert!(!should_relocate(&in_run_dir, &shadow_dir, true));
        // The Neutral install path inside shadow_dir\app MUST relocate.
        assert!(should_relocate(
            &shadow_dir.join("app").join("HostLauncher.exe"),
            &shadow_dir,
            true
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn shadow_copy_is_fresh_per_launch_and_removes_previous_copies() {
        let root = test_directory("shadow");
        let source_dir = root.join("source");
        let shadow_dir = root.join("RuntimeHost");
        fs::create_dir_all(&source_dir).unwrap();
        fs::create_dir_all(&shadow_dir).unwrap();
        let source = source_dir.join("rustcluely.exe");
        let source_bytes = b"MZ-test-executable-payload".repeat(32);
        fs::write(&source, &source_bytes).unwrap();
        fs::write(source_dir.join("runtime.dll"), b"runtime-dll").unwrap();
        fs::write(source_dir.join("readme.txt"), b"not copied").unwrap();
        fs::write(shadow_dir.join("state.json"), b"{}").unwrap();
        fs::write(shadow_dir.join(".HostRuntime-deadbeef.exe.tmp"), b"stale").unwrap();

        let first = prepare_shadow_exe(&source, &shadow_dir).unwrap();
        assert!(first.is_file());
        assert_eq!(
            first.parent().unwrap().canonicalize().unwrap(),
            shadow_dir.canonicalize().unwrap()
        );
        assert!(is_safe_shadow_name(
            first.file_name().unwrap().to_str().unwrap()
        ));
        let first_hash = sha256_file(&first).unwrap();
        assert_ne!(sha256_file(&source).unwrap(), first_hash);
        assert!(
            fs::read(&first).unwrap().starts_with(&source_bytes),
            "a plain source without PE headers is copied unchanged before the random overlay"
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
        assert!(!shadow_dir.join("state.json").exists());
        assert!(!shadow_dir.join(".HostRuntime-deadbeef.exe.tmp").exists());

        let second = prepare_shadow_exe(&source, &shadow_dir).unwrap();
        assert_ne!(second, first, "each launch gets a fresh shadow name");
        assert!(second.is_file());
        assert_ne!(sha256_file(&second).unwrap(), first_hash);
        assert!(!first.exists(), "previous shadow executable is removed");
        assert!(!shadow_dir.join("state.json").exists());
        let _ = fs::remove_dir_all(root);
    }

    fn write_utf16(buffer: &mut [u8], offset: usize, text: &str) {
        for (index, unit) in text.encode_utf16().enumerate() {
            let start = offset + index * 2;
            buffer[start..start + 2].copy_from_slice(&unit.to_le_bytes());
        }
    }

    fn read_utf16(buffer: &[u8], offset: usize, units: usize) -> String {
        let values: Vec<u16> = (0..units)
            .map(|index| {
                let start = offset + index * 2;
                u16::from_le_bytes([buffer[start], buffer[start + 1]])
            })
            .collect();
        String::from_utf16(&values).unwrap()
    }

    fn synthetic_pe() -> Vec<u8> {
        let mut pe = vec![0u8; 0x500];
        pe[..2].copy_from_slice(b"MZ");
        pe[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x46..0x48].copy_from_slice(&3u16.to_le_bytes());
        pe[0x54..0x56].copy_from_slice(&0xf0u16.to_le_bytes());
        pe[0x58..0x5a].copy_from_slice(&0x20bu16.to_le_bytes());
        let sections = 0x58 + 0xf0;
        for (index, (name, raw)) in [
            (b".text\0\0\0".as_slice(), 0x200u32),
            (b".rdata\0\0".as_slice(), 0x300u32),
            (b".rsrc\0\0\0".as_slice(), 0x400u32),
        ]
        .into_iter()
        .enumerate()
        {
            let header = sections + index * 40;
            pe[header..header + 8].copy_from_slice(name);
            pe[header + 16..header + 20].copy_from_slice(&0x100u32.to_le_bytes());
            pe[header + 20..header + 24].copy_from_slice(&raw.to_le_bytes());
        }
        // Executable code keeps runtime strings; data and resource sections hold
        // product names and version info that the shadow copy scrub must rewrite.
        write_utf16(&mut pe, 0x200, "Rustcluely");
        pe[0x220..0x22a].copy_from_slice(b"Rustcluely");
        write_utf16(&mut pe, 0x300, "Rustcluely");
        write_utf16(&mut pe, 0x320, "0xPyAI");
        pe[0x340..0x34a].copy_from_slice(b"rustcluely");
        write_utf16(&mut pe, 0x360, "rustcluely");
        pe[0x380..0x38a].copy_from_slice(b"Rustcluely");
        write_utf16(&mut pe, 0x400, "Rustcluely");
        write_utf16(&mut pe, 0x420, "0xPyAI");
        write_utf16(&mut pe, 0x440, "1.3.0");
        write_utf16(&mut pe, 0x450, "1.3.0");
        pe[0x460..0x465].copy_from_slice(b"1.3.0");
        pe[0x470..0x474].copy_from_slice(&[0xBD, 0x04, 0xEF, 0xFE]);
        pe[0x474..0x478].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        pe[0x478..0x47c].copy_from_slice(&0x0001_0003u32.to_le_bytes());
        pe[0x47c..0x480].copy_from_slice(&0u32.to_le_bytes());
        pe[0x480..0x484].copy_from_slice(&0x0001_0003u32.to_le_bytes());
        pe[0x484..0x488].copy_from_slice(&0u32.to_le_bytes());
        // Build username embedded as a full path component inside source paths.
        pe[0x3a0..0x3bc].copy_from_slice(b"C:\\Users\\aswathvanan\\lib.rs\0");
        pe[0x3c0..0x3cb].copy_from_slice(b"role:\"user\"");
        write_utf16(&mut pe, 0x3d0, "C:\\Users\\aswathvanan\\");
        pe
    }

    #[test]
    fn pe_timestamp_and_build_username_scrub_are_neutralized() {
        let mut pe = synthetic_pe();
        let original = read_u32_le(&pe, 0x48).unwrap();
        assert!(randomize_pe_timestamp(&mut pe));
        let first = read_u32_le(&pe, 0x48).unwrap();
        assert_ne!(first, original);
        assert!(randomize_pe_timestamp(&mut pe));
        let second = read_u32_le(&pe, 0x48).unwrap();
        assert_ne!(second, first);

        // Timestamps must look like realistic recent builds (within the last 45 days, not future).
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as u32;
        for stamp in [first, second] {
            assert!(stamp > 0 && stamp <= now_secs);
            assert!(now_secs - stamp <= 45 * 86_400);
        }

        assert!(scrub_pe_username(&mut pe, "aswathvanan"));
        assert!(!pe[0x300..0x500].windows(11).any(|w| w == b"aswathvanan"));
        let name: Vec<u8> = "aswathvanan"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert!(
            !pe[0x300..0x500]
                .windows(name.len())
                .any(|w| w == name.as_slice())
        );
        assert_eq!(&pe[0x3c0..0x3cb], b"role:\"user\"");
        assert!(!scrub_pe_username(&mut pe, "aswathvanan"));
        assert!(!scrub_pe_username(&mut pe, ""));
        assert!(!scrub_pe_username(&mut pe, "ab"));
    }

    #[test]
    fn scrub_pe_username_replaces_only_full_path_components_and_never_user_text() {
        let mut pe = synthetic_pe();
        pe[0x3a0..0x3c0].fill(0);
        pe[0x3c0..0x3d0].fill(0);
        pe[0x3d0..0x400].fill(0);
        let ascii_in = b"C:/Users/user/a.rs\0";
        let bare_in = b"user:userText\0";
        pe[0x3a0..0x3a0 + ascii_in.len()].copy_from_slice(ascii_in);
        pe[0x3c0..0x3c0 + bare_in.len()].copy_from_slice(bare_in);
        write_utf16(&mut pe, 0x3d0, "C:\\Users\\user\\src");

        assert!(scrub_pe_username(&mut pe, "user"));
        let ascii_out = b"C:/Users/buil/a.rs\0";
        assert_eq!(ascii_out.len(), ascii_in.len());
        assert_eq!(&pe[0x3a0..0x3a0 + ascii_out.len()], ascii_out);
        assert_eq!(&pe[0x3c0..0x3c0 + bare_in.len()], bare_in);
        assert_eq!(read_utf16(&pe, 0x3d0, 17), "C:\\Users\\buil\\src");
        assert!(!scrub_pe_username(&mut pe, "user"));
    }

    #[test]
    fn dpapi_sealed_evasion_setting_bytes_decode_to_configured_bool() {
        let plain = br#"{"stealth":{"evasionMode":false}}"#;
        let sealed = crate::config::at_rest::seal(plain).expect("dpapi seal succeeds");
        assert!(crate::config::at_rest::is_sealed(&sealed));
        assert!(!evasion_enabled_in_bytes(&sealed));
        assert!(!evasion_enabled_in_bytes(plain));

        let sealed_true = crate::config::at_rest::seal(br#"{"stealth":{"evasionMode":true}}"#)
            .expect("dpapi seal succeeds");
        assert!(evasion_enabled_in_bytes(&sealed_true));
        assert!(evasion_enabled_in_bytes(b"not json"));
        assert!(evasion_enabled_in_bytes(&[0xff, 0xfe, 0xfd]));
    }

    #[test]
    fn launcher_copy_scrubs_once_and_preserves_already_scrubbed_bytes() {
        let mut bytes = synthetic_pe();
        assert!(scrub_launcher_bytes_if_needed(&mut bytes));
        let scrubbed_once = bytes.clone();
        assert!(!scrub_launcher_bytes_if_needed(&mut bytes));
        assert_eq!(bytes, scrubbed_once);
    }

    #[test]
    fn pe_version_scrub_rewrites_resource_version_fields() {
        let mut pe = synthetic_pe();
        assert!(scrub_pe_version(&mut pe, "1.3.0", "7.2.4"));
        assert_eq!(read_utf16(&pe, 0x440, 5), "7.2.4");
        assert_eq!(read_utf16(&pe, 0x450, 5), "7.2.4");
        assert_eq!(&pe[0x460..0x465], b"7.2.4");
        assert_eq!(&pe[0x470..0x474], &[0xBD, 0x04, 0xEF, 0xFE]);
        let file_ms = u32::from_le_bytes(pe[0x478..0x47c].try_into().unwrap());
        let file_ls = u32::from_le_bytes(pe[0x47c..0x480].try_into().unwrap());
        let product_ms = u32::from_le_bytes(pe[0x480..0x484].try_into().unwrap());
        let product_ls = u32::from_le_bytes(pe[0x484..0x488].try_into().unwrap());
        assert_eq!(file_ms, (7 << 16) | 2);
        assert_eq!(file_ls, 4 << 16);
        assert_eq!(product_ms, file_ms);
        assert_eq!(product_ls, file_ls);
        assert!(!scrub_pe_version(&mut pe, "1.3.0", "7.2.4"));
        assert!(!scrub_pe_version(&mut pe, "1.3.0", "7.2"));
        assert!(!scrub_pe_version(&mut vec![0u8; 0x500], "1.3.0", "7.2.4"));
    }

    #[test]
    fn random_version_like_keeps_the_shape_and_differs_from_the_product() {
        for _ in 0..32 {
            let candidate = random_version_like("1.3.0");
            assert_eq!(candidate.len(), 5);
            assert_ne!(candidate, "1.3.0");
            assert!(candidate.starts_with("1."), "major version stays unchanged");
            assert_eq!(candidate.as_bytes()[1], b'.');
            assert_eq!(candidate.as_bytes()[3], b'.');
            for (index, byte) in candidate.bytes().enumerate() {
                if index != 1 && index != 3 {
                    assert!(byte.is_ascii_digit());
                }
            }
        }
        for _ in 0..16 {
            let candidate = random_version_like("12.34.56");
            assert_eq!(candidate.len(), 8);
            assert!(candidate.starts_with("12."));
            assert_ne!(candidate, "12.34.56");
        }
        assert_eq!(random_version_like("dev"), "dev");
    }

    #[test]
    fn hardened_webview_arguments_append_once_keep_safe_values_and_block_debugging() {
        let expected = WEBVIEW2_HARDENING_ARGS.join(" ");
        assert_eq!(hardened_webview_arguments(None).to_string_lossy(), expected);
        assert_eq!(
            hardened_webview_arguments(Some("   ".into())).to_string_lossy(),
            expected
        );
        let existing = hardened_webview_arguments(Some("--no-sandbox".into()));
        assert_eq!(
            existing.to_string_lossy(),
            format!("--no-sandbox {expected}")
        );
        assert_eq!(hardened_webview_arguments(Some(existing.clone())), existing);
        let debug = hardened_webview_arguments(Some(
            "--remote-debugging-port=9333 --remote-debugging-pipe --remote-allow-origins=* --auto-open-devtools-for-tabs --lang=en-US".into(),
        ));
        let debug_text = debug.to_string_lossy();
        assert!(!debug_text.contains("remote-debugging"));
        assert!(!debug_text.contains("remote-allow-origins"));
        assert!(!debug_text.contains("devtools"));
        assert!(debug_text.starts_with("--lang=en-US "));
        assert_eq!(
            hardened_webview_arguments(Some(
                "--disable-renderer-accessibility --disable-breakpad --disable-crash-reporter"
                    .into(),
            ))
            .to_string_lossy(),
            expected
        );

        // Quoted values with embedded spaces survive intact, case-insensitive debug flags drop.
        let quoted = hardened_webview_arguments(Some(
            "\"--foo=bar baz\" --Remote-Debugging-Port=9222 \"--Remote-Debugging-Pipe\" --lang=fr"
                .into(),
        ));
        let quoted_text = quoted.to_string_lossy();
        assert!(quoted_text.contains("\"--foo=bar baz\""));
        assert!(
            !quoted_text
                .to_ascii_lowercase()
                .contains("remote-debugging")
        );
        assert!(quoted_text.contains("--lang=fr"));
        // Round-trip through hardened_webview_arguments again stays identical.
        assert_eq!(hardened_webview_arguments(Some(quoted.clone())), quoted);
        assert_eq!(
            hardened_webview_arguments(Some("\"--auto-open-devtools-for-tabs\"".into()))
                .to_string_lossy(),
            expected
        );
    }

    #[test]
    fn pe_scrub_rewrites_data_and_resource_brand_strings_but_not_code() {
        let mut pe = synthetic_pe();
        assert!(scrub_pe_identity(&mut pe));
        // Read-only data strings are scrubbed.
        assert_eq!(read_utf16(&pe, 0x300, 10), "UtilityApp");
        assert_eq!(read_utf16(&pe, 0x320, 6), "Vendor");
        assert_eq!(&pe[0x340..0x34a], b"utilityapp");
        assert_eq!(read_utf16(&pe, 0x360, 10), "utilityapp");
        assert_eq!(&pe[0x380..0x38a], b"UtilityApp");
        // Resource strings are scrubbed.
        assert_eq!(read_utf16(&pe, 0x400, 10), "UtilityApp");
        assert_eq!(read_utf16(&pe, 0x420, 6), "Vendor");
        // Executable code strings stay unchanged.
        assert_eq!(read_utf16(&pe, 0x200, 10), "Rustcluely");
        assert_eq!(&pe[0x220..0x22a], b"Rustcluely");
        assert!(!scrub_pe_identity(&mut pe), "a second pass changes nothing");

        let mut not_a_pe = vec![0u8; 0x500];
        write_utf16(&mut not_a_pe, 0x400, "Rustcluely");
        assert!(!scrub_pe_identity(&mut not_a_pe));
        assert!(!write_pe_checksum(&mut not_a_pe));
        assert_eq!(read_utf16(&not_a_pe, 0x400, 10), "Rustcluely");
    }

    fn contains_brand(bytes: &[u8]) -> bool {
        for brand in ["Rustcluely", "rustcluely", "0xPyAI"] {
            let ascii = brand.as_bytes();
            let utf16: Vec<u8> = brand
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes())
                .collect();
            if bytes.windows(ascii.len()).any(|window| window == ascii) {
                return true;
            }
            if bytes
                .windows(utf16.len())
                .any(|window| window == utf16.as_slice())
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn pe_checksum_is_recomputed_and_stable() {
        let mut pe = synthetic_pe();
        assert!(write_pe_checksum(&mut pe));
        let stored = u32::from_le_bytes(pe[0x98..0x9c].try_into().unwrap());
        assert_ne!(stored, 0);
        let mut again = pe.clone();
        assert!(write_pe_checksum(&mut again));
        assert_eq!(&pe[0x98..0x9c], &again[0x98..0x9c]);
        pe[0x200] ^= 0xff;
        assert!(write_pe_checksum(&mut pe));
        let changed = u32::from_le_bytes(pe[0x98..0x9c].try_into().unwrap());
        assert_ne!(stored, changed);
    }

    #[test]
    fn shadow_copy_scrubs_pe_identity_and_checksum() {
        let root = test_directory("pe-shadow");
        let source_dir = root.join("source");
        let shadow_dir = root.join("RuntimeHost");
        fs::create_dir_all(&source_dir).unwrap();
        let source = source_dir.join("rustcluely.exe");
        let source_bytes = synthetic_pe();
        assert!(contains_brand(&source_bytes[0x300..0x500]));
        fs::write(&source, &source_bytes).unwrap();

        let shadow = prepare_shadow_exe(&source, &shadow_dir).unwrap();
        let bytes = fs::read(&shadow).unwrap();
        assert_eq!(bytes.len(), source_bytes.len() + SHADOW_PADDING_LEN);
        assert!(
            !contains_brand(&bytes[0x300..0x500]),
            "data and resource sections must not keep a brand in ASCII or UTF-16"
        );
        // Code strings at 0x200 stay, so this only checks the scrubbed sections.
        assert!(
            bytes[0x200..0x240]
                .windows(10)
                .any(|window| window == b"Rustcluely")
        );
        let product_version: Vec<u8> = env!("CARGO_PKG_VERSION")
            .encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert!(
            !bytes[0x400..0x500]
                .windows(product_version.len())
                .any(|window| window == product_version.as_slice()),
            "resource section must not keep the product version"
        );
        let file_ms = u32::from_le_bytes(bytes[0x478..0x47c].try_into().unwrap());
        // FileVersionMS packs only major.minor; minor (and build) can randomly stay unchanged.
        assert_eq!(
            file_ms >> 16,
            1,
            "randomized FileVersionMS keeps major version"
        );
        let mut copy = bytes.clone();
        assert!(write_pe_checksum(&mut copy));
        assert_eq!(&bytes[0x98..0x9c], &copy[0x98..0x9c]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn neutral_titles_are_stable_and_contain_no_product_name() {
        for label in ["pill", "answer", "snipper", "settings", "onboarding"] {
            let neutral = neutral_window_title(label);
            let original = configured_window_title(label);
            assert!(original.contains("Rustcluely"));
            assert!(!neutral.to_ascii_lowercase().contains("rustcluely"));
            assert!(!neutral.is_empty());
            assert_eq!(
                neutral,
                neutral_window_title(label),
                "the chosen title must stay stable per launch"
            );
            assert_eq!(neutral_title_for_configured_title(original), neutral);
            assert!(neutral_title_pool(label).contains(&neutral));
        }
        for pool in [
            NOTES_TITLES.as_slice(),
            ANSWER_TITLES.as_slice(),
            CAPTURE_TITLES.as_slice(),
            SETTINGS_TITLES.as_slice(),
            ONBOARDING_TITLES.as_slice(),
            OTHER_TITLES.as_slice(),
        ] {
            for title in pool {
                let lower = title.to_ascii_lowercase();
                assert!(!title.is_empty());
                assert!(!lower.contains("rustcluely"));
                assert!(!lower.contains("0xpyai"));
            }
        }
        let profile = webview_profile_dir();
        assert!(profile.ends_with(SHADOW_PROFILE_DIR));
        assert!(
            !profile
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("rustcluely")
        );
    }

    #[test]
    fn stale_run_folders_and_legacy_root_files_are_removed_but_data_folders_stay() {
        let root = test_directory("run-cleanup");
        for dir in [
            "a1b2c3d4-e5f60718",
            "11112222-33334444",
            "run-deadbeef",
            "wv",
            "models",
            "logs",
            "other",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("run-deadbeef").join("x.exe"), b"old").unwrap();
        fs::write(root.join("11112222-33334444").join("x.exe"), b"old").unwrap();
        fs::write(root.join("wv").join("keep.bin"), b"profile").unwrap();
        fs::write(root.join("models").join("keep.bin"), b"models").unwrap();
        fs::write(root.join("HostRuntime-00112233.exe"), b"legacy").unwrap();
        fs::write(root.join("state.json"), b"{}").unwrap();
        fs::write(root.join(".HostRuntime-00112233.exe.tmp"), b"tmp").unwrap();
        fs::write(root.join("launch.lock"), b"pid").unwrap();

        cleanup_stale_run_dirs(&root, Some("a1b2c3d4-e5f60718"));
        assert!(
            root.join("a1b2c3d4-e5f60718").is_dir(),
            "active run folder stays"
        );
        assert!(!root.join("11112222-33334444").exists());
        assert!(
            !root.join("run-deadbeef").exists(),
            "legacy run folder is removed"
        );
        assert!(
            !root.join("wv").exists(),
            "old persistent profile is removed"
        );
        assert!(root.join("models").join("keep.bin").is_file());
        assert!(root.join("logs").is_dir());
        assert!(root.join("other").is_dir());
        assert!(!root.join("HostRuntime-00112233.exe").exists());
        assert!(!root.join("state.json").exists());
        assert!(!root.join(".HostRuntime-00112233.exe.tmp").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn relocation_accepts_shadow_copies_inside_a_run_subfolder() {
        let root = test_directory("relocate-run");
        fs::create_dir_all(root.join("a1b2c3d4-e5f60718")).unwrap();
        let shadow = root
            .join("a1b2c3d4-e5f60718")
            .join("HostRuntime-a1b2c3d4.exe");
        fs::write(&shadow, b"shadow").unwrap();
        assert!(path_is_within_dir(&shadow, &root));
        assert!(!should_relocate(&shadow, &root, true));
        let outside = root.parent().unwrap().join("outside.exe");
        assert!(!path_is_within_dir(&outside, &root));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn relocation_uses_pure_lexical_run_dir_check_without_disk() {
        let shadow_dir = Path::new(r"C:\fake-local\RuntimeHost");
        assert!(should_relocate(
            Path::new(r"C:\fake-local\RuntimeHost\app\HostLauncher.exe"),
            shadow_dir,
            true
        ));
        assert!(should_relocate(
            Path::new(r"C:\fake-local\RuntimeHost\HostRuntime-12345678.exe"),
            shadow_dir,
            true
        ));
        assert!(!should_relocate(
            Path::new(r"C:\fake-local\RuntimeHost\deadbeef-cafebabe\HostRuntime-12345678.exe"),
            shadow_dir,
            true
        ));
        assert!(!should_relocate(
            Path::new(r"\\?\C:\fake-local\RuntimeHost\deadbeef-cafebabe\HostRuntime-12345678.exe"),
            shadow_dir,
            true
        ));
        assert!(!should_relocate(
            Path::new("C:/fake-local/runtimehost/deadbeef-cafebabe/./HostRuntime-12345678.exe"),
            shadow_dir,
            true
        ));
        assert!(should_relocate(
            Path::new(
                r"C:\fake-local\RuntimeHost\other\deadbeef-cafebabe\HostRuntime-12345678.exe"
            ),
            shadow_dir,
            true
        ));
        assert!(should_relocate(
            Path::new(r"C:\fake-local\RuntimeHost\run-deadbeef\HostRuntime-12345678.exe"),
            shadow_dir,
            true
        ));
        assert!(!should_relocate(
            Path::new(r"C:\fake-local\RuntimeHost\app\HostLauncher.exe"),
            shadow_dir,
            false
        ));
    }

    #[test]
    fn replace_file_via_swap_swaps_and_rolls_back_on_failure() {
        let dir = test_directory("swap");
        let target = dir.join("HostLauncher.exe");
        let staged = dir.join(format!(".staged.{}.tmp", std::process::id()));
        fs::write(&target, b"previous-launcher").unwrap();
        fs::write(&staged, b"new-launcher!").unwrap();

        replace_file_via_swap(&staged, &target).expect("swap succeeds");
        assert_eq!(fs::read(&target).unwrap(), b"new-launcher!");
        assert!(!staged.exists(), "staged temp moved into place");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".old"))
            .collect();
        assert!(leftovers.is_empty(), "backup removed after successful swap");

        // Failure path: staged file does not exist, previous target is restored intact.
        let missing_staged = dir.join("does-not-exist-staged.exe");
        assert!(replace_file_via_swap(&missing_staged, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"new-launcher!");

        // Fresh target that does not exist yet.
        let fresh = dir.join("fresh-launcher.exe");
        let staged_fresh = dir.join("fresh-staged.exe");
        fs::write(&staged_fresh, b"brand-new").unwrap();
        replace_file_via_swap(&staged_fresh, &fresh).expect("fresh swap");
        assert_eq!(fs::read(&fresh).unwrap(), b"brand-new");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn launcher_currency_checks_length_mtime_and_coff_timestamp() {
        let dir = test_directory("launcher-currency");
        let source = dir.join("source.exe");
        let target = dir.join("HostLauncher.exe");
        let source_bytes = synthetic_pe();
        let mut source_with_stamp = source_bytes.clone();
        source_with_stamp[0x48..0x4c].copy_from_slice(&1_750_000_000u32.to_le_bytes());
        fs::write(&source, &source_with_stamp).unwrap();

        // Build target from source the way ensure_neutral_launcher does (len + COFF stamp kept).
        let mut target_bytes = source_with_stamp.clone();
        assert!(scrub_launcher_bytes_if_needed(&mut target_bytes));
        fs::write(&target, &target_bytes).unwrap();
        assert!(launcher_is_current(&source, &target));

        // Change ONLY COFF timestamp while keeping identical length and a fresh mtime.
        target_bytes[0x48..0x4c].copy_from_slice(&1_760_000_000u32.to_le_bytes());
        fs::write(&target, &target_bytes).unwrap();
        assert!(!launcher_is_current(&source, &target));

        // write_scrubbed_launcher_copy keeps COFF timestamp un-randomized.
        write_scrubbed_launcher_copy(&source, &target).expect("write launcher copy");
        assert_eq!(pe_coff_timestamp(&source), pe_coff_timestamp(&target));
        assert_eq!(pe_coff_timestamp(&target), Some(1_750_000_000u32));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn toolkit_titles_are_detected_case_insensitively() {
        assert!(title_mentions_toolkit("TAURI_DRAG_RESIZE_WINDOW"));
        assert!(title_mentions_toolkit("tauri helper"));
        assert!(!title_mentions_toolkit("Notes"));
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
