//! Beacon Remote's own windows answer to the person at the computer, not to the person connected to it (ADR 0095).
//!
//! What a connected person types and clicks is marked as it enters Windows. A window that asks for permission, changes
//! access or picks a folder drops marked presses, so nobody can allow their own request.
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::*,
};

/// Carried by every press and key a connected person sends.
pub const FROM_AFAR: usize = 0x4252_4146;

/// True for a press that must not reach one of our windows. Letting go always passes, so nothing stays held, and the
/// window can still be moved aside or minimized to reach what is under it.
fn refused(message: u32, wparam: WPARAM, extra: usize) -> bool {
    if extra != FROM_AFAR {
        return false;
    }
    match message {
        WM_NCLBUTTONDOWN => !matches!(wparam as u32, HTCAPTION | HTMINBUTTON),
        WM_NCLBUTTONDBLCLK | WM_NCRBUTTONDOWN | WM_NCRBUTTONDBLCLK | WM_NCMBUTTONDOWN
        | WM_NCMBUTTONDBLCLK => true,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN
        | WM_MBUTTONDBLCLK | WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => true,
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        _ => false,
    }
}

unsafe extern "system" fn read(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = &mut *(lparam as *mut MSG);
        if refused(
            message.message,
            message.wParam,
            GetMessageExtraInfo() as usize,
        ) {
            message.message = WM_NULL;
            message.wParam = 0;
            message.lParam = 0;
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Covers every window of the calling thread, also dialogs of Windows it opens, for as long as the thread lives.
pub fn local_only() -> std::io::Result<()> {
    let hook = unsafe {
        SetWindowsHookExW(
            WH_GETMESSAGE,
            Some(read),
            std::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
    if hook.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connected_person_cannot_press_our_buttons_but_the_person_here_can() {
        for press in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_KEYDOWN, WM_SYSKEYDOWN] {
            assert!(refused(press, 0, FROM_AFAR));
            assert!(!refused(press, 0, 0));
        }
        // The close button declines or hides; only moving aside and minimizing are theirs.
        assert!(refused(WM_NCLBUTTONDOWN, HTCLOSE as usize, FROM_AFAR));
        assert!(!refused(WM_NCLBUTTONDOWN, HTCAPTION as usize, FROM_AFAR));
        // Nothing stays held.
        assert!(!refused(WM_LBUTTONUP, 0, FROM_AFAR));
        assert!(!refused(WM_KEYUP, 0, FROM_AFAR));
    }
}
