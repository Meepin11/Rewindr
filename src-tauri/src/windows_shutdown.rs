//! Keep system error dialogs out of unattended capture and stop before media children.
use windows::Win32::System::Diagnostics::Debug::{
    GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, THREAD_ERROR_MODE,
};
use windows::Win32::System::Threading::{SetProcessShutdownParameters};

pub fn configure() {
    unsafe {
        // Children inherit this mode. Keep system error boxes out of unattended capture.
        SetErrorMode(THREAD_ERROR_MODE(GetErrorMode()) | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        // Windows shuts down higher levels first. Give Rewind time before default-level children.
        if let Err(e) = SetProcessShutdownParameters(0x280, 0) {
            tracing::warn!("could not set shutdown order: {e}");
        }
    }
}
