//! Real speech recognition test: Windows' own text-to-speech records the phrases to WAV files, which are fed to the
//! recognizer in place of a microphone. Skips itself where there is no speech engine.
#![cfg(windows)]

use parking_lot::Mutex;
use rewind_lib::voice::{Command, Listener, Source};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn say(dir: &Path, name: &str, text: &str) -> Option<PathBuf> {
    let wav = dir.join(format!("{name}.wav"));
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.SetOutputToWaveFile('{}'); $s.Speak('{}'); $s.Dispose()",
        wav.display(),
        text
    );
    let ok = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().ok()?.success();
    ok.then_some(wav)
}

fn heard(cmds: &[Command], wav: PathBuf) -> Option<Vec<String>> {
    let got = Arc::new(Mutex::new(Vec::<String>::new()));
    let g = got.clone();
    let mut l = Listener::start(cmds.to_vec(), Source::File(wav), Arc::new(move |id| g.lock().push(id.to_string()))).ok()?;
    l.wait_finished();
    let v = got.lock().clone();
    Some(v)
}

#[test]
fn recognises_assigned_phrases_and_ignores_other_speech() {
    let dir = tempfile::tempdir().unwrap();
    let cmds = vec![
        Command { id: "short".into(), phrase: "rewind clip that".into() },
        Command { id: "long".into(), phrase: "save the last five minutes".into() },
    ];
    let Some(a) = say(dir.path(), "a", "rewind clip that") else { return };
    let Some(b) = say(dir.path(), "b", "save the last five minutes") else { return };
    let Some(c) = say(dir.path(), "c", "the weather is really nice today and I like pizza") else { return };
    let Some(ra) = heard(&cmds, a) else {
        eprintln!("no speech engine; skipping");
        return;
    };
    eprintln!("a -> {ra:?}");
    assert_eq!(ra, vec!["short".to_string()]);
    assert_eq!(heard(&cmds, b).unwrap(), vec!["long".to_string()]);
    assert!(heard(&cmds, c).unwrap().is_empty(), "unrelated speech must not trigger a clip");
}

/// Needs a working microphone and speech engine, so it only runs when asked: `cargo test --test voice -- --ignored`.
#[test]
#[ignore]
fn opens_the_default_microphone() {
    let cmds = vec![Command { id: "a".into(), phrase: "clip that".into() }];
    let l = Listener::start(cmds, Source::DefaultMic, Arc::new(|_| {}));
    assert!(l.is_ok(), "{:?}", l.err());
    std::thread::sleep(std::time::Duration::from_millis(800));
}
