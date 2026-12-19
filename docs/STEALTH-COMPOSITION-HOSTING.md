# Stealth rewrite decision: WebView2 composition hosting

## Current state

Rustcluely uses Tauri 2 with wry 0.58.2. On Windows, wry creates a windowed
WebView2 controller in each overlay window. Those windows show these child
classes when enumerated with `EnumChildWindows`:

| Class | Owning process |
| --- | --- |
| `HostWebView` | shadow host (patched wry class) |
| `Chrome_WidgetWin_0` | shadow host |
| `Chrome_WidgetWin_1` | `msedgewebview2.exe` browser process |
| `Chrome_RenderWidgetHostHWND` | `msedgewebview2.exe` browser process |
| `Intermediate D3D Window` | `msedgewebview2.exe` GPU process |

Tested browser flags `--disable-gpu --disable-gpu-compositing
--disable-direct-composition` still left all five classes. Windows has no API
to rename a window class owned by another process.

## Why this is a rewrite, not a patch

- `src-tauri/vendor/wry/src/webview2/mod.rs` uses only
  `ICoreWebView2Controller` (`CreateCoreWebView2EnvironmentWithOptions` plus
  `CreateCoreWebView2ControllerWithOptions`). It has no
  `ICoreWebView2CompositionController` code.
- `webview2-com` 0.39 exposes
  `CreateCoreWebView2CompositionControllerCompletedHandler` and
  `ICoreWebView2CompositionController`, but wry does not enable the needed
  DirectComposition / input-forwarding code or the `windows` crate features
  (`Win32_Graphics_DirectComposition`, visual hosting, pointer input).
- The wry and tauri-runtime-wry window lifecycle (bounds, visibility,
  transparent background, focus, drag/resize, drag-and-drop subclassing, DPI)
  all assume a windowed controller. Each path needs a composition-controller
  equivalent.
- Input is the largest hidden cost: composition hosting requires forwarding
  mouse and pointer input (`SendMouseInput` / `SendPointerInput`), cursor
  updates, and keyboard focus into the controller. Without this work the
  overlay text inputs and buttons do not respond.

Expected effort: a focused multi-day to multi-week fork of the vendored wry
Windows backend plus regression testing of all five overlay windows.

## Decision options

1. **Accept the child-class limit.** These classes are generic Chromium
   classes shared by all WebView2 apps. They do not contain the product name.
   Stealth Evasion already hides UIA content, capture, titles, metadata, paths,
   logs, credentials and brand strings.
2. **Fork wry for composition hosting.** Removes windowed child classes only if
   the browser and GPU processes do not create replacement helper windows for
   composition targets; this must be verified with a prototype first.
3. **Replace the renderer.** A native renderer would remove WebView2 classes but
   is a full rewrite of the Svelte UI layer.

## Items already closed in code

- Frontend bundle and shadow executable contain no product-name literal; the
  Rust bootstrap supplies the display name (`Rustcluely` in normal mode,
  `Assistant` under evasion).
- Neutral launcher at `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` with
  scrubbed metadata and DLLs covers later launches, Prefetch, USN and AmCache.
- Normal quit removes the active run folder.

## Items that remain outside user-mode code

- Same-user process memory inspection can read API keys, answers and chat text
  while the app runs. Protected Process Light needs a Microsoft-signed binary.
- A physical camera can photograph the display.
- The original file and first launch artifacts remain; clearing Prefetch,
  AmCache, USN or event logs needs administrator cleanup.
