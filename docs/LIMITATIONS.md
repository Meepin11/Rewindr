# Known limitations for 1.0.4-beta.2

## Pending hardware verification

- League of Legends can miss all global shortcuts while focused. Alt+F8 worked after Alt+Tab on an earlier build. The new fallback needs gameplay verification, including duplicate checks and tray mode. The Library shows whether a clip actually saved.

- Windows HDR capture requires DXGI floating-point desktop duplication and a working D3D11 compute and video pipeline. If unavailable, capture can fail. Live exposure, HDR switching and GPU performance are pending verification. Output is SDR.
- One NVIDIA tester reported saved clips showing a black screen or desktop instead of gameplay, including Apex Legends. The capture changes have automated coverage. Live gameplay remains unverified.
- One AMD tester reported AMF failures. Driver compatibility, the native texture path and fallback on AMD still need testing. Intel Quick Sync and hybrid graphics also need verification.
- A tester reported an FFmpeg dialog blocking Windows shutdown. The new bounded cleanup needs a real shutdown and sign-out check. An export still running at the deadline can be interrupted.
- The candidate needs clean offline installation, upgrade, Windows 10, sleep/wake, hot-plug, external storage and display scaling checks. See the [manual checklist](MANUAL_TESTS.md).

**By design / platform limits**
- Records whole monitors, not individual windows.
- Protected (DRM) content, secure desktops (UAC prompts, lock screen) capture as black or pause capture; Rewind never claims otherwise.
- Hotkeys: Windows delivers them only if no other program owns the combination, and not to/through elevated (administrator) apps unless Rewind is elevated too. Rewind reports registration failures but can't see inside every game's own input handling.
- The built-in player uses the system's video decoder: some formats (e.g. HEVC without Windows' HEVC extension) need the one-click "Convert for playback".
- Clips start up to ~1 second *earlier* than the exact requested moment (they begin on a keyframe so no re-encoding is needed); buffer gaps, restarts and a short recording history can reduce the duration.
- The audio/video sync compensation is based on earlier development tests. Other systems may need the Audio → Sync adjustment slider.
- Scaling below the monitor's resolution without the GPU resizer (fallback mode) costs noticeable CPU; recording at native resolution is the lightest.
- Use local drives for the replay buffer, library and sounds. Network drives and UNC paths are unsupported.
- The editor trims only (start/end). There is no picture crop yet. Trimming re-encodes the video (GPU encoder, high quality) and copies the audio. "Replace original" is permanent.
- The clip-saved banner and sound are shown only while Rewind is running; the banner is a separate click-through window and can't appear over some exclusive-fullscreen games.

## Voice commands
- Uses the Windows speech recognizer built into Windows, offline. It listens to the Windows **default** microphone, not the one chosen for recording. Needs the speech recognizer for your Windows language (English is included by default).
- Short or common phrases trigger by accident; Rewind requires at least two words. A phrase of unusual words or names may not be learnable.
- Loud game or voice-chat audio near the microphone can hide your voice or, rarely, cause a false trigger. Headset microphones work best.
- Voice accuracy varies with the recognizer, room noise and microphone.
