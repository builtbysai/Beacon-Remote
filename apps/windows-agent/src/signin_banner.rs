//! ADR 0068: while one connection continues onto the owner's desktop, sharing stays visible there. The sign-in
//! worker's own Disable window lives on the sign-in desktop, so this draws a small always-on-top notice with Stop on
//! the owner's desktop ("Default"). Stop sets the same signal as the Disable window's Stop: the scope ends at once.
use crate::HostError;
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        StationsAndDesktops::{
            CloseDesktop, OpenDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW,
            DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
        },
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
        KillTimer, PeekMessageW, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage,
        BS_PUSHBUTTON, MSG, PM_REMOVE, SM_CXSCREEN, WM_COMMAND, WM_DESTROY, WM_QUIT, WM_TIMER,
        WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    },
};

const STOP_BUTTON: usize = 1;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// The words on the notice: who is connected, and that Stop ends it.
pub(crate) fn notice(controller: &str) -> String {
    let name: String = controller
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    format!("Beacon Remote: {name} is viewing and controlling this computer. Stop ends it now.")
}

/// A running notice; dropping it closes the window.
pub(crate) struct Banner {
    close: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Banner {
    pub(crate) fn show(controller: &str, stop: Arc<AtomicBool>) -> Result<Self, HostError> {
        let close = Arc::new(AtomicBool::new(false));
        let text = notice(controller);
        let owned_close = close.clone();
        let thread = std::thread::Builder::new()
            .name("signin-banner".into())
            .spawn(move || {
                let _ = run(&text, &stop, &owned_close);
                // Losing the notice must not leave sharing invisible: end the scope.
                if !owned_close.load(Ordering::Acquire) {
                    stop.store(true, Ordering::Release);
                }
            })?;
        Ok(Self {
            close,
            thread: Some(thread),
        })
    }
}

impl Drop for Banner {
    fn drop(&mut self) {
        self.close.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

thread_local! {
    static STOP: std::cell::RefCell<Option<Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND if w & 0xffff == STOP_BUTTON => {
            STOP.with(|stop| {
                if let Some(stop) = stop.borrow().as_ref() {
                    stop.store(true, Ordering::Release);
                }
            });
            unsafe { DestroyWindow(window) };
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

fn run(text: &str, stop: &Arc<AtomicBool>, close: &AtomicBool) -> Result<(), HostError> {
    unsafe {
        // This thread owns no windows yet, so it may move to the owner's desktop.
        let name = wide("Default");
        let desktop = OpenDesktopW(
            name.as_ptr(),
            0,
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
        );
        if desktop.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        struct Desktop(windows_sys::Win32::System::StationsAndDesktops::HDESK);
        impl Drop for Desktop {
            fn drop(&mut self) {
                unsafe {
                    CloseDesktop(self.0);
                }
            }
        }
        let desktop = Desktop(desktop);
        if SetThreadDesktop(desktop.0) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        STOP.with(|slot| *slot.borrow_mut() = Some(stop.clone()));
        let instance = GetModuleHandleW(null());
        let class = wide("BeaconRemote.OwnerDesktop.Notice");
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&definition);
        let width = 560;
        let left = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Beacon Remote").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_VISIBLE,
            left.max(0),
            8,
            width,
            86,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let label = wide(text);
        CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            label.as_ptr(),
            WS_CHILD | WS_VISIBLE,
            10,
            8,
            420,
            40,
            window,
            null_mut(),
            instance,
            null(),
        );
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("Stop").as_ptr(),
            WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON as u32,
            440,
            10,
            100,
            32,
            window,
            STOP_BUTTON as _,
            instance,
            null(),
        );
        SetTimer(window, 1, 200, None);
        let mut message: MSG = std::mem::zeroed();
        loop {
            if close.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
                KillTimer(window, 1);
                DestroyWindow(window);
            }
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                if message.message != WM_TIMER {
                    TranslateMessage(&message);
                }
                DispatchMessageW(&message);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::notice;

    #[test]
    fn the_notice_names_the_controller_and_strips_control_characters() {
        assert_eq!(
            notice("ann@example.com\r\n"),
            "Beacon Remote: ann@example.com is viewing and controlling this computer. Stop ends it now."
        );
        assert!(notice(&"x".repeat(500)).len() < 200);
    }
}
