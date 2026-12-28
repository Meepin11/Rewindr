# First launch guide

## 1. Setup (about 30 seconds)
When Rewind opens for the first time it asks four quick things:
1. **Welcome** – just read and continue.
2. **Clips folder** – where clips are saved. Choose a writable folder on a local drive, including a USB drive. Rewind creates a sub-folder for each game inside it. Videos already in this folder (from Medal, OBS...) will appear in your Library.
3. **Recording** – choose the screen you game on (if you have several). Rewind picked good defaults: your screen's native resolution, 60 FPS, your graphics card's hardware encoder. You can also switch on your microphone here.
4. **Hotkeys** – the default shortcuts:
   - `Alt+F8` save the last 1 minute
   - `Alt+F9` save the last 2 minutes
   - `Alt+F10` save the last 5 minutes
   - `Ctrl+Alt+F8` save the last 30 seconds

   If Windows cannot register a shortcut, check the warning in **Settings → Hotkeys**. Choose another combination or release the conflicting binding and save again.

## 2. Check it's recording
The top bar shows a green dot and "Recording · N s buffered". The sidebar shows your resolution, frame rate and encoder. If it says anything else, a banner explains the problem and what to do.

## 3. Save your first clip
Play for a bit, then press a hotkey. You'll hear a short chime (can be turned off) and, a few seconds later, a notification says the clip is saved. Open **Library** to watch it.

## 4. Save moments that haven't finished yet
In **Settings → Hotkeys** each shortcut has "…and keep recording after the key press". Set it to e.g. 15 seconds and Rewind saves the 60 seconds before *and* 15 seconds after your key press as one clip. A card in the corner counts down while it's still recording.

## 5. Everyday use
- Closing the window keeps Rewind recording from the tray. Click the tray icon to reopen it.
- Right-click the tray icon to save a clip, pause/resume recording, open your clips folder, or quit.
- Right-click any clip in the Library to play, rename, show in File Explorer, copy its path, or delete it (deleted clips go to the Recycle Bin).
- Turn on **Start Rewind with Windows** in **Settings → Application** if you want it always ready.

## Good to know
- Rewind records the monitor you chose, not individual windows. If you switch monitors, the replay buffer starts fresh so a clip never mixes two screens.
- Protected video (some streaming/DRM content) may appear black; that's a Windows restriction.
- If a game runs "as administrator", Windows may not deliver your hotkeys to Rewind. Run Rewind as administrator too in that case.
