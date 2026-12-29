//! ADR 0068, ADR 0087: while one connection continues onto the owner's desktop, sharing stays visible there. The sign-in
//! worker's own Disable window lives on the sign-in desktop, so this draws a small always-on-top bar with Stop on the
//! owner's desktop ("Default"). Stop sets the same signal as the Disable window's Stop: the scope ends at once.
//!
//! The bar opens with who is connected and, after a few seconds, shrinks to its live dot and Stop. Pointing at it, or
//! anything newly turned on (camera, terminal, tunnel), opens it again. It never disappears. It can be dragged to any
//! display and takes that display's scale. For a person the owner allowed (ADR 0097) it stays open.
use crate::{native_ui as ui, HostError};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::{
            BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateRoundRectRgn,
            DeleteDC, DeleteObject, EndPaint, GetDC, GetMonitorInfoW, GetTextExtentPoint32W,
            InvalidateRect, MonitorFromPoint, ReleaseDC, SelectObject, SetWindowRgn, HDC,
            MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, SRCCOPY,
        },
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        StationsAndDesktops::{
            CloseDesktop, OpenDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW,
            DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
        },
    },
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_SELECTED},
        HiDpi::{
            GetDpiForWindow, SetThreadDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
        WindowsAndMessaging::*,
    },
};

const STOP_BUTTON: usize = 1;
/// The bar's height, and the Stop button in it, in device-independent pixels.
const HEIGHT: f32 = 34.0;
const STOP_WIDTH: f32 = 54.0;
const STOP_INSET: f32 = 4.0;
/// Where the words start, after the live dot.
const WORDS: f32 = 30.0;
const MAX_WORDS: f32 = 380.0;
/// How long the bar stays open by itself.
const OPEN: Duration = Duration::from_secs(6);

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

/// What the person connected has, in the open bar after their name.
pub(crate) fn extras([camera, terminal, tunnel]: [bool; 3]) -> String {
    let on: Vec<_> = [
        (camera, "camera"),
        (terminal, "terminal"),
        (tunnel, "tunnel"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if on.is_empty() {
        "in control".to_owned()
    } else {
        format!("in control, {} on", on.join(", "))
    }
}

/// A rectangle as left, top, right, bottom.
type Area = (i32, i32, i32, i32);

/// The bar's top left corner: centred on `middle`, wholly inside the display's work area.
fn place(middle: (i32, i32), (width, height): (i32, i32), area: Area) -> (i32, i32) {
    let keep = |at: i32, size: i32, low: i32, high: i32| at.min(high - size).max(low);
    (
        keep(middle.0 - width / 2, width, area.0, area.2),
        keep(middle.1 - height / 2, height, area.1, area.3),
    )
}

/// A running notice; dropping it closes the window.
pub(crate) struct Banner {
    close: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Banner {
    /// `person`: not the owner, so the address stays readable the whole time.
    pub(crate) fn show(
        controller: &str,
        person: bool,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, HostError> {
        let close = Arc::new(AtomicBool::new(false));
        let controller = controller.to_owned();
        let owned_close = close.clone();
        let thread = std::thread::Builder::new()
            .name("signin-banner".into())
            .spawn(move || {
                let ended = run(&controller, person, &stop, &owned_close);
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

struct Bar {
    controller: String,
    stop: Arc<AtomicBool>,
    button: HWND,
    open: bool,
    /// Where on the bar it is held while dragged, as a share of its size: the size changes between displays.
    held: Option<(f32, f32)>,
    on: [bool; 3],
    /// The middle of the bar. It grows and shrinks around this point.
    middle: (i32, i32),
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}
/// Where the bar was last put, for the next connection.
static LAST_PLACE: Mutex<Option<(i32, i32)>> = Mutex::new(None);

/// The bar is dark on every desktop, so it stands out from the window under it, unless Windows shows high contrast.
fn colors() -> ui::Palette {
    let mut palette = ui::palette();
    if !palette.contrast {
        palette.surface = ui::rgb(0x14171f);
        palette.line = ui::rgb(0x343b49);
        palette.strong = ui::rgb(0xf5f7fa);
        palette.muted = ui::rgb(0x98a2b3);
        palette.danger = ui::CORAL;
        palette.danger_soft = ui::rgb(0x3a2224);
    }
    palette
}

fn work_area(at: (i32, i32)) -> Area {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let area = info.rcWork;
        (area.left, area.top, area.right, area.bottom)
    }
}

unsafe fn text_width(text: &str, size: f32, weight: i32, scale: f32) -> f32 {
    let screen = GetDC(null_mut());
    let font = ui::gdi_font((size * scale) as i32, weight);
    let previous = SelectObject(screen, font);
    let text = wide(text);
    let mut size = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(screen, text.as_ptr(), text.len() as i32 - 1, &mut size);
    SelectObject(screen, previous);
    ui::delete_font(font);
    ReleaseDC(null_mut(), screen);
    size.cx as f32 / scale
}

impl Bar {
    /// The width of the name and of what is on, in device-independent pixels.
    unsafe fn words(&self, scale: f32) -> (f32, f32) {
        let extras = extras(self.on);
        let extras = text_width(&extras, 12.0, 400, scale) * 1.03 + 18.0;
        let name = text_width(&controller_name(&self.controller), 13.0, 600, scale) * 1.03 + 12.0;
        (name.min(MAX_WORDS - extras), extras)
    }
    unsafe fn width(&self, scale: f32) -> f32 {
        let words = if self.open {
            let (name, extras) = self.words(scale);
            name + extras + 8.0
        } else {
            0.0
        };
        WORDS + words + STOP_WIDTH + STOP_INSET
    }
    /// Sizes the bar for the display it is on and keeps it wholly on that display.
    unsafe fn arrange(&self, window: HWND) {
        let area = work_area(self.middle);
        let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
        let width = (self.width(scale) * scale).round() as i32;
        let height = (HEIGHT * scale).round() as i32;
        let (left, top) = place(self.middle, (width, height), area);
        SetWindowPos(
            window,
            HWND_TOPMOST,
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        // Windows 11 rounds the window itself, smoothly. Before it, the window is cut round.
        let round = 2u32; // DWMWCP_ROUND
        if DwmSetWindowAttribute(window, 33, (&round as *const u32).cast(), 4) != 0 {
            let corner = (18.0 * scale) as i32;
            SetWindowRgn(
                window,
                CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner),
                1,
            );
        }
        let inset = (STOP_INSET * scale).round() as i32;
        let button = (STOP_WIDTH * scale).round() as i32;
        SetWindowPos(
            self.button,
            null_mut(),
            width - button - inset,
            inset,
            button,
            height - 2 * inset,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        InvalidateRect(window, null(), 0);
        InvalidateRect(self.button, null(), 0);
    }
    unsafe fn paint(&self, dc: HDC, (width, height): (i32, i32), scale: f32) {
        let palette = colors();
        let Some(mut canvas) = ui::Canvas::new(dc, scale) else {
            return;
        };
        canvas.one_line = true;
        let (w, h) = (width as f32 / scale, height as f32 / scale);
        canvas.fill(0.0, 0.0, w, h, 0.0, palette.surface);
        canvas.circle(16.0, h / 2.0, 7.0, palette.danger_soft);
        canvas.circle(16.0, h / 2.0, 4.0, palette.danger);
        if self.open {
            let (name, more) = self.words(scale);
            canvas.text(
                &controller_name(&self.controller),
                (WORDS, 0.0, name, h),
                13.0,
                600,
                palette.strong,
                ui::Align::Left,
                true,
            );
            if more > 0.0 {
                canvas.text(
                    &extras(self.on),
                    (WORDS + name, 0.0, more, h),
                    12.0,
                    400,
                    palette.muted,
                    ui::Align::Left,
                    true,
                );
            }
        }
    }
}

unsafe fn paint_stop(dc: HDC, (width, height): (i32, i32), scale: f32, pressed: bool) {
    let palette = colors();
    let Some(canvas) = ui::Canvas::new(dc, scale) else {
        return;
    };
    let (w, h) = (width as f32 / scale, height as f32 / scale);
    canvas.fill(0.0, 0.0, w, h, 0.0, palette.surface);
    let fill = if pressed {
        palette.danger
    } else {
        palette.danger_soft
    };
    let ink = if pressed {
        palette.on_accent
    } else {
        palette.danger
    };
    canvas.fill(0.0, 0.0, w, h, 6.0, fill);
    canvas.text(
        "Stop",
        (0.0, 0.0, w, h),
        13.0,
        600,
        ink,
        ui::Align::Center,
        true,
    );
}

/// Paints off screen first, so the bar never flickers while it is dragged.
unsafe fn buffered(dc: HDC, (width, height): (i32, i32), paint: impl FnOnce(HDC)) {
    let memory = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, width, height);
    let previous = SelectObject(memory, bitmap);
    paint(memory);
    BitBlt(dc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
    SelectObject(memory, previous);
    DeleteObject(bitmap);
    DeleteDC(memory);
}

fn cursor() -> Option<(i32, i32)> {
    let mut at = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut at) } != 0).then_some((at.x, at.y))
}

unsafe fn bounds(window: HWND) -> RECT {
    let mut rect: RECT = std::mem::zeroed();
    GetWindowRect(window, &mut rect);
    rect
}

/// Windows sends messages while the bar is being changed (a move to another display changes its scale at once), so the
/// bar is copied out of its cell for as long as Windows is called.
unsafe fn change(window: HWND, alter: impl FnOnce(&mut Bar)) {
    let Some(mut bar) = BAR.with(|bar| bar.try_borrow_mut().ok().and_then(|mut bar| bar.take()))
    else {
        return;
    };
    alter(&mut bar);
    bar.arrange(window);
    // Once more: the first call may have brought it to a display with another scale.
    bar.arrange(window);
    BAR.with(|slot| *slot.borrow_mut() = Some(bar));
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let size = || {
        let rect = unsafe { bounds(window) };
        (rect.right - rect.left, rect.bottom - rect.top)
    };
    match message {
        WM_PAINT => {
            unsafe {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(window, &mut paint);
                let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
                BAR.with(|bar| {
                    if let Some(bar) = bar.borrow().as_ref() {
                        buffered(dc, size(), |dc| bar.paint(dc, size(), scale));
                    }
                });
                EndPaint(window, &paint);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_DRAWITEM if w == STOP_BUTTON => {
            unsafe {
                let item = &*(l as *const DRAWITEMSTRUCT);
                let size = (
                    item.rcItem.right - item.rcItem.left,
                    item.rcItem.bottom - item.rcItem.top,
                );
                let scale = GetDpiForWindow(window).max(96) as f32 / 96.0;
                buffered(item.hDC, size, |dc| {
                    paint_stop(dc, size, scale, item.itemState & ODS_SELECTED != 0)
                });
            }
            1
        }
        // The bar moves by dragging anywhere on it except Stop (a child window that takes its own clicks).
        WM_LBUTTONDOWN => {
            if let Some(at) = cursor() {
                unsafe {
                    let rect = bounds(window);
                    let (width, height) = size();
                    SetCapture(window);
                    change(window, |bar| {
                        bar.held = Some((
                            (at.0 - rect.left) as f32 / width.max(1) as f32,
                            (at.1 - rect.top) as f32 / height.max(1) as f32,
                        ));
                    });
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let held = BAR.with(|bar| bar.borrow().as_ref().and_then(|bar| bar.held));
            if let (Some(held), Some(at)) = (held, cursor()) {
                let (width, height) = size();
                unsafe {
                    change(window, |bar| {
                        bar.middle = (
                            at.0 + ((0.5 - held.0) * width as f32) as i32,
                            at.1 + ((0.5 - held.1) * height as f32) as i32,
                        );
                    });
                }
            }
            0
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            let was_held = BAR.with(|bar| {
                bar.try_borrow_mut()
                    .ok()
                    .and_then(|mut bar| bar.as_mut().and_then(|bar| bar.held.take()))
            });
            if was_held.is_some() {
                unsafe {
                    ReleaseCapture();
                    // Where it ended up, which is on a display even if it was let go beyond one.
                    let rect = bounds(window);
                    let middle = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
                    change(window, |bar| bar.middle = middle);
                    if let Ok(mut last) = LAST_PLACE.lock() {
                        *last = Some(middle);
                    }
                }
            }
            0
        }
        // A display was added, removed or changed: stay wholly on one that exists.
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            unsafe { change(window, |_| {}) };
            0
        }
        WM_DPICHANGED => {
            unsafe { change(window, |_| {}) };
            0
        }
        WM_COMMAND if w & 0xffff == STOP_BUTTON => {
            BAR.with(|bar| {
                if let Some(bar) = bar.borrow().as_ref() {
                    bar.stop.store(true, Ordering::Release);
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

fn run(
    controller: &str,
    person: bool,
    stop: &Arc<AtomicBool>,
    close: &AtomicBool,
) -> Result<(), HostError> {
    unsafe {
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
        let instance = GetModuleHandleW(null());
        let class = wide("BeaconRemote.OwnerDesktop.Notice");
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_SIZEALL),
            ..std::mem::zeroed()
        };
        RegisterClassW(&definition);
        // Where it was last put, else the top of the main display.
        let main = work_area((0, 0));
        let middle = LAST_PLACE
            .lock()
            .ok()
            .and_then(|last| *last)
            .unwrap_or(((main.0 + main.2) / 2, main.1));
        // The window's name is the whole notice, which screen readers announce.
        let window = CreateWindowExW(
            // Never the active window: it must not take the keyboard from what the person is typing in.
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide(&notice(controller)).as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            middle.0,
            middle.1,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let button = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide("Stop").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            1,
            1,
            window,
            STOP_BUTTON as _,
            instance,
            null(),
        );
        if button.is_null() {
            let error = std::io::Error::last_os_error();
            DestroyWindow(window);
            return Err(error.into());
        }
        // Stop has an ordinary pointer; the rest of the bar shows that it moves.
        SetClassLongPtrW(
            button,
            GCLP_HCURSOR,
            LoadCursorW(null_mut(), IDC_ARROW) as _,
        );
        let now = || {
            [
                crate::signin_media::camera_is_on(),
                crate::signin_media::terminal_is_on(),
                crate::signin_media::ports_are_on(),
            ]
        };
        BAR.with(|bar| {
            *bar.borrow_mut() = Some(Bar {
                controller: controller.to_owned(),
                stop: stop.clone(),
                button,
                open: true,
                held: None,
                on: now(),
                middle,
            })
        });
        change(window, |_| {});
        let mut open_until = Instant::now() + OPEN;
        let mut raised = Instant::now();
        let mut message: MSG = std::mem::zeroed();
        loop {
            if close.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
                DestroyWindow(window);
            } else {
                let on = now();
                let (open, was_on, held) = BAR.with(|bar| {
                    bar.borrow().as_ref().map_or((true, on, false), |bar| {
                        (bar.open, bar.on, bar.held.is_some())
                    })
                });
                let rect = bounds(window);
                let pointed = cursor().is_none_or(|(x, y)| {
                    (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
                });
                if on != was_on {
                    open_until = Instant::now() + OPEN;
                } else if pointed || held {
                    open_until = open_until.max(Instant::now() + Duration::from_millis(1200));
                }
                let should_open = person || Instant::now() < open_until;
                if on != was_on || should_open != open {
                    change(window, |bar| {
                        bar.on = on;
                        bar.open = should_open;
                    });
                }
                // Another always-on-top window must not cover it for long.
                if raised.elapsed() >= Duration::from_secs(1) {
                    raised = Instant::now();
                    SetWindowPos(
                        window,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            // Wakes at once for the mouse, so the bar follows a drag smoothly.
            MsgWaitForMultipleObjects(0, null(), 0, 50, QS_ALLINPUT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extras, notice, place};

    #[test]
    fn the_notice_names_the_controller_and_strips_control_characters() {
        assert_eq!(
            notice("ann@example.com\r\n"),
            "Beacon Remote: ann@example.com is viewing and controlling this computer. Stop ends it now."
        );
        assert!(notice(&"x".repeat(500)).len() < 200);
        assert_eq!(extras([false; 3]), "in control");
        assert_eq!(extras([true, false, false]), "in control, camera on");
        assert_eq!(
            extras([false, true, true]),
            "in control, terminal, tunnel on"
        );
    }

    #[test]
    fn the_bar_stays_wholly_on_a_display() {
        let above = (0, -1080, 1920, 0);
        assert_eq!(place((960, -500), (200, 34), above), (860, -517));
        // At the top edge, past the right edge, and below the display.
        assert_eq!(place((960, -1080), (200, 34), above), (860, -1080));
        assert_eq!(place((5000, -500), (200, 34), above), (1720, -517));
        assert_eq!(place((-90, 400), (200, 34), above), (0, -34));
    }

    /// For looking at the bar: `BAR_PICTURES=<folder> cargo test bar_pictures -- --ignored`.
    #[test]
    #[ignore]
    fn bar_pictures() {
        use super::*;
        use windows_sys::Win32::Graphics::Gdi::*;
        let folder = std::env::var("BAR_PICTURES").unwrap();
        for (name, open, on, scale) in [
            ("open", true, [false; 3], 2.0),
            ("extras", true, [true, true, false], 2.0),
            ("small", false, [false; 3], 2.0),
            ("open-100", true, [false; 3], 1.0),
        ] {
            let bar = Bar {
                controller: "ann@example.com".into(),
                stop: Arc::new(AtomicBool::new(false)),
                button: null_mut(),
                open,
                held: None,
                on,
                middle: (0, 0),
            };
            unsafe {
                let width = (bar.width(scale) * scale).round() as i32;
                let height = (HEIGHT * scale).round() as i32;
                let screen = GetDC(null_mut());
                let dc = CreateCompatibleDC(screen);
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = width;
                info.bmiHeader.biHeight = -height;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut bits = null_mut();
                let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                SelectObject(dc, bitmap);
                bar.paint(dc, (width, height), scale);
                let (bw, bh) = (
                    (STOP_WIDTH * scale) as i32,
                    height - (2.0 * STOP_INSET * scale) as i32,
                );
                let stop = CreateCompatibleDC(screen);
                let stop_bitmap = CreateCompatibleBitmap(screen, bw, bh);
                SelectObject(stop, stop_bitmap);
                paint_stop(stop, (bw, bh), scale, false);
                let inset = (STOP_INSET * scale) as i32;
                BitBlt(dc, width - bw - inset, inset, bw, bh, stop, 0, 0, SRCCOPY);
                GdiFlush();
                let size = (width * height * 4) as usize;
                let pixels = std::slice::from_raw_parts(bits as *const u8, size);
                let mut file = Vec::from(*b"BM");
                file.extend((54 + size as u32).to_le_bytes());
                file.extend([0; 4]);
                file.extend(54u32.to_le_bytes());
                file.extend(std::slice::from_raw_parts(
                    (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
                    40,
                ));
                file.extend(pixels);
                std::fs::write(format!("{folder}/{name}.bmp"), file).unwrap();
            }
        }
    }
}
