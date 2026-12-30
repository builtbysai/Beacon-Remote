//! Keeps this computer from falling asleep while somebody uses it from elsewhere (ADR 0124). Windows counts only its own
//! keyboard and mouse as use. Nothing is held once the value is dropped or the program ends, and a person's own Sleep, a
//! closed lid and an empty battery still win.
#[cfg(windows)]
pub struct Awake {
    request: windows_sys::Win32::Foundation::HANDLE,
}
// SAFETY: a handle belongs to the process, not to the thread that made it.
#[cfg(windows)]
unsafe impl Send for Awake {}
#[cfg(windows)]
unsafe impl Sync for Awake {}

#[cfg(windows)]
impl Awake {
    /// The screen stays on: somebody is looking at it. A screen that is off cannot be captured.
    pub fn showing() -> Self {
        use windows_sys::Win32::System::Power::PowerRequestDisplayRequired;
        Self::hold(&[PowerRequestDisplayRequired])
    }
    /// The screen may go off, the computer goes on: files, a terminal.
    pub fn working() -> Self {
        Self::hold(&[])
    }
    fn hold(more: &[i32]) -> Self {
        use windows_sys::Win32::System::{
            Power::{
                PowerCreateRequest, PowerRequestExecutionRequired, PowerRequestSystemRequired,
                PowerSetRequest,
            },
            SystemServices::POWER_REQUEST_CONTEXT_VERSION,
            Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0},
        };
        let mut reason: Vec<u16> = "Beacon Remote is in use"
            .encode_utf16()
            .chain([0])
            .collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        // SAFETY: Windows copies the reason. A request it does not give is an invalid handle, which the calls refuse.
        let request = unsafe { PowerCreateRequest(&context) };
        for kind in [PowerRequestSystemRequired, PowerRequestExecutionRequired]
            .iter()
            .chain(more)
        {
            unsafe { PowerSetRequest(request, *kind) };
        }
        Self { request }
    }
}
#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: made above, closed once; its requests end with it.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.request) };
    }
}

/// Linux: not done yet.
#[cfg(not(windows))]
pub struct Awake;
#[cfg(not(windows))]
impl Awake {
    pub fn showing() -> Self {
        Self
    }
    pub fn working() -> Self {
        Self
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_grants_the_request() {
        for awake in [Awake::working(), Awake::showing()] {
            assert_ne!(
                awake.request,
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE
            );
        }
    }
}
