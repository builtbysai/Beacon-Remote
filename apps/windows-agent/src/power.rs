//! What an owner can do to this computer without connecting to it (ADR 0102): lock it, let it sleep, sign out.
//! Restarting is in `restart_this_computer` (ADR 0043).

/// Whether Windows can sleep here at all. Virtual machines and some desktops cannot.
#[cfg(windows)]
pub fn can_sleep() -> bool {
    capabilities().is_some_and(|can| can.SystemS1 || can.SystemS2 || can.SystemS3 || can.AoAc)
}

/// Whether this computer sleeps with its screen off and its network on (modern standby). Windows does not tell services
/// about that sleep as it does about the older one (seen on the lab laptop, December 30).
#[cfg(windows)]
pub fn sleeps_connected() -> bool {
    capabilities().is_some_and(|can| can.AoAc)
}

#[cfg(windows)]
fn capabilities() -> Option<windows_sys::Win32::System::Power::SYSTEM_POWER_CAPABILITIES> {
    let mut can = Default::default();
    unsafe { windows_sys::Win32::System::Power::GetPwrCapabilities(&mut can) }.then_some(can)
}

/// Does what the owner asked; anything else is ignored. Nothing is forced: a program with unsaved work can still hold up
/// signing out, as it can when a person there signs out.
#[cfg(windows)]
pub fn act(action: &str) {
    use windows_sys::Win32::System::Shutdown::{ExitWindowsEx, EWX_LOGOFF};
    match action {
        "lock" => crate::lock_workstation(),
        // Returns when the computer is awake again, so not on the thread that reports presence.
        "sleep" if can_sleep() => {
            std::thread::spawn(sleep);
        }
        "signout" => {
            unsafe { ExitWindowsEx(EWX_LOGOFF, 0) };
        }
        _ => {}
    }
}

#[cfg(windows)]
fn sleep() {
    use windows_sys::Win32::{
        System::Power::SetSuspendState,
        UI::WindowsAndMessaging::{PostMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND},
    };
    if capabilities().is_some_and(|can| can.AoAc) {
        // Such a computer sleeps when its screen goes off, and refuses the call below or hibernates.
        const OFF: isize = 2;
        unsafe { PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, OFF) };
        return;
    }
    if allow_shutdown() {
        unsafe { SetSuspendState(false, false, false) };
    }
}

/// Every signed-in person may let Windows sleep, but a program has to switch that right on first.
#[cfg(windows)]
fn allow_shutdown() -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_SUCCESS},
        Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
            TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return false;
        }
        let mut wanted = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        wanted.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let allowed = LookupPrivilegeValueW(
            std::ptr::null(),
            SE_SHUTDOWN_NAME,
            &mut wanted.Privileges[0].Luid,
        ) != 0
            && AdjustTokenPrivileges(
                token,
                0,
                &wanted,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            && GetLastError() == ERROR_SUCCESS;
        CloseHandle(token);
        allowed
    }
}

#[cfg(not(windows))]
pub fn act(_: &str) {}

#[cfg(all(test, windows))]
mod tests {
    // Locking, sleeping and signing out are tried on a test computer, not here.
    #[test]
    fn the_right_to_sleep_can_be_switched_on() {
        assert!(super::allow_shutdown());
    }
    #[test]
    fn an_unknown_request_does_nothing() {
        super::act("shutdown");
        super::act("");
    }
}
