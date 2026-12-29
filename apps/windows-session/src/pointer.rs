//! The `beacon-pointer-v1` data channel (ADR 0108): somebody helping points at this screen and draws on it. The marks
//! lie in a window that no press ever reaches and fade by themselves, with the helper's name beside them. Nothing here clicks,
//! types or reads, so it comes with seeing the screen and is not a permission of its own.
use crate::channel::Channel;
use beacon_remote_core::Display;
use serde::Deserialize;
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use webrtc::data_channel::DataChannelEvent;

/// The longest message this channel takes.
const MAX_MESSAGE: usize = 96;
/// More than a hand makes in a second, and the most this computer listens to.
const MAX_PER_SECOND: u32 = 240;
/// How long the pointer stays after it last moved, and a line after it was last drawn on.
const POINT_LASTS: Duration = Duration::from_millis(2500);
const LINE_LASTS: Duration = Duration::from_secs(6);
/// The oldest lines go first beyond this.
const MAX_POINTS: usize = 3000;

/// A place on the shared display, in 65535ths of its width and height.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Mark {
    Point { x: u16, y: u16 },
    Draw { x: u16, y: u16, start: bool },
}

fn parse(message: &[u8]) -> Option<Mark> {
    (message.len() <= MAX_MESSAGE)
        .then(|| serde_json::from_slice(message).ok())
        .flatten()
}

/// What is on the screen now.
#[derive(Default)]
struct Ink {
    point: Option<((u16, u16), Instant)>,
    lines: Vec<(Vec<(u16, u16)>, Instant)>,
}
impl Ink {
    fn add(&mut self, mark: Mark, now: Instant) {
        match mark {
            Mark::Point { x, y } => self.point = Some(((x, y), now)),
            Mark::Draw { x, y, start } => {
                self.point = Some(((x, y), now));
                match self.lines.last_mut() {
                    Some((line, at)) if !start => {
                        line.push((x, y));
                        *at = now;
                    }
                    _ => self.lines.push((vec![(x, y)], now)),
                }
                let mut points: usize = self.lines.iter().map(|(line, _)| line.len()).sum();
                while points > MAX_POINTS {
                    if self.lines.len() > 1 {
                        points -= self.lines.remove(0).0.len();
                    } else {
                        self.lines[0].0.remove(0);
                        points -= 1;
                    }
                }
            }
        }
    }
    /// Takes off what has faded. True when anything went.
    fn fade(&mut self, now: Instant) -> bool {
        let before = (self.point.is_some(), self.lines.len());
        self.point = self
            .point
            .filter(|(_, at)| now.duration_since(*at) < POINT_LASTS);
        self.lines
            .retain(|(_, at)| now.duration_since(*at) < LINE_LASTS);
        before != (self.point.is_some(), self.lines.len())
    }
    fn is_empty(&self) -> bool {
        self.point.is_none() && self.lines.is_empty()
    }
}

/// Where a mark lies in a picture of this many pixels.
fn pixel((x, y): (u16, u16), (width, height): (i32, i32)) -> (i32, i32) {
    let at = |share: u16, size: i32| (share as i64 * (size as i64 - 1) / 65535) as i32;
    (at(x, width), at(y, height))
}

/// The helper's name as it is written beside the pointer.
fn short_name(controller: &str) -> String {
    controller
        .split('@')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() && !('\u{200e}'..='\u{202e}').contains(c))
        .take(24)
        .collect()
}

pub fn start(
    channel: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
    display_id: Option<String>,
    controller: &str,
) -> tokio::task::JoinHandle<()> {
    let name = short_name(controller);
    tokio::spawn(async move {
        run(&channel, &authority, display_id.as_deref(), name).await;
        let _ = tokio::time::timeout(Duration::from_millis(500), channel.close()).await;
    })
}

async fn run(
    channel: &Arc<dyn Channel>,
    authority: &crate::input_transport::Authority,
    display_id: Option<&str>,
    name: String,
) -> Option<()> {
    let display = crate::capture::display(display_id).ok()?;
    let geometry = serde_json::json!({"type":"display","id":display.id,"width":display.width,"height":display.height}).to_string();
    // Its window comes with the first mark and goes when this does.
    let mut screen: Option<mpsc::SyncSender<Mark>> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let (mut opened, started) = (false, Instant::now());
    let (mut second, mut messages) = (Instant::now(), 0);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if (opened && authority.ended()) || (!opened && started.elapsed() > Duration::from_secs(60)) {
                    return None;
                }
                // Paused: nothing of the helper's stays on the screen.
                if crate::pause::is_paused() {
                    screen = None;
                }
            }
            event = channel.poll() => match event {
                Some(DataChannelEvent::OnOpen) => {
                    opened = true;
                    tokio::time::timeout(Duration::from_millis(500), channel.send_text(&geometry)).await.ok()?.ok()?;
                }
                Some(DataChannelEvent::OnMessage(message)) => {
                    if authority.ended() || !message.is_string {
                        return None;
                    }
                    let mark = parse(&message.data)?;
                    if second.elapsed() >= Duration::from_secs(1) {
                        (second, messages) = (Instant::now(), 0);
                    }
                    messages += 1;
                    if messages > MAX_PER_SECOND || !authority.live() || crate::pause::is_paused() {
                        continue;
                    }
                    let sender = screen.get_or_insert_with(|| overlay::show(display.clone(), name.clone()));
                    // A full line means that the window is behind: the next mark says where the pointer is by then.
                    if let Err(mpsc::TrySendError::Disconnected(_)) = sender.try_send(mark) {
                        screen = None;
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => return None,
                Some(_) => {}
            }
        }
    }
}

mod overlay {
    use super::*;
    use std::{cell::RefCell, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::*,
        },
    };

    const CLASS: &str = "BeaconRemote.Pointer";
    /// Never drawn: Windows leaves these pixels out, so the screen under them shows.
    const NOTHING: u32 = 0x0003_0201;
    const CORAL: u32 = 0x004a_5aff;
    const WHITE: u32 = 0x00ff_ffff;
    const DARK: u32 = 0x001f_1714;

    struct Shown {
        ink: Ink,
        name: Vec<u16>,
        size: (i32, i32),
        /// 1 for a display of 1080 lines.
        scale: f32,
        /// Beacon's own windows, which stay clear: nobody may cover Stop or a question with a drawing.
        clear: Vec<[i32; 4]>,
    }
    thread_local! {
        static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    }
    /// What `window`'s class makes of it: one of Beacon's windows the marks must not cover.
    unsafe fn ours(window: HWND) -> bool {
        let mut name = [0u16; 64];
        let length = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0);
        let name = String::from_utf16_lossy(&name[..length as usize]);
        name.starts_with("BeaconRemote") && name != CLASS
    }
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> windows_sys::core::BOOL {
        // A question of Windows' own belongs to the window that asks.
        if IsWindowVisible(window) != 0 && (ours(window) || ours(GetWindow(window, GW_OWNER))) {
            let mut area: RECT = std::mem::zeroed();
            if GetWindowRect(window, &mut area) != 0 {
                (*(list as *mut Vec<[i32; 4]>)).push([
                    area.left,
                    area.top,
                    area.right,
                    area.bottom,
                ]);
            }
        }
        1
    }
    /// Where Beacon's own windows are, counted from the shared display's corner.
    unsafe fn our_windows(display: &Display) -> Vec<[i32; 4]> {
        let mut list: Vec<[i32; 4]> = Vec::new();
        EnumWindows(Some(collect), (&mut list as *mut Vec<[i32; 4]>) as LPARAM);
        for [left, top, right, bottom] in &mut list {
            *left -= display.origin_x;
            *right -= display.origin_x;
            *top -= display.origin_y;
            *bottom -= display.origin_y;
        }
        list
    }
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// Shows marks on `display` until the sender is dropped.
    pub fn show(display: Display, name: String) -> mpsc::SyncSender<Mark> {
        let (sender, receiver) = mpsc::sync_channel(256);
        let _ = std::thread::Builder::new()
            .name("pointer".into())
            .spawn(move || unsafe { run(&display, &name, &receiver) });
        sender
    }

    unsafe fn stroke(dc: HDC, points: &[POINT], width: i32, color: u32) {
        let pen = CreatePen(PS_SOLID, width, color);
        let old = SelectObject(dc, pen);
        // A line of one point is a dot.
        if let [only] = points {
            MoveToEx(dc, only.x, only.y, null_mut());
            LineTo(dc, only.x + 1, only.y);
        } else {
            Polyline(dc, points.as_ptr(), points.len() as i32);
        }
        SelectObject(dc, old);
        DeleteObject(pen);
    }

    impl Shown {
        fn dip(&self, value: f32) -> i32 {
            (value * self.scale).round().max(1.0) as i32
        }
        unsafe fn paint(&self, dc: HDC) {
            for [left, top, right, bottom] in &self.clear {
                ExcludeClipRect(dc, *left, *top, *right, *bottom);
            }
            for (line, _) in &self.ink.lines {
                let points: Vec<POINT> = line
                    .iter()
                    .map(|at| pixel(*at, self.size))
                    .map(|(x, y)| POINT { x, y })
                    .collect();
                // White under the colour, so that it shows on anything.
                stroke(dc, &points, self.dip(9.0), WHITE);
                stroke(dc, &points, self.dip(5.0), CORAL);
            }
            let Some((at, _)) = self.ink.point else {
                return;
            };
            let (x, y) = pixel(at, self.size);
            for (radius, color) in [(12.0, WHITE), (9.0, CORAL)] {
                let radius = self.dip(radius);
                let brush = CreateSolidBrush(color);
                let old = (
                    SelectObject(dc, brush),
                    SelectObject(dc, GetStockObject(NULL_PEN)),
                );
                Ellipse(dc, x - radius, y - radius, x + radius + 1, y + radius + 1);
                SelectObject(dc, old.0);
                SelectObject(dc, old.1);
                DeleteObject(brush);
            }
            if self.name.len() <= 1 {
                return;
            }
            let face = wide("Segoe UI");
            // Not smoothed: a soft edge would mix with the colour that is left out.
            let font = CreateFontW(
                -self.dip(15.0),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                NONANTIALIASED_QUALITY as u32,
                0,
                face.as_ptr(),
            );
            let old = SelectObject(dc, font);
            let mut words = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(
                dc,
                self.name.as_ptr(),
                self.name.len() as i32 - 1,
                &mut words,
            );
            let (wide, high) = (words.cx + self.dip(14.0), words.cy + self.dip(6.0));
            // Beside the pointer, on the side where there is room.
            let gap = self.dip(18.0);
            let left = if x + gap + wide <= self.size.0 {
                x + gap
            } else {
                x - gap - wide
            };
            let top = (y - high / 2).clamp(0, (self.size.1 - high).max(0));
            let mut area = RECT {
                left,
                top,
                right: left + wide,
                bottom: top + high,
            };
            let brush = CreateSolidBrush(DARK);
            FillRect(dc, &area, brush);
            DeleteObject(brush);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, WHITE);
            DrawTextW(
                dc,
                self.name.as_ptr(),
                -1,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteObject(font);
        }
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        match message {
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let screen = BeginPaint(window, &mut paint);
                let area = paint.rcPaint;
                let (width, height) = (area.right - area.left, area.bottom - area.top);
                // Drawn aside and put up in one go, so that nothing flickers.
                let dc = CreateCompatibleDC(screen);
                let picture = CreateCompatibleBitmap(screen, width.max(1), height.max(1));
                let old = SelectObject(dc, picture);
                SetViewportOrgEx(dc, -area.left, -area.top, null_mut());
                let nothing = CreateSolidBrush(NOTHING);
                FillRect(dc, &area, nothing);
                DeleteObject(nothing);
                SHOWN.with(|shown| {
                    if let Some(shown) = shown.borrow().as_ref() {
                        shown.paint(dc);
                    }
                });
                BitBlt(
                    screen, area.left, area.top, width, height, dc, area.left, area.top, SRCCOPY,
                );
                SelectObject(dc, old);
                DeleteObject(picture);
                DeleteDC(dc);
                EndPaint(window, &paint);
                0
            }
            WM_ERASEBKGND => 1,
            // Beside WS_EX_TRANSPARENT, so that no press ever stays here.
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            _ => DefWindowProcW(window, message, w, l),
        }
    }

    unsafe fn run(display: &Display, name: &str, marks: &mpsc::Receiver<Mark>) {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        });
        let size = (display.width as i32, display.height as i32);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class.as_ptr(),
            wide("Beacon Remote pointer").as_ptr(),
            WS_POPUP,
            display.origin_x,
            display.origin_y,
            size.0,
            size.1,
            null_mut(),
            null_mut(),
            instance,
            std::ptr::null(),
        );
        if window.is_null() {
            return;
        }
        SetLayeredWindowAttributes(window, NOTHING, 0, LWA_COLORKEY);
        SHOWN.with(|shown| {
            *shown.borrow_mut() = Some(Shown {
                ink: Ink::default(),
                name: wide(name),
                size,
                scale: (size.1.min(size.0) as f32 / 1080.0).clamp(0.75, 3.0),
                clear: Vec::new(),
            })
        });
        let mut visible = false;
        'open: loop {
            let mut changed = false;
            // Nothing to draw needs no more than a look now and then.
            let wait = Duration::from_millis(if visible { 15 } else { 200 });
            let mut next = marks.recv_timeout(wait);
            let now = Instant::now();
            loop {
                match next {
                    Ok(mark) => {
                        changed = true;
                        SHOWN.with(|shown| {
                            if let Some(shown) = shown.borrow_mut().as_mut() {
                                shown.ink.add(mark, now);
                            }
                        });
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break 'open,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                }
                next = marks.try_recv().map_err(|error| match error {
                    mpsc::TryRecvError::Empty => mpsc::RecvTimeoutError::Timeout,
                    mpsc::TryRecvError::Disconnected => mpsc::RecvTimeoutError::Disconnected,
                });
            }
            let empty = SHOWN.with(|shown| {
                shown.borrow_mut().as_mut().is_none_or(|shown| {
                    changed |= shown.ink.fade(now);
                    shown.ink.is_empty()
                })
            });
            if !empty {
                let clear = our_windows(display);
                SHOWN.with(|shown| {
                    if let Some(shown) = shown.borrow_mut().as_mut() {
                        changed |= shown.clear != clear;
                        shown.clear = clear;
                    }
                });
            }
            if changed {
                InvalidateRect(window, std::ptr::null(), 0);
            }
            if visible == empty {
                visible = !empty;
                // On top again each time: another window may have gone there since.
                SetWindowPos(
                    window,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOACTIVATE
                        | if visible {
                            SWP_SHOWWINDOW
                        } else {
                            SWP_HIDEWINDOW
                        },
                );
            }
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
        DestroyWindow(window);
        SHOWN.with(|shown| shown.borrow_mut().take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marks_within_the_screen_are_understood() {
        assert_eq!(
            parse(br#"{"type":"point","x":0,"y":65535}"#),
            Some(Mark::Point { x: 0, y: 65535 })
        );
        assert_eq!(
            parse(br#"{"type":"draw","x":1,"y":2,"start":true}"#),
            Some(Mark::Draw {
                x: 1,
                y: 2,
                start: true
            })
        );
        for wrong in [
            r#"{"type":"point","x":65536,"y":0}"#,
            r#"{"type":"point","x":-1,"y":0}"#,
            r#"{"type":"point","x":1.5,"y":0}"#,
            r#"{"type":"point","x":1,"y":0,"text":"hello"}"#,
            r#"{"type":"draw","x":1,"y":2}"#,
            r#"{"type":"click","x":1,"y":2}"#,
            "",
        ] {
            assert_eq!(parse(wrong.as_bytes()), None, "{wrong}");
        }
        let long = format!(
            r#"{{"type":"point","x":1,"y":2{}}}"#,
            " ".repeat(MAX_MESSAGE)
        );
        assert_eq!(parse(long.as_bytes()), None);
    }

    #[test]
    fn a_mark_lands_on_the_shared_display_and_never_beside_it() {
        assert_eq!(pixel((0, 0), (1920, 1080)), (0, 0));
        assert_eq!(pixel((65535, 65535), (1920, 1080)), (1919, 1079));
        assert_eq!(pixel((32768, 32768), (1921, 1081)), (960, 540));
    }

    #[test]
    fn everything_fades_and_a_long_drawing_loses_its_oldest_lines() {
        let start = Instant::now();
        let mut ink = Ink::default();
        ink.add(
            Mark::Draw {
                x: 1,
                y: 1,
                start: true,
            },
            start,
        );
        ink.add(
            Mark::Draw {
                x: 2,
                y: 2,
                start: false,
            },
            start + Duration::from_secs(1),
        );
        ink.add(
            Mark::Draw {
                x: 9,
                y: 9,
                start: true,
            },
            start + Duration::from_secs(2),
        );
        assert_eq!(
            ink.lines
                .iter()
                .map(|(line, _)| line.len())
                .collect::<Vec<_>>(),
            [2, 1]
        );
        assert!(!ink.fade(start + Duration::from_secs(3)));
        assert!(ink.fade(start + Duration::from_secs(5)));
        assert!(ink.point.is_none() && ink.lines.len() == 2);
        assert!(ink.fade(start + Duration::from_millis(7500)));
        assert_eq!(ink.lines.len(), 1);
        assert!(ink.fade(start + Duration::from_secs(9)));
        assert!(ink.is_empty());
        // Going on with a line that has faded begins a new one.
        ink.add(
            Mark::Draw {
                x: 3,
                y: 3,
                start: false,
            },
            start,
        );
        for at in 0..MAX_POINTS as u16 + 50 {
            ink.add(
                Mark::Draw {
                    x: at,
                    y: 0,
                    start: at == 10,
                },
                start,
            );
        }
        assert_eq!(ink.lines.len(), 1);
        assert_eq!(ink.lines[0].0.len(), MAX_POINTS);
    }

    #[test]
    fn the_name_is_short_and_plain() {
        assert_eq!(short_name("ann@example.com"), "ann");
        assert_eq!(short_name("a\u{202e}b\nc@x"), "abc");
        assert_eq!(short_name(&"x".repeat(80)).len(), 24);
    }
}
