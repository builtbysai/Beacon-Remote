//! One application window instead of the whole monitor (roadmap M7, RemoteApp-like on any Windows edition): the viewer
//! picks a window from the owner's desktop, the picture is cropped to it (following it as it moves) and the pointer
//! maps into it. Nothing new is started and no second session is made; it is the owner's own console, shown narrower.
//! Only on the owner's desktop (the caller checks), only windows of the console session, titles bounded.
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL},
    },
    System::{
        RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId},
        Threading::{AttachThreadInput, GetCurrentThreadId},
    },
    UI::{
        HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::{
            EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowTextW,
            GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible,
            SetForegroundWindow, SetWindowPos, GWL_EXSTYLE, GW_OWNER, HWND_NOTOPMOST, HWND_TOPMOST,
            SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST,
        },
    },
};

/// Windows offered to the viewer at most.
pub(crate) const MAX_WINDOWS: usize = 40;
/// Characters of a title sent at most.
const MAX_TITLE: usize = 80;
/// The smallest picture a window is cropped to (smaller windows keep this much around them).
const MIN_SIDE: i32 = 64;

/// The window shown (its handle), or 0 for the whole monitor.
static SHOWN: AtomicIsize = AtomicIsize::new(0);
/// The last frame's crop inside its monitor (left, top, width, height in physical pixels), for mapping input.
static CROP: Mutex<Option<(i32, i32, u32, u32)>> = Mutex::new(None);

/// Physical pixels for the calling thread while this lives (window and monitor rectangles both in device pixels).
pub(crate) struct Physical(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);
impl Physical {
    pub(crate) fn new() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for Physical {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn in_console_session(window: HWND) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    let mut session = 0;
    process != 0
        && unsafe { ProcessIdToSessionId(process, &mut session) } != 0
        && session == unsafe { WTSGetActiveConsoleSessionId() }
}

/// A window a person would call an application window: visible, not minimised, not hidden by DWM, not a tool window or
/// an owned popup, with a title, in the console session.
fn offered(window: HWND) -> bool {
    unsafe {
        if IsWindowVisible(window) == 0
            || IsIconic(window) != 0
            || !GetWindow(window, GW_OWNER).is_null()
        {
            return false;
        }
        if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            4,
        ) == 0
            && cloaked != 0
        {
            return false;
        }
    }
    !title(window).is_empty() && in_console_session(window)
}

fn title(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    let text = String::from_utf16_lossy(&buffer[..length.max(0) as usize]);
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The owner's application windows, front to back: (handle, title).
pub(crate) fn list() -> Vec<(isize, String)> {
    unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> i32 {
        let found = unsafe { &mut *(found as *mut Vec<(isize, String)>) };
        if offered(window) {
            found.push((window as isize, title(window)));
        }
        i32::from(found.len() < MAX_WINDOWS)
    }
    let mut found: Vec<(isize, String)> = Vec::new();
    unsafe {
        EnumWindows(
            Some(visit),
            (&mut found as *mut Vec<(isize, String)>) as LPARAM,
        )
    };
    found
}

/// Puts the window in front and gives it the keyboard. Windows may refuse the plain request to a program without a window
/// of its own, and says so only by not doing it: the picture would show what lies over the window, and typing would go
/// elsewhere.
pub(crate) fn bring_forward(window: HWND) {
    unsafe {
        SetForegroundWindow(window);
        let front = GetForegroundWindow();
        if front == window {
            return;
        }
        if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
            let only_order = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, only_order);
            SetWindowPos(window, HWND_NOTOPMOST, 0, 0, 0, 0, only_order);
        }
        // Sharing the input queue of the window in front gives the right to hand the front on. Never with a window that
        // no longer answers: that would hold this thread too.
        if front.is_null() || IsHungAppWindow(front) != 0 || IsHungAppWindow(window) != 0 {
            return;
        }
        let (own, other) = (
            GetCurrentThreadId(),
            GetWindowThreadProcessId(front, std::ptr::null_mut()),
        );
        if other != 0 && other != own && AttachThreadInput(own, other, 1) != 0 {
            SetForegroundWindow(window);
            AttachThreadInput(own, other, 0);
        }
    }
}

/// Shows this window (it must be one `list` would offer now) and brings it to the front. Returns its monitor's handle.
pub(crate) fn show(handle: isize) -> Option<isize> {
    let window = handle as HWND;
    if handle == 0 || unsafe { IsWindow(window) } == 0 || !offered(window) {
        return None;
    }
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) };
    if monitor.is_null() {
        return None;
    }
    bring_forward(window);
    SHOWN.store(handle, Ordering::Release);
    // Where it is now, so the first display message already describes the window and not the whole monitor.
    clear_crop();
    if let Some((_, crop, _)) = now(window) {
        if let Ok(mut stored) = CROP.lock() {
            *stored = crop;
        }
    }
    Some(monitor as isize)
}

/// Back to the whole monitor.
pub(crate) fn clear() {
    if SHOWN.swap(0, Ordering::AcqRel) != 0 {
        crate::signin_capture::new_view();
    }
    clear_crop();
}

fn clear_crop() {
    if let Ok(mut crop) = CROP.lock() {
        *crop = None;
    }
}

/// The window shown, if any.
pub(crate) fn shown() -> Option<isize> {
    Some(SHOWN.load(Ordering::Acquire)).filter(|&handle| handle != 0)
}

/// The last frame's crop inside its monitor, for mapping input (None while the whole monitor is shown).
pub(crate) fn crop() -> Option<(i32, i32, u32, u32)> {
    CROP.lock().ok().and_then(|crop| *crop)
}

type Crop = (i32, i32, u32, u32);
/// Where the window shown is, seen from the monitor being captured.
pub(crate) enum Place {
    /// On it: this even-sized rectangle of its picture, at least `MIN_SIDE` on each side.
    Here(Crop),
    /// Mostly on this other monitor.
    Elsewhere(isize),
    /// Closed or minimised.
    Gone,
}

/// The window's monitor, its rectangle inside that monitor, and the monitor's size, all in physical pixels.
fn now(window: HWND) -> Option<(isize, Option<Crop>, (u32, u32))> {
    let _physical = Physical::new();
    if unsafe { IsWindow(window) } == 0 || unsafe { IsIconic(window) } != 0 {
        return None;
    }
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    if monitor.is_null()
        || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0
        || unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut frame as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        } != 0
    {
        return None;
    }
    let area = info.rcMonitor;
    let size = (
        u32::try_from(area.right - area.left).ok()?,
        u32::try_from(area.bottom - area.top).ok()?,
    );
    let crop = place(
        (
            frame.left - area.left,
            frame.top - area.top,
            frame.right - area.left,
            frame.bottom - area.top,
        ),
        size.0,
        size.1,
    );
    Some((monitor as isize, crop, size))
}

/// The part of a `width` x `height` picture of `captured` to show. While the viewer holds a button, finger or pen down
/// it stays where it was: a picture that followed the window being dragged would move the drag's own target.
pub(crate) fn follow(captured: isize, width: u32, height: u32) -> Place {
    let Some(window) = shown() else {
        return Place::Gone;
    };
    if crate::signin_input::holding() {
        if let Some(crop) = crop() {
            if crop.0 as u32 + crop.2 <= width && crop.1 as u32 + crop.3 <= height {
                return Place::Here(crop);
            }
        }
    }
    match now(window as HWND) {
        Some((monitor, _, _)) if monitor != captured => Place::Elsewhere(monitor),
        Some((_, Some(crop), size)) if size == (width, height) => {
            if let Ok(mut stored) = CROP.lock() {
                let resized = stored.is_none_or(|old| (old.2, old.3) != (crop.2, crop.3));
                *stored = Some(crop);
                if resized {
                    crate::signin_capture::new_view();
                }
            }
            Place::Here(crop)
        }
        _ => Place::Gone,
    }
}

/// Whether the window is no longer where the last picture showed it (after a drag, on a screen that is now still).
pub(crate) fn has_moved() -> bool {
    shown().is_some_and(|window| now(window as HWND).is_none_or(|(_, place, _)| place != crop()))
}

/// A window rectangle (left, top, right, bottom relative to its monitor) clipped to the frame, grown to `MIN_SIDE` and
/// made even (the encoder needs even sizes).
pub(crate) fn place(
    rect: (i32, i32, i32, i32),
    width: u32,
    height: u32,
) -> Option<(i32, i32, u32, u32)> {
    let (frame_width, frame_height) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    if frame_width < MIN_SIDE || frame_height < MIN_SIDE {
        return None;
    }
    let left = rect.0.clamp(0, frame_width);
    let top = rect.1.clamp(0, frame_height);
    let right = rect.2.clamp(0, frame_width);
    let bottom = rect.3.clamp(0, frame_height);
    if right <= left || bottom <= top {
        return None;
    }
    let grow = |start: i32, end: i32, limit: i32| {
        let size = (end - start).max(MIN_SIDE).min(limit) & !1;
        let start = start.min(limit - size).max(0);
        (start, size)
    };
    let (left, crop_width) = grow(left, right, frame_width);
    let (top, crop_height) = grow(top, bottom, frame_height);
    Some((left, top, crop_width as u32, crop_height as u32))
}

/// Copies a crop out of a top-down BGRA frame.
pub(crate) fn cut(bgra: &[u8], width: u32, crop: (i32, i32, u32, u32)) -> Vec<u8> {
    let (left, top, crop_width, crop_height) = crop;
    let row = crop_width as usize * 4;
    let mut out = Vec::with_capacity(row * crop_height as usize);
    for y in 0..crop_height as usize {
        let start = ((top as usize + y) * width as usize + left as usize) * 4;
        out.extend_from_slice(&bgra[start..start + row]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_clipped_to_its_monitor_grown_to_the_minimum_and_made_even() {
        // Inside: kept, odd sizes rounded down to even.
        assert_eq!(
            place((100, 50, 901, 651), 1920, 1080),
            Some((100, 50, 800, 600))
        );
        // Hanging off the left and bottom edges: clipped.
        assert_eq!(
            place((-50, 900, 300, 1200), 1920, 1080),
            Some((0, 900, 300, 180))
        );
        // A tiny window: grown to 64 and kept on the frame.
        assert_eq!(
            place((1900, 1070, 1910, 1075), 1920, 1080),
            Some((1856, 1016, 64, 64))
        );
        // Entirely off the frame (on another monitor now): nothing.
        assert_eq!(place((2000, 0, 2500, 400), 1920, 1080), None);
    }

    #[test]
    fn a_crop_is_cut_row_by_row() {
        // A 4x3 frame where each pixel holds its index; cut the 2x2 block at (1, 1).
        let bgra: Vec<u8> = (0..12u8).flat_map(|i| [i, i, i, 255]).collect();
        let out = cut(&bgra, 4, (1, 1, 2, 2));
        let pixels: Vec<u8> = out.chunks(4).map(|pixel| pixel[0]).collect();
        assert_eq!(pixels, [5, 6, 9, 10]);
    }
}
