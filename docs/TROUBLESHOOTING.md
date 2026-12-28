# Troubleshooting

First step for almost anything: **Settings → Application → Copy info** copies a diagnostics summary (hardware, encoders, monitors, hotkey status, recorder state). **Open logs folder** shows the detailed log (`rewind.log`, kept for two weeks).

| Problem | What to do |
|---|---|
| **A hotkey does nothing / banner says a hotkey doesn't work** | Another program owns that combination (NVIDIA/AMD overlays and other recorders commonly use Alt+F8–F10). Choose a different one in Settings → Hotkeys. Rewind says "Active" next to hotkeys that registered successfully. |
| **Hotkeys don't work inside one particular game** | Compare the result in game and after Alt+Tab. Check the Library, the game and overlay bindings, and the last recorded shortcut stage in the logs. Try another binding or borderless mode. Rewind uses standard user permissions. |
| **"No clip saved: Rewind isn't recording"** | Recording is paused, off, or recovering. The sidebar and tray show the state; resume from the tray or Settings → Replay buffer. |
| **Clip is shorter than I asked** | The buffer hadn't filled yet, or capture restarted (monitor change, driver reset, sleep). The notification says how much was available. Clips never silently join footage across a restart. |
| **Clip failed: save drive isn't connected / not enough space** | Reconnect the drive or free space. Rewind never saves somewhere else without asking. Nothing already on the drive is touched. |
| **Black video** | Rewind now notices a solid-black picture after about 15 seconds, tries a different capture method automatically. If clips are still black: protected (DRM) content or a secure window cannot be captured; exclusive-fullscreen games with unusual overlays may also capture black, so try borderless/windowed fullscreen. On a laptop with two graphics chips, make sure the game and Rewind use the same one. Compare the clip-time foreground display with the capture display in the logs. Redact personal paths and game names before sharing excerpts. |
| **High CPU use while recording** | Check the encoder in Settings → Recording is a GPU one (NVENC/AMF/Quick Sync), not "CPU". If you record below your monitor's resolution, keep **Resize on the graphics card** on. Recording at **Auto (native)** is the lightest. |
| **Audio is delayed or early** | Settings → Audio → Sync adjustment. Positive delays the audio. Most PCs need 0. |
| **No game audio / mic missing** | Pick the correct device in Settings → Audio (Windows default is used otherwise). If a device is unplugged, Rewind waits and reconnects. |
| **A video in my library won't play** | The player offers "Convert for playback" (makes a temporary copy; your original is untouched). |
| **Library is missing videos** | Settings → Library → Rescan. Only your clips folder is scanned. Damaged/unsupported files are skipped (shown as a count). |
| **Monitor not listed / wrong monitor recorded** | Settings → Monitors. If the chosen monitor is turned off, Rewind records the primary one and tells you; it switches back when the monitor returns. |
| **Recording stops after sleep / driver reset** | Rewind detects stalled capture within ~6 seconds and restarts it automatically. The "restarts" count appears in Settings → Replay buffer. If it keeps failing, update your graphics driver. |
| **Installer asks to install WebView2** | Windows 11 includes it. On older Windows 10 the installer fetches Microsoft's small WebView2 runtime once (the only online step). |

If something still fails, send the copied diagnostics text; it contains no personal files or account details.
