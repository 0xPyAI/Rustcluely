# Contributing to Rustcluely

Start with the Windows toolchain in `README.md`. Rustcluely builds for Windows x64 only; other targets fail to compile. Work on a branch based on `main`. Describe the behavior you want to change, how to reproduce it and the checks you ran.

## Project layout

- `src/windows` contains the toolbar, setup, preferences, screen selection and answer windows. The preference tabs are separate components in `src/components/settings`.
- `src/lib` contains shared frontend logic and tests. `src/stores` connects Svelte to Tauri commands and events.
- `src-tauri/src` contains Windows integration, model routing, audio, OCR, speech recognition, settings, chat storage and the optional updater. Tauri commands live in focused modules under `src-tauri/src/commands`; `lib.rs` holds shared state, shortcut registration and startup.
- `src-tauri/capabilities` contains one capability file per window. Add or change permissions in the matching window file and update `src/lib/capabilities.test.ts`. No window uses `core:default`: all windows get only `core:event:allow-listen` and `core:event:allow-unlisten`, `pill`/`answer`/`settings`/`onboarding` also get `core:window:allow-start-dragging`, and clipboard write access is limited to `answer` and `settings` (no clipboard read). Custom Tauri commands are not restricted by capability JSON, so every command also checks its caller with `require_window` (`ALL_WINDOWS` or an explicit label allowlist). When adding a command, add its `window: WebviewWindow` guard and update tests.
- `scripts` contains build helpers and runtime verification. The CPU settings shared by Windows builds live in `src-tauri/.cargo/config.toml`.
- `deny.toml` sets the dependency policy for `cargo deny check`.

## Run and test

Run the following from the repository root.

```powershell
npm ci
npm run check
npm test
npm run build
npm run desktop:check
```

`desktop:check` runs rustfmt, Clippy with warnings treated as errors, and the Rust tests with the locked dependencies. Run `npm run desktop:dev` to try native windows, hotkeys and file drops. The Vite preview can show the interface without Windows integration.

The `CI` workflow runs `npm audit --audit-level=high`, the frontend check, tests and build, `scripts\verify-vendor-patches.ps1` (asserts `tao`, `wry`, `tauri-runtime-wry` and `global-hotkey` resolve once to local `src-tauri/vendor` paths), Rust formatting, Clippy with `--features stealth-test-hook` and `-D warnings`, `cargo test --locked --features stealth-test-hook` (plus default-feature tests run locally via `npm run desktop:check`), and the disposable Windows Credential Manager round-trip test (`windows_disposable_credential_round_trip -- --ignored`). Its package job builds and packages with an ephemeral self-signed code-signing certificate, then runs `scripts\verify-package.ps1` (signatures plus launcher version/metadata/checksums) and `scripts\verify-install-modes.ps1` (28 checks across Normal install/uninstall, `/NEUTRAL` install/uninstall and an `/S /NEUTRAL` then `/S /UPDATE /P` updater-mode pass that must not create a second branded install). `verify-install-modes.ps1` refuses to run over pre-existing installs or shortcuts. Rust caches use separate keys for debug tests, release packages and stealth feature builds. The `Stealth Evasion Check` workflow runs on manual dispatch and on pushes/PRs to `main` touching platform, window, vendor, NSIS or stealth-verification paths. It runs on `windows-latest`, builds with `--features stealth-test-hook --no-bundle`, runs `scripts\verify-stealth.ps1 -DataRoot <isolated runner temp folder>`, and uploads `stealth-verify.txt` and `stealth-host.log`. The `CodeQL & Dependency Security` workflow runs CodeQL, `cargo audit`, `cargo deny check` with `deny.toml` and pull request dependency review. `deny.toml` denies yanked crates, wildcard dependencies and unknown registries or Git sources, and it lists the allowed licenses. Keep all third-party workflow actions pinned to a commit SHA.

CI builds MSVC on `windows-latest`. Local GNU builds are supported through `npm run desktop:check` (which configures Ninja, CMake include and libclang for MinGW), but CI does not run a GNU package leg. Prefer `npm run desktop:check` over plain `cargo test` on a GNU host because plain `cargo test` needs `LIBCLANG_PATH` and CMake variables set manually. `npm test` uses Vitest's `vmThreads` pool so all test files finish quickly.

For changes to the speech runtime, run `npm run fetch:sherpa-onnx`. The optional Nemotron integration test uses the directory in `NEMOTRON_MODEL_DIR`, including the model's sample WAV. Run `npm run desktop:check -- real_model_gives_the_same_text -- --ignored` to select that test. The separate Gemini Live integration test sends audio to Google and requires explicit test credentials and a suitable sample. Routine checks use simulated responses.

Check changed windows at their sizes in `src-tauri/tauri.conf.json`. Use fictional content for screenshots and fixtures. Describe changes to data storage, network requests, keyboard shortcuts or hardware requirements in your pull request.

## Prepare a Windows release

1. Set the same version in the npm and Cargo manifests and lockfiles and in `src-tauri/tauri.conf.json`. The frontend suite checks for drift.
2. Run `npm run desktop:build` and `npm run desktop:package`, then `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-package.ps1`. Test the installer and portable archive on Windows. Keep build output and signing files out of Git.
3. In a published repository, the release workflow validates a tag of the form `v<version>`. A manual `workflow_dispatch` run only builds, verifies (including `verify-package.ps1` and `verify-install-modes.ps1`) and uploads workflow artifacts; it never publishes a release (there is no `dry_run` input). Only `v*` tag pushes publish to the repository that runs the workflow. `build-windows` runs with `contents: read` only (no OIDC token or publish permission during npm/cargo execution). A separate `publish-release` job (`contents: write`, `id-token: write`, `attestations: write`) downloads the verified artifacts, generates/uses `latest.json`, attests build provenance for the installer and portable ZIP, and publishes the GitHub release. Verify a download with `gh attestation verify <file> --repo <owner/repo>`. Signed updates re-verify the server manifest before download. Tauri runs NSIS with `/P /UPDATE /R` and exits the app via `std::process::exit(0)`. On Neutral installs, Tauri's `/R` targets `$INSTDIR\rustcluely.exe`, which Neutral mode deletes, so Rust also spawns a hidden PowerShell `-EncodedCommand` helper before install. That helper waits for app exit and for NSIS's last-step `RuntimeHost\update-ready.flag` marker, then launches the contained `HostLauncher.exe` path read from `RuntimeHost\install-dir.txt`.

### Optional Authenticode signing

`npm run desktop:build` runs the `beforeBundleCommand` hook `scripts\prepare-bundle.ps1`. That script generates `HostLauncher.exe` from the scrubbed executable and, when signing variables are set, signs `HostLauncher.exe` with description `UtilityApp` and signs `rustcluely.exe` before NSIS bundles them. `npm run desktop:package` checks or signs `rustcluely.exe`, requires the prebuilt `HostLauncher.exe` to have a valid signature when signing is configured, signs the NSIS installer, builds the portable ZIP, and writes `SHA256SUMS.txt`. `scripts\windows-signing.ps1` holds the shared `signtool.exe` logic, signs each file, and checks it with `signtool.exe verify /pa` so verification does not depend on PowerShell security module autoloading. Set the signing variables for both `desktop:build` and `desktop:package`; without a certificate, both commands still produce unsigned files. The per-launch shadow copy still loses Authenticode because Rustcluely appends bytes and scrubs metadata; the source executable, neutral launcher and installer carry the signature. The local launcher copy under `%LOCALAPPDATA%\HostLauncher\HostLauncher.exe` is copied byte-for-byte from an already-scrubbed prebuilt launcher, so its signature also stays valid.

| Value | Use |
| --- | --- |
| `RUSTCLUELY_SIGN_PFX` | Local path to a PFX or P12 certificate file |
| `RUSTCLUELY_SIGN_PFX_BASE64` | Base64-encoded PFX; the release workflow reads it from a repository secret |
| `RUSTCLUELY_SIGN_PFX_PASSWORD` | Password for the PFX; the release workflow reads it from a repository secret |
| `RUSTCLUELY_SIGN_THUMBPRINT` | SHA-1 thumbprint of a certificate in the Windows certificate store |
| `RUSTCLUELY_TIMESTAMP_URL` | Optional timestamp server; the default is `http://timestamp.digicert.com` |

Signing needs `signtool.exe` from the Windows SDK. The helper removes a temporary PFX file when each script finishes. `scripts\verify-package.ps1` requires valid signatures on the installer, portable `HostLauncher.exe` and portable `rustcluely.exe` when signing variables are present. The `CI` package job creates a disposable self-signed code-signing certificate for the current runner, trusts it in the elevated runner's machine Root store, and sets `RUSTCLUELY_SIGN_PFX_BASE64` and `RUSTCLUELY_SIGN_PFX_PASSWORD` to exercise the real `signtool.exe` signing flow. Authenticode signing is separate from the updater signature below.

### Optional signed updates

Local builds ship with automatic updates disabled. To opt in, configure all of the following for the publisher's own repository.

| Value | Source |
| --- | --- |
| `RUSTCLUELY_REPOSITORY` | The workflow uses the current GitHub `owner/repository` pair |
| `TAURI_SIGNING_PUBLIC_KEY` | Repository variable containing the Tauri updater public key |
| `TAURI_SIGNING_PRIVATE_KEY` | Repository secret containing the matching private key |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Repository secret for an encrypted signing key |

The build embeds the public key and constructs the update URL for this repository. The workflow attaches the installer signature and `latest.json` for a signed tag. The update signature is separate from Windows Authenticode signing. Keep the private key in a protected backup and use the same signing identity for future releases.

Providing a repository name also enables GitHub star and download statistics. Omit it for builds without GitHub integration.
