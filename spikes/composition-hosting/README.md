# WebView2 composition-hosting spike

Minimal probe for `docs/STEALTH-COMPOSITION-HOSTING.md`.

It creates a Win32 window, a DirectComposition target and visual, and a WebView2
`ICoreWebView2CompositionController` with the visual as its root visual target.
It keeps the window alive for `SPIKE_SECONDS` (default 12) so an external tool
can inspect window ownership and child classes.

## Build and run

```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP 'opencode\spike-target'
cargo build --release --manifest-path spikes/composition-hosting/Cargo.toml
Copy-Item src-tauri/target/release/WebView2Loader.dll "$env:CARGO_TARGET_DIR\release\" -Force
& "$env:CARGO_TARGET_DIR\release\composition-spike.exe"
```

## Observed result

- Host child tree: only a zero-size `Chrome_WidgetWin_0` owned by the host.
- Browser process top-level window: visible `Chrome_WidgetWin_1`.
- Its children: `Chrome_RenderWidgetHostHWND` and `Intermediate D3D Window`.
- The composition object casts to `ICoreWebView2Controller`.

Composition hosting detaches Chromium classes from the host window tree instead
of removing them, so the full wry fork does not close the child-class detection
route.
