# Contributing to Rewind

Start with a focused issue or a [playtest](docs/MANUAL_TESTS.md). For Windows development, follow the [build instructions](README.md) with a disposable clips folder and a separate replay buffer. The recorder can start when the app opens.

## Where to help

- **Linux** — Prototype capture with PipeWire and the desktop portal. Document permission prompts, audio routing and global shortcuts on Wayland and X11.
- **macOS** — Explore ScreenCaptureKit, system audio and screen recording permissions. Test a short replay on Apple silicon and document the capture requirements.
- **Translations** — Identify hard-coded strings, propose local language catalogs and test longer labels, plural forms and keyboard navigation. Keep translations available offline.
- **Hardware and accessibility** — Compare HDR and SDR clips, test AMD fallback and multi-monitor capture, or check focus, contrast and reduced motion across all six themes.

The ports are proposals. Start with a design issue describing how a new backend would preserve local storage, user consent and Windows behavior.

## Submitting a change

1. Describe the behavior you want to change and how to reproduce it.
2. Keep changes focused. Preserve old settings, local favorites and recorded files. Keep capture, playback and the interface functional offline.
3. Run the affected checks. Use `npm run build` for the frontend and `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib` for Rust. Run the `engine` integration tests when changing the clip pipeline.
4. Describe the tested Windows version, GPU, driver, capture mode and encoder where relevant. Separate automated results from hardware observations. Use the [manual checklist](docs/MANUAL_TESTS.md) for release testing.

## Report a playtest

Record only what you observed. Use **Partial** for mixed results, **Skip** for an intentional omission and **Not Tested** for checks you haven’t run. Export before shutdown and again after restarting. Review the Markdown report for private details, then include the relevant test IDs and results in your issue.

For a bug report, copy diagnostics from Settings → Application. Remove personal paths, game names, identifiers and any credentials before sharing. Logs may include full command lines. Use synthetic examples or a short, non-sensitive clip with permission to share it.

Keep installers, binaries, local notes, build caches, settings, database files and recordings out of changes. Include the license and provenance for any new third-party code or assets. See [third-party notices](THIRD_PARTY_NOTICES.md).

Contributions to Rewind are licensed under [GPL-3.0-or-later](LICENSE).
