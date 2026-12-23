use crate::platform::traits::{StealthConfig, StealthOverlay, StealthStatus};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::Duration;
use tauri::WebviewWindow;

use super::evasion;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_DISALLOW_PEEK, DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowDisplayAffinity,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HTCLIENT, HWND_TOPMOST, IDC_ARROW,
    IsWindow, IsWindowVisible, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, SM_SWAPBUTTON, SW_HIDE,
    SW_SHOW, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE, WINDOW_DISPLAY_AFFINITY,
    WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_GETOBJECT, WM_MOUSEACTIVATE, WM_NCDESTROY,
    WM_SETCURSOR, WM_SETTINGCHANGE, WM_SHOWWINDOW, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const SUBCLASS_ID: usize = 0x0C10_E11A;
const DRAG_POLL_INTERVAL_MS: u64 = 12;
const MAX_DRAG_TICKS: u32 = 5_000;
const AFFINITY_REASSERT_INTERVAL_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AffinityMode {
    Off,
    Exclude,
    Monitor,
}

impl AffinityMode {
    fn from_raw(value: u32) -> Self {
        match value {
            value if value == WDA_EXCLUDEFROMCAPTURE.0 => Self::Exclude,
            value if value == WDA_MONITOR.0 => Self::Monitor,
            _ => Self::Off,
        }
    }

    fn is_protected(self) -> bool {
        matches!(self, Self::Exclude | Self::Monitor)
    }

    fn api_value(self) -> WINDOW_DISPLAY_AFFINITY {
        match self {
            Self::Off => WDA_NONE,
            Self::Exclude => WDA_EXCLUDEFROMCAPTURE,
            Self::Monitor => WDA_MONITOR,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AffinityTarget {
    protect: bool,
}

#[derive(Clone)]
struct WindowTarget {
    affinity: AffinityTarget,
    config: StealthConfig,
    allow_focus: bool,
}

/// Capture exclusion hides the window itself in recordings and leaves the desktop
/// behind it intact. `WDA_MONITOR` stays as the fallback for older drivers because
/// it can appear as a black box in captures.
fn capture_affinity_plan(protect: bool) -> &'static [AffinityMode] {
    if protect {
        &[AffinityMode::Exclude, AffinityMode::Monitor]
    } else {
        &[AffinityMode::Off]
    }
}

static NON_ACTIVATING_LOCK: AtomicBool = AtomicBool::new(true);
static CURSOR_LOCK: AtomicBool = AtomicBool::new(true);
static FOCUS_UNLOCKED: AtomicBool = AtomicBool::new(false);
static EVASION_ENABLED: AtomicBool = AtomicBool::new(false);

/// True while Stealth Evasion wants accessibility providers blocked.
pub(crate) fn evasion_is_enabled() -> bool {
    EVASION_ENABLED.load(Ordering::Acquire)
}
static AFFINITY_WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);
static DRAG_GENERATION: AtomicU64 = AtomicU64::new(0);
static SUBCLASSED_HWNDS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
static NON_ACTIVATING_HWNDS: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
/// Desired stealth state per top-level HWND. Disabled capture protection stays
/// as an explicit target so pending re-assertion is cancelled too.
static WINDOW_TARGETS: OnceLock<Mutex<HashMap<usize, WindowTarget>>> = OnceLock::new();

fn subclass_registry() -> &'static Mutex<HashSet<usize>> {
    SUBCLASSED_HWNDS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn non_activating_windows() -> &'static Mutex<HashSet<usize>> {
    NON_ACTIVATING_HWNDS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn window_targets() -> &'static Mutex<HashMap<usize, WindowTarget>> {
    WINDOW_TARGETS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_hwnd_block_activation(hwnd: HWND, block: bool) {
    if let Ok(mut set) = non_activating_windows().lock() {
        let key = hwnd.0 as usize;
        if block {
            set.insert(key);
        } else {
            set.remove(&key);
        }
    }
}

fn hwnd_in_non_activating_set(hwnd: HWND) -> bool {
    non_activating_windows()
        .lock()
        .map(|set| set.contains(&(hwnd.0 as usize)))
        .unwrap_or(false)
}

fn hwnd_blocks_activation(hwnd: HWND) -> bool {
    NON_ACTIVATING_LOCK.load(Ordering::Acquire)
        && (hwnd_has_noactivate(hwnd) || hwnd_in_non_activating_set(hwnd))
}

fn current_display_affinity(hwnd: HWND) -> AffinityMode {
    let mut raw = WDA_NONE.0;
    if unsafe { GetWindowDisplayAffinity(hwnd, &mut raw) }.is_ok() {
        AffinityMode::from_raw(raw)
    } else {
        AffinityMode::Off
    }
}

/// Applies and verifies capture protection. Capture-exclusion mode is preferred
/// and older drivers fall back to the monitor-only affinity mode.
fn ensure_hwnd_affinity(hwnd: HWND, target: AffinityTarget) -> AffinityMode {
    let current = current_display_affinity(hwnd);
    if !target.protect {
        if current != AffinityMode::Off {
            unsafe {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
            }
        }
        return current_display_affinity(hwnd);
    }
    let plan = capture_affinity_plan(target.protect);
    if current == plan[0] && current.is_protected() == target.protect {
        return current;
    }
    for mode in plan {
        if *mode == current && current.is_protected() {
            return current;
        }
        if unsafe { SetWindowDisplayAffinity(hwnd, mode.api_value()) }.is_err() {
            continue;
        }
        let actual = current_display_affinity(hwnd);
        if actual.is_protected() {
            return actual;
        }
    }
    current_display_affinity(hwnd)
}

fn apply_ex_style_now(hwnd: HWND, config: &StealthConfig, allow_focus: bool) {
    let current_ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let next_ex = compute_ex_style_bits(current_ex, config, allow_focus);
    if next_ex == current_ex {
        return;
    }
    unsafe {
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
        if (next_ex & (WS_EX_LAYERED.0 as isize)) != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

fn register_window_target(hwnd: HWND, config: &StealthConfig, allow_focus: bool) -> AffinityTarget {
    let affinity = AffinityTarget {
        protect: config.exclude_from_capture,
    };
    if let Ok(mut targets) = window_targets().lock() {
        targets.insert(
            hwnd.0 as usize,
            WindowTarget {
                affinity,
                config: config.clone(),
                allow_focus,
            },
        );
    }
    ensure_affinity_watchdog();
    affinity
}

fn update_window_allow_focus(hwnd: HWND, allow_focus: bool) {
    if let Ok(mut targets) = window_targets().lock()
        && let Some(target) = targets.get_mut(&(hwnd.0 as usize))
    {
        target.allow_focus = allow_focus;
    }
}

fn eject_window_target(hwnd: HWND) {
    if let Ok(mut targets) = window_targets().lock() {
        targets.remove(&(hwnd.0 as usize));
    }
    if let Ok(mut set) = non_activating_windows().lock() {
        set.remove(&(hwnd.0 as usize));
    }
}

fn reassert_affinity_for(hwnd: HWND) -> Option<AffinityMode> {
    let target = window_targets().lock().ok().and_then(|targets| {
        targets
            .get(&(hwnd.0 as usize))
            .map(|target| target.affinity)
    })?;
    Some(ensure_hwnd_affinity(hwnd, target))
}

fn reassert_window_target(hwnd: HWND) -> Option<AffinityMode> {
    let target = window_targets()
        .lock()
        .ok()
        .and_then(|targets| targets.get(&(hwnd.0 as usize)).cloned())?;
    let mode = ensure_hwnd_affinity(hwnd, target.affinity);
    apply_ex_style_now(hwnd, &target.config, target.allow_focus);
    Some(mode)
}

fn reassert_all_window_targets() {
    let targets: Vec<(usize, WindowTarget)> = match window_targets().lock() {
        Ok(targets) => targets
            .iter()
            .map(|(&raw, target)| (raw, target.clone()))
            .collect(),
        Err(_) => return,
    };
    let mut stale = Vec::new();
    for (raw, target) in targets {
        let hwnd = HWND(raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            stale.push(raw);
            continue;
        }
        let _ = ensure_hwnd_affinity(hwnd, target.affinity);
        apply_ex_style_now(hwnd, &target.config, target.allow_focus);
    }
    if !stale.is_empty()
        && let Ok(mut targets) = window_targets().lock()
    {
        for raw in stale {
            targets.remove(&raw);
        }
    }
}

fn ensure_affinity_watchdog() {
    if AFFINITY_WATCHDOG_STARTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("winhost-watchdog".to_string())
        .spawn(|| {
            loop {
                std::thread::sleep(Duration::from_millis(AFFINITY_REASSERT_INTERVAL_MS));
                reassert_all_window_targets();
                if EVASION_ENABLED.load(Ordering::Acquire) {
                    evasion::harden_process_windows();
                }
            }
        });
    if spawned.is_err() {
        AFFINITY_WATCHDOG_STARTED.store(false, Ordering::Release);
    }
}

fn hide_from_peek_and_thumbnails(hwnd: HWND) {
    let enabled: u32 = 1;
    let ptr = (&enabled as *const u32).cast::<c_void>();
    let size = std::mem::size_of::<u32>() as u32;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_DISALLOW_PEEK, ptr, size);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_EXCLUDED_FROM_PEEK, ptr, size);
    }
}

pub fn set_runtime_focus_unlock(unlocked: bool) {
    FOCUS_UNLOCKED.store(unlocked, Ordering::Release);
}

fn hwnd_has_noactivate(hwnd: HWND) -> bool {
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    (ex & (WS_EX_NOACTIVATE.0 as isize)) != 0
}

/// Computes updated top-left physical window origin from initial rects and current cursor delta.
pub fn compute_drag_origin(
    window_origin: (i32, i32),
    start_cursor: (i32, i32),
    current_cursor: (i32, i32),
) -> (i32, i32) {
    let dx = current_cursor.0.saturating_sub(start_cursor.0);
    let dy = current_cursor.1.saturating_sub(start_cursor.1);
    (
        window_origin.0.saturating_add(dx),
        window_origin.1.saturating_add(dy),
    )
}

fn primary_mouse_vkey(buttons_swapped: bool) -> i32 {
    if buttons_swapped {
        VK_RBUTTON.0 as i32
    } else {
        VK_LBUTTON.0 as i32
    }
}

fn is_primary_button_down(vkey: i32) -> bool {
    (unsafe { GetAsyncKeyState(vkey) } as u16 & 0x8000) != 0
}

pub fn any_mouse_button_down() -> bool {
    is_primary_button_down(VK_LBUTTON.0 as i32) || is_primary_button_down(VK_RBUTTON.0 as i32)
}

pub fn foreground_hwnd_raw() -> usize {
    unsafe { GetForegroundWindow().0 as usize }
}

pub fn is_window_visible_raw(hwnd_raw: usize) -> bool {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn cursor_inside_window_raw(hwnd_raw: usize) -> bool {
    let hwnd = HWND(hwnd_raw as *mut _);
    let mut rect = RECT::default();
    let mut pt = POINT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || unsafe { GetCursorPos(&mut pt) }.is_err()
    {
        return false;
    }
    pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
}

pub fn cursor_monitor_origin_raw() -> Option<(i32, i32)> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return None;
    }
    let hmon: HMONITOR = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
        Some((info.rcMonitor.left, info.rcMonitor.top))
    } else {
        None
    }
}

pub fn cursor_position_raw() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Executes a Win32 window mutation on the owning GUI thread without self-deadlock.
pub fn run_on_owning_thread<F, T>(window: &WebviewWindow, op: F) -> Result<T, String>
where
    F: FnOnce(&WebviewWindow) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let hwnd = to_win32_hwnd(window)?;
    let owner_tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let current_tid = unsafe { GetCurrentThreadId() };
    if owner_tid == 0 || owner_tid == current_tid {
        return op(window);
    }

    let label = window.label().to_string();
    let win_clone = window.clone();
    let aborted = std::sync::Arc::new(AtomicBool::new(false));
    let aborted_clone = aborted.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    window
        .run_on_main_thread(move || {
            if !aborted_clone.load(Ordering::Acquire) {
                let _ = tx.send(op(&win_clone));
            }
        })
        .map_err(|e| {
            aborted.store(true, Ordering::Release);
            format!("failed dispatching UI operation for `{label}` to main thread: {e}")
        })?;

    match rx.recv_timeout(Duration::from_millis(800)) {
        Ok(result) => result,
        Err(err) => {
            aborted.store(true, Ordering::Release);
            Err(format!(
                "main thread window operation for `{label}` failed or timed out after 800ms: {err}"
            ))
        }
    }
}

fn step_window_drag(
    hwnd_raw: usize,
    window_origin: (i32, i32),
    start_cursor: (i32, i32),
    last_origin: (i32, i32),
) -> Option<(i32, i32)> {
    let hwnd = HWND(hwnd_raw as *mut _);
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return None;
    }
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return Some(last_origin);
    }
    let next = compute_drag_origin(window_origin, start_cursor, (cursor.x, cursor.y));
    if next == last_origin {
        return Some(last_origin);
    }
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            None,
            next.0,
            next.1,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )
    };
    moved.is_ok().then_some(next)
}

async fn track_window_drag_loop(
    hwnd_raw: usize,
    generation: u64,
    vkey: i32,
    window_origin: (i32, i32),
    start_cursor: (i32, i32),
) {
    let mut last_origin = window_origin;
    for _ in 0..MAX_DRAG_TICKS {
        if DRAG_GENERATION.load(Ordering::Acquire) != generation || !is_primary_button_down(vkey) {
            break;
        }
        let Some(next) = step_window_drag(hwnd_raw, window_origin, start_cursor, last_origin)
        else {
            break;
        };
        last_origin = next;
        tokio::time::sleep(Duration::from_millis(DRAG_POLL_INTERVAL_MS)).await;
    }
}

/// Starts smooth cursor-tracked window drag without stealing foreground activation or modal-blocking the UI loop.
pub fn begin_window_drag_windows(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = to_win32_hwnd(window)?;
    let mut start_cursor = POINT::default();
    unsafe { GetCursorPos(&mut start_cursor) }.map_err(|e| format!("GetCursorPos failed: {e}"))?;
    let mut start_rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut start_rect) }
        .map_err(|e| format!("GetWindowRect failed: {e}"))?;

    let vkey = primary_mouse_vkey(unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0);
    if !is_primary_button_down(vkey) {
        return Ok(());
    }

    let generation = DRAG_GENERATION
        .fetch_add(1, Ordering::SeqCst)
        .saturating_add(1);
    let hwnd_raw = hwnd.0 as usize;
    let window_origin = (start_rect.left, start_rect.top);
    let start_pt = (start_cursor.x, start_cursor.y);

    tauri::async_runtime::spawn(async move {
        track_window_drag_loop(hwnd_raw, generation, vkey, window_origin, start_pt).await;
    });
    Ok(())
}

/// Pure bitflag transformation tested across glass, opaque, click-through, and focus modes.
pub fn compute_ex_style_bits(
    current_ex_style: isize,
    config: &StealthConfig,
    focus_unlocked: bool,
) -> isize {
    let mut style = current_ex_style;

    // Never appear in Alt+Tab or taskbar switchers.
    style |= WS_EX_TOOLWINDOW.0 as isize;
    style &= !(WS_EX_APPWINDOW.0 as isize);

    if config.non_activating && !focus_unlocked && !config.evasion_mode {
        style |= WS_EX_NOACTIVATE.0 as isize;
    } else {
        style &= !(WS_EX_NOACTIVATE.0 as isize);
    }

    if config.click_through {
        // WS_EX_TRANSPARENT hit-testing requires WS_EX_LAYERED on Windows top-level overlays.
        style |= (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
    } else {
        // Never leave un-attributed WS_EX_LAYERED on DWM-transparent WebView2 windows.
        style &= !((WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize);
    }

    style
}

unsafe extern "system" fn overlay_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            if hwnd_blocks_activation(hwnd) {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_GETOBJECT => {
            if EVASION_ENABLED.load(Ordering::Acquire) {
                return LRESULT(0);
            }
        }
        WM_SETCURSOR => {
            if CURSOR_LOCK.load(Ordering::Acquire) && hwnd_blocks_activation(hwnd) {
                let hit_test = (lparam.0 & 0xFFFF) as u32;
                if hit_test == HTCLIENT
                    && let Ok(arrow) = unsafe { LoadCursorW(None, IDC_ARROW) }
                {
                    unsafe {
                        let _ = SetCursor(Some(arrow));
                    }
                    return LRESULT(1);
                }
            }
        }
        WM_DWMCOMPOSITIONCHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_SHOWWINDOW => {
            // A DWM restart, monitor change, driver reset or external show can
            // drop display affinity while the overlay stays visible.
            let _ = reassert_affinity_for(hwnd);
        }
        WM_NCDESTROY => {
            eject_window_target(hwnd);
            if let Ok(mut set) = subclass_registry().lock() {
                set.remove(&(hwnd.0 as usize));
            }
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(overlay_subclass_proc), SUBCLASS_ID);
            }
        }
        _ => {}
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn to_win32_hwnd(window: &WebviewWindow) -> Result<HWND, String> {
    let raw = window
        .hwnd()
        .map_err(|e| format!("failed resolving HWND: {e}"))?;
    Ok(HWND(raw.0))
}

fn ensure_subclass_installed(hwnd: HWND) {
    evasion::harden_accessibility_tree(hwnd);
    let key = hwnd.0 as usize;
    let Ok(mut set) = subclass_registry().lock() else {
        return;
    };
    if set.contains(&key) {
        return;
    }
    let ok = unsafe { SetWindowSubclass(hwnd, Some(overlay_subclass_proc), SUBCLASS_ID, 0) };
    if ok.as_bool() {
        set.insert(key);
    }
}

pub fn show_window_no_activate(window: &WebviewWindow, topmost: bool) -> Result<(), String> {
    run_on_owning_thread(window, move |win| {
        let hwnd = to_win32_hwnd(win)?;
        ensure_subclass_installed(hwnd);
        let _ = reassert_window_target(hwnd);
        evasion::apply_evasion_window_title(
            hwnd,
            win.label(),
            EVASION_ENABLED.load(Ordering::Acquire),
        );
        hide_from_peek_and_thumbnails(hwnd);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let z_insert = if topmost { Some(HWND_TOPMOST) } else { None };
            let flags = if topmost {
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER
            } else {
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
            };
            SetWindowPos(hwnd, z_insert, 0, 0, 0, 0, flags)
                .map_err(|e| format!("SetWindowPos show failed: {e}"))?;
        }
        Ok(())
    })
}

pub fn hide_window_instant(window: &WebviewWindow) -> Result<(), String> {
    run_on_owning_thread(window, |win| {
        let hwnd = to_win32_hwnd(win)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        let _ = win.hide();
        // Tao may restore its own extended styles on hide; keep evasion bits clean.
        let _ = reassert_window_target(hwnd);
        Ok(())
    })
}

pub fn show_window_focused_synced(
    window: &WebviewWindow,
    config: &StealthConfig,
) -> Result<(), String> {
    let cfg = config.clone();
    run_on_owning_thread(window, move |win| {
        let _ = win.set_focusable(true);
        let hwnd = to_win32_hwnd(win)?;
        ensure_subclass_installed(hwnd);
        let mut local_cfg = cfg.clone();
        local_cfg.click_through = false;
        EVASION_ENABLED.store(local_cfg.evasion_mode, Ordering::Release);
        set_hwnd_block_activation(hwnd, false);
        // Apply display affinity, peek exclusion and style bits *before* showing so no initial frame leaks.
        let target = register_window_target(hwnd, &local_cfg, true);
        let _ = ensure_hwnd_affinity(hwnd, target);
        hide_from_peek_and_thumbnails(hwnd);
        evasion::apply_evasion_window_title(hwnd, win.label(), local_cfg.evasion_mode);
        let _ = win.show();
        // Tao reapplies its own extended window styles on show; restore stealth bits after it.
        apply_ex_style_now(hwnd, &local_cfg, true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = win.set_focus();
        Ok(())
    })
}

pub fn focus_window_synced(window: &WebviewWindow) -> Result<(), String> {
    run_on_owning_thread(window, |win| {
        let _ = win.set_focus();
        let hwnd = to_win32_hwnd(win)?;
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(())
    })
}

pub fn set_window_focusable_style(window: &WebviewWindow, focusable: bool) -> Result<(), String> {
    run_on_owning_thread(window, move |win| {
        let hwnd = to_win32_hwnd(win)?;
        update_window_allow_focus(hwnd, focusable);
        set_hwnd_block_activation(
            hwnd,
            !focusable && NON_ACTIVATING_LOCK.load(Ordering::Acquire),
        );
        let current_ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let evasion_enabled = EVASION_ENABLED.load(Ordering::Acquire);
        let next_ex = if focusable || evasion_enabled {
            current_ex & !(WS_EX_NOACTIVATE.0 as isize)
        } else {
            current_ex | (WS_EX_NOACTIVATE.0 as isize)
        };
        if next_ex != current_ex {
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
        Ok(())
    })
}

pub fn set_window_rect_no_activate(
    window: &WebviewWindow,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    run_on_owning_thread(window, move |win| {
        let hwnd = to_win32_hwnd(win)?;
        let _ = reassert_affinity_for(hwnd);
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
            .map_err(|e| format!("SetWindowPos move/resize failed: {e}"))?;
        }
        Ok(())
    })
}

/// Real Win32 stealth enforcement: capture exclusion, non-activating clicks, cursor lock, opaque toggle.
#[derive(Default)]
pub struct WindowsStealth;

impl WindowsStealth {
    pub fn apply_with_focus_state(
        &self,
        window: &WebviewWindow,
        config: &StealthConfig,
        allow_focus: bool,
    ) -> Result<StealthStatus, String> {
        let cfg = config.clone();
        run_on_owning_thread(window, move |win| {
            let hwnd = to_win32_hwnd(win)?;

            EVASION_ENABLED.store(cfg.evasion_mode, Ordering::Release);
            NON_ACTIVATING_LOCK.store(cfg.non_activating, Ordering::Release);
            CURSOR_LOCK.store(cfg.lock_cursor, Ordering::Release);
            ensure_subclass_installed(hwnd);
            set_hwnd_block_activation(hwnd, cfg.non_activating && !allow_focus);
            let target = register_window_target(hwnd, &cfg, allow_focus);
            let affinity_mode = ensure_hwnd_affinity(hwnd, target);
            hide_from_peek_and_thumbnails(hwnd);
            apply_ex_style_now(hwnd, &cfg, allow_focus);
            evasion::apply_evasion_window_title(hwnd, win.label(), cfg.evasion_mode);
            if cfg.evasion_mode {
                evasion::harden_process_windows();
            }

            let capture_excluded = cfg.exclude_from_capture && affinity_mode.is_protected();
            let compatibility = affinity_mode == AffinityMode::Monitor;
            let summary = if capture_excluded {
                let mode = if compatibility {
                    "compatibility mode"
                } else {
                    "capture filter"
                };
                if cfg.opaque_mode {
                    format!("Hidden from screen share ({mode}) · Solid view")
                } else {
                    format!("Hidden from screen share ({mode}) · Glass view")
                }
            } else if !cfg.exclude_from_capture {
                "Visible in screen share (hiding disabled)".to_string()
            } else {
                "Screen-share hiding unsupported on this display driver".to_string()
            };

            Ok(StealthStatus {
                capture_excluded,
                non_activating: cfg.non_activating && !allow_focus,
                layered_stripped: !cfg.click_through,
                summary,
            })
        })
    }
}

impl StealthOverlay for WindowsStealth {
    fn capabilities(&self) -> StealthStatus {
        StealthStatus {
            capture_excluded: false,
            non_activating: false,
            layered_stripped: false,
            summary: "Capture protection not verified yet".to_string(),
        }
    }

    fn apply(
        &self,
        window: &WebviewWindow,
        config: &StealthConfig,
    ) -> Result<StealthStatus, String> {
        self.apply_with_focus_state(window, config, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_ex_style_strips_noactivate_when_evasion_is_enabled() {
        let cfg = StealthConfig::default();
        let next = compute_ex_style_bits(
            (WS_EX_APPWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE).0 as isize,
            &cfg,
            false,
        );
        assert_ne!(next & (WS_EX_TOOLWINDOW.0 as isize), 0);
        assert_eq!(next & (WS_EX_APPWINDOW.0 as isize), 0);
        assert_eq!(next & (WS_EX_NOACTIVATE.0 as isize), 0);
        assert_eq!(next & (WS_EX_LAYERED.0 as isize), 0);
        assert_eq!(next & (WS_EX_TRANSPARENT.0 as isize), 0);
    }

    #[test]
    fn compute_ex_style_sets_noactivate_only_without_evasion_when_focus_is_locked() {
        let cfg = StealthConfig {
            evasion_mode: false,
            ..Default::default()
        };
        let next = compute_ex_style_bits((WS_EX_APPWINDOW | WS_EX_LAYERED).0 as isize, &cfg, false);
        assert_ne!(next & (WS_EX_TOOLWINDOW.0 as isize), 0);
        assert_eq!(next & (WS_EX_APPWINDOW.0 as isize), 0);
        assert_ne!(next & (WS_EX_NOACTIVATE.0 as isize), 0);
        assert_eq!(next & (WS_EX_LAYERED.0 as isize), 0);
        assert_eq!(next & (WS_EX_TRANSPARENT.0 as isize), 0);
    }

    #[test]
    fn evasion_click_through_keeps_noactivate_clear() {
        let cfg = StealthConfig {
            click_through: true,
            ..Default::default()
        };
        let next = compute_ex_style_bits(WS_EX_NOACTIVATE.0 as isize, &cfg, false);
        assert_ne!(next & (WS_EX_TOOLWINDOW.0 as isize), 0);
        assert_ne!(next & (WS_EX_LAYERED.0 as isize), 0);
        assert_ne!(next & (WS_EX_TRANSPARENT.0 as isize), 0);
        assert_eq!(next & (WS_EX_NOACTIVATE.0 as isize), 0);
    }

    #[test]
    fn click_through_enables_transparent_layered_and_focus_unlock_keeps_noactivate_clear() {
        let cfg = StealthConfig {
            opaque_mode: true,
            click_through: true,
            ..Default::default()
        };

        let initial = WS_EX_NOACTIVATE.0 as isize;
        let next = compute_ex_style_bits(initial, &cfg, true);

        assert_ne!(next & (WS_EX_LAYERED.0 as isize), 0);
        assert_eq!(next & (WS_EX_NOACTIVATE.0 as isize), 0);
        assert_ne!(next & (WS_EX_TRANSPARENT.0 as isize), 0);
    }

    #[test]
    fn compute_drag_origin_applies_signed_cursor_deltas() {
        assert_eq!(
            compute_drag_origin((500, 20), (620, 40), (700, 15)),
            (580, -5)
        );
        assert_eq!(
            compute_drag_origin((-1200, 100), (-800, 150), (-950, 220)),
            (-1350, 170)
        );
    }

    #[test]
    fn primary_mouse_vkey_respects_swap_setting() {
        assert_eq!(primary_mouse_vkey(false), VK_LBUTTON.0 as i32);
        assert_eq!(primary_mouse_vkey(true), VK_RBUTTON.0 as i32);
    }

    #[test]
    fn capture_protection_always_prefers_capture_exclusion_with_monitor_fallback() {
        assert_eq!(
            capture_affinity_plan(true),
            &[AffinityMode::Exclude, AffinityMode::Monitor][..]
        );
        assert_eq!(capture_affinity_plan(false), &[AffinityMode::Off][..]);
        assert_eq!(
            AffinityMode::Exclude.api_value().0,
            WDA_EXCLUDEFROMCAPTURE.0
        );
        assert_eq!(AffinityMode::Monitor.api_value().0, WDA_MONITOR.0);
        assert_eq!(AffinityMode::Off.api_value().0, WDA_NONE.0);
    }

    #[test]
    fn affinity_modes_parse_known_values_and_treat_other_values_as_off() {
        assert_eq!(
            AffinityMode::from_raw(WDA_EXCLUDEFROMCAPTURE.0),
            AffinityMode::Exclude
        );
        assert_eq!(AffinityMode::from_raw(WDA_MONITOR.0), AffinityMode::Monitor);
        assert_eq!(AffinityMode::from_raw(WDA_NONE.0), AffinityMode::Off);
        assert_eq!(AffinityMode::from_raw(99), AffinityMode::Off);
        assert!(AffinityMode::Exclude.is_protected());
        assert!(AffinityMode::Monitor.is_protected());
        assert!(!AffinityMode::Off.is_protected());
    }

    #[test]
    fn capabilities_do_not_claim_unverified_capture_protection() {
        let status = WindowsStealth.capabilities();
        assert!(!status.capture_excluded);
        assert!(!status.non_activating);
        assert!(!status.layered_stripped);
        assert_eq!(status.summary, "Capture protection not verified yet");
    }
}
