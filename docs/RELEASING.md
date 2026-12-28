# Windows x64 beta packaging

Before packaging, confirm the intended public repository in `src-tauri/src/updates.rs` and the privacy notice. Check the default offline behavior and the optional GitHub release lookup separately. Verify release notes and the browser link once a public release exists.

The candidate is 1.0.4-beta.2. Keep the existing application identifier for upgrades. Align the three manifests and both lockfiles. Build from a clean copy with the media tools identified in [third-party notices](../THIRD_PARTY_NOTICES.md). Use npm run build:installer on Windows with the MSVC toolchain. Tauri can download NSIS and the WebView2 standalone installer at build time. The offline installer is written to src-tauri/target/release/bundle/nsis/.

Use the new installer only. Stage a new public source directory with `node scripts/stage-source.mjs release/public-source`. Review its contents and check `git ls-files -ci --exclude-standard` in a Git checkout for tracked exclusions. Historical releases, signatures, caches, credentials, profiles and developer notes are outside the public source tree. Verify the installer hash and contents, then follow the [manual checks](MANUAL_TESTS.md) on a disposable offline machine.

## Distribution gates

- Rewind uses [GPL-3.0-or-later](../LICENSE). Confirm copyright notices before distribution. Claude generated the logo and default notification sound for Rewind. Confirm the applicable service terms and any third-party inputs before distribution. Document any human edits and the scope of the approved license.
- Complete the third-party review in [third-party notices](../THIRD_PARTY_NOTICES.md). Obtain the corresponding FFmpeg source including static dependencies and build scripts. If unavailable, create a documented replacement build with complete sources, then rebuild and retest the installer. Offer the sources with the binary download.
- Review the offline Windows tests and any outstanding hardware problems. Confirm WebView2 redistribution terms. Decide whether to sign the installer before computing the final hash. Obtain explicit publication approval.
