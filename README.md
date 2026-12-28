# Rewind 1.0.4-beta.2

Save a moment after it happens. Rewind keeps a rolling recording on your PC. Press a shortcut to save the last 30 seconds, one minute or a custom interval, with optional footage after the press. Browse, play and trim clips from Rewind, Medal and OBS in one library.

Rewind is free and works offline on Windows 10 and 11 x64. It has no accounts, ads, telemetry or watermarks. The beta is awaiting release approval. See the [release notes](CHANGELOG.md), [known limitations](docs/LIMITATIONS.md) and [privacy notice](docs/PRIVACY.md).

## Install and save your first clip

1. Upgrading? Quit Rewind from the tray and back up your clips and `%APPDATA%\com.rewind.clipper`. Leave **Delete the application data** unchecked if prompted.
2. Verify the installer against its SHA-256 file, then run it. The unsigned beta installer includes FFmpeg, FFprobe and the offline WebView2 installer.
3. Open **Rewind** from Start. Choose a local clips folder and the display you play on. Rewind captures the entire display. The microphone starts off.
4. Wait for **Recording** and 30 seconds of buffered footage. Press **Ctrl+Alt+F8** and open the new clip in **Library**. **Alt+F8** saves up to a minute.
5. Closing the window normally keeps recording in the tray. Choose **Quit Rewind** from the tray to stop it completely.

See the [first launch guide](docs/FIRST_LAUNCH.md) and [troubleshooting](docs/TROUBLESHOOTING.md). Choose a theme in Settings → Appearance and save it locally.

## Optional update checks

In **Settings → Application**, choose **Check for Updates** or enable **Check for Updates on Startup** and save. Startup checks are off by default. GitHub receives your IP address when Rewind requests the public release list. Rewind displays release notes and lets you decide whether to open the release page. Downloads and installation are manual. See the [privacy notice](docs/PRIVACY.md).

## What it does

| Feature | Details |
|---|---|
| Replay buffer | Records to short temporary files on disk (not RAM), keeps only what your longest hotkey needs. |
| Configurable hotkeys | Each has its own key combo, "save the previous N seconds", and "keep recording N seconds after the press" (default 0). Conflicts are detected and explained. |
| One continuous clip | Footage before and after the key press is joined without re-encoding, avoiding a second encode. |
| Hardware encoding | NVIDIA NVENC, AMD AMF, Intel Quick Sync (H.264 and HEVC), CPU fallback. |
| Windows HDR | GPU tone mapping from linear scRGB to SDR BT.709 on supported displays. See [known limitations](docs/LIMITATIONS.md). |
| Quality | 720p / 1080p / 1440p / 4K (never upscaled), 30 or 60 FPS, bitrate presets or custom, MP4 or MKV. |
| Lower-than-native resolution | GPU resizing where supported, with CPU scaling as a fallback. |
| Monitors | Detected live (model, resolution, refresh rate). Switch with a dropdown or hotkey. Handles plugging/unplugging. |
| Audio | Game/system sound and microphone, live volume, separate tracks plus a mixed track, sync fine-tune. |
| Games | Foreground-game detection with an editable name list; clips go to `Clips\<Game>\<Game>_<date>_<time>.mp4` (or `Desktop`). |
| Library | Recursive scan of your clips folder (local drive), thumbnails, search/sort/filter, built-in player, rename, delete (to Recycle Bin). Favorites and optional storage cleanup. Automatic deletion is off by default. |
| Editor | Trim clips; keep the original alongside or replace it. |
| Reliability | Auto-recovers from capture failures, warns if the save drive disappears (never saves elsewhere), clips are written as `.part` and renamed only when complete. |

## Help build Rewind

Windows is the supported platform. Linux and macOS ports, translations, accessibility testing and graphics driver coverage are welcome. See [contribution opportunities](CONTRIBUTING.md) for starting points and the [playtest checklist](docs/MANUAL_TESTS.md) for ways to help without writing code.

## For developers

Rewind uses Tauri 2, Rust, React, TypeScript and Tailwind 4. SDR capture uses FFmpeg’s `ddagrab` or D3D11. HDR capture uses D3D11 to tone-map linear scRGB into SDR BT.709. WASAPI supplies audio. Rewind saves one-second MPEG-TS segments and exports clips by stream copy.

Use Windows x64 with Node.js 24, Rust stable (MSVC), C++ Build Tools, the Windows SDK and WebView2. Install the locked dependencies. Place matching FFmpeg and FFprobe Windows builds in src-tauri/resources alongside FFMPEG-LICENSE.txt. For the candidate use Gyan Essentials 9.0.1 and check the hashes in THIRD_PARTY_NOTICES.md. Media binaries are separate build inputs. Obtain the matching Windows x64 tools and license from the [Gyan release](https://github.com/GyanD/codexffmpeg/releases/tag/9.0.1). Set REWIND_FFMPEG_SRC to the extracted bin directory and run npm run prepare:ffmpeg before building. Verify the hashes against the [third-party notices](THIRD_PARTY_NOTICES.md).

```powershell
npm ci
npm run tauri dev
npm run test -- --locked --lib
npm run build:installer
```

The build machine must have cached dependencies and Tauri tooling or access to download them. The current-user NSIS installer in src-tauri/target/release/bundle/nsis/ includes the offline WebView2 installer and media tools. Use a separate test profile for the [release checklist](docs/MANUAL_TESTS.md).

The React interface lives in `src/`, the Rust engine in `src-tauri/src/` and integration tests in `src-tauri/tests/`.

See [contribution guidelines](CONTRIBUTING.md), [packaging](docs/RELEASING.md) and [third-party notices](THIRD_PARTY_NOTICES.md). Rewind is licensed under [GPL-3.0-or-later](LICENSE). The bundled FFmpeg license applies to the media tools.

## Acknowledgements

Rewind was built with the assistance of Claude by Anthropic
and Codex by OpenAI. Both tools were used throughout development
for implementation, debugging, testing and refinement.

Claude generated the Rewind logo and default notification sound specifically for this project.
