//! The "clip saved" chime: the bundled default, or a sound the user picked.
//!
//! Windows' PlaySound only understands WAV, so a picked file (mp3, ogg, flac, m4a, aac, wma, opus...) is converted once
//! with the bundled FFmpeg into a short WAV inside Rewind's data folder and that copy is what gets played. The original
//! file is never touched or needed again.

use std::path::{Path, PathBuf};

/// Longest sound kept; a chime, not a song.
const MAX_SECONDS: &str = "10";
/// Refuse absurd inputs (an hour-long podcast) before FFmpeg even starts.
const MAX_INPUT_BYTES: u64 = 200 * 1024 * 1024;

static DEFAULT_SOUND: &[u8] = include_bytes!("../assets/clip.wav");

/// Where the converted custom sound lives.
pub fn custom_path(data_dir: &Path) -> PathBuf {
    data_dir.join("clip-sound.wav")
}

/// Convert any audio file FFmpeg can read into `dst` (16-bit stereo WAV, at most 10 seconds).
pub fn convert(ffmpeg: &Path, src: &Path, dst: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(src).map_err(|_| "That file doesn't exist any more.".to_string())?;
    if !meta.is_file() {
        return Err("Choose a sound file.".into());
    }
    if meta.len() > MAX_INPUT_BYTES {
        return Err("That file is too big for a chime. Pick a short sound.".into());
    }
    let part = dst.with_extension("wav.part");
    let out = crate::ffmpeg::output(crate::ffmpeg::command(ffmpeg)
        .args(["-v", "error", "-y", "-t", MAX_SECONDS, "-protocol_whitelist", "file,pipe", "-i"])
        .arg(src)
        .args(["-vn", "-ar", "44100", "-ac", "2", "-c:a", "pcm_s16le", "-f", "wav"])
        .arg(&part))
        .map_err(|e| format!("Couldn't run FFmpeg: {e}"))?;
    let size = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if !out.status.success() || size < 1000 {
        let _ = std::fs::remove_file(&part);
        return Err("Rewind couldn't read any sound from that file. Try an MP3 or WAV.".into());
    }
    std::fs::rename(&part, dst).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Couldn't save the sound: {e}")
    })
}

/// Play `custom` if given and present, otherwise the built-in chime. Returns immediately.
pub fn play(custom: Option<&Path>) {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT};
    unsafe {
        match custom.filter(|p| p.is_file()) {
            Some(p) => {
                let w: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
                let _ = PlaySoundW(PCWSTR(w.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
            }
            None => {
                let _ = PlaySoundW(PCWSTR(DEFAULT_SOUND.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a tone in several formats with FFmpeg and checks each converts to a playable WAV.
    #[test]
    fn converts_common_audio_formats() {
        let Some(ff) = crate::ffmpeg::locate("ffmpeg") else { return };
        let d = tempfile::tempdir().unwrap();
        let mut converted = 0;
        for (ext, codec) in [("mp3", "libmp3lame"), ("ogg", "libvorbis"), ("flac", "flac"), ("m4a", "aac"), ("wav", "pcm_s16le")] {
            let src = d.path().join(format!("tone.{ext}"));
            let ok = crate::ffmpeg::command(&ff)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=880:duration=1", "-c:a", codec])
                .arg(&src)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                continue; // this FFmpeg build lacks that encoder
            }
            let dst = d.path().join(format!("out-{ext}.wav"));
            convert(&ff, &src, &dst).unwrap_or_else(|e| panic!("{ext}: {e}"));
            let b = std::fs::read(&dst).unwrap();
            assert_eq!(&b[..4], b"RIFF", "{ext}");
            assert!(b.len() > 100_000, "{ext}: about a second of 44.1k stereo");
            converted += 1;
        }
        assert!(converted >= 2, "at least wav and one compressed format should be testable");
    }

    #[test]
    fn long_files_are_cut_and_garbage_is_refused() {
        let Some(ff) = crate::ffmpeg::locate("ffmpeg") else { return };
        let d = tempfile::tempdir().unwrap();
        let long = d.path().join("long.wav");
        let _ = crate::ffmpeg::command(&ff).args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=30"]).arg(&long).status();
        let dst = d.path().join("o.wav");
        convert(&ff, &long, &dst).unwrap();
        let len = std::fs::metadata(&dst).unwrap().len();
        assert!(len < 44100 * 4 * 11, "cut to 10 s, got {len} bytes");
        let junk = d.path().join("notes.mp3");
        std::fs::write(&junk, b"this is not audio at all").unwrap();
        assert!(convert(&ff, &junk, &d.path().join("j.wav")).is_err());
        assert!(!d.path().join("j.wav.part").exists() && !d.path().join("j.wav").exists());
        assert!(convert(&ff, &d.path().join("missing.mp3"), &dst).is_err());
    }
}
