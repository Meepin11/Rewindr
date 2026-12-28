# Rewind 1.0.4-beta.2

Windows x64 beta candidate. The main change addresses overexposed recordings on Windows HDR displays. Output remains SDR for compatibility.

- Windows HDR displays use a linear scRGB capture path and GPU tone mapping to SDR BT.709. Changes to HDR mode or the Windows SDR white level restart capture. Live exposure still needs hardware verification.
- Standalone installation includes FFmpeg, FFprobe and the WebView2 offline installer. Existing local clips, favorites and compatible settings remain available.
- Settings → Application offers a manual GitHub release check and an optional startup check that defaults to off. GitHub receives your IP address when checking. Release notes appear in Rewind. Opening a release page, downloading and installing are separate user actions.
- Registered hotkeys have a second Windows delivery path for games that miss shortcut messages. The League of Legends focus issue remains open pending physical key tests.
- Theme previews spread from the selected swatch in about 620 ms. Windows reduced motion switches colors immediately.
- Settings → Appearance offers Default, Purple, OLED Black, Midnight, Forest and Light. Preview a selection and save it locally. The clip banner follows the saved theme.
- Capture tracks display remaps, waits for valid desktop frames and switches paths sooner after sustained black video. Diagnostics identify the recorded and foreground displays.
- Hardware probes use recording options. Failed AMF capture can retry using NV12 frames. Rewind can fall back to another supported GPU or CPU H.264.
- Shutdown gives pending exports time to finish before stopping media processes. Cache cleanup now matches specific temporary filenames.

## Verification

Automated Windows tests confirmed that the tone-mapping shader separates bright highlights and responds to the SDR white level. FFprobe confirmed limited-range BT.709 metadata in synthetic H.264 and HEVC exports. H.264 re-encoding also retained the tags.

Live HDR exposure, NVIDIA gameplay capture, AMD fallback, shutdown, offline installation and upgrades still need manual verification. Use a copy of existing data for upgrade testing. See [known limitations](docs/LIMITATIONS.md) and the [playtest checklist](docs/MANUAL_TESTS.md).
