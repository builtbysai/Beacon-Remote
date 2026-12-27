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
        WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        WS_VISIBLE,
    },
};

const STOP_BUTTON: usize = 1;
const TITLE: usize = 2;
const DETAIL: usize = 3;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn controller_name(controller: &str) -> String {
    controller
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect()
}

/// The whole notice in one sentence (the window's name, which screen readers announce).
pub(crate) fn notice(controller: &str) -> String {
    let name = controller_name(controller);
    format!("Beacon Remote: {name} is viewing and controlling this computer. Stop ends it now.")
}

/// The notice's two lines: what is happening (always whole), then who (a long name ends in an ellipsis) and what Stop
/// does.
pub(crate) fn lines(controller: &str, [camera, terminal, tunnel]: [bool; 3]) -> (String, String) {
    let title = match (camera, terminal, tunnel) {
        (false, false, false) => "This computer is being controlled remotely".into(),
        (true, false, false) => "Controlled remotely · Your viewer's camera is on".into(),
        (false, true, false) => "Controlled remotely · A terminal is open".into(),
        (false, false, true) => "Controlled remotely · A tunnel to a port is open".into(),
        _ => {
            let open = [
                (camera, "camera"),
                (terminal, "terminal"),
                (tunnel, "tunnel"),
            ];
            let open: Vec<_> = open.iter().filter(|one| one.0).map(|one| one.1).collect();
            format!("Controlled remotely · On: {}", open.join(", "))
        }
    };
    (
        title,
        format!("{} · Stop ends it now", controller_name(controller)),
    )
}

/// A running notice; dropping it closes the window.
pub(crate) struct Banner {
    close: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Banner {
    pub(crate) fn show(controller: &str, stop: Arc<AtomicBool>) -> Result<Self, HostError> {
        let close = Arc::new(AtomicBool::new(false));
        let controller = controller.to_owned();
        let owned_close = close.clone();
        let thread = std::thread::Builder::new()
            .name("signin-banner".into())
            .spawn(move || {
                let ended = run(&controller, &stop, &owned_close);
                // Losing the notice must not leave sharing invisible: end the scope.
                if !owned_close.load(Ordering::Acquire) {
                    crate::signin_worker::trace(&match ended {
                        Err(error) => format!("notice: could not be shown: {error}"),
                        Ok(()) if stop.load(Ordering::Acquire) => "notice: Stop".into(),
                        Ok(()) => "notice: its window was closed".into(),
                    });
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
    // The notice's colours, so the text controls paint on its panel.
    static COLORS: std::cell::Cell<(u32, u32, u32)> = const { std::cell::Cell::new((0, 0, 0)) };
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows_sys::Win32::{
        Graphics::Gdi::{SetBkColor, SetTextColor, HDC},
        UI::WindowsAndMessaging::{
            GetDlgCtrlID, HTCAPTION, HTCLIENT, WM_CTLCOLORSTATIC, WM_NCHITTEST,
        },
    };
    match message {
        // The panel moves by dragging anywhere on it except Stop (a child window that takes its own clicks).
        WM_NCHITTEST => {
            let hit = unsafe { DefWindowProcW(window, message, w, l) };
            if hit == HTCLIENT as LRESULT {
                HTCAPTION as LRESULT
            } else {
                hit
            }
        }
        WM_CTLCOLORSTATIC => {
            let (surface, strong, muted) = COLORS.with(|colors| colors.get());
            let id = unsafe { GetDlgCtrlID(l as HWND) } as usize;
            unsafe {
                SetTextColor(w as HDC, if id == TITLE { strong } else { muted });
                SetBkColor(w as HDC, surface);
            }
            let brush =
                unsafe { crate::native_ui::surface_brush(crate::native_ui::palette().surface) };
            brush as LRESULT
        }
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

fn run(controller: &str, stop: &Arc<AtomicBool>, close: &AtomicBool) -> Result<(), HostError> {
    use windows_sys::Win32::UI::{
        HiDpi::{
            GetDpiForSystem, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::{SendMessageW, SetWindowTextW, WM_SETFONT, WS_BORDER},
    };
    unsafe {
        // Sized for the screen it is on: the notice was a fixed 560 px, tiny on a high-DPI laptop.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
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
        let palette = crate::native_ui::palette();
        COLORS.with(|colors| {
            colors.set((
                crate::native_ui::colorref(palette.surface),
                crate::native_ui::colorref(palette.strong),
                crate::native_ui::colorref(palette.muted),
            ))
        });
        let dpi = GetDpiForSystem().max(96) as i32;
        let s = |value: i32| value * dpi / 96;
        let instance = GetModuleHandleW(null());
        let class = wide("BeaconRemote.OwnerDesktop.Notice");
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hbrBackground: crate::native_ui::surface_brush(palette.surface),
            hCursor: windows_sys::Win32::UI::WindowsAndMessaging::LoadCursorW(
                null_mut(),
                windows_sys::Win32::UI::WindowsAndMessaging::IDC_SIZEALL,
            ),
            ..std::mem::zeroed()
        };
        RegisterClassW(&definition);
        let (width, height) = (s(500), s(64));
        let left = (GetSystemMetrics(SM_CXSCREEN) - width) / 2;
        // The window's name is the whole notice, which screen readers announce.
        let window = CreateWindowExW(
            // Never the active window: it must not take the keyboard from what the person is typing in.
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide(&notice(controller)).as_ptr(),
            WS_POPUP | WS_BORDER | WS_VISIBLE,
            left.max(0),
            s(10),
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let now = || {
            [
                crate::signin_media::camera_is_on(),
                crate::signin_media::terminal_is_on(),
                crate::signin_media::ports_are_on(),
            ]
        };
        let mut shown = now();
        let (title, detail) = lines(controller, shown);
        let title_font = crate::native_ui::gdi_font(s(15), 600);
        let detail_font = crate::native_ui::gdi_font(s(12), 400);
        let button_font = crate::native_ui::gdi_font(s(14), 600);
        let child = |class: &str, text: &str, style: u32, rect: (i32, i32, i32, i32), id: usize| {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                window,
                id as _,
                instance,
                null(),
            )
        };
        let text_width = width - s(16 + 96 + 12 + 14);
        // SS_ENDELLIPSIS: a name too long for the line ends in "…" instead of pushing the rest out of sight.
        let ellipsis: u32 = 0x4000; // SS_ENDELLIPSIS
        let title_window = child(
            "STATIC",
            &title,
            ellipsis,
            (s(16), s(11), text_width, s(22)),
            TITLE,
        );
        let detail_window = child(
            "STATIC",
            &detail,
            ellipsis,
            (s(16), s(34), text_width, s(18)),
            DETAIL,
        );
        let stop_window = child(
            "BUTTON",
            "Stop",
            BS_PUSHBUTTON as u32 | windows_sys::Win32::UI::WindowsAndMessaging::WS_TABSTOP,
            (width - s(96 + 14), s(14), s(96), s(34)),
            STOP_BUTTON,
        );
        SendMessageW(title_window, WM_SETFONT, title_font as WPARAM, 1);
        SendMessageW(detail_window, WM_SETFONT, detail_font as WPARAM, 1);
        SendMessageW(stop_window, WM_SETFONT, button_font as WPARAM, 1);
        struct Fonts([windows_sys::Win32::Graphics::Gdi::HFONT; 3]);
        impl Drop for Fonts {
            fn drop(&mut self) {
                for font in self.0 {
                    unsafe { crate::native_ui::delete_font(font) };
                }
            }
        }
        let _fonts = Fonts([title_font, detail_font, button_font]);
        SetTimer(window, 1, 200, None);
        let mut message: MSG = std::mem::zeroed();
        loop {
            if close.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
                KillTimer(window, 1);
                DestroyWindow(window);
            } else if shown != now() {
                shown = now();
                let (title, _) = lines(controller, shown);
                SetWindowTextW(title_window, wide(&title).as_ptr());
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
    use super::{lines, notice};

    #[test]
    fn the_notice_names_the_controller_and_strips_control_characters() {
        assert_eq!(
            notice("ann@example.com\r\n"),
            "Beacon Remote: ann@example.com is viewing and controlling this computer. Stop ends it now."
        );
        assert!(notice(&"x".repeat(500)).len() < 200);
        assert_eq!(
            lines("ann@example.com\n", [false; 3]).1,
            "ann@example.com · Stop ends it now"
        );
        assert!(lines("ann", [false; 3]).0.contains("controlled"));
        assert!(lines("ann", [true, false, false])
            .0
            .contains("camera is on"));
        assert!(lines("ann", [false, true, false])
            .0
            .contains("terminal is open"));
        assert!(lines("ann", [false, false, true])
            .0
            .contains("tunnel to a port is open"));
        assert!(lines("ann", [false, true, true])
            .0
            .ends_with("On: terminal, tunnel"));
    }
}
