//! Verification-only Windows Graphics Capture probe. It is compiled only with
//! the `stealth-test-hook` feature and never ships in release packages.
//!
//! The probe places a magenta marker window behind the visible overlay window,
//! captures the monitor through Windows Graphics Capture, and checks that the
//! overlay pixels are absent from the captured frame.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
};
use windows::Graphics::DirectX::Direct3D11::{IDirect3DDevice, IDirect3DSurface};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, GetMonitorInfoW, HBRUSH, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromWindow, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE,
    GetWindowLongPtrW, GetWindowRect, HWND_TOP, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    ShowWindow, TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE, WNDCLASSEXW, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};
use windows::core::{Interface, PCWSTR, factory, w};

unsafe extern "system" fn marker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the message to the default window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

const MARKER_COLOR: u32 = 0x00FF_00FF; // COLORREF magenta (R=255, G=0, B=255)
const SAMPLE_MARGIN: i32 = 8;

struct MarkerWindow {
    hwnd: HWND,
    class_name: Vec<u16>,
    hinstance: HINSTANCE,
    brush: HBRUSH,
}

impl Drop for MarkerWindow {
    fn drop(&mut self) {
        // SAFETY: hwnd, class_name and brush were created for this probe.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.hinstance));
            let _ = DeleteObject(HGDIOBJ(self.brush.0));
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn create_marker(rect: RECT, width: i32, height: i32) -> Result<MarkerWindow, String> {
    let class_name = wide(&format!(
        "StealthProbeWgcMarker_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let hinstance = HINSTANCE(module.0);
    let brush = unsafe { CreateSolidBrush(COLORREF(MARKER_COLOR)) };
    if brush.0.is_null() {
        return Err("CreateSolidBrush failed".to_string());
    }
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: windows::Win32::UI::WindowsAndMessaging::WNDCLASS_STYLES(0x0003), // CS_HREDRAW | CS_VREDRAW
        lpfnWndProc: Some(marker_wnd_proc),
        hInstance: hinstance,
        hbrBackground: brush,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        return Err(format!(
            "RegisterClassExW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            w!(""),
            WS_POPUP | WS_VISIBLE,
            rect.left,
            rect.top,
            width,
            height,
            None,
            None,
            Some(hinstance),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            unsafe {
                let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinstance));
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            return Err(format!("CreateWindowExW marker failed: {error}"));
        }
    };
    let marker = MarkerWindow {
        hwnd,
        class_name,
        hinstance,
        brush,
    };
    unsafe {
        let _ = ShowWindow(marker.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            marker.hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = UpdateWindow(marker.hwnd);
    }
    pump_messages(Duration::from_millis(400));
    Ok(marker)
}

fn pump_messages(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        // SAFETY: PeekMessage/DispatchMessage only touch the calling thread queue.
        unsafe {
            let mut message = std::mem::zeroed::<MSG>();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let _ = DwmFlush();
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn create_d3d_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_0];
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        // SAFETY: pointers are valid out-parameters for this call.
        let result = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        if let Ok(()) = result
            && let (Some(device), Some(context)) = (device, context)
        {
            return Ok((device, context));
        }
    }
    Err("D3D11CreateDevice failed for hardware and WARP".to_string())
}

fn pixel_matches_magenta(b: u8, g: u8, r: u8) -> bool {
    b == 0xFF && g == 0x00 && r == 0xFF
}

fn run_wgc_probe(overlay: HWND) -> Result<String, String> {
    let _previous_dpi =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let overlay_style = unsafe { GetWindowLongPtrW(overlay, GWL_EXSTYLE) };
    if (overlay_style & (WS_EX_TOPMOST.0 as isize)) == 0 {
        return Err(format!(
            "overlay window is not topmost (exstyle=0x{overlay_style:x})"
        ));
    }
    let mut rect = RECT::default();
    unsafe { GetWindowRect(overlay, &mut rect) }
        .map_err(|e| format!("GetWindowRect failed: {e}"))?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 16 || height < 16 {
        return Err(format!("overlay rectangle is too small: {width}x{height}"));
    }
    let monitor = unsafe { MonitorFromWindow(overlay, MONITOR_DEFAULTTONEAREST) };
    if monitor.0.is_null() {
        return Err("MonitorFromWindow returned null".to_string());
    }
    let mut monitor_info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut monitor_info) }.as_bool() {
        return Err(format!(
            "GetMonitorInfoW failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let _ro = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let monitor_left = monitor_info.rcMonitor.left;
    let monitor_top = monitor_info.rcMonitor.top;
    let _marker = create_marker(rect, width, height)?;

    let interop: IGraphicsCaptureItemInterop =
        factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("GraphicsCaptureItem factory failed: {e}"))?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor) }
        .map_err(|e| format!("CreateForMonitor failed: {e}"))?;
    let item_size = item
        .Size()
        .map_err(|e| format!("capture item Size failed: {e}"))?;
    if item_size.Width <= 0 || item_size.Height <= 0 {
        return Err(format!(
            "capture item has invalid size {}x{}",
            item_size.Width, item_size.Height
        ));
    }

    let (device, context) = create_d3d_device()?;
    let dxgi_device: IDXGIDevice = device
        .cast()
        .map_err(|e| format!("IDXGIDevice cast failed: {e}"))?;
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
        .map_err(|e| format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"))?;
    let direct3d_device: IDirect3DDevice = inspectable
        .cast()
        .map_err(|e| format!("IDirect3DDevice cast failed: {e}"))?;

    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &direct3d_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        SizeInt32 {
            Width: item_size.Width,
            Height: item_size.Height,
        },
    )
    .map_err(|e| format!("CreateFreeThreaded frame pool failed: {e}"))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("CreateCaptureSession failed: {e}"))?;
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);

    let (sender, receiver) = mpsc::channel::<Direct3D11CaptureFrame>();
    let handler = windows::Foundation::TypedEventHandler::<
        Direct3D11CaptureFramePool,
        windows::core::IInspectable,
    >::new(move |pool_ref, _| {
        if let Some(pool) = pool_ref.as_ref()
            && let Ok(frame) = pool.TryGetNextFrame()
        {
            let _ = sender.send(frame);
        }
        Ok(())
    });
    let token = pool
        .FrameArrived(&handler)
        .map_err(|e| format!("FrameArrived subscription failed: {e}"))?;
    let frame = {
        session
            .StartCapture()
            .map_err(|e| format!("StartCapture failed: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut received: Option<Direct3D11CaptureFrame> = None;
        while Instant::now() < deadline {
            pump_messages(Duration::from_millis(20));
            match receiver.try_recv() {
                Ok(frame) => {
                    received = Some(frame);
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        received
            .ok_or_else(|| "no Windows Graphics Capture frame arrived within 5 s".to_string())?
    };

    let result = (|| -> Result<(usize, usize, usize), String> {
        let surface: IDirect3DSurface = frame
            .Surface()
            .map_err(|e| format!("frame.Surface failed: {e}"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|e| format!("IDirect3DDxgiInterfaceAccess cast failed: {e}"))?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
            .map_err(|e| format!("GetInterface(ID3D11Texture2D) failed: {e}"))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let frame_width = desc.Width as i32;
        let frame_height = desc.Height as i32;
        let mut staging_desc = desc;
        staging_desc.Usage = D3D11_USAGE_STAGING;
        staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        staging_desc.BindFlags = 0;
        staging_desc.MiscFlags = 0;
        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }
            .map_err(|e| format!("CreateTexture2D staging failed: {e}"))?;
        let staging = staging.ok_or_else(|| "staging texture is null".to_string())?;
        unsafe { context.CopyResource(&staging, &texture) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(|e| format!("Map staging texture failed: {e}"))?;
        let pitch = mapped.RowPitch as usize;
        let base = mapped.pData as *const u8;
        let local_left = rect.left - monitor_left;
        let local_top = rect.top - monitor_top;
        let margin = SAMPLE_MARGIN.min(width / 4).min(height / 4);
        let start_x = margin;
        let end_x = width - margin - 1;
        let start_y = margin;
        let end_y = height - margin - 1;
        let step_x = ((end_x - start_x) / 10).max(1);
        let step_y = ((end_y - start_y) / 2).max(1);
        let (mut samples, mut matches) = (0usize, 0usize);
        let mut first_mismatch = String::new();
        for y in (start_y..=end_y).step_by(step_y as usize) {
            for x in (start_x..=end_x).step_by(step_x as usize) {
                let frame_x = local_left + x;
                let frame_y = local_top + y;
                if frame_x < 0 || frame_y < 0 || frame_x >= frame_width || frame_y >= frame_height {
                    continue;
                }
                samples += 1;
                // SAFETY: mapped staging texture covers frame_width/frame_height rows of pitch bytes.
                let pixel = unsafe { base.add(frame_y as usize * pitch + frame_x as usize * 4) };
                let (b, g, r) = unsafe { (*pixel, *pixel.add(1), *pixel.add(2)) };
                if pixel_matches_magenta(b, g, r) {
                    matches += 1;
                } else if first_mismatch.is_empty() {
                    first_mismatch = format!(
                        "({x},{y})={r},{g},{b} frame={frame_width}x{frame_height} local={local_left},{local_top}"
                    );
                }
            }
        }
        unsafe { context.Unmap(&staging, 0) };
        if samples < 12 {
            return Err(format!(
                "only {samples} overlay samples fit in the capture frame ({first_mismatch})"
            ));
        }
        if matches != samples {
            return Err(format!(
                "overlay pixels present in WGC frame: {matches}/{samples} magenta, first mismatch {first_mismatch}"
            ));
        }
        Ok((samples, matches, frame_width as usize))
    })();
    let _ = frame.Close();
    let _ = pool.RemoveFrameArrived(token);
    let _ = session.Close();
    let _ = pool.Close();
    result.map(|(samples, matches, frame_width)| {
        format!(
            "samples={samples}\nmatches={matches}\nframe_width={frame_width}\nrect={},{},{},{}\nmonitor={},{}\n",
            rect.left, rect.top, width, height, monitor_left, monitor_top
        )
    })
}

fn write_report(path: Option<&Path>, text: &str) {
    if let Some(path) = path {
        let _ = fs::write(path, text);
    }
}

/// Handles `--wgc-probe <overlay-hwnd> <report-path>` in verification builds.
pub fn handle_wgc_probe_cli() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("--wgc-probe")) {
        return false;
    }
    let hwnd_text = args.next().unwrap_or_default();
    let report_path = args.next().map(PathBuf::from);
    let hwnd_value = hwnd_text
        .to_string_lossy()
        .trim()
        .parse::<isize>()
        .unwrap_or(0);
    if hwnd_value == 0 {
        write_report(
            report_path.as_deref(),
            "ok=false\nerror=invalid overlay hwnd\n",
        );
        std::process::exit(1);
    }
    match run_wgc_probe(HWND(hwnd_value as *mut core::ffi::c_void)) {
        Ok(details) => write_report(report_path.as_deref(), &format!("ok=true\n{details}")),
        Err(error) => {
            write_report(
                report_path.as_deref(),
                &format!("ok=false\nerror={error}\n"),
            );
            std::process::exit(1);
        }
    }
    true
}
