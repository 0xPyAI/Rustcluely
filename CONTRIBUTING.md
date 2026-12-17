# Contributing to Rustcluely

Start with the Windows toolchain in `README.md`. Work on a branch based on `main`. Describe the behavior you want to change, how to reproduce it and the checks you ran.

## Project layout

- `src/windows` contains the toolbar, setup, preferences, screen selection and answer windows.
- `src/lib` contains shared frontend logic and tests. `src/stores` connects Svelte to Tauri commands and events.
- `src-tauri/src` contains Windows integration, model routing, audio, OCR, speech recognition, settings, chat storage and the optional updater.
- `scripts` contains build helpers and runtime verification. The CPU settings shared by Windows builds live in `src-tauri/.cargo/config.toml`.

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

For changes to the speech runtime, run `npm run fetch:sherpa-onnx`. The optional Nemotron integration test uses the directory in `NEMOTRON_MODEL_DIR`, including the model's sample WAV. Run `npm run desktop:check -- real_model_gives_the_same_text -- --ignored` to select that test. The separate Gemini Live integration test sends audio to Google and requires explicit test credentials and a suitable sample. Routine checks use simulated responses.

Check changed windows at their sizes in `src-tauri/tauri.conf.json`. Use fictional content for screenshots and fixtures. Describe changes to data storage, network requests, keyboard shortcuts or hardware requirements in your pull request.

## Prepare a Windows release

1. Set the same version in the npm and Cargo manifests and lockfiles and in `src-tauri/tauri.conf.json`. The frontend suite checks for drift.
2. Run `npm run desktop:build` and `npm run desktop:package`. Test the installer and portable archive on Windows. Keep build output and signing files out of Git.
3. In a published repository, the release workflow validates a tag of the form `v<version>`. A manual run defaults to a dry run. A tag push publishes to the repository that runs the workflow.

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
