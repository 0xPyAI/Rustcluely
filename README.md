<img src="src/assets/app-logo.svg" alt="" width="76" height="76">

# Rustcluely

Rustcluely is a Windows desktop assistant for asking questions about code, screen content and conversations. Select an area of the screen, drop a file into chat or dictate a question. Follow up in the same conversation while you work.

Built with Rust, Tauri 2 and Svelte 5. Maintained by **0xPyAI** at <https://github.com/0xPyAI>.

## Get started

Rustcluely supports Windows 10 or 11 on an x64 PC only. It needs an AVX2-capable CPU and Microsoft Edge WebView2.

1. Run the **Rustcluely** setup executable for a per-user installation. For a portable copy, extract the entire ZIP and open `HostLauncher.exe` with its DLLs alongside it (the first launch can also be started from `rustcluely.exe`, which creates the neutral launcher). The installer can download WebView2 if needed.
2. In **Setup**, choose an AI provider. Select **Local Ollama** if you already run a model on this PC. For a hosted model, enter your own API key and use **Test**.
3. In **Setup → Voice**, click **Download** beside a model to install and select it. Choose **NVIDIA Nemotron 0.6B** (~662 MB) for streaming English captions, **Whisper Base** (~60 MB) for a smaller English download, or **Whisper Small** (~190 MB) or **Large v3 Turbo** (~574 MB) for multilingual speech. Wait for **Ready** to use it immediately. If you launch early, the download continues and your existing speech settings stay in place.
4. Press **Ctrl+,** to open **Preferences**. In **Audio & Whisper**, manage downloads and select installed models. Select a model to switch to offline speech. **Auto-send after speech** is on by default: after you start listening (for example with `Alt+R`), each finished speech-to-text turn goes straight to the AI and the reply streams in the Answer window — no mouse click on **Answer** and no Enter key. Under **AI Models**, check the model name, endpoint and enabled fallback providers.
5. Press **Ctrl+Shift+C** and try a question such as “Why does this Rust function need a lifetime?” Drop in the source file or use **Ctrl+Shift+A** to select the code.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+C` | Open chat |
| `Ctrl+Shift+P` | Pause all processing or resume |
| `Ctrl+Shift+A` | Select a screen region |
| `Ctrl+Shift+S` | Capture the full screen |
| `Alt+R` | Start or stop listening. If the key is taken, Rustcluely tries `Alt+Shift+M`. The toolbar shows the active shortcut. |
| `Ctrl+,` | Open or close Preferences |
| `Ctrl+Shift+V` | Show or hide Rustcluely |
| `Esc` | Cancel a screen selection or stop automatic typing |

These are the defaults. Open **Preferences → Stealth & Keys → Global Shortcuts** to check the combinations Windows registered, replace a conflict, unassign a key or restore its default. The toolbar shows the active bindings.

**Pause all** stops listening, Auto-Watch, typing, pending image reviews, answers, retries and downloads. It leaves your saved chats in place. Select **Resume** to allow new actions. Start listening or Auto-Watch again when ready. Use **Stop** on an answer to cancel only that request. Deleting a chat cancels its pending work, including file preparation.

## Screen capture protection

Windows hides Rustcluely overlay windows from supported screen captures through display affinity. Rustcluely verifies the result, falls back to the monitor-only capture mode on older drivers, and rechecks the filter every second and after display, desktop or driver changes. Overlay windows stay out of the taskbar, Alt+Tab and Peek previews, and the toolbar does not take keyboard focus.

The filter is on by default. Change it in **Preferences → Stealth & Keys**. Some capture tools, remote desktop sessions and virtual machines can still show or detect the overlay. Preview the result before sharing sensitive content.

### Stealth evasion

**Stealth Evasion** is on by default in **Preferences → Stealth & Keys**. In a release build, each launch (including launches from a Neutral install under `RuntimeHost\app`, or when running the installed `rustcluely.exe` directly) creates a fresh run folder `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\` and a renamed copy `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\<stem>-<8 hex>.exe` inside it, unless the process is already inside such a run folder. The stem is `HostRuntime`, `NativeHost`, `WindowHost` or `SessionHost`. The copy has 32 random bytes after the original executable, a recent random PE COFF timestamp within the last 45 days, build-user directory path-component scrubbing in embedded paths (only full `\username\` or `/username/` segments, never bare words inside strings), neutral version-resource text in place of product names, a random same-shape version number that keeps the major version, and a matching PE checksum. Its read-only data, writable data, export name table and resource sections also replace product names with neutral same-length text, so the copy contains no ASCII or UTF-16 product string. The launcher preference read decodes DPAPI-sealed `settings.json` correctly, so turning Stealth Evasion off stops shadow relaunch on the next start. Rustcluely copies the runtime DLLs beside it, starts the copy and exits the original process. Earlier run folders, old temporary files, legacy root copies and the old `state.json` file are removed at the next launch. On a normal quit, a hidden helper waits two seconds and removes the active run folder; a forced process kill leaves it for the next launch to remove.

The portable ZIP includes `HostLauncher.exe` with neutral metadata. The build's `beforeBundleCommand` hook (`scripts\prepare-bundle.ps1`) creates `HostLauncher.exe` from the scrubbed app before NSIS bundles it, and signs both files when signing variables are set. The installer copies that prebuilt launcher beside the installed files and retargets the Start Menu shortcut, existing desktop shortcuts, and the desktop shortcut created on the finish page. On the first launch, or when the launcher is absent, Rustcluely writes the same neutral launcher to `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` and copies runtime DLLs beside it. If the running executable is already a scrubbed neutral launcher, this copy is byte-for-byte, so a valid Authenticode signature on the prebuilt launcher is preserved. Otherwise the copy gets metadata scrub and a new checksum. To keep later Windows Prefetch, USN journal and AmCache entries neutral, start Rustcluely from a neutral launcher or a shortcut to it. The first launch of the original file, and the original file on disk, still carry the product name.

### Neutral install mode

Pass `/NEUTRAL` to the setup executable to install under `%LOCALAPPDATA%\RuntimeHost\app\` instead of `%LOCALAPPDATA%\Rustcluely\`. Neutral mode installs `HostLauncher.exe` (not `rustcluely.exe`), removes old `Rustcluely.lnk` shortcuts and a proven previous `%LOCALAPPDATA%\Rustcluely` program folder (identified by `uninstall.exe`), and creates `Utility.lnk` desktop and Start Menu shortcuts that target `HostLauncher.exe`. It registers a `UtilityApp` uninstall entry at `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\UtilityApp` whose uninstall command passes `/NEUTRAL`, and stores install-path metadata under neutral keys (`HKCU\Software\RuntimeHost` and `RuntimeHost\install-dir.txt`) so signed updater runs (`/P /UPDATE /R`) and uninstall runs detect the neutral location without `/NEUTRAL`. Signed updates overwrite the existing install folder and relaunch `HostLauncher.exe` through a hidden helper that waits for installer completion. Running `uninstall.exe` without `/NEUTRAL` also detects the neutral install location, closes running launcher/shadow processes (or prompts in interactive mode), removes the neutral shortcuts, Start Menu folder, install folder and registry entries, and leaves `%LOCALAPPDATA%\RuntimeHost` data intact unless app-data deletion is requested. Interactive uninstall's **Delete app data** checkbox (or `/DELETEAPPDATA` on silent uninstall) also deletes `%APPDATA%\RuntimeHost` and `%LOCALAPPDATA%\RuntimeHost` data folders. Switching from Neutral to Normal by running a Normal install removes leftover `Utility.lnk` shortcuts, the `UtilityApp` entry and the old `RuntimeHost\app` program folder.

```powershell
# Silent neutral install and uninstall:
.\release-artifacts\Rustcluely_1.3.0_x64-setup.exe /S /NEUTRAL
& "$env:LOCALAPPDATA\RuntimeHost\app\uninstall.exe" /S
```

The installer file name itself still carries the product name, so launch artifacts for running the installer can still name it; start the installed app from the neutral `Utility.lnk` shortcut or `HostLauncher.exe`.

While Stealth Evasion is on, Rustcluely hides its `ShortcutHost` global-hotkey helper window and removes overlay styles from the event-loop helper window. The bundled `src-tauri/vendor` patches rename the default helper window classes to `HostWindow`, `HostWebView`, `HOST_RESIZE_BORDERS`, `EventTargetWindow` and `ShortcutHost` (and the resize helper window title to `HostResizeBorders`), so the windows do not advertise the UI toolkit; `wry` also appends `--disable-renderer-accessibility --disable-breakpad --disable-crash-reporter` to default WebView2 browser arguments. Run `scripts\verify-vendor-patches.ps1` to confirm Cargo resolves each patched crate once from `src-tauri/vendor`. Single-instance detection uses a neutral named mutex and event (`Local\WinHostRuntime-<hash>` and its `-evt` event), so no helper window contains the product identifier, and a second launch wakes the running instance before any run folder is created. Rustcluely picks one neutral title per window each launch from small pools such as `Notes`/`Scratchpad`/`Memo`, `Screen Capture`/`Screenshot`/`Snip`, `Preferences`/`Settings`/`Options` and `Setup`/`Welcome`/`Getting Started`. It prefers `WDA_EXCLUDEFROMCAPTURE`, so recordings show the desktop behind the overlay instead of a black box, and keeps `WDA_MONITOR` only as the fallback for older drivers. Visible overlay windows are also checked with `PrintWindow`: the capture bitmap is empty. If applying capture protection fails on any window, the remaining windows are still applied and the failure is reported with the unconfirmed window labels; bootstrap never claims capture exclusion before it is verified. Non-activating clicks use `MA_NOACTIVATE` window messages while `WS_EX_NOACTIVATE` is kept clear under evasion, and explicit focus unlock is used for typing into Settings, Onboarding and Answer input. Background watchdog threads use neutral names such as `winhost-watchdog` rather than product names. Each relocated launch creates a fresh run folder `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\` and keeps the WebView2 profile inside it at `wv\EBWebView`. All five windows run in WebView2 InPrivate mode (`incognito`), so the profile and cache are removed with the run folder on quit; the old persistent `%LOCALAPPDATA%\RuntimeHost\wv` folder is removed at the next relocated launch. `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` adds `--disable-renderer-accessibility`, `--disable-breakpad` and `--disable-crash-reporter`, drops inherited remote-debugging and DevTools switches (case-insensitively, preserving quoted values), and the code answers `WM_GETOBJECT` with zero on its own windows. The process sets `SetErrorMode` flags at startup to suppress critical-error and GP-fault dialogs. Provider-key buffers and credential read buffers are cleared with volatile writes after use. The page title is `Notes`. While evasion is on, the web content masks product names in `alt`, `title`, `aria-label` and `aria-description` attributes and static UI text, keeps answer markdown and form values unchanged, and marks the `#app` mount node and page roots `aria-hidden`. With the mount node hidden, the Edge WebView2 UI Automation provider exposes only the neutral window and document nodes, not overlay controls or text. The bundled logo file is named `app-logo.svg`. The launcher PID passes to the copy through the neutral `HOST_HANDOFF_PID` variable, which the copy removes before WebView2 starts. Turning Evasion off restores configured titles, page title and accessible attributes, and the next launch reads the DPAPI-sealed preference and skips shadow relocation. Hardening browser arguments and a neutral WebView2 user-data folder under `%LOCALAPPDATA%\RuntimeHost` also apply when Evasion is off.

Stealth Evasion lowers common local detection signals. It does not make Rustcluely undetectable. Kernel drivers, process-tree and memory inspection (API keys, answers and user content remain in memory while used), WebView2 child window classes (`Chrome_WidgetWin_0`, `Chrome_WidgetWin_1`, `Chrome_RenderWidgetHostHWND` and `Intermediate D3D Window`), screen photography, remote proctoring services and file scans can still find or block it. Temporary bearer buffers, extra-body clones and plaintext buffers before DPAPI sealing are zeroized where feasible, but provider libraries, HTTP clients and TLS/WebSocket session stacks keep internal copies of keys, headers and request bodies while requests are active. The built frontend bundle contains no product-name literal, so the WebView2 renderer does not load one under evasion; the Rust bootstrap supplies the neutral display name. Appending bytes also makes an optional Authenticode signature invalid on the shadow copy. Security products can also flag a program that copies its own executable. A forced process kill leaves the active run folder in `%LOCALAPPDATA%\RuntimeHost` until the next launch removes it. Windows launch artifacts from the original file and installer remain; the neutral launcher only covers later launches from that path. See `docs/STEALTH-COMPOSITION-HOSTING.md` for the WebView2 child-class rewrite decision and its scope.

### Key-free exam profile

For a key-free session, set **AI Models → Local only** on, enable only **Ollama** or a Custom endpoint on loopback, remove every saved provider key, choose a local speech model, and keep **Screen and file sharing** on **Text only**. While `Local only` is on, the app does not read Credential Manager for key-presence flags or stored-key lookups, reports provider keys as absent, rejects saving new provider keys, disables key-entry fields, and blocks cloud speech and cloud routes. Removing a saved key still deletes it. Check `cmdkey /list` for no `HostRuntime:KEY:` entries so saved credentials are deleted from disk too. With saved keys removed and local-only routing enforced, API keys do not enter process memory from the credential store; answers, transcripts and chat text still exist in memory while the app runs.

Run the read-only artifact report to see what Windows records on this PC. It lists matching Prefetch files when readable, MuiCache and UserAssist entries, and Run-key values. It does not delete anything.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\report-launch-artifacts.ps1
```

The report is read-only. With `-Clean`, `clean-launch-artifacts.ps1` lists matching Prefetch files, MuiCache values and UserAssist values, warns that cleanup is audited, then deletes them after confirmation and verifies they are gone. Matching is narrowed to Rustcluely names, hex-tagged shadow executable names, `HostLauncher.exe` paths and neutral `RuntimeHost` paths so unrelated software entries are not matched. AmCache, USN and Run-key values are never deleted. Exit codes: `0` when clean (or nothing skipped), `1` when deletions failed, and `2` when HKCU entries were cleaned without elevation but Prefetch files were skipped (Prefetch needs elevation to delete).

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\report-launch-artifacts.ps1
# Elevated session only:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\clean-launch-artifacts.ps1 -Clean
```

Run the release check after a build. It verifies legacy plain-text settings migration to sealed settings, then launches the app and verifies the shadow copy metadata, PE timestamp and build-user-name scrub, product-string scan and built frontend bundle, window classes, neutral hotkey helper class, WebView2 arguments and ephemeral profile inside the run folder, and capture checks on every visible overlay window: an empty `PrintWindow` capture, a `BitBlt` screen capture with a marker window behind the overlay, a Windows Graphics Capture monitor frame with the marker, and a Windows Graphics Capture window capture (a black or transparent frame, no frame when WGC suppresses the protected window, or a WGC capture-refusal result such as `0x80070057`; an unprotected control window capture must succeed first). It also verifies UI Automation names and controls, neutral launcher metadata and loader files, second launch, neutral paths, log text, Credential Manager names and CaptureGuard score, then exits through the file hook and confirms that the host stops and removes the active run folder with its WebView2 profile. It also starts the neutral launcher copy, confirms a shadow host starts, and confirms the run folder is removed on exit.

Pass `-DataRoot <folder>` to isolate `APPDATA` and `LOCALAPPDATA` for the app and every process the script starts in a disposable test profile, leaving your real `RuntimeHost` data untouched. CI uses this option.

Run the release check with the verification hook feature and `--no-bundle` (no installer is needed for verification). The shipped package is built without that feature and has no file-triggered exit path.

```powershell
node scripts/desktop.mjs build --features stealth-test-hook --no-bundle
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-stealth.ps1
# Optional isolated profile:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-stealth.ps1 -DataRoot "$env:TEMP\stealth-profile-test"
```

With that hook build, `verify-stealth.ps1` has 70 checks and passed 70 of 70 locally on 2026-12-23 under an isolated `-DataRoot`, with no capability-denial, CSP or subscription errors in `host.log`. The `BitBlt` and Windows Graphics Capture monitor checks require the marker behind each overlay to be unobstructed; another overlapping window inside an overlay's rectangle can fail those two screen probes until it moves.

## Offline captions

Nemotron uses a CPU-based INT8 model that processes new audio in 560 ms chunks. The chunk length is part of the model configuration. How soon you see text also depends on speech detection, caption timing and CPU load. Whisper transcribes the growing sentence again at each caption update. Turning off live captions lets Whisper transcribe just once per sentence.

Rustcluely checks model files against pinned SHA-256 hashes. **Repair** lists the damaged or missing files (including a damaged on-disk Silero voice-activity file) and downloads only those components. If **Local only** is on, switch it off for downloads.

Select **Try sample** beside an installed model in Setup or Preferences to compare models on this PC. It uses a bundled English clip, leaves your chosen model unchanged and needs neither the microphone nor a network connection. Results separate warm-up, mean caption update time and final recognition time. The word error rate compares one recording to its reference. The timings exclude recording and end-of-speech detection. Speed and accuracy vary by recording, speaker and CPU.

In **Audio & Whisper**, choose **Conversation** for a 600 ms pause or **Dictation** for 1.8 seconds, or adjust the slider. Only voiced frames count toward the speech minimum. When recognition falls behind, completed speech takes priority over partial captions. Watch for a warning if a full buffer drops audio. Changing speech engines discards queued work from the previous session. A normal stop lets the last turn finish.

To revisit Setup, open **Preferences → Guide & Logs → Start from Onboarding**.

## Import a résumé

Open **Preferences → Skills & Profile**. Drop a résumé onto the window or select **Browse files**. Choose one PDF, Word (.docx or .doc), UTF-8 text or Markdown file up to 10 MB. For Google Docs, download a Word or PDF copy first. PDFs can have up to 50 pages. Scanned documents need a searchable text layer. If the text exceeds 50,000 characters, paste selected highlights instead.

Check the extracted text in **Resume summary**. Edit it, use **Undo import** to restore the previous text, or select **Save Local Profile**. The importer reads the file on your PC and saves only the profile text. To share a field with a chat, select it in **Review**.

## Choose where data goes

- **Answers** use enabled providers with the required configuration. Check **Preferences → AI Models → Answer order** for the order in which Rustcluely can try them. When none are ready, the app explains what to configure and leaves the request unsent.
- **Local only** in **AI Models** restricts answers to Ollama or a Custom endpoint on this PC and forces offline voice. It also blocks cloud tests, model downloads and update checks, and disables update buttons in **About** with a tooltip explaining why. In **Local only**, the router never loads stored keys for provider fallback and skips Credential Manager presence/stored-key reads (including the Custom route's key). **Remove saved key** still deletes the selected credential via `CredDeleteW` and verifies removal without returning any secret value. Install your speech model first. If switching this off restores a cloud speech engine, listening stops until you explicitly start it again. Only use a local server you trust, since it controls any onward connections.
- **Review** in chat shows the provider order, instructions, recent turns and draft. Each chat starts with profile sharing off. Turn on individual fields for your role, résumé or job description. Previously sent text may still be present in conversation history.
- **Voice** can run on this PC or send audio to a cloud engine such as Groq Whisper, Deepgram, Azure or Gemini Live. Offline voice alone does not restrict where you send the transcript for an answer.
- **Auto-send after speech** (`voiceAutoSend`, default on, in **Preferences → Audio & Whisper**) sends finished STT turns automatically to AI and streams the response without clicking **Answer** or pressing Enter. Works with all STT engines (offline Whisper, Nemotron, Groq Whisper, Deepgram, Azure and Gemini Live) and applies to whichever sources are captured under **Sound Input Source** (`Microphone Only`, `Computer Speaker Only` or `Both`). Implementation runs in one native backend worker, not in the five WebViews, so it fires once per turn even when windows are hidden. A 250 ms merge window joins near-simultaneous final fragments and removes duplicate lines in the batch; prompts are capped at 32,000 characters (keeping newest lines first) and known Whisper hallucination strings are skipped. Each AI answer runs to completion before the next queued batch starts, and utterances spoken during a slow reply are merged into the next follow-up turn in the current chat. Pause, Panic Wipe or restarting listening invalidates pending turns from the old session, and while paused no new prompts are sent. The setting takes effect immediately without restarting listening; turn it off to use only the manual **Answer** button. Note that every sent STT turn is transmitted to your enabled AI providers (local endpoints only while **Local only** is on).
- **Screen and file sharing** defaults to **Ask before image**. Preview an image and its destinations, then send once or cancel. Auto-Watch skips frames that require an image in this mode. **Text only** uses local OCR and stops if no text is available. **Allow images** skips review. Extracted text, files, prompts and earlier messages can still reach enabled providers. Only capture material and conversations you have permission to use.
- **Saved keys and regions** in **AI Models** lets you remove an individual credential after confirmation. This removes the local copy. Azure regions are validated as strict lowercase alphanumeric region names such as `eastus` on save and before building the Speech URL, so the subscription key can never be redirected to another host. Language query parameters are URL-encoded, and STT auth headers are marked sensitive. Revoke compromised keys with the provider.
- **Native command and capability boundaries**: Every custom Tauri command checks its caller window label (`require_window`) before acting. Security settings, key storage and profile writes require `settings` (and `onboarding` for setup flows); image review approval is accepted only from `answer` and only with an unguessable per-review `reviewToken` generated on the native side (chat entry IDs cannot approve an image). Focus unlock only targets the caller window's own label, Panic Wipe and Snipper hide are serialized with start/open commands under `lifecycle`, and region snip hides the Snipper natively after snapshotting its position (no fixed delay or post-hide position read). Window capabilities omit `core:default` and `allow-emit`/`allow-emit-to`, so WebViews can listen to native events but cannot emit spoofed `hud:*` events to other windows. The Content Security Policy adds `script-src 'self'`, `object-src 'none'`, `base-uri 'none'` and `frame-ancestors 'none'`.
- **Network endpoints, prompts and shortcuts**: Custom Base URLs strip query/fragment before appending API paths, reject URL userinfo and link-local metadata hosts (`169.254.0.0/16`, `fe80::/10`, `metadata.google.internal`) while allowing loopback and LAN servers; error addresses strip query tokens and credentials; Gemini model IDs are path-encoded and error/model-list response bodies are size-capped. Prompts cap at 32,000 characters (custom instruction 8,000) and auto-type/Tap-to-Type snippets cap at 50,000 characters. Cancel Esc in auto-type and Tap-to-Type is swallowed so it does not reach the target app, Tap-to-Type suppresses key auto-repeat and stops cleanly instead of dropping queued taps, and delimiter keys map to the foreground keyboard layout. User-customized shortcuts bind before factory defaults and OS system chords (`Alt+F4`, `Alt+Tab`, `Alt+Esc`, `Ctrl+Esc`, `Ctrl+Shift+Esc`, `Win+L`) cannot be assigned. In answers, HTTP(S) links open in the default browser through the hardened external-link handler, currency ranges like `$10-$20` are not parsed as math, and unchanged earlier turns are not re-rendered on every token. Gemini Live retries HTTP 429 and per-minute rate-limit closes with backoff instead of stopping permanently, and buffers incoming audio during connection and after Stop for clean tail transcription. Try sample unloads warm pipeline models first to avoid doubling model RAM.

Rustcluely has its own Windows application ID and starts with a new profile. Portable and installed copies use the same Windows user data. Data paths use the neutral `RuntimeHost` folder names, so settings, logs and the WebView2 profile do not show the product name. On the first start after an upgrade, Rustcluely migrates settings, chats, profile, custom skills and speech models from the earlier `io.github.0xpyai.rustcluely` folders without data loss: existing destination files win conflicts, non-conflicting files in `skills` and `models` merge file by file, conflicting legacy files stay in the legacy folder (never deleted), and empty legacy folders are removed. The old WebView2 cache and old logs are deleted. Keys saved by earlier versions under `Rustcluely:BYOK:` move to the neutral target when they are read and are removed when deleted.

| Data | Location |
| --- | --- |
| Settings, chats, profile and custom skills | `%APPDATA%\RuntimeHost\` |
| Local speech models | `%LOCALAPPDATA%\RuntimeHost\models\` |
| Stealth Evasion runtime copy | `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\<stem>-<8 hex>.exe` and copied runtime DLLs |
| Neutral launch copy | `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` and copied runtime DLLs |
| Stealth Evasion WebView2 profile | `%LOCALAPPDATA%\RuntimeHost\<8 hex>-<8 hex>\wv\EBWebView` (InPrivate, removed with the run folder) |
| Log | `%LOCALAPPDATA%\RuntimeHost\logs\host.log` and `host.log.1` |
| Provider API keys | Windows Credential Manager, under `HostRuntime:KEY:` |

Rustcluely writes chats, settings and profile through temporary-file replacement (under per-file writer locks). `chats.json`, `settings.json` and `profile.json` rotate a DPAPI-sealed `*.bak` backup from the last valid file; unreadable primaries recover from a valid `.bak` instead of silently resetting, and chat recovery shows a storage warning. Unreadable chat primary bytes are kept only as a DPAPI-sealed `.damaged` copy (never plaintext) and removed on purge. Mutating chat commands return an error when saving to disk fails, and failed saves emit the storage warning. Deleting chats clears recovery copies (`purge`), and purge also clears `chats.json.damaged`. Stored chats are bounded to 100 sessions and 1,000 entries per session. The log file rotates to `host.log.1` when it exceeds 512 KiB and keeps one previous file; **Clear logs** empties `host.log` and deletes `host.log.1`. Log text and sources replace product names, redact credentials, cap entries to 64 source characters and 8,192 message characters, and do not include unneutralized crate module targets.

Streamed answers save partial text every 1.5 seconds or 2,048 characters. An interrupted answer keeps the text that arrived. Follow-up requests keep the newest turns within 30 messages and a 24,000-character budget (built by walking newest entries without cloning the whole chat history first); the newest turn always stays. Diagnostic log entries and provider key-check errors redact API keys, bearer tokens, URL credentials and password fields.

`settings.json`, chat history (`chats.json`, its backup), profile (`profile.json` and its `.bak`) and custom skill `<skill>.md` files are sealed at rest with Windows DPAPI for the current user; any process running as the same user can unseal them. Plain-text files from earlier versions are re-sealed immediately on first load. Use the API key field for secrets. Custom endpoint URLs, extra headers and request options are stored in sealed `settings.json` (Custom Advanced UI text says so accurately). Settings writes carry a monotonic `settingsRevision` so windows ignore stale settings events, and numeric ranges (`typerWpm` 30–220, watch interval 1.2–60 s, VAD silence 0.3–10 s, opacity, window gap) and string lengths are validated on both load and save. Custom skill IDs must match letters/digits/`_`/`-` (1–64 chars) and files are capped at 64 KB so skill paths cannot traverse directories. Profile field lengths are bounded (target role 200 chars, résumé summary 50,000 chars, job description 30,000 chars). Dropped images are decoded under strict dimension/allocation limits (up to 6,000×6,000 and 256 MiB allocation) and dropped text prompts are bounded to 60,000 characters. PDF/DOCX/DOC imports also pre-check DOCX ZIP central-directory uncompressed sizes before unpacking (`word/document.xml` up to 4 MiB, 32 MiB total unpacked, at most 512 entries).

## Build from source

Install Node.js 22.12+ with npm, stable Rust 1.92+ with Clippy and rustfmt, CMake, Ninja and WebView2. Choose the toolchain that matches `rustc -vV`.

- For **MSVC**, install the Visual Studio C++ desktop build tools and Windows SDK. Use a developer shell with `LIBCLANG_PATH` set to the directory containing `libclang.dll`.
- For **GNU**, install WinLibs x64 with MinGW-w64 headers and add its `bin` directory to `PATH`. Set `LIBCLANG_PATH` or install `uv` so the build command can obtain libclang in an isolated environment.

Run these commands from the project root in PowerShell.

```powershell
npm ci
npm run fetch:sherpa-onnx
npm run desktop:dev
```

Fetching the speech runtime is optional for development without Nemotron. The release build fetches the two runtime DLLs and their license files and verifies their SHA-256 hashes.

```powershell
npm run check
npm test
npm run desktop:check
npm run desktop:build
npm run desktop:package
```

The last command places the installer, portable ZIP and `SHA256SUMS.txt` in `release-artifacts`. During the build, `beforeBundleCommand` runs `scripts\prepare-bundle.ps1`, which generates the scrubbed `HostLauncher.exe` from the release executable and signs it when signing variables are set. The installer copies that prebuilt launcher beside the app, and the portable ZIP includes the same file. Run `release-artifacts\portable\HostLauncher.exe` to try the app without installing it. Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-package.ps1` to check the checksums, portable launcher metadata (`UtilityApp`/`Vendor` and version match), portable executable version fields and optional signatures (16 checks unsigned, 19 signed). Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-install-modes.ps1` for 28 real install/uninstall checks covering Normal silent mode, `/NEUTRAL` silent mode and an updater-style `/S /UPDATE /P` pass over an existing Neutral install; the script refuses to run over an existing installation or shortcuts and cleans up in `finally`. Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-vendor-patches.ps1` to verify patched crates resolve once to local vendor paths. Local builds have no update feed. See `CONTRIBUTING.md` for release and Authenticode signing, and `SECURITY.md` for private reporting.

### Check offline recognition and model repair

With Nemotron and Whisper Base installed, run both optional checks from the project root in PowerShell. The repair check needs about 750 MB of scratch space for disposable copies. It simulates damage and serves the replacement file over loopback. The sample check prints one JSON result per model and caption setting. Neither test reads your microphone or calls a cloud provider.

```powershell
$env:RUSTCLUELY_BENCHMARK_DIR = Join-Path $env:LOCALAPPDATA 'RuntimeHost\models'
npm run desktop:check -- --release --lib -- --ignored bundled_sample_on_installed_engines verified_repair_fetches_only_the_corrupt_component --test-threads=1 --nocapture
```

## Credits and license

Rustcluely is based on OpenCluely 2.0.7 by TechyCSR and its contributors. The original copyright and the MIT terms are preserved in `LICENSE`. The earlier UI drew inspiration from Vysper by varun-singhh at <https://github.com/varun-singhh/Vysper>.

Local speech uses whisper.cpp through whisper-rs, sherpa-onnx and ONNX Runtime. The packaged runtime includes its license texts and third-party notices. Downloaded models have their own licenses.

The offline test uses a decoded clip from LibriSpeech dev-clean by Vassil Panayotov, Guoguo Chen, Daniel Povey and Sanjeev Khudanpur, available at <https://www.openslr.org/12/> under CC BY 4.0 <https://creativecommons.org/licenses/by/4.0/>. See `LibriSpeech-NOTICE.txt` for the source, conversion and checksum.
