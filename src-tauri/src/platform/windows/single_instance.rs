//! Single-instance lock built from neutral named kernel objects.
//!
//! The stock Tauri plugin creates a hidden window whose class and title contain
//! the application identifier. This version keeps the same behavior without a
//! helper window: the first instance owns a named mutex and event, and a second
//! launch signals the event so the first instance can restore its HUD.

use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use std::thread;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, SetLastError,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::core::PCWSTR;

/// Neutral namespace used for the single-instance object names. It must not
/// contain a product name because the shadow copy scrub rewrites data strings.
const INSTANCE_NAMESPACE: &str = "WinHostRuntime:single-instance";
const INSTANCE_PREFIX: &str = "Local\\WinHostRuntime-";
const EVENT_SUFFIX: &str = "-evt";
const SIGNAL_RETRY_COUNT: u32 = 40;
const SIGNAL_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(25);
const LISTENER_POLL_MS: u32 = 500;

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn object_names() -> &'static (String, String) {
    static NAMES: OnceLock<(String, String)> = OnceLock::new();
    NAMES.get_or_init(|| {
        let digest = Sha256::digest(INSTANCE_NAMESPACE.as_bytes());
        let mut tag = String::with_capacity(16);
        for byte in &digest[..8] {
            use std::fmt::Write as _;
            let _ = write!(tag, "{byte:02x}");
        }
        (
            format!("{INSTANCE_PREFIX}{tag}"),
            format!("{INSTANCE_PREFIX}{tag}{EVENT_SUFFIX}"),
        )
    })
}

/// Owns the first-instance mutex and event for the lifetime of the process.
pub struct InstanceGuard {
    mutex: HANDLE,
    event: HANDLE,
}

// SAFETY: kernel handles can be waited on and closed from any thread.
unsafe impl Send for InstanceGuard {}
// SAFETY: Tauri state only needs shared access; handles stay open for the process lifetime.
unsafe impl Sync for InstanceGuard {}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the mutex handle is owned by this guard and is not closed elsewhere.
        unsafe {
            let _ = CloseHandle(self.mutex);
        }
        // `self.event` is intentionally NOT closed here: the detached listener thread holds a
        // copy of this handle value, and closing it while the thread might wake could close a
        // recycled handle or leave the thread waiting on a closed handle. Windows reclaims all
        // process handles on process exit anyway.
    }
}

impl InstanceGuard {
    /// Handle used by a background thread that waits for later launches.
    pub fn listener(&self) -> InstanceListener {
        InstanceListener { event: self.event }
    }
}

/// Waits for another launch to signal the first instance.
pub struct InstanceListener {
    event: HANDLE,
}

// SAFETY: the event handle can be waited on from another thread while owned by the guard.
unsafe impl Send for InstanceListener {}

impl InstanceListener {
    /// Waits in bounded slices so the thread never blocks in an `INFINITE` wait.
    fn wait_once(&self) -> bool {
        loop {
            // SAFETY: `self.event` remains open for the entire process lifetime.
            let status = unsafe { WaitForSingleObject(self.event, LISTENER_POLL_MS) };
            if status == WAIT_OBJECT_0 {
                return true;
            }
            if status != WAIT_TIMEOUT {
                return false;
            }
        }
    }

    /// Starts a listener thread that calls `on_reactivate` for every later launch.
    pub fn listen<F>(self, mut on_reactivate: F)
    where
        F: FnMut() + Send + 'static,
    {
        let _ = thread::Builder::new()
            .name("host-instance".to_string())
            .spawn(move || {
                let listener = self;
                loop {
                    if !listener.wait_once() {
                        break;
                    }
                    on_reactivate();
                }
            });
    }
}

/// Returns `Some` for the first instance. When another instance exists, signals
/// it to restore its HUD and returns `None`.
///
/// The named event is created before the mutex, so any process that observes an
/// existing mutex is guaranteed to find the named event already created.
pub fn acquire_primary() -> Option<InstanceGuard> {
    let (mutex_name, event_name) = object_names();
    let mutex_wide = wide_null(mutex_name);
    let event_wide = wide_null(event_name);
    // SAFETY: name buffers are NUL-terminated and valid for the duration of each call.
    let event = unsafe { CreateEventW(None, false, false, PCWSTR(event_wide.as_ptr())) }.ok()?;
    // SAFETY: no pointers; resets last error so mutex creation result is unambiguous.
    unsafe { SetLastError(ERROR_SUCCESS) };
    // SAFETY: name buffer is NUL-terminated and valid for the duration of the call.
    let mutex = match unsafe { CreateMutexW(None, false, PCWSTR(mutex_wide.as_ptr())) } {
        Ok(handle) => handle,
        Err(_) => {
            // SAFETY: `event` is a valid handle owned by this function on the failure path.
            unsafe {
                let _ = CloseHandle(event);
            }
            return None;
        }
    };
    // SAFETY: reads thread-local last error set by CreateMutexW.
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        // SAFETY: both handles are valid and owned locally; the primary holds its own handles.
        unsafe {
            let _ = CloseHandle(mutex);
            let _ = CloseHandle(event);
        }
        signal_existing_instance(&event_wide);
        return None;
    }
    Some(InstanceGuard { mutex, event })
}

fn signal_existing_instance(event_name: &[u16]) {
    for _ in 0..SIGNAL_RETRY_COUNT {
        // SAFETY: `event_name` is a NUL-terminated UTF-16 buffer valid for this call.
        match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(event_name.as_ptr())) } {
            Ok(event) => {
                // SAFETY: `event` is a valid handle opened with EVENT_MODIFY_STATE.
                unsafe {
                    let _ = SetEvent(event);
                    let _ = CloseHandle(event);
                }
                return;
            }
            Err(_) => thread::sleep(SIGNAL_RETRY_DELAY),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_names_are_neutral_stable_and_distinct() {
        let (mutex, event) = object_names();
        let (again_mutex, again_event) = object_names();
        assert_eq!(mutex, again_mutex);
        assert_eq!(event, again_event);
        assert_ne!(mutex, event);
        for name in [mutex, event] {
            assert!(name.starts_with(INSTANCE_PREFIX));
            let lower = name.to_ascii_lowercase();
            assert!(!lower.contains("rustcluely"));
            assert!(!lower.contains("0xpyai"));
            assert!(!lower.contains("cluely"));
            assert!(!name.contains("-sic"));
            assert!(!name.contains("-siw"));
        }
    }
}
