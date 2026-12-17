<img src="src/assets/rustcluely.svg" alt="" width="76" height="76">

# Rustcluely

Rustcluely is a Windows desktop assistant for asking questions about code, screen content and conversations. Select an area of the screen, drop a file into chat or dictate a question. Follow up in the same conversation while you work.

Built with Rust, Tauri 2 and Svelte 5. Maintained by **0xPyAI** at <https://github.com/0xPyAI>.

## Get started

Use Windows 10 or 11 on an x64 PC with an AVX2-capable CPU and Microsoft Edge WebView2.

1. Run the **Rustcluely** setup executable for a per-user installation. For a portable copy, extract the entire ZIP and open `rustcluely.exe` with its DLLs alongside it. The installer can download WebView2 if needed.
2. In **Setup**, choose an AI provider. Select **Local Ollama** if you already run a model on this PC. For a hosted model, enter your own API key and use **Test**.
3. In **Setup → Voice**, click **Download** beside a model to install and select it. Choose **NVIDIA Nemotron 0.6B** (~662 MB) for streaming English captions, **Whisper Base** (~60 MB) for a smaller English download, or **Whisper Small** (~190 MB) or **Large v3 Turbo** (~574 MB) for multilingual speech. Wait for **Ready** to use it immediately. If you launch early, the download continues and your existing speech settings stay in place.
4. Press **Ctrl+,** to open **Preferences**. In **Audio & Whisper**, manage downloads and select installed models. Select a model to switch to offline speech. Under **AI Models**, check the model name, endpoint and enabled fallback providers.
5. Press **Ctrl+Shift+C** and try a question such as “Why does this Rust function need a lifetime?” Drop in the source file or use **Ctrl+Shift+A** to select the code.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+C` | Open chat |
| `Ctrl+Shift+A` | Select a screen region |
| `Ctrl+Shift+S` | Capture the full screen |
| `Alt+R` | Start or stop listening. If the key is taken, Rustcluely tries `Alt+Shift+M`. The toolbar shows the active shortcut. |
| `Ctrl+,` | Open or close Preferences |
| `Ctrl+Shift+V` | Show or hide Rustcluely |
| `Esc` | Cancel a screen selection or stop automatic typing |

## Offline captions

Nemotron uses a CPU-based INT8 model that processes new audio in 560 ms chunks. The chunk length is part of the model configuration. How soon you see text also depends on speech detection, caption timing and CPU load. Whisper transcribes the growing sentence again at each caption update. Turning off live captions lets Whisper transcribe just once per sentence.

Speed and word errors depend on the hardware, recording and speaker. Compare the models on the same speech with your usual caption setting. To revisit Setup, open **Preferences → Guide & Logs → Start from Onboarding**.

## Choose where data goes

- **Answers** can come from local Ollama, an OpenAI-compatible endpoint, Google Gemini, Groq, OpenRouter, OpenAI or Anthropic. A request can include previous turns, a profile, files, images, recognized text and transcripts. If no enabled route passes the configuration check, a disabled cloud provider with a saved key can still receive a request.
- **Profile** fields are stored locally. Rustcluely includes nonempty résumé highlights, target role and job description in the instructions it sends with answer requests. Leave these fields blank to omit them.
- **Voice** can run locally through Whisper or the English Nemotron streaming model. Cloud choices include Groq Whisper, Deepgram, Azure and Gemini Live. A cloud speech engine receives audio.
- **Screen capture** supports Windows OCR and image-capable models. If OCR fails or extracts too little text, the request may include a screenshot. Check your capture settings before sharing sensitive content. Only capture material and conversations you have permission to use.
- **Local processing** requires a working local answer model and local speech recognition. For a local-only configuration, use only local endpoints and avoid saving cloud provider keys. Download the speech model first. A local transcription engine alone does not keep AI requests local.

Rustcluely has its own Windows application ID and starts with a new profile. Portable and installed copies use the same Windows user data.

| Data | Location |
| --- | --- |
| Settings, chats, profile and custom skills | `%APPDATA%\io.github.0xpyai.rustcluely\` |
| Local speech models | `%LOCALAPPDATA%\io.github.0xpyai.rustcluely\models\` |
| Log | `%LOCALAPPDATA%\io.github.0xpyai.rustcluely\logs\rustcluely.log` |
| Provider API keys | Windows Credential Manager, under `Rustcluely:BYOK:` |

Settings, chat history and profile files are plain text. Use the API key field for secrets. Custom endpoint URLs, extra headers and request options are stored in `settings.json`.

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

The last command places the installer, portable ZIP and `SHA256SUMS.txt` in `release-artifacts`. Run `release-artifacts\portable\rustcluely.exe` to try the app without installing it. Local builds have no update feed. See `CONTRIBUTING.md` for release signing and `SECURITY.md` for private reporting.

## Credits and license

Rustcluely is based on OpenCluely 2.0.7 by TechyCSR and its contributors. The original copyright and the MIT terms are preserved in `LICENSE`. The earlier UI drew inspiration from Vysper by varun-singhh at <https://github.com/varun-singhh/Vysper>.

Local speech uses whisper.cpp through whisper-rs, sherpa-onnx and ONNX Runtime. The packaged runtime includes its license texts and third-party notices. Downloaded models have their own licenses.
