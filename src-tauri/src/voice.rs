//! Voice commands: say a phrase you chose ("clip that") and the matching hotkey's clip is saved.
//!
//! Uses the speech recognizer that ships with Windows (SAPI), fully offline: no audio leaves the PC and nothing is
//! downloaded. The recognizer is given a tiny grammar made only of the user's phrases, one rule per hotkey, which is far
//! more reliable (and cheaper) than general dictation: it just decides "which of these phrases, if any, was that?".

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// A phrase that triggers the hotkey `id`.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub id: String,
    pub phrase: String,
}

/// Where the recognizer listens. `File` exists for tests (feed a recording instead of the microphone).
#[derive(Debug, Clone)]
pub enum Source {
    DefaultMic,
    File(PathBuf),
}

pub type OnMatch = Arc<dyn Fn(&str) + Send + Sync>;

/// Lower-case, letters/digits/apostrophes only, single spaces. `None` if nothing usable remains.
pub fn normalize_phrase(p: &str) -> Option<String> {
    let cleaned: String = p
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    }
}

/// Why a phrase is a bad idea, or `None` if fine. Short phrases trigger on everyday talking.
pub fn phrase_problem(p: &str) -> Option<String> {
    let Some(n) = normalize_phrase(p) else {
        return Some("Type the words you'll say, for example \"clip that\".".into());
    };
    let words = n.split(' ').count();
    if words < 2 {
        return Some("Use at least two words (for example \"clip that\"), otherwise normal talking will set it off.".into());
    }
    if words > 6 {
        return Some("Keep it to six words or fewer.".into());
    }
    None
}

pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Phrases the engine could not learn (usually an unknown word), in the user's own spelling.
    pub rejected: Vec<String>,
}

impl Listener {
    /// Starts listening. Returns once the recognizer is ready (or has failed), so errors can be shown right away.
    pub fn start(commands: Vec<Command>, source: Source, on_match: OnMatch) -> Result<Listener, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || imp::run(commands, source, on_match, stop2, tx))
            .map_err(|e| e.to_string())?;
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Ok(rejected)) => Ok(Listener { stop, thread: Some(thread), rejected }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err("The speech recognizer didn't start in time.".into())
            }
        }
    }

    /// Blocks until the input ends (only meaningful for `Source::File`).
    pub fn wait_finished(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::{Interface, IUnknown, PCWSTR};
    use windows::Win32::Media::Speech::*;
    use windows::Win32::System::Com::*;

    type Ready = std::sync::mpsc::Sender<Result<Vec<String>, String>>;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// SAPI event bit for event id `e` (adds the two "valid event" flag bits SAPI requires).
    fn interest(e: SPEVENTENUM) -> u64 {
        (1u64 << e.0) | (1u64 << 30) | (1u64 << 33)
    }

    struct Setup {
        reco: ISpRecognizer,
        ctx: ISpRecoContext,
        _grammar: ISpRecoGrammar,
        rejected: Vec<String>,
    }

    unsafe fn setup(commands: &[Command], source: &Source) -> Result<Setup, String> {
        let reco: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)
            .map_err(|_| "Windows' speech recognizer isn't installed for your language (Settings > Time & language > Speech).".to_string())?;
        match source {
            Source::DefaultMic => {
                let audio: IUnknown = CoCreateInstance(&SpMMAudioIn, None, CLSCTX_ALL).map_err(|e| format!("Couldn't open the microphone: {e}"))?;
                reco.SetInput(&audio, true).map_err(|e| format!("Couldn't use the microphone for voice commands: {e}"))?;
            }
            Source::File(p) => {
                let st: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
                let w = wide(&p.to_string_lossy());
                st.BindToFile(PCWSTR(w.as_ptr()), SPFM_OPEN_READONLY, None, None, 0).map_err(|e| format!("Couldn't open {}: {e}", p.display()))?;
                reco.SetInput(&st, true).map_err(|e| e.to_string())?;
            }
        }
        let ctx = reco.CreateRecoContext().map_err(|e| e.to_string())?;
        ctx.SetNotifyWin32Event().map_err(|e| e.to_string())?;
        let mask = interest(SPEI_RECOGNITION) | interest(SPEI_END_SR_STREAM);
        ctx.SetInterest(mask, mask).map_err(|e| e.to_string())?;
        let grammar = ctx.CreateGrammar(1).map_err(|e| e.to_string())?;

        let mut rejected = Vec::new();
        let mut added = 0;
        for (i, c) in commands.iter().enumerate() {
            let Some(norm) = normalize_phrase(&c.phrase) else { continue };
            let name = wide(&format!("cmd{i}"));
            let mut state = SPSTATEHANDLE(std::ptr::null_mut());
            let attrs = (SPRAF_TopLevel.0 | SPRAF_Active.0 | SPRAF_Dynamic.0) as u32;
            let r = grammar
                .GetRule(PCWSTR(name.as_ptr()), (i + 1) as u32, attrs, true, &mut state)
                .and_then(|_| {
                    let (p, sep) = (wide(&norm), wide(" "));
                    grammar.AddWordTransition(state, SPSTATEHANDLE(std::ptr::null_mut()), PCWSTR(p.as_ptr()), PCWSTR(sep.as_ptr()), SPWT_LEXICAL, 1.0, std::ptr::null())
                });
            match r {
                Ok(()) => added += 1,
                Err(e) => {
                    tracing::warn!("voice: couldn't add phrase {:?}: {e}", c.phrase);
                    rejected.push(c.phrase.clone());
                }
            }
        }
        if added == 0 {
            return Err("None of the voice phrases could be learned. Try plainer words.".into());
        }
        grammar.Commit(0).map_err(|e| format!("Couldn't load the voice phrases: {e}"))?;
        grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE).map_err(|e| e.to_string())?;
        reco.SetRecoState(SPRST_ACTIVE).map_err(|e| e.to_string())?;
        Ok(Setup { reco, ctx, _grammar: grammar, rejected })
    }

    pub fn run(commands: Vec<Command>, source: Source, on_match: OnMatch, stop: Arc<AtomicBool>, ready: Ready) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let s = match setup(&commands, &source) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    CoUninitialize();
                    return;
                }
            };
            let _ = ready.send(Ok(s.rejected.clone()));
            let is_file = matches!(source, Source::File(_));

            'outer: while !stop.load(Ordering::SeqCst) {
                let _ = s.ctx.WaitForNotifyEvent(200);
                loop {
                    let mut ev = SPEVENT::default();
                    let mut fetched = 0u32;
                    if s.ctx.GetEvents(1, &mut ev, &mut fetched).is_err() || fetched == 0 {
                        break;
                    }
                    let id = ev._bitfield & 0xFFFF;
                    if id == SPEI_END_SR_STREAM.0 {
                        if is_file {
                            break 'outer;
                        }
                    } else if id == SPEI_RECOGNITION.0 && ev.lParam.0 != 0 {
                        // The event owns one reference to the result object; wrapping it releases it on drop.
                        let unk = IUnknown::from_raw(ev.lParam.0 as *mut core::ffi::c_void);
                        if let Ok(res) = unk.cast::<ISpRecoResult>() {
                            if let Ok(p) = res.GetPhrase() {
                                let rule = (*p).Base.Rule;
                                CoTaskMemFree(Some(p as *const core::ffi::c_void));
                                // Low-confidence guesses are what everyday speech looks like to a tiny grammar: ignore them.
                                if rule.Confidence >= 0 {
                                    if let Some(c) = commands.get((rule.ulId as usize).wrapping_sub(1)) {
                                        tracing::info!("voice: heard {:?} (confidence {})", c.phrase, rule.Confidence);
                                        on_match(&c.id);
                                    }
                                } else {
                                    tracing::debug!("voice: ignored a low-confidence match");
                                }
                            }
                        }
                    }
                }
            }
            let _ = s.reco.SetRecoState(SPRST_INACTIVE);
            drop(s);
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn run(_: Vec<Command>, _: Source, _: OnMatch, _: Arc<AtomicBool>, ready: std::sync::mpsc::Sender<Result<Vec<String>, String>>) {
        let _ = ready.send(Err("Voice commands need Windows.".into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_are_normalised_and_checked() {
        assert_eq!(normalize_phrase("  Rewind, CLIP that!! ").as_deref(), Some("rewind clip that"));
        assert_eq!(normalize_phrase("don't miss it").as_deref(), Some("don't miss it"));
        assert_eq!(normalize_phrase("?!"), None);
        assert!(phrase_problem("clip").is_some());
        assert!(phrase_problem("").is_some());
        assert!(phrase_problem("one two three four five six seven").is_some());
        assert!(phrase_problem("clip that").is_none());
    }
}
