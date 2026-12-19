# CaptureGuard

CaptureGuard is a small PowerShell tool for the team demo. It shows what a proctoring or endpoint tool can see, then stops a known overlay app. It is a separate program and does not change Rustcluely.

## Files

- `CaptureGuard.ps1`: detection library. Enumerates visible top-level windows and scores them.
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

The default score threshold is 40. Scan and Watch report only windows that reach the threshold. Watch with `-Kill` stops a process when its window reaches the threshold and has `HiddenFromCapture`, `KnownHash` or `KnownName`.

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

Options:

- `-MinimumScore 40`: score needed to report or stop a window.
- `-IntervalSeconds 2`: delay between watch cycles.
- `-DurationSeconds 0`: stop watch mode after this many seconds. `0` runs until Ctrl+C.
- `-IncludeClean`: also show windows below the threshold.
- `-KnownBadPath <file>`: use a different block list.

Self-test:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\defense\Test-CaptureGuard.ps1
```

## Validation on 2026-12-19

- `Test-CaptureGuard.ps1` passed 9 of 9 checks.
- Before Stealth Evasion, a scan against the packaged `Rustcluely_1.3.0` portable app found its `Rustcluely` window with `WDA_EXCLUDEFROMCAPTURE` and score 120. Watch mode with `-Kill -Yes` stopped the packaged app within one cycle.
- With Stealth Evasion enabled (the default, also when `settings.json` has no `evasionMode`), the updated portable app exited the launcher and ran from `%LOCALAPPDATA%\RuntimeHost\NativeHost-a74f8f3c.exe`. The scan found two visible windows named `Notes` and `Options` (from the per-launch title pools) with `WDA_EXCLUDEFROMCAPTURE` (17) and score 60 each (capture exclusion only). No known name or hash matched. `Get-Item` on the copy reported `ProductName` and `FileDescription` as `UtilityApp`, `CompanyName` and `LegalCopyright` with no product name, and the old `state.json` and previous `HostRuntime` copy were removed. A `msedgewebview2.exe` child command line showed `--webview-exe-name=NativeHost-a74f8f3c.exe` and `--user-data-dir="...\AppData\Local\RuntimeHost\wv\EBWebView"` with no product folder. The global-hotkey and single-instance helper windows were hidden. The Tao event-loop helper window stayed visible with score 0.
- With `evasionMode` set to false, the app ran from `release-artifacts\portable\rustcluely.exe` with title `Rustcluely`, `WDA_EXCLUDEFROMCAPTURE` (17) and score 80 (capture exclusion plus known process name).

## Limits

- Hash and name matching fails after a rebuild or rename until `known-bad.json` is updated.
- `Stop-Process` needs an integrity level equal to or higher than the target process.
- This Windows Home edition has no AppLocker PowerShell module. In an enterprise network, convert the block list to a WDAC or AppLocker policy and deploy it from an administrator account.
- A capture-hidden window proves only that the window hides from screen capture. It does not prove exam misconduct.
- CaptureGuard is a stand-in detector. It scores visible top-level windows only and does not model kernel drivers, ETW, process-tree or memory inspection, PE metadata, screen photography or remote proctoring.
- With Stealth Evasion on, `WDA_EXCLUDEFROMCAPTURE` scores 60 and reaches the default threshold. This is deliberate: the window stays invisible in recordings while the desktop behind it stays visible, instead of showing the black box that `WDA_MONITOR` (25) can produce. CaptureGuard therefore catches the updated evasion when capture exclusion is active.
