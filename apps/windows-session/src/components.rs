//! Keeps Windows' components in memory for as long as this program runs.
//!
//! Capture, encoder and clipboard threads each start Windows' component system and let go of it when they end. When the
//! last one ends, Windows unloads its libraries. The `windows` crate keeps the address of screen capture's class for good,
//! so the next capture called into a library that was gone, and the program crashed. That happened when a lost
//! connection came back: one capture had ended and the next had not begun.
use std::sync::OnceLock;
use windows::Win32::System::Com::CoIncrementMTAUsage;

/// Called once at the start, and never undone: the program's end releases everything.
pub fn hold() -> windows::core::Result<()> {
    static HELD: OnceLock<windows::core::Result<()>> = OnceLock::new();
    HELD.get_or_init(|| unsafe { CoIncrementMTAUsage() }.map(|_| ()))
        .clone()
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows_capture::graphics_capture_api::GraphicsCaptureApi;

    // Without `hold` this ends the test program with an access violation when it runs alone.
    #[test]
    fn a_capture_after_the_last_one_ended_does_not_crash() {
        if std::env::var_os("BEACON_TEST_WITHOUT_HOLD").is_none() {
            super::hold().unwrap();
        }
        for _ in 0..3 {
            std::thread::spawn(|| unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
                let _ = GraphicsCaptureApi::is_cursor_settings_supported();
                CoUninitialize();
            })
            .join()
            .unwrap();
        }
    }
}
