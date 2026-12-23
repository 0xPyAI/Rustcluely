# CaptureGuard

CaptureGuard is a small PowerShell tool for the team demo. It shows what a proctoring or endpoint tool can see, then stops a known overlay app. It is a separate program and does not change Rustcluely.

## Files

- `CaptureGuard.ps1`: detection library. Enumerates visible top-level windows, scores them, and provides `Select-CaptureGuardVictims` for kill filtering. Caches executable SHA-256 hashes (by path, size and last-write time) and the block list (by path, size and last-write time) across watch cycles.
- `Invoke-CaptureGuard.ps1`: command line for scan, watch and kill.
- `known-bad.json`: names and SHA-256 hashes of the Rustcluely 1.0.0, 1.0.1 and 1.3.0 release files.
- `Test-CaptureGuard.ps1`: self-test with temporary windows.

## What it detects

| Signal | Points |
| --- | --- |
| `GetWindowDisplayAffinity` returns `WDA_EXCLUDEFROMCAPTURE` (0x11) | 60 |
| `GetWindowDisplayAffinity` returns `WDA_MONITOR` (0x1) | 25 |
| Process SHA-256 is in `known-bad.json` | 40 |
| Process name is in `known-bad.json` | 20 |
| `WS_EX_LAYERED` + `WS_EX_TOOLWINDOW` + `WS_EX_NOACTIVATE` | 15 |
| `WS_EX_TOPMOST` + `WS_EX_LAYERED` | 5 |
| `WS_EX_TRANSPARENT` | 5 |

The default score threshold is 40. Scan and Watch report only windows that reach the threshold. By default, Watch with `-Kill` stops a process only when its window reaches the threshold and has `KnownHash` or `KnownName` (it never stops the CaptureGuard process itself). Unrelated windows that only set `HiddenFromCapture` are not stopped unless you also pass `-AllowAnyHiddenKill`.

## Usage

Run from the repository root in Windows PowerShell 5.1 or later.

Scan:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\defense\Invoke-CaptureGuard.ps1
```

JSON output:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\defense\Invoke-CaptureGuard.ps1 -AsJson
```

Watch and stop matching processes:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\defense\Invoke-CaptureGuard.ps1 -Mode Watch -Kill
```

Add `-Yes` to skip the confirmation prompt for each process. Add `-LogPath .\guard.log` to keep a log.

Parameter rules:

- `-Kill` is allowed only with `-Mode Watch` (`-Mode Scan -Kill` fails with an error and stops nothing).
- `-AsJson` is supported only with `-Mode Scan` (`-Mode Watch -AsJson` fails with an error).
- Executable hashes are cached across watch cycles by path, file size and last-write time, and `known-bad.json` is cached by path, size and timestamp, so a 2-second watch loop does not re-hash unchanged executables every cycle.

Options:

- `-MinimumScore 40`: score needed to report a window or (with `-Kill`) select it for stopping.
- `-IntervalSeconds 2`: delay in seconds between watch cycles (`1` to `86400`).
- `-DurationSeconds 0`: stop watch mode after this many seconds (`0` to `86400`; `0` runs until Ctrl+C).
- `-AllowAnyHiddenKill`: with Watch `-Kill`, also stop any capture-excluded window (`HiddenFromCapture`) that reaches `-MinimumScore`, even when it is not in `known-bad.json`. Omit this switch to stop only processes matching `KnownHash` or `KnownName` so unrelated capture-excluded windows stay untouched.
- `-IncludeClean`: also show windows below the threshold.
- `-KnownBadPath <file>`: use a different block list.

Self-test:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\defense\Test-CaptureGuard.ps1
```

## Validation on 2026-12-23

- `Test-CaptureGuard.ps1` passed **14 of 14** checks locally on 2026-12-23 (exit code 0). New checks cover `Select-CaptureGuardVictims` default known-hash/name filtering, deduplication, `-AllowAnyHidden`, `-ExcludeProcessId` and `MinimumScore` enforcement. Parameter validation of `Invoke-CaptureGuard.ps1` (`-Mode Scan -Kill`, `-Mode Watch -AsJson`, `-IntervalSeconds 0`) was also verified to exit 1 before running, and read-only Scan `-AsJson` still exits 0.
- Latest hosted Stealth Evasion run before this 2026-12-23 local batch: [run 51249926673](https://github.com/0xPyAI/Rustcluely/actions/runs/51249926673) passed **69** Stealth checks on GitHub-hosted Windows (that run predates the changes in this working tree). After rebuilding locally with `node scripts/desktop.mjs build --features stealth-test-hook --no-bundle`, `scripts\verify-stealth.ps1 -DataRoot <isolated temp folder>` passed **70 of 70** checks locally on 2026-12-23 (exit code 0, including the neutral `winhost-watchdog` thread-name check and the build-user path-segment scrub checks), and `host.log` had 0 capability-denial, CSP, subscription or error lines. On the first run, 2 of 70 screen-marker probes (`BitBlt` and WGC monitor capture) saw non-magenta pixels in a bottom 10-pixel band where an unrelated overlapping window sat; `PrintWindow`, WGC window capture and `WDA_EXCLUDEFROMCAPTURE` passed throughout, and a full rerun on a fresh profile passed all 70.
- Latest hosted CI signed package and install-mode run before this 2026-12-23 local batch: [run 51249905905](https://github.com/0xPyAI/Rustcluely/actions/runs/51249905905) completed CI signed package verification and normal/neutral install-mode verification (that run predates the changes in this working tree). Locally on 2026-12-23, `npm run desktop:build` and `npm run desktop:package` built an unsigned package (no `signtool.exe` or certificate on this PC); `scripts\verify-package.ps1` passed **16 of 16** unsigned checks and `scripts\verify-install-modes.ps1` passed **28 of 28** live Normal, `/NEUTRAL` and `/S /UPDATE /P` install/uninstall checks. Live testing caught and fixed Tauri's `SetOutPath $INSTDIR` running before `NSIS_HOOK_PREINSTALL` and leaving an empty `%LOCALAPPDATA%\Rustcluely` folder after `/UPDATE`; the hook now removes that empty folder with non-recursive `RMDir` only. Post-run checks confirmed 0 leftover install folders, shortcuts, uninstall keys or marker values.

## Validation on 2026-12-19

- `Test-CaptureGuard.ps1` passed 9 of 9 checks on 2026-12-19 (now 14 of 14 on 2026-12-23).
- Before Stealth Evasion, a scan against the packaged `Rustcluely_1.3.0` portable app found its `Rustcluely` window with `WDA_EXCLUDEFROMCAPTURE` and score 120. Watch mode with `-Kill -Yes` stopped the packaged app within one cycle.
- After the neutral-path, full binary-scrub, accessibility-hide, neutral-launcher and exit-cleanup changes, `scripts\verify-stealth.ps1` passed 68 of 68 checks both locally and on hosted GitHub Actions [run 50737877073](https://github.com/0xPyAI/Rustcluely/actions/runs/50737877073). The release app exited the launcher and ran from `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\<stem>-<8 hex>.exe` with `HostWindow` windows (no `Tauri Window` or `Tao Thread Event Target` class), a visible `EventTargetWindow`, a hidden `ShortcutHost` helper (no `global_hotkey_app` class) and `HostWebView` child class. `Get-Item` on the copy reported `UtilityApp` for `ProductName`/`FileDescription`, `Vendor` for `CompanyName` and a random same-shape `FileVersion` such as `3.8.6`. A byte scan of the 23 MB shadow executable found 0 ASCII and 0 UTF-16 occurrences of `Rustcluely`, `rustcluely` or `0xPyAI` across data, resource and export-name sections. The WebView2 command line showed the matching shadow name, the random `--webview-exe-version`, `--user-data-dir="...\AppData\Local\RuntimeHost\<8 hex>-<8 hex>\wv\EBWebView"` and `--disable-renderer-accessibility`, with no product name; the old persistent `%LOCALAPPDATA%\RuntimeHost\wv` folder was absent. The shadow PE COFF timestamp differed from the source and the build user name was absent in ASCII and UTF-16. A second launch kept the original host PID and created no new run folder. The app moved settings, profile and speech models to `%APPDATA%\RuntimeHost` and `%LOCALAPPDATA%\RuntimeHost`, removed both old `io.github.0xpyai.rustcluely` folders including the old WebView2 cache, wrote `logs\host.log` with neutral `[HostApp_lib]` source text and left no Rustcluely entry in the Credential Manager list. CaptureGuard reported the visible `HostWindow` with `WDA_EXCLUDEFROMCAPTURE` (17), score 60 and no known name or hash match. `PrintWindow` on the visible overlay returned an all-zero bitmap, so the overlay pixels are absent from that capture API. A `BitBlt` screen capture with a magenta marker window behind the visible overlay returned only marker pixels, so the overlay is also absent from screen BitBlt captures. A Windows Graphics Capture monitor frame with the same marker window returned only marker pixels, so the overlay is absent from Windows Graphics Capture too. UI Automation listed 4 neutral names (`Memo`, `Notes`, `Notes - Web content`, `Notes`) and no overlay controls or text, because the page documents and `#app` mount node are `aria-hidden`; product names in attributes and static UI text are masked and the logo asset is `app-logo.svg`. WebView2 child classes (`Chrome_WidgetWin_0`, `Chrome_WidgetWin_1`, `Chrome_RenderWidgetHostHWND`, `Intermediate D3D Window`), process memory, screen photography and OS launch artifacts remain detection routes. A normal quit check in the same script confirms that the app stops and removes the active run folder in about three seconds; `HOST_HANDOFF_PID` is removed before WebView2 starts. The launch created `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` with `UtilityApp`/`Vendor` metadata, 0 ASCII/0 UTF-16 product strings and `WebView2Loader.dll` beside it on GNU builds that import the loader; starting `HostLauncher.exe` directly exits the launcher, starts a `SessionHost-*` shadow host and removes its run folder on quit. The built frontend bundle scan reports 0 product strings. Inherited WebView2 remote-debugging and DevTools switches are dropped, breakpad and crash-reporter switches are added, and provider-key and credential buffers are cleared with volatile writes. The script's file-hook exit removes the active run folder, and launching `HostLauncher.exe` starts a new shadow host and removes its run folder on exit. The verification-only settings probe round trip wrote legacy plain-text settings, loaded them, saved a DPAPI-sealed file and reloaded matching values under the built executable. The script checks a real `PrintWindow` capture, a `BitBlt` marker capture and a Windows Graphics Capture marker frame in addition to affinity, and `verify-stealth.ps1` passed 68 of 68 checks when built with `--features stealth-test-hook`. The release build without that feature has 0 `HOST_EXIT_WHEN_FILE` strings. API key checks use zeroizing reads, command/STT key strings are cleared with volatile writes, temporary bearer buffers and `CustomAdvanced` extra-body clones are cleared, and the Gemini Live key moves into a drop-zeroizing config before capture startup. Settings, chats, profile and custom skill files are sealed at rest with DPAPI for the current user; logs remain plain text with credential redaction and no transcript files are stored outside chats/profile. Provider libraries, HTTP clients and TLS/WebSocket session stacks still retain internal copies of keys, headers and bodies during requests, and the process sets crash-dialog suppression flags at startup. - Starting from the neutral launcher covers later Prefetch, USN and AmCache entries; the original file and first launch still leave branded artifacts.
- Silent NSIS install/uninstall test: `Rustcluely_1.3.0_x64-setup.exe /S` exited 0, installed `rustcluely.exe`, `HostLauncher.exe`, speech DLLs and the uninstaller, created HKCU uninstall data, and pointed both the Start Menu and desktop `Rustcluely.lnk` shortcuts at `$LOCALAPPDATA\Rustcluely\HostLauncher.exe` (`UtilityApp`/`Vendor`, `FileVersion=1.3.0`). `uninstall.exe /S` exited 0 and left no install folder, shortcuts or uninstall registry key.
- Interactive NSIS installer test on 2026-12-20: the GUI installer ran through the finish page and created both the Start Menu and desktop `Rustcluely.lnk` shortcuts pointing to `C:\Users\aswathvanan\AppData\Local\Rustcluely\HostLauncher.exe`; the installed `HostLauncher.exe` reported `UtilityApp`/`Vendor`/`FileVersion=1.3.0`, and the app started as `WindowHost-*`. `uninstall.exe /S` exited 0 and removed the install folder, both shortcuts and the HKCU uninstall key.
- Elevated `scripts\clean-launch-artifacts.ps1 -Clean` run on 2026-12-20 matched and deleted **91** entries (Prefetch files, MuiCache values and UserAssist values) after the warning and confirmation. The follow-up report showed **0** MuiCache, **0** UserAssist and **0** Run-key matches; Prefetch needs elevation to list. AmCache and the USN journal were not changed. New launches will create new entries unless subsequent runs start from the neutral launcher.
- Hosted signed package validation on 2026-12-21: GitHub-hosted CI [run 50746868685](https://github.com/0xPyAI/Rustcluely/actions/runs/50746868685) created a disposable code-signing certificate, added it to the elevated runner's machine Root store, and ran `npm run desktop:build` and `npm run desktop:package` with `RUSTCLUELY_SIGN_PFX_BASE64`. `signtool.exe` signed `HostLauncher.exe`, `rustcluely.exe`, and the NSIS installer, and `scripts\verify-package.ps1` passed **17 of 17** checks, including valid signatures on the portable launcher, portable `rustcluely.exe`, and installer. At that time unsigned local packages passed 14 checks; the current `verify-package.ps1` checks 16 unsigned or 19 signed (16 unsigned verified locally on 2026-12-23, alongside 28 of 28 live Normal, `/NEUTRAL` and `/UPDATE` install-mode checks).
- With `evasionMode` set to false, the app runs from the original executable with title `Rustcluely` and score 80 (capture exclusion plus known process name), as measured before the neutral-path changes; the data folders and credential target stay neutral in both modes.

## Limits

- Hash and name matching fails after a rebuild or rename until `known-bad.json` is updated.
- `Stop-Process` needs an integrity level equal to or higher than the target process.
- This Windows Home edition has no AppLocker PowerShell module. In an enterprise network, convert the block list to a WDAC or AppLocker policy and deploy it from an administrator account.
- A capture-hidden window proves only that the window hides from screen capture. It does not prove exam misconduct.
- CaptureGuard is a stand-in detector. It scores visible top-level windows only and does not model kernel drivers, ETW, process-tree or memory inspection, PE metadata, screen photography or remote proctoring.
- With Stealth Evasion on, `WDA_EXCLUDEFROMCAPTURE` scores 60 and reaches the default threshold. This is deliberate: the window stays invisible in recordings while the desktop behind it stays visible, instead of showing the black box that `WDA_MONITOR` (25) can produce. CaptureGuard therefore catches the updated evasion when capture exclusion is active.
