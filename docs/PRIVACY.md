# Rewind privacy

Recording, editing, playback and settings work offline. Rewind stores your clips and replay buffer on your PC. It has no accounts, advertising, analytics or telemetry.

## Optional GitHub connections

Rewind checks for updates only when you select **Check for Updates** in **Settings → Application** or start Rewind with **Check for Updates on Startup** enabled. The startup setting defaults to off, including for older settings files. Save changes to apply it on the next launch.

The checker requests public release metadata over HTTPS from GitHub's Releases API. **GitHub receives your IP address** and standard connection information, including the app name in the request header. Rewind sends no account credentials, cookies, device identifiers, hardware details, installed version, filenames, clips, game activity or diagnostics. Version comparisons happen locally.

Rewind displays release notes as plain text. It never downloads, runs or installs an update. Choosing **Open GitHub release page** opens that release in your default browser. Your browser's settings and GitHub's privacy policy apply to that visit.

## Development builds

The intended repository is `Meepin11/Rewind`. Until it is public and has releases, the checker may report an unavailable repository or an empty release list. This does not affect local features. Developers can change the repository in the `REPOSITORY` constant in `src-tauri/src/updates.rs` before packaging.
