//! Privacy mode for the one console connection (owner's desktop only): the local keyboard and mouse are blocked and
//! the local monitor shows a dark panel saying the
//! computer is being used remotely, while the viewer keeps seeing the real desktop. The panel is excluded from screen
//! capture (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004+), click-through and never takes focus, so the viewer's own
//! input reaches the windows under it.
//!
//! It never outlives what it stands for: it closes when the viewer turns it off, on any desktop switch (Ctrl+Alt+Del,
//! the lock screen, UAC), when the connection ends, or if it cannot be drawn excluded from capture. Sharing itself
//! stays visible: the panel says so, and the owner-desktop notice with Stop remains.
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};

struct Overlay {
    close: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.close.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

static OVERLAY: Mutex<Option<Overlay>> = Mutex::new(None);

/// What the local screen says while blanked.
pub(crate) const MESSAGE: &str =
    "This computer is being used remotely.\nPress Ctrl+Alt+Del to take back control.";

/// Turns privacy mode on or off. Turning it on twice is one overlay.
pub(crate) fn set(on: bool) {
    let Ok(mut overlay) = OVERLAY.lock() else {
        return;
    };
    if !on {
        *overlay = None;
        return;
    }
    if overlay
        .as_ref()
        .is_some_and(|current| !current.close.load(Ordering::Acquire))
    {
        return;
    }
    let close = Arc::new(AtomicBool::new(false));
    let owned = close.clone();
    let thread = std::thread::Builder::new()
        .name("signin-privacy".into())
        .spawn(move || {
            crate::signin_worker::trace("privacy: on");
            if let Err(error) = run(&owned) {
                crate::signin_worker::trace(&format!(
                    "privacy: the panel could not be shown: {error}"
                ));
            }
            crate::signin_worker::trace("privacy: off");
            owned.store(true, Ordering::Release);
        })
        .ok();
    *overlay = Some(Overlay { close, thread });
}

/// Whether the overlay is up.
#[cfg(test)]
pub(crate) fn active() -> bool {
    OVERLAY.lock().is_ok_and(|overlay| {
        overlay
            .as_ref()
            .is_some_and(|current| !current.close.load(Ordering::Acquire))
    })
}

/// Ends privacy mode (connection over).
pub(crate) fn clear() {
    set(false);
}

#[cfg(windows)]
fn run(close: &AtomicBool) -> Result<(), crate::HostError> {
    use windows_sys::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BeginPaint, CreateSolidBrush, DrawTextW, EndPaint, FillRect, SelectObject, SetBkMode,
            SetTextColor, DT_CENTER, DT_WORDBREAK, PAINTSTRUCT, TRANSPARENT,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            StationsAndDesktops::{
                CloseDesktop, GetThreadDesktop, OpenDesktopW, OpenInputDesktop, SetThreadDesktop,
                DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
            },
            Threading::GetCurrentThreadId,
        },
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
                GetSystemMetrics, PeekMessageW, RegisterClassW, SetLayeredWindowAttributes,
                SetWindowDisplayAffinity, ShowWindow, LWA_ALPHA, MSG, PM_REMOVE,
                SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
                SW_SHOWNOACTIVATE, WM_PAINT, WM_QUIT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    };
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        if message == WM_PAINT {
            unsafe {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(window, &mut paint);
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(window, &mut client);
                let background = CreateSolidBrush(0x0016_1110 as COLORREF);
                FillRect(dc, &client, background);
                windows_sys::Win32::Graphics::Gdi::DeleteObject(background);
                let font = crate::native_ui::gdi_font(client.bottom / 24, 600);
                let previous = SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0x00fa_f7f5);
                let mut area = RECT {
                    left: client.right / 8,
                    top: client.bottom * 2 / 5,
                    right: client.right * 7 / 8,
                    bottom: client.bottom,
                };
                let mut text = wide(MESSAGE);
                DrawTextW(
                    dc,
                    text.as_mut_ptr(),
                    -1,
                    &mut area,
                    DT_CENTER | DT_WORDBREAK,
                );
                SelectObject(dc, previous);
                crate::native_ui::delete_font(font);
                EndPaint(window, &paint);
            }
            return 0;
        }
        unsafe { DefWindowProcW(window, message, w, l) }
    }
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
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
        let own = GetThreadDesktop(GetCurrentThreadId());
        let instance = GetModuleHandleW(null());
        let class = wide("BeaconRemote.OwnerDesktop.Privacy");
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&definition);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class.as_ptr(),
            wide("Beacon Remote privacy").as_ptr(),
            WS_POPUP,
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        // Without capture exclusion the viewer would see the panel instead of the desktop: then there is no privacy
        // mode at all, rather than a blank remote view.
        if SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) == 0 {
            DestroyWindow(window);
            return Err(std::io::Error::last_os_error().into());
        }
        SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        // The local keyboard and mouse are blocked too, so nobody at the computer can work blind against the viewer.
        // Low-level hooks drop only physical input (the viewer's input is injected and passes), and Windows never lets
        // them hold back Ctrl+Alt+Del, the way back.
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT,
            MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL,
        };
        unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            const LLKHF_INJECTED: u32 = 0x10;
            if code == 0 && unsafe { (*(l as *const KBDLLHOOKSTRUCT)).flags } & LLKHF_INJECTED == 0
            {
                return 1;
            }
            unsafe { CallNextHookEx(null_mut(), code, w, l) }
        }
        unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            const LLMHF_INJECTED: u32 = 0x1;
            if code == 0 && unsafe { (*(l as *const MSLLHOOKSTRUCT)).flags } & LLMHF_INJECTED == 0 {
                return 1;
            }
            unsafe { CallNextHookEx(null_mut(), code, w, l) }
        }
        // The hooks get a thread of their own that does nothing but answer them: Windows removes a low-level hook that
        // is slow to answer, and this panel's loop also checks the desktop, which let the touchpad through on the lab
        // laptop.
        let stop_hooks = Arc::new(AtomicBool::new(false));
        struct StopHooks(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
        impl Drop for StopHooks {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
                if let Some(thread) = self.1.take() {
                    let _ = thread.join();
                }
            }
        }
        let hook_stop = stop_hooks.clone();
        let hook_thread = std::thread::Builder::new()
            .name("signin-privacy-input".into())
            .spawn(move || {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    GetMessageW, KillTimer, SetTimer, TranslateMessage,
                };
                let name = wide("Default");
                let desktop = OpenDesktopW(
                    name.as_ptr(),
                    0,
                    0,
                    DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
                );
                if desktop.is_null() || SetThreadDesktop(desktop) == 0 {
                    crate::signin_worker::trace(
                        "privacy: local input could not be blocked (desktop)",
                    );
                    if !desktop.is_null() {
                        CloseDesktop(desktop);
                    }
                    return;
                }
                let module = GetModuleHandleW(null());
                let keyboard_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
                let keyboard_error = std::io::Error::last_os_error();
                let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
                let mouse_error = std::io::Error::last_os_error();
                // Where Windows refuses the hooks (seen on the lab laptop), its own BlockInput does the same job:
                // physical keyboard and mouse stop, injected input (the viewer's) still passes, and Windows lifts it
                // on Ctrl+Alt+Del. Only this thread may lift it, which it does when privacy ends.
                let blocked_by_call = (keyboard_hook.is_null() || mouse_hook.is_null())
                    && windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(1) != 0;
                let state = |hook: bool, error: &std::io::Error| {
                    if hook {
                        "blocked".to_owned()
                    } else {
                        format!("hook refused ({error})")
                    }
                };
                crate::signin_worker::trace(&format!(
                    "privacy: local keyboard {}, mouse {}{}",
                    state(!keyboard_hook.is_null(), &keyboard_error),
                    state(!mouse_hook.is_null(), &mouse_error),
                    if blocked_by_call {
                        "; both blocked with BlockInput instead"
                    } else if keyboard_hook.is_null() || mouse_hook.is_null() {
                        "; BlockInput refused too"
                    } else {
                        ""
                    }
                ));
                // A thread timer wakes the loop to notice the stop signal; otherwise it only answers the hooks.
                let timer = SetTimer(null_mut(), 0, 100, None);
                let mut message: MSG = std::mem::zeroed();
                while !hook_stop.load(Ordering::Acquire)
                    && GetMessageW(&mut message, null_mut(), 0, 0) > 0
                {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                KillTimer(null_mut(), timer);
                if blocked_by_call {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(0);
                }
                if !keyboard_hook.is_null() {
                    UnhookWindowsHookEx(keyboard_hook);
                }
                if !mouse_hook.is_null() {
                    UnhookWindowsHookEx(mouse_hook);
                }
                CloseDesktop(desktop);
            })
            .ok();
        let _hooks = StopHooks(stop_hooks, hook_thread);
        let mut message: MSG = std::mem::zeroed();
        loop {
            // Close on request, or as soon as the desktop receiving input is no longer this one (Ctrl+Alt+Del, lock,
            // UAC): the person at the computer then sees what Windows shows, never a panel over it.
            let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
            let same = !input.is_null() && {
                let mut a = [0u16; 64];
                let mut b = [0u16; 64];
                let mut length = 0u32;
                use windows_sys::Win32::System::StationsAndDesktops::{
                    GetUserObjectInformationW, UOI_NAME,
                };
                GetUserObjectInformationW(input, UOI_NAME, a.as_mut_ptr().cast(), 128, &mut length)
                    != 0
                    && GetUserObjectInformationW(
                        own,
                        UOI_NAME,
                        b.as_mut_ptr().cast(),
                        128,
                        &mut length,
                    ) != 0
                    && a == b
            };
            if !input.is_null() {
                CloseDesktop(input);
            }
            if close.load(Ordering::Acquire) || !same {
                DestroyWindow(window);
                return Ok(());
            }
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    DestroyWindow(window);
                    return Ok(());
                }
                DispatchMessageW(&message);
            }
            // Wake at once for input: the hooks above run on this thread, and every key or click (the viewer's too)
            // waits for them, so the loop must never sleep through one.
            windows_sys::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjects(
                0,
                null(),
                0,
                200,
                windows_sys::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
            );
        }
    }
}

#[cfg(not(windows))]
fn run(_close: &AtomicBool) -> Result<(), crate::HostError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_local_screen_says_how_to_take_back_control() {
        assert!(super::MESSAGE.contains("Ctrl+Alt+Del"));
        assert!(super::MESSAGE.contains("remotely"));
        assert!(!super::active());
    }
}
