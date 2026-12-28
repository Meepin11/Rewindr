# Third-party software

Rewind bundles and runs **FFmpeg** (`ffmpeg.exe`, `ffprobe.exe`), the "essentials" Windows build from gyan.dev (https://www.gyan.dev/ffmpeg/builds/), as separate programs launched by Rewind. This build is licensed under the **GNU GPL v3** (it includes x264 and x265). Its license text is installed next to the app as `FFMPEG-LICENSE.txt`. FFmpeg source code and build information are available from https://ffmpeg.org/ and https://www.gyan.dev/ffmpeg/builds/. Rewind itself does not link against FFmpeg; it only runs it as a command-line tool.

Rewind is built with open-source libraries including Tauri (MIT/Apache-2.0), React (MIT), Tailwind CSS (MIT), lucide-react (ISC), rusqlite/SQLite (MIT/public domain), the `windows` crate (MIT/Apache-2.0), `notify`, `walkdir`, `tracing`, `serde`, `chrono`, `parking_lot` and others, under their respective licenses (see each project).

Microsoft WebView2 is used to render the interface and is a Microsoft component.

## Candidate inputs

The Windows media tools identify as Gyan Essentials 9.0.1. Their SHA-256 digests are

- ffmpeg.exe — 72A489ECCD008C2EC2C0A5856C5C75BC3D8BBFA90166C4566865C246445E6AA3
- ffprobe.exe — 19202B23C0043F15AD1B7BCE2344F406FD52BD6EFD8F995CE02E7392A1CEC52F

The upstream FFmpeg 9.0.1 archive was verified against the FFmpeg release signing key. This establishes the source release's authenticity. It does not establish the exact build inputs of the Gyan binaries. [FFmpeg downloads](https://ffmpeg.org/download.html) [Gyan release](https://github.com/GyanD/codexffmpeg/releases/tag/9.0.1)

## Distribution checklist

The bundled FFmpeg and FFprobe identify as Gyan Essentials 9.0.1. Keep the GPLv3 text and attribution. Before distributing binaries, obtain the exact corresponding source for the build, including relevant dependencies, modifications and build scripts. Provide it under a GPLv3 section 6 distribution method. For downloads, offer equivalent source access at no additional charge alongside the binaries. A generic upstream link alone is insufficient. Verify the matching source and build details before release. [GPLv3](https://www.gnu.org/licenses/gpl-3.0.en.html) [FFmpeg licensing](https://ffmpeg.org/legal.html)

THIRD_PARTY_LICENSES.txt lists the Windows runtime packages and collected notices. Confirm outstanding notices for alloc-stdlib, plist, selectors, webview2-com and webview2-com-sys against their upstream releases. Supply source access for MPL-covered components, including selectors, cssparser, dtoa-short and option-ext. [MPL 2.0](https://www.mozilla.org/en-US/MPL/2.0/) Review Microsoft's redistribution terms for the bundled WebView2 Evergreen Standalone Installer. The project owner still needs to select Rewind's own license. [WebView2 distribution](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)
