//! Minimal WebView2 composition-hosting probe.
//!
//! Creates one Win32 window, hosts a WebView2 controller through
//! `ICoreWebView2CompositionController` and DirectComposition, keeps it alive
//! for `SPIKE_SECONDS` (default 12), and prints whether the composition
//! controller also exposes `ICoreWebView2Controller`. External probes can
//! enumerate the child windows of the host HWND while it runs.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use webview2_com::{
  CreateCoreWebView2CompositionControllerCompletedHandler,
  CreateCoreWebView2EnvironmentCompletedHandler, CoreWebView2EnvironmentOptions,
  Microsoft::Web::WebView2::Win32::*,
};
use windows::core::{w, Interface, IUnknown, PCWSTR};
use windows::Win32::{
  Foundation::{E_POINTER, E_UNEXPECTED, HWND, LPARAM, LRESULT, WPARAM},
  Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
  },
  System::{Com::*, LibraryLoader::GetModuleHandleW},
  UI::WindowsAndMessaging::*,
};

unsafe extern "system" fn wndproc(
  hwnd: HWND,
  message: u32,
  wparam: WPARAM,
  lparam: LPARAM,
) -> LRESULT {
  if message == WM_DESTROY {
    PostQuitMessage(0);
    return LRESULT(0);
  }
  DefWindowProcW(hwnd, message, wparam, lparam)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  unsafe {
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let instance = GetModuleHandleW(None)?;
    let class = w!("CompositionSpikeHost");
    let window_class = WNDCLASSEXW {
      cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
      lpfnWndProc: Some(wndproc),
      hInstance: instance.into(),
      lpszClassName: class,
      ..Default::default()
    };
    if RegisterClassExW(&window_class) == 0 {
      return Err("RegisterClassExW failed".into());
    }
    let hwnd = CreateWindowExW(
      WINDOW_EX_STYLE(0),
      class,
      w!("CompositionSpike"),
      WS_OVERLAPPEDWINDOW | WS_VISIBLE,
      80,
      80,
      480,
      320,
      None,
      None,
      Some(instance.into()),
      None,
    )?;
    let _ = ShowWindow(hwnd, SW_SHOW);
    println!("host hwnd=0x{:X}", hwnd.0 as usize);

    let device: IDCompositionDevice = DCompositionCreateDevice2(None)?;
    let target: IDCompositionTarget = device.CreateTargetForHwnd(hwnd, true)?;
    let visual: IDCompositionVisual = device.CreateVisual()?;
    target.SetRoot(&visual)?;
    device.Commit()?;

    let (env_tx, env_rx) = mpsc::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    options.set_additional_browser_arguments(
      "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-breakpad --disable-crash-reporter".to_string(),
    );
    let profile = std::env::temp_dir().join("composition-spike-profile");
    let profile = windows::core::HSTRING::from(profile.to_string_lossy().as_ref());
    CreateCoreWebView2EnvironmentWithOptions(
      PCWSTR::null(),
      &profile,
      &ICoreWebView2EnvironmentOptions::from(options),
      &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |error_code, environment| {
          let result: Result<ICoreWebView2Environment, webview2_com::Error> = (|| {
            error_code?;
            environment.ok_or_else(|| windows::core::Error::from(E_POINTER).into())
          })();
          env_tx
            .send(result)
            .map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        },
      )),
    )?;
    let environment = webview2_com::wait_with_pump(env_rx)??;
    println!("environment ready");

    let environment3: ICoreWebView2Environment3 = environment.cast()?;
    let (controller_tx, controller_rx) = mpsc::channel();
    environment3.CreateCoreWebView2CompositionController(
      hwnd,
      &CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
        move |error_code, controller| {
          let result: Result<ICoreWebView2CompositionController, webview2_com::Error> = (|| {
            error_code?;
            controller.ok_or_else(|| windows::core::Error::from(E_POINTER).into())
          })();
          controller_tx
            .send(result)
            .map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        },
      )),
    )?;
    let composition = webview2_com::wait_with_pump(controller_rx)??;
    let visual_unknown: IUnknown = visual.cast()?;
    composition.SetRootVisualTarget(&visual_unknown)?;
    device.Commit()?;
    println!("composition controller ready");

    match composition.cast::<ICoreWebView2Controller>() {
      Ok(controller) => {
        println!("composition object also exposes ICoreWebView2Controller");
        let _ = controller.SetIsVisible(true);
        let _ = controller.SetBounds(windows::Win32::Foundation::RECT {
          left: 0,
          top: 0,
          right: 480,
          bottom: 320,
        });
        if let Ok(webview) = controller.CoreWebView2() {
          let url = windows::core::HSTRING::from(
            "data:text/html,<html><body style='background:%231e293b;color:white'><h1>composition</h1></body></html>",
          );
          let _ = webview.Navigate(&url);
        }
      }
      Err(error) => {
        println!("composition object does not cast to ICoreWebView2Controller: {error}");
      }
    }

    let seconds = std::env::var("SPIKE_SECONDS")
      .ok()
      .and_then(|value| value.parse::<u64>().ok())
      .unwrap_or(12);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(seconds) {
      let mut message = MSG::default();
      while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&message);
        DispatchMessageW(&message);
      }
      std::thread::sleep(Duration::from_millis(20));
    }
    println!("spike finished");
    let _ = DestroyWindow(hwnd);
    let _ = CoUninitialize();
  }
  Ok(())
}
