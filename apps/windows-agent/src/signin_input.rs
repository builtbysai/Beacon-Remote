//! Sign-in input is separate from the ordinary desktop adapter. No clipboard,
//! commands, desktop switching, UIAccess, token borrowing or SAS key emulation.
//! Secure attention is a separate fixed-purpose service request after key release.
use crate::{
    signin_scope::{self, SignInScope, TICKS_PER_MILLISECOND as T},
    HostError,
};
use beacon_remote_core::{Display, Input, MouseButton, PenPhase, TouchPhase, MAX_TOUCH_CONTACTS};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    os::windows::io::AsRawHandle,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::*,
    System::Threading::WaitForSingleObject,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use zeroize::{Zeroize, Zeroizing};

const MAX_MESSAGE: usize = 4096;
const IDLE: u64 = 1500 * T;
const CLEANUP: u64 = 3000 * T;
const SILENCE: u64 = 30_000 * T;
/// Shift, Ctrl, Alt and the Windows keys: the only keys a person holds down on the sign-in screen.
fn modifier(scan_code: u16, extended: bool) -> bool {
    matches!(
        (scan_code, extended),
        (0x2a | 0x36 | 0x1d | 0x38, _) | (0x5b | 0x5c, true)
    )
}
/// Names the rule that refused it, so the error log says which one ended a connection.
#[track_caller]
fn rejected() -> HostError {
    format!(
        "Sign-in input unavailable or rejected (signin_input.rs:{})",
        std::panic::Location::caller().line()
    )
    .into()
}
struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    fn physical() -> Result<Self, HostError> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.is_null() {
            return Err(rejected());
        }
        Ok(Self(previous))
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Layout {
    device: [u16; 32],
    monitor: usize,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    virtual_left: i32,
    virtual_top: i32,
    virtual_width: i32,
    virtual_height: i32,
    rotation: u32,
}
impl Layout {
    fn read() -> Result<Self, HostError> {
        let _dpi = Dpi::physical()?;
        // The monitor shown to the viewer (ADR 0068, several monitors), else the main one.
        let shown = crate::signin_capture::SHOWN_MONITOR.load(Ordering::Acquire);
        if shown == crate::signin_capture::ALL_MONITORS {
            return Self::spanning();
        }
        let monitor = if shown != 0 {
            shown as _
        } else {
            unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
        };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
        if monitor.is_null()
            || unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast()) } == 0
            || (shown == 0 && info.monitorInfo.dwFlags & 1 == 0)
        {
            return Err(rejected());
        }
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if unsafe { EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) }
            == 0
            || mode.dmFields & DM_DISPLAYORIENTATION == 0
        {
            return Err(rejected());
        }
        let rect = info.monitorInfo.rcMonitor;
        let layout = Self {
            device: info.szDevice,
            monitor: monitor as usize,
            left: rect.left,
            top: rect.top,
            width: rect
                .right
                .checked_sub(rect.left)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(rejected)?,
            height: rect
                .bottom
                .checked_sub(rect.top)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(rejected)?,
            virtual_left: unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
            virtual_top: unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
            virtual_width: unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) },
            virtual_height: unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) },
            rotation: unsafe { mode.Anonymous1.Anonymous2.dmDisplayOrientation },
        };
        if layout.width == 0
            || layout.height == 0
            || layout.rotation > 3
            || mode.dmPelsWidth != layout.width
            || mode.dmPelsHeight != layout.height
        {
            return Err(rejected());
        }
        layout.monitor_pointer(0, 0)?;
        layout.monitor_pointer(layout.width - 1, layout.height - 1)?;
        Ok(layout)
    }
    /// Every monitor at once: the whole virtual screen, in physical pixels (the caller made this thread DPI-aware), the
    /// same rectangle the combined picture shows.
    fn spanning() -> Result<Self, HostError> {
        let virtual_left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let virtual_top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let virtual_width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let virtual_height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        let layout = Self {
            device: [0; 32],
            monitor: 0,
            left: virtual_left,
            top: virtual_top,
            width: u32::try_from(virtual_width).map_err(|_| rejected())?,
            height: u32::try_from(virtual_height).map_err(|_| rejected())?,
            virtual_left,
            virtual_top,
            virtual_width,
            virtual_height,
            rotation: 0,
        };
        if layout.width == 0 || layout.height == 0 {
            return Err(rejected());
        }
        layout.pointer(0, 0)?;
        layout.pointer(layout.width - 1, layout.height - 1)?;
        Ok(layout)
    }
    /// The shown window's crop, when one is shown on this monitor (roadmap M7): input lands inside it.
    fn crop(&self, x: u32, y: u32) -> Result<(u32, u32), HostError> {
        match crate::signin_window::crop().filter(|_| self.monitor != 0) {
            Some((left, top, width, height)) => {
                // The window may have shrunk since this was sent.
                Ok((
                    left as u32 + x.min(width - 1),
                    top as u32 + y.min(height - 1),
                ))
            }
            None => Ok((x, y)),
        }
    }
    fn pointer(&self, x: u32, y: u32) -> Result<(i32, i32), HostError> {
        let (x, y) = self.crop(x, y)?;
        self.monitor_pointer(x, y)
    }
    fn monitor_pointer(&self, x: u32, y: u32) -> Result<(i32, i32), HostError> {
        if x >= self.width || y >= self.height {
            return Err(rejected());
        }
        Ok((
            axis(
                self.left as i64 + x as i64 - self.virtual_left as i64,
                self.virtual_width,
            )?,
            axis(
                self.top as i64 + y as i64 - self.virtual_top as i64,
                self.virtual_height,
            )?,
        ))
    }
    /// A picture pixel as a position for synthetic touch and pen. Windows counts those in physical pixels from the
    /// top left corner of all displays together, not from the main display's: measured on three displays, one above
    /// and one beside the main one, where uncorrected touches landed on another display.
    fn synthetic(&self, x: u32, y: u32) -> Result<(i32, i32), HostError> {
        let (x, y) = self.crop(x, y)?;
        if x >= self.width || y >= self.height {
            return Err(rejected());
        }
        Ok((
            self.left - self.virtual_left + x as i32,
            self.top - self.virtual_top + y as i32,
        ))
    }
    fn display(&self) -> Display {
        // One window shown: the viewer's picture is that window.
        let (width, height) = crate::signin_window::crop()
            .filter(|_| self.monitor != 0)
            .map_or((self.width, self.height), |(_, _, width, height)| {
                (width, height)
            });
        Display {
            id: crate::signin_capture::display_id(),
            width,
            height,
            origin_x: self.left,
            origin_y: self.top,
            scale: 1.0,
        }
    }
}
fn axis(pixel: i64, size: i32) -> Result<i32, HostError> {
    if size <= 0 || size > 65536 || pixel < 0 || pixel >= size as i64 {
        return Err(rejected());
    }
    // Center of the pixel's normalized absolute-input bin, not a CSS coordinate.
    Ok(((2 * pixel + 1) * 65536 / (2 * size as i64)).min(65535) as i32)
}

/// Whether this connection's input counts; false while someone else connected drives (ADR 0076).
static DRIVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub(crate) fn driving() -> bool {
    DRIVING.load(std::sync::atomic::Ordering::Acquire)
}
pub(crate) fn set_driving(on: bool) {
    DRIVING.store(on, std::sync::atomic::Ordering::Release);
}

/// Whether the viewer holds a button, a finger or the pen down.
static HOLDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn holding() -> bool {
    HOLDING.load(std::sync::atomic::Ordering::Acquire)
}

/// When the first key or button press since the last captured frame reached Windows; the video thread takes it to time
/// input to the next changed frame.
pub(crate) static LAST_INPUT: std::sync::Mutex<Option<std::time::Instant>> =
    std::sync::Mutex::new(None);
/// One touch frame for Windows: every finger in contact (or lifting), at `Layout::synthetic` positions.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TouchFrame {
    count: usize,
    contacts: [(u8, i32, i32, TouchPhase); MAX_TOUCH_CONTACTS],
}
impl TouchFrame {
    fn contacts(&self) -> &[(u8, i32, i32, TouchPhase)] {
        &self.contacts[..self.count]
    }
}
/// One pen event for Windows, at a `Layout::synthetic` position.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PenEvent {
    x: i32,
    y: i32,
    phase: PenPhase,
    pressure: u16,
    tilt_x: i8,
    tilt_y: i8,
    barrel: bool,
    eraser: bool,
}
/// Where the pen is: out of range, above the screen, or touching it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PenState {
    Away,
    Hovering,
    Touching,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    Pointer(i32, i32),
    /// A relative mouse move (a locked pointer).
    Relative(i32, i32),
    Touch(TouchFrame),
    Pen(PenEvent),
    Button(MouseButton, bool),
    Scroll(i32, bool),
    Scan(u16, bool, bool),
    Unicode(u16, bool),
}
trait Sink: Send {
    fn layout(&self) -> Result<Layout, HostError>;
    fn send(&mut self, event: Event) -> Result<(), HostError>;
    /// The name of the picture shown now, which pointer input must carry.
    fn display_id(&self) -> String {
        crate::signin_capture::DISPLAY.to_owned()
    }
    /// The displays changed. True when input goes on with the new layout, as on the owner's desktop.
    fn follow_displays(&self) -> bool {
        false
    }
    /// Whether keys are held as the person holds them (the owner's own desktop), or each is one complete tap (the
    /// sign-in screen and Windows' administrator prompt).
    fn holds_keys(&self) -> bool {
        false
    }
    /// The viewer let go of everything (true: it holds something down).
    fn holds(&self, _something: bool) {}
    /// The keyboard layout's key for a typed character, when it has one (see `text_keys`). None types it as Unicode.
    fn layout_key(&self, _unit: u16) -> Option<beacon_remote_session::text_keys::LayoutKey> {
        None
    }
}
trait Gate: Send + Sync {
    fn live(&self) -> bool;
    fn cleanup(&self) -> bool;
    fn stop(&self);
}
impl Gate for SignInScope {
    fn live(&self) -> bool {
        self.authorize().is_ok()
    }
    fn cleanup(&self) -> bool {
        self.release_allowed()
    }
    fn stop(&self) {
        SignInScope::stop(self);
    }
}
/// ADR 0068: what may still be delivered right after Windows has switched desktops. Only a release: it
/// starts nothing, and Windows keeps one button and key state for the whole session, so dropping it would leave a
/// button pressed (a stuck drag) on the desktop now shown. Anything else was aimed at the old desktop and is dropped.
fn delivered_across_a_switch(event: Event) -> bool {
    match event {
        Event::Button(_, false) | Event::Scan(_, _, false) | Event::Unicode(_, false) => true,
        // Lifting the pen or taking it away is a release too.
        Event::Pen(pen) => matches!(pen.phase, PenPhase::Up | PenPhase::Leave),
        // Lifting every finger is a release too.
        Event::Touch(frame) => frame
            .contacts()
            .iter()
            .all(|contact| contact.3 == TouchPhase::Up),
        _ => false,
    }
}
/// Windows' input, and the synthetic touch and pen devices once a viewer uses them (created on first use, Windows 10
/// 1809+).
struct WindowsSink {
    touch: isize,
    pen: isize,
}
impl Drop for WindowsSink {
    fn drop(&mut self) {
        for device in [self.touch, self.pen] {
            if device != 0 {
                unsafe {
                    windows_sys::Win32::UI::Controls::DestroySyntheticPointerDevice(device as _)
                };
            }
        }
    }
}
impl WindowsSink {
    fn pen(&mut self, pen: &PenEvent) -> Result<(), HostError> {
        use windows_sys::Win32::UI::{
            Controls::{CreateSyntheticPointerDevice, POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO},
            Input::Pointer::*,
        };
        if self.pen == 0 {
            let device =
                unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT) };
            if device.is_null() {
                return Err(rejected());
            }
            self.pen = device as isize;
        }
        let touching = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_FIRSTBUTTON;
        let mut flags = match pen.phase {
            PenPhase::Hover => POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE,
            PenPhase::Down => POINTER_FLAG_DOWN | touching,
            PenPhase::Move => POINTER_FLAG_UPDATE | touching,
            PenPhase::Up => POINTER_FLAG_UP | POINTER_FLAG_INRANGE,
            PenPhase::Leave => POINTER_FLAG_UPDATE,
        };
        let mut pen_flags = PEN_FLAG_NONE;
        if pen.barrel {
            flags |= POINTER_FLAG_SECONDBUTTON;
            pen_flags |= PEN_FLAG_BARREL;
        }
        if pen.eraser {
            pen_flags |= PEN_FLAG_ERASER | PEN_FLAG_INVERTED;
        }
        let mut info = POINTER_PEN_INFO::default();
        info.pointerInfo.pointerType = PT_PEN;
        info.pointerInfo.pointerId = 0;
        info.pointerInfo.ptPixelLocation = POINT { x: pen.x, y: pen.y };
        info.pointerInfo.pointerFlags = flags;
        info.penFlags = pen_flags;
        info.penMask = PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        info.pressure = u32::from(pen.pressure);
        info.tiltX = i32::from(pen.tilt_x);
        info.tiltY = i32::from(pen.tilt_y);
        let typed = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: windows_sys::Win32::UI::Controls::POINTER_TYPE_INFO_0 { penInfo: info },
        };
        if unsafe { InjectSyntheticPointerInput(self.pen as _, &typed, 1) } == 0 {
            return Err(rejected());
        }
        Ok(())
    }
    fn touch(&mut self, frame: &TouchFrame) -> Result<(), HostError> {
        use windows_sys::Win32::UI::{
            Controls::{CreateSyntheticPointerDevice, POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO},
            Input::Pointer::*,
        };
        if self.touch == 0 {
            let device = unsafe {
                CreateSyntheticPointerDevice(
                    PT_TOUCH,
                    MAX_TOUCH_CONTACTS as u32,
                    POINTER_FEEDBACK_DEFAULT,
                )
            };
            if device.is_null() {
                return Err(rejected());
            }
            self.touch = device as isize;
        }
        let mut infos = [POINTER_TYPE_INFO::default(); MAX_TOUCH_CONTACTS];
        for (info, &(id, x, y, phase)) in infos.iter_mut().zip(frame.contacts()) {
            let mut touch = POINTER_TOUCH_INFO::default();
            touch.pointerInfo.pointerType = PT_TOUCH;
            touch.pointerInfo.pointerId = u32::from(id);
            touch.pointerInfo.ptPixelLocation = POINT { x, y };
            touch.pointerInfo.pointerFlags = match phase {
                TouchPhase::Down => {
                    POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT
                }
                TouchPhase::Move => {
                    POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT
                }
                TouchPhase::Up => POINTER_FLAG_UP,
            };
            touch.touchFlags = TOUCH_FLAG_NONE;
            touch.touchMask = TOUCH_MASK_NONE;
            info.r#type = PT_TOUCH;
            info.Anonymous.touchInfo = touch;
        }
        if unsafe {
            InjectSyntheticPointerInput(self.touch as _, infos.as_ptr(), frame.count as u32)
        } == 0
        {
            return Err(rejected());
        }
        Ok(())
    }
}
impl Sink for WindowsSink {
    fn layout(&self) -> Result<Layout, HostError> {
        Layout::read()
    }
    fn holds_keys(&self) -> bool {
        crate::signin_worker::continuing() && crate::signin_worker::on_user_desktop()
    }
    fn layout_key(&self, unit: u16) -> Option<beacon_remote_session::text_keys::LayoutKey> {
        beacon_remote_session::text_keys::for_unit(unit)
    }
    fn display_id(&self) -> String {
        crate::signin_capture::display_id()
    }
    fn follow_displays(&self) -> bool {
        if !crate::signin_worker::continuing() {
            return false;
        }
        crate::signin_capture::find_shown_again();
        true
    }
    fn holds(&self, something: bool) {
        if HOLDING.swap(something, Ordering::AcqRel)
            && !something
            && crate::signin_window::has_moved()
        {
            // The window was dragged and the screen is now still: take a new picture of where it is.
            crate::signin_capture::MONITOR_CHANGES.fetch_add(1, Ordering::AcqRel);
        }
    }
    fn send(&mut self, event: Event) -> Result<(), HostError> {
        // ADR 0068: Windows just switched desktops (sign-in, the owner's desktop, UAC). This event was meant for the
        // old one: drop it rather than deliver it somewhere the person did not aim it, unless it only releases
        // something held. By time, not "the first one": that lost the key a person answers a UAC prompt with.
        if crate::signin_worker::continuing() {
            crate::signin_worker::follow_input_desktop();
            if !crate::signin_worker::aimed_at_shown_desktop() && !delivered_across_a_switch(event)
            {
                return Ok(());
            }
        }
        if let Event::Touch(frame) = event {
            let _dpi = Dpi::physical()?;
            return self.touch(&frame);
        }
        if let Event::Pen(pen) = event {
            let _dpi = Dpi::physical()?;
            return self.pen(&pen);
        }
        let mut input = INPUT::default();
        let _dpi = if matches!(event, Event::Pointer(..)) {
            Some(Dpi::physical()?)
        } else {
            None
        };
        match event {
            Event::Touch(_) | Event::Pen(_) => unreachable!("sent above"),
            Event::Relative(dx, dy) => {
                input.r#type = INPUT_MOUSE;
                input.Anonymous.mi = MOUSEINPUT {
                    dx,
                    dy,
                    dwFlags: MOUSEEVENTF_MOVE,
                    ..Default::default()
                };
            }
            Event::Pointer(x, y) => {
                input.r#type = INPUT_MOUSE;
                input.Anonymous.mi = MOUSEINPUT {
                    dx: x,
                    dy: y,
                    dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    ..Default::default()
                };
            }
            Event::Button(button, down) => {
                let flags = match (button, down) {
                    (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                    (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                    (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                    (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                    (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
                };
                input.r#type = INPUT_MOUSE;
                input.Anonymous.mi = MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                };
            }
            Event::Scroll(amount, horizontal) => {
                input.r#type = INPUT_MOUSE;
                input.Anonymous.mi = MOUSEINPUT {
                    mouseData: amount as u32,
                    dwFlags: if horizontal {
                        MOUSEEVENTF_HWHEEL
                    } else {
                        MOUSEEVENTF_WHEEL
                    },
                    ..Default::default()
                };
            }
            Event::Scan(scan, extended, down) => {
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki = KEYBDINPUT {
                    wScan: scan,
                    dwFlags: KEYEVENTF_SCANCODE
                        | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 }
                        | if down { 0 } else { KEYEVENTF_KEYUP },
                    ..Default::default()
                };
            }
            Event::Unicode(unit, down) => {
                input.r#type = INPUT_KEYBOARD;
                input.Anonymous.ki = KEYBDINPUT {
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | if down { 0 } else { KEYEVENTF_KEYUP },
                    ..Default::default()
                };
            }
        }
        if unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) } != 1 {
            return Err(rejected());
        }
        Ok(())
    }
}
struct Tracked<S: Sink> {
    sink: S,
    gate: Arc<dyn Gate>,
    layout: Layout,
    keys: BTreeSet<(u16, bool)>,
    /// Modifiers the viewer holds. On the sign-in desktop they are pressed only around each key tap, never left down.
    modifiers: BTreeSet<(u16, bool)>,
    buttons: BTreeSet<MouseButton>,
    unicode: BTreeSet<u16>,
    /// Fingers in contact and where each last was (screen pixels): lifted on release like held keys.
    touches: BTreeMap<u8, (i32, i32)>,
    /// The pen and where it last was: lifted and taken away on release.
    pen: (PenState, i32, i32),
    sequence: u64,
    activity: u64,
    ended: Option<u64>,
    /// The picture the mouse was last moved on. A press counts only there: after a switch the mouse is still where it
    /// was on the earlier one.
    aimed_at: String,
    /// Since when the displays cannot be read (Windows is changing them).
    unreadable: Option<u64>,
}
/// How long the displays may be unreadable before input ends.
const DISPLAYS_CHANGING: u64 = 5000;
impl<S: Sink> Tracked<S> {
    fn new(sink: S, gate: Arc<dyn Gate>, now: u64) -> Result<Self, HostError> {
        let layout = sink.layout()?;
        let aimed_at = sink.display_id();
        Ok(Self {
            aimed_at,
            unreadable: None,
            sink,
            gate,
            layout,
            keys: BTreeSet::new(),
            modifiers: BTreeSet::new(),
            buttons: BTreeSet::new(),
            unicode: BTreeSet::new(),
            touches: BTreeMap::new(),
            pen: (PenState::Away, 0, 0),
            sequence: 0,
            activity: now,
            ended: None,
        })
    }
    fn held(&self) -> bool {
        !self.keys.is_empty()
            || !self.buttons.is_empty()
            || !self.unicode.is_empty()
            || !self.touches.is_empty()
            || self.pen.0 != PenState::Away
    }
    fn release(&mut self) {
        // Remembered modifiers are only a note for the next key; a release forgets them even when nothing can be sent.
        self.modifiers.clear();
        if !self.gate.cleanup() {
            return;
        }
        // Only successful key-ups relinquish cleanup ownership. Never send a
        // fresh down event while retrying a failed or partially completed send.
        self.keys.retain(|&(scan, ext)| {
            !self.gate.cleanup() || self.sink.send(Event::Scan(scan, ext, false)).is_err()
        });
        self.buttons.retain(|&button| {
            !self.gate.cleanup() || self.sink.send(Event::Button(button, false)).is_err()
        });
        self.unicode.retain(|&unit| {
            !self.gate.cleanup() || self.sink.send(Event::Unicode(unit, false)).is_err()
        });
        self.release_contacts();
    }
    /// Lifts every finger and the pen.
    fn release_contacts(&mut self) {
        // Every finger still down is lifted in one frame (Windows needs them together).
        if !self.touches.is_empty() && self.gate.cleanup() {
            let mut frame = TouchFrame {
                count: 0,
                contacts: [(0, 0, 0, TouchPhase::Up); MAX_TOUCH_CONTACTS],
            };
            for (&id, &(x, y)) in &self.touches {
                frame.contacts[frame.count] = (id, x, y, TouchPhase::Up);
                frame.count += 1;
            }
            if self.sink.send(Event::Touch(frame)).is_ok() {
                self.touches.clear();
            }
        }
        // The pen is lifted if touching, then taken out of range.
        let (state, x, y) = self.pen;
        let pen = |phase| {
            Event::Pen(PenEvent {
                x,
                y,
                phase,
                pressure: 0,
                tilt_x: 0,
                tilt_y: 0,
                barrel: false,
                eraser: false,
            })
        };
        if state == PenState::Touching
            && self.gate.cleanup()
            && self.sink.send(pen(PenPhase::Up)).is_ok()
        {
            self.pen.0 = PenState::Hovering;
        }
        if self.pen.0 == PenState::Hovering
            && self.gate.cleanup()
            && self.sink.send(pen(PenPhase::Leave)).is_ok()
        {
            self.pen.0 = PenState::Away;
        }
    }
    /// Whether pointer input names the picture shown now. False for an earlier one: it was aimed at what is no longer
    /// there and is dropped.
    fn aimed_here(&self, id: &str) -> Result<bool, HostError> {
        if id == self.sink.display_id() {
            Ok(true)
        } else if crate::signin_capture::once_shown(id) {
            Ok(false)
        } else {
            Err(rejected())
        }
    }
    /// Follows a change of the displays. False when this input should be dropped because of it.
    fn check_layout(&mut self, now: u64) -> Result<bool, HostError> {
        let layout = match self.sink.layout() {
            Ok(layout) => layout,
            Err(error) => {
                let since = *self.unreadable.get_or_insert(now);
                if !self.sink.follow_displays() || now.saturating_sub(since) >= DISPLAYS_CHANGING {
                    return Err(error);
                }
                return Ok(false);
            }
        };
        self.unreadable = None;
        if layout == self.layout {
            return Ok(true);
        }
        if !self.sink.follow_displays() {
            return Err(rejected());
        }
        self.release();
        self.layout = layout;
        crate::signin_capture::new_view();
        Ok(false)
    }
    fn end(&mut self, now: u64) {
        self.ended.get_or_insert(now);
        self.gate.stop();
        self.release();
    }
    fn live_send(&mut self, event: Event) -> Result<(), HostError> {
        if !self.gate.live() || self.sink.layout()? != self.layout {
            return Err(rejected());
        }
        self.sink.send(event)?;
        // For the latency trace: when a key or button went down (what an application acts on; its release and
        // pointer moves are not paired with a picture change). The first one not yet answered by a frame is kept.
        let touched = matches!(event, Event::Touch(frame) if frame.contacts().iter().any(|c| c.3 == TouchPhase::Down))
            || matches!(event, Event::Pen(pen) if pen.phase == PenPhase::Down);
        if touched
            || matches!(
                event,
                Event::Button(_, true) | Event::Scan(_, _, true) | Event::Unicode(_, true)
            )
        {
            if let Ok(mut last) = LAST_INPUT.lock() {
                last.get_or_insert_with(std::time::Instant::now);
            }
        }
        if !self.gate.live() {
            return Err(rejected());
        }
        Ok(())
    }
    /// The owner's desktop: a key goes down and up when the person's does, so Alt+Tab, the Windows key by itself,
    /// Ctrl with the mouse and a key held in a game work as at the computer.
    fn hold(&mut self, key: (u16, bool), down: bool) -> Result<(), HostError> {
        let is_modifier = modifier(key.0, key.1);
        if !down {
            self.modifiers.remove(&key);
            if self.keys.contains(&key) {
                self.live_send(Event::Scan(key.0, key.1, false))?;
                self.keys.remove(&key);
            }
            return Ok(());
        }
        if !is_modifier {
            // Held since before Windows came to this desktop: down now, before the key it goes with.
            for (scan, ext) in self.modifiers.clone() {
                if self.keys.insert((scan, ext)) {
                    self.live_send(Event::Scan(scan, ext, true))?;
                }
            }
        } else {
            self.modifiers.insert(key);
        }
        self.keys.insert(key);
        self.live_send(Event::Scan(key.0, key.1, true))
    }
    fn process(&mut self, sequence: u64, input: &Input, now: u64) -> Result<(), HostError> {
        let result = (|| {
            if self.ended.is_some()
                || sequence == 0
                || sequence <= self.sequence
                || !self.gate.live()
            {
                return Err(rejected());
            }
            input.validate().map_err(|_| rejected())?;
            if matches!(input, Input::ClipboardRead) {
                return Err(rejected());
            }
            self.sequence = sequence;
            self.activity = now;
            if !self.check_layout(now)? {
                return Ok(());
            }
            match input {
                Input::MovePointer { display_id, x, y } => {
                    if !self.aimed_here(display_id)? {
                        return Ok(());
                    }
                    let (x, y) = self.layout.pointer(*x, *y)?;
                    self.live_send(Event::Pointer(x, y))?;
                    self.aimed_at.clone_from(display_id);
                }
                Input::Key {
                    scan_code,
                    extended,
                    down,
                } => {
                    let key = (*scan_code, *extended);
                    if self.sink.holds_keys() {
                        return self.hold(key, *down);
                    }
                    // Held on the owner's desktop when Windows left it: let go before anything is pressed here.
                    if *down {
                        for (scan, ext) in self.keys.clone() {
                            self.live_send(Event::Scan(scan, ext, false))?;
                            self.keys.remove(&(scan, ext));
                        }
                    } else if self.keys.contains(&key) {
                        self.live_send(Event::Scan(key.0, key.1, false))?;
                        self.keys.remove(&key);
                    }
                    if modifier(*scan_code, *extended) {
                        // Shift, Ctrl, Alt and Windows are remembered, not pressed: a password screen never needs one
                        // held on its own, and nothing may be left down when Windows leaves this desktop on sign-in.
                        if *down {
                            self.modifiers.insert(key);
                        } else {
                            self.modifiers.remove(&key);
                        }
                    } else if *down {
                        // Every other key is one complete step, sent when it goes down, with the remembered modifiers
                        // around it; its later key-up is ignored. Enter submits the password on key-down and Windows
                        // leaves this desktop before the key-up arrives.
                        let around: Vec<_> = self.modifiers.iter().copied().collect();
                        for &(scan, ext) in &around {
                            self.keys.insert((scan, ext));
                            self.live_send(Event::Scan(scan, ext, true))?;
                        }
                        self.keys.insert(key);
                        self.live_send(Event::Scan(key.0, key.1, true))?;
                        self.live_send(Event::Scan(key.0, key.1, false))?;
                        self.keys.remove(&key);
                        for &(scan, ext) in around.iter().rev() {
                            self.live_send(Event::Scan(scan, ext, false))?;
                            self.keys.remove(&(scan, ext));
                        }
                    }
                }
                Input::Button { button, down } => {
                    if *down {
                        if self.aimed_at != self.sink.display_id() {
                            return Ok(());
                        }
                        self.buttons.insert(*button);
                        self.live_send(Event::Button(*button, true))?;
                    } else if self.buttons.contains(button) {
                        self.live_send(Event::Button(*button, false))?;
                        self.buttons.remove(button);
                    }
                }
                Input::Scroll {
                    horizontal,
                    vertical,
                } => {
                    if *horizontal != 0 {
                        self.live_send(Event::Scroll(*horizontal, true))?;
                    }
                    if *vertical != 0 {
                        self.live_send(Event::Scroll(*vertical, false))?;
                    }
                }
                Input::TypeText { text } => {
                    use beacon_remote_session::text_keys::{SHIFT_SCAN, UNICODE_GAP};
                    for unit in text.encode_utf16() {
                        // A character the layout has is pressed as its key (with Shift if needed), as a person types
                        // it; Unicode keys in a burst can all arrive as the latest character in some apps.
                        // Not while a key is held: a held Shift or Ctrl would change it.
                        if let Some(key) =
                            self.sink.layout_key(unit).filter(|_| self.keys.is_empty())
                        {
                            let shift = (SHIFT_SCAN, false);
                            let pressed = (key.scan, key.extended);
                            if key.shift {
                                self.keys.insert(shift);
                                self.live_send(Event::Scan(SHIFT_SCAN, false, true))?;
                            }
                            self.keys.insert(pressed);
                            self.live_send(Event::Scan(key.scan, key.extended, true))?;
                            self.live_send(Event::Scan(key.scan, key.extended, false))?;
                            self.keys.remove(&pressed);
                            if key.shift {
                                self.live_send(Event::Scan(SHIFT_SCAN, false, false))?;
                                self.keys.remove(&shift);
                            }
                            thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        self.unicode.insert(unit);
                        self.live_send(Event::Unicode(unit, true))?;
                        self.live_send(Event::Unicode(unit, false))?;
                        self.unicode.remove(&unit);
                        thread::sleep(UNICODE_GAP);
                    }
                }
                Input::ReleaseAll => {
                    self.release();
                    if self.held() {
                        return Err(rejected());
                    }
                }
                Input::KeepAlive => (),
                Input::ClipboardRead => return Err(rejected()),
                Input::MoveRelative { dx, dy } => {
                    self.live_send(Event::Relative(*dx, *dy))?;
                    self.aimed_at = self.sink.display_id();
                }
                Input::Pen {
                    display_id,
                    x,
                    y,
                    phase,
                    pressure,
                    tilt_x,
                    tilt_y,
                    barrel,
                    eraser,
                } => {
                    if !self.aimed_here(display_id)? {
                        return Ok(());
                    }
                    // A step may be lost while the picture changes: a pen that is down when it should not be is lifted
                    // first, and a move or lift of a pen that is not down means nothing.
                    if self.pen.0 == PenState::Touching
                        && matches!(phase, PenPhase::Hover | PenPhase::Down | PenPhase::Leave)
                    {
                        self.release_contacts();
                    }
                    // Each step follows from where the pen is: it goes down from above the screen (or straight from
                    // out of range), moves and lifts while touching, and leaves when not touching.
                    let next = match (self.pen.0, phase) {
                        (PenState::Away | PenState::Hovering, PenPhase::Hover) => {
                            PenState::Hovering
                        }
                        (PenState::Away | PenState::Hovering, PenPhase::Down) => PenState::Touching,
                        (PenState::Touching, PenPhase::Move) => PenState::Touching,
                        (PenState::Touching, PenPhase::Up) => PenState::Hovering,
                        (PenState::Hovering, PenPhase::Leave) => PenState::Away,
                        _ => return Ok(()),
                    };
                    let (sx, sy) = self.layout.synthetic(*x, *y)?;
                    let event = PenEvent {
                        x: sx,
                        y: sy,
                        phase: *phase,
                        pressure: if matches!(phase, PenPhase::Down | PenPhase::Move) {
                            *pressure
                        } else {
                            0
                        },
                        tilt_x: *tilt_x,
                        tilt_y: *tilt_y,
                        barrel: *barrel,
                        eraser: *eraser,
                    };
                    let before = self.pen;
                    self.pen = (next, sx, sy);
                    if let Err(error) = self.live_send(Event::Pen(event)) {
                        // Not delivered: the pen is where it was.
                        self.pen = before;
                        return Err(error);
                    }
                }
                Input::Touch {
                    display_id,
                    contacts,
                } => {
                    if !self.aimed_here(display_id)? {
                        return Ok(());
                    }
                    if contacts.iter().enumerate().any(|(at, contact)| {
                        contacts[..at].iter().any(|other| other.id == contact.id)
                    }) {
                        return Err(rejected());
                    }
                    // Windows needs every finger in every frame, and each one down, moving, then up. A frame may be
                    // lost while the picture changes, so when this one does not follow from the last, the fingers held
                    // are lifted and only fingers that go down now count.
                    if contacts.iter().any(|contact| {
                        self.touches.contains_key(&contact.id)
                            == (contact.phase == TouchPhase::Down)
                    }) || self
                        .touches
                        .keys()
                        .any(|id| !contacts.iter().any(|contact| contact.id == *id))
                    {
                        self.release_contacts();
                    }
                    let mut frame = TouchFrame {
                        count: 0,
                        contacts: [(0, 0, 0, TouchPhase::Up); MAX_TOUCH_CONTACTS],
                    };
                    for contact in contacts {
                        let known = self.touches.contains_key(&contact.id);
                        if known == (contact.phase == TouchPhase::Down) {
                            continue;
                        }
                        let (x, y) = self.layout.synthetic(contact.x, contact.y)?;
                        frame.contacts[frame.count] = (contact.id, x, y, contact.phase);
                        frame.count += 1;
                    }
                    if frame.count == 0 {
                        return Ok(());
                    }
                    for &(id, x, y, phase) in frame.contacts() {
                        if phase == TouchPhase::Up {
                            self.touches.remove(&id);
                        } else {
                            self.touches.insert(id, (x, y));
                        }
                    }
                    if let Err(error) = self.live_send(Event::Touch(frame)) {
                        // Not delivered: fingers that just went down are not held; known ones stay to be lifted.
                        for &(id, _, _, phase) in frame.contacts() {
                            if phase == TouchPhase::Down {
                                self.touches.remove(&id);
                            }
                        }
                        return Err(error);
                    }
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.end(now);
        }
        self.sink.holds(
            !self.buttons.is_empty()
                || !self.touches.is_empty()
                || self.pen.0 == PenState::Touching,
        );
        result
    }
    // Returns true once an ended scope has completed cleanup or exhausted its
    // bounded retry window. The latter remains explicitly unconfirmed.
    fn poll(&mut self, now: u64) -> bool {
        if !self.gate.live() || now.saturating_sub(self.activity) >= SILENCE {
            self.end(now);
        }
        if let Some(ended) = self.ended {
            self.release();
            return !self.held() || now.saturating_sub(ended) >= CLEANUP;
        }
        if now.saturating_sub(self.activity) >= IDLE {
            self.release();
            if self.held() {
                self.end(now);
            }
        }
        false
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SignInEvent {
    Input(Input),
    Attention(AttentionInput),
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum AttentionInput {
    SecureAttention {},
    /// The person answered "Still there?".
    StillHere {},
    /// Privacy mode on the owner's desktop (ADR 0068): blank the local monitor while the viewer works.
    LocalPrivacy {
        blank: bool,
    },
    /// Show another of the owner's monitors (ADR 0068); 0 is the main one.
    SelectMonitor {
        index: u8,
    },
    /// Show every monitor at once, laid out as Windows arranges them (ADR 0068).
    AllMonitors {},
    /// The viewer draws the pointer at its own mouse position (no round trip); the worker sends its shape instead.
    LocalCursor {
        on: bool,
    },
    /// ADR 0071: the viewer times this input channel; the worker answers at once with the same id.
    LatencyPing {
        id: u64,
    },
    /// ADR 0071: the viewer wants a copy of each small frame on a lane of its own.
    FastFrames {},
    /// Roadmap M5: the computer's sound on (the worker opens its lane) or off.
    Sound {
        on: bool,
    },
    /// Roadmap M4: the viewer shares a folder as a drive (the worker opens its lane) or stops.
    ShareFolder {
        on: bool,
    },
    /// Roadmap M6: the viewer's camera on (the worker opens its lane) or off.
    Camera {
        on: bool,
    },
    /// ADR 0080: a terminal (the worker opens its lane), or its end.
    Terminal {
        on: bool,
    },
    /// ADR 0082: tunnels to ports (the worker opens their lane), or their end.
    Ports {
        on: bool,
    },
    /// ADR 0118: a check for what is wrong (the worker opens its lane), or its end.
    Check {
        on: bool,
    },
    /// ADR 0080: whether the viewer shows the picture; hidden, nothing is captured.
    Picture {
        on: bool,
    },
    /// ADR 0110: whether the picture is to use less data.
    LessData {
        on: bool,
    },
    /// ADR 0125: the space the viewer has for the picture, in its own pixels.
    PictureSpace {
        width: u16,
        height: u16,
    },
    /// Roadmap M7: the owner's application windows, to pick one.
    ListWindows {},
    /// Show one window (its id from the list), or the whole monitor again with `select_monitor`.
    SelectWindow {
        id: i64,
    },
}
impl SignInEvent {
    /// Whether a person did this. The viewer's page sends the others on its own, also with nobody in front of it.
    fn is_use(&self) -> bool {
        !matches!(
            self,
            Self::Input(Input::KeepAlive | Input::ReleaseAll)
                | Self::Attention(
                    AttentionInput::LatencyPing { .. }
                        | AttentionInput::LocalCursor { .. }
                        | AttentionInput::FastFrames {}
                        | AttentionInput::Picture { .. }
                        | AttentionInput::LessData { .. }
                        | AttentionInput::PictureSpace { .. }
                )
        )
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Command {
    version: u8,
    scope: String,
    lease_id: String,
    instance_id: String,
    console_session_id: u32,
    sequence: u64,
    input: SignInEvent,
}
impl Command {
    fn decode(bytes: &[u8]) -> Result<Self, HostError> {
        if bytes.len() > MAX_MESSAGE {
            return Err(rejected());
        }
        let command: Self = serde_json::from_slice(bytes).map_err(|_| rejected())?;
        if command.version != 1 || command.scope != "windows:sign-in" || command.sequence == 0 {
            return Err(rejected());
        }
        Ok(command)
    }
}
impl Drop for Command {
    fn drop(&mut self) {
        if let SignInEvent::Input(Input::TypeText { text }) = &mut self.input {
            text.zeroize();
        }
    }
}
/// One authenticated peer's input lane. It cannot be constructed from an
/// ordinary desktop grant. Transport must end its shared scope on peer loss.
pub struct SignInInput {
    scope: Arc<SignInScope>,
    state: Arc<Mutex<Tracked<WindowsSink>>>,
    cancel: Arc<AtomicBool>,
    watchdog: Option<JoinHandle<()>>,
    /// The viewer switched monitors: the display message must be sent again.
    geometry_changed: bool,
    /// A latency ping to answer (its id), sent by the input loop.
    pong: Option<u64>,
    /// The viewer asked for the window list; the input loop sends it.
    windows_asked: bool,
}
impl SignInInput {
    /// Whether the display message must be sent again (a monitor switch); clears it.
    pub fn take_geometry_change(&mut self) -> bool {
        std::mem::take(&mut self.geometry_changed)
    }
    /// The latency ping to answer now, if one came in; clears it.
    pub fn take_pong(&mut self) -> Option<u64> {
        self.pong.take()
    }
    /// Whether the window list must be sent; clears it.
    pub fn take_windows_asked(&mut self) -> bool {
        std::mem::take(&mut self.windows_asked)
    }
    pub fn start(scope: Arc<SignInScope>) -> Result<Self, HostError> {
        let result = Self::start_inner(scope.clone());
        if let Err(error) = &result {
            scope.stop_because(&error.to_string());
        }
        result
    }
    fn start_inner(scope: Arc<SignInScope>) -> Result<Self, HostError> {
        scope.authorize()?;
        let state = Arc::new(Mutex::new(Tracked::new(
            WindowsSink { touch: 0, pen: 0 },
            scope.clone(),
            signin_scope::tick(),
        )?));
        let cancel = Arc::new(AtomicBool::new(false));
        let watcher_state = state.clone();
        let watcher_cancel = cancel.clone();
        let watcher_scope = scope.clone();
        let watchdog = thread::Builder::new()
            .name("signin-input-expiry".into())
            .spawn(move || loop {
                let Ok(mut state) = watcher_state.lock() else {
                    watcher_scope.stop();
                    return;
                };
                let now = signin_scope::tick();
                if watcher_cancel.load(Ordering::Acquire) {
                    state.end(now);
                }
                if state.poll(now) {
                    return;
                }
                drop(state);
                thread::sleep(Duration::from_millis(25));
            })?;
        Ok(Self {
            scope,
            state,
            cancel,
            geometry_changed: false,
            pong: None,
            windows_asked: false,
            watchdog: Some(watchdog),
        })
    }
    pub fn geometry(&self) -> Result<Display, HostError> {
        self.scope.authorize()?;
        let mut state = self.state.lock().map_err(|_| rejected())?;
        if state.check_layout(signin_scope::tick()).is_err() {
            self.scope.stop();
            return Err(rejected());
        }
        Ok(state.layout.display())
    }
    /// Releases everything this connection holds.
    pub(crate) fn let_go(&self) -> Result<(), HostError> {
        self.state.lock().map_err(|_| rejected())?.release();
        Ok(())
    }
    pub fn receive(&mut self, bytes: Vec<u8>) -> Result<(), HostError> {
        let bytes = Zeroizing::new(bytes);
        let result = (|| {
            let command = Command::decode(&bytes)?;
            self.scope.authorize_binding(
                &command.lease_id,
                &command.instance_id,
                command.console_session_id,
            )?;
            if command.input.is_use() {
                self.scope.used();
            }
            let mut state = self.state.lock().map_err(|_| rejected())?;
            // Someone else drives (ADR 0076): this connection watches. Its messages still count as a sign of life.
            if !driving() {
                return state.process(command.sequence, &Input::KeepAlive, signin_scope::tick());
            }
            match &command.input {
                SignInEvent::Input(input) => {
                    state.process(command.sequence, input, signin_scope::tick())
                }
                SignInEvent::Attention(AttentionInput::StillHere {}) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())
                }
                SignInEvent::Attention(AttentionInput::SecureAttention {}) => {
                    // Shares the input lane's replay sequence. Release all owned
                    // keys/buttons before the service can request secure attention.
                    state.process(command.sequence, &Input::ReleaseAll, signin_scope::tick())?;
                    self.scope.request_attention(command.sequence)
                }
                SignInEvent::Attention(AttentionInput::LocalPrivacy { blank }) => {
                    // Shares the input lane's replay sequence; only while continuing on the owner's own desktop (the
                    // sign-in screen has nothing private to hide, and Windows' own screens must stay visible).
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    if *blank && !crate::signin_worker::continuing() {
                        return Err(rejected());
                    }
                    crate::signin_privacy::set(*blank);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::SelectMonitor { index }) => {
                    // Nothing held may cross to another monitor's coordinates; then capture and input both move.
                    state.process(command.sequence, &Input::ReleaseAll, signin_scope::tick())?;
                    if !crate::signin_worker::continuing()
                        || !crate::signin_capture::show_monitor(usize::from(*index))
                    {
                        return Err(rejected());
                    }
                    state.layout = state.sink.layout()?;
                    self.geometry_changed = true;
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::AllMonitors {}) => {
                    // As a switch: nothing held crosses over; then the picture and the pointer span every monitor.
                    state.process(command.sequence, &Input::ReleaseAll, signin_scope::tick())?;
                    if !crate::signin_worker::continuing()
                        || !crate::signin_capture::show_all_monitors()
                    {
                        return Err(rejected());
                    }
                    state.layout = state.sink.layout()?;
                    self.geometry_changed = true;
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::ShareFolder { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_folder(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Camera { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_camera(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::FastFrames {}) => {
                    // Only how frames travel changes; nothing is injected.
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_fast_frames(true);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Sound { on }) => {
                    // Only where the sound goes changes; nothing is injected.
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_sound(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Terminal { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_terminal(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Ports { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_ports(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Check { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_check(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::Picture { on }) => {
                    // Nothing stays held on a screen nobody sees.
                    state.process(command.sequence, &Input::ReleaseAll, signin_scope::tick())?;
                    crate::signin_media::show_picture(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::LessData { on }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::want_less_data(*on);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::PictureSpace { width, height }) => {
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_media::picture_space(Some((
                        u32::from(*width),
                        u32::from(*height),
                    )));
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::ListWindows {}) => {
                    // Answered everywhere (an empty list away from the owner's desktop), so a viewer asking early is not
                    // cut off.
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    self.windows_asked = true;
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::SelectWindow { id }) => {
                    // As a monitor switch: nothing held crosses over; then capture and input follow the window. A window
                    // that closed since the list was sent is simply not shown (the connection carries on).
                    state.process(command.sequence, &Input::ReleaseAll, signin_scope::tick())?;
                    if *id <= 0 {
                        return Err(rejected());
                    }
                    if crate::signin_worker::continuing()
                        && crate::signin_capture::show_window(*id as isize)
                    {
                        state.layout = state.sink.layout()?;
                    }
                    self.geometry_changed = true;
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::LatencyPing { id }) => {
                    // Shares the input lane's replay sequence; nothing is injected.
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    if *id == 0 || *id > (1 << 31) {
                        return Err(rejected());
                    }
                    self.pong = Some(*id);
                    Ok(())
                }
                SignInEvent::Attention(AttentionInput::LocalCursor { on }) => {
                    // The viewer draws the pointer itself; the picture stops including it. Nothing is injected.
                    state.process(command.sequence, &Input::KeepAlive, signin_scope::tick())?;
                    crate::signin_capture::set_local_cursor(*on);
                    Ok(())
                }
            }
        })();
        if let Err(error) = &result {
            self.scope.stop_because(&error.to_string());
            if let Ok(mut state) = self.state.lock() {
                state.end(signin_scope::tick());
            }
        }
        result
    }
    /// Counts only, never which keys: for the supervisor's log when cleanup is not confirmed.
    pub fn cleanup_summary(&self) -> String {
        self.state.lock().map_or_else(
            |_| "state unavailable".into(),
            |state| {
                format!(
                    "ended {}, keys {}, buttons {}, text {}",
                    state.ended.is_some(),
                    state.keys.len(),
                    state.buttons.len(),
                    state.unicode.len()
                )
            },
        )
    }
    pub fn cleanup_confirmed(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.ended.is_some() && !state.held())
    }
}

impl Drop for SignInInput {
    fn drop(&mut self) {
        self.scope.stop();
        self.cancel.store(true, Ordering::Release);
        if let Some(watchdog) = self.watchdog.take() {
            unsafe {
                WaitForSingleObject(watchdog.as_raw_handle(), 3500);
            }
            if watchdog.is_finished() {
                let _ = watchdog.join();
            }
        }
        if self.state.try_lock().map_or(true, |state| state.held()) {
            eprintln!("Sign-in input cleanup could not be confirmed on its original desktop.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct TestGate {
        live: AtomicBool,
        cleanup: AtomicBool,
    }
    impl Gate for TestGate {
        fn live(&self) -> bool {
            self.live.load(Ordering::Acquire)
        }
        fn cleanup(&self) -> bool {
            self.cleanup.load(Ordering::Acquire)
        }
        fn stop(&self) {
            self.live.store(false, Ordering::Release);
        }
    }
    struct TestSink {
        events: Arc<Mutex<Vec<Event>>>,
        layout: Layout,
        fail_up: Arc<AtomicBool>,
        expire_after_down: Option<Arc<TestGate>>,
        /// A one-key layout for the text tests: 'a' (scan 0x1e) and 'A' (with Shift); everything else is Unicode.
        layout_keys: bool,
        shown: String,
        /// Whether the owner's own desktop is shown, where keys are held.
        desktop: Arc<AtomicBool>,
    }
    impl Sink for TestSink {
        fn layout(&self) -> Result<Layout, HostError> {
            Ok(self.layout)
        }
        fn display_id(&self) -> String {
            self.shown.clone()
        }
        fn holds_keys(&self) -> bool {
            self.desktop.load(Ordering::Acquire)
        }
        fn layout_key(&self, unit: u16) -> Option<beacon_remote_session::text_keys::LayoutKey> {
            (self.layout_keys && (unit == 'a' as u16 || unit == 'A' as u16)).then_some(
                beacon_remote_session::text_keys::LayoutKey {
                    scan: 0x1e,
                    extended: false,
                    shift: unit == 'A' as u16,
                },
            )
        }
        fn send(&mut self, event: Event) -> Result<(), HostError> {
            self.events.lock().unwrap().push(event);
            if matches!(
                event,
                Event::Scan(_, _, true) | Event::Unicode(_, true) | Event::Button(_, true)
            ) {
                if let Some(gate) = &self.expire_after_down {
                    gate.live.store(false, Ordering::Release);
                }
            }
            if self.fail_up.load(Ordering::Acquire)
                && matches!(
                    event,
                    Event::Scan(_, _, false) | Event::Unicode(_, false) | Event::Button(_, false)
                )
            {
                return Err(rejected());
            }
            Ok(())
        }
    }
    fn layout() -> Layout {
        Layout {
            device: [0; 32],
            monitor: 1,
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            virtual_left: -1920,
            virtual_top: -1080,
            virtual_width: 3840,
            virtual_height: 2160,
            rotation: 0,
        }
    }
    fn fixture() -> (Tracked<TestSink>, Arc<TestGate>) {
        let gate = Arc::new(TestGate {
            live: AtomicBool::new(true),
            cleanup: AtomicBool::new(true),
        });
        let sink = TestSink {
            events: Arc::new(Mutex::new(Vec::new())),
            layout: layout(),
            fail_up: Arc::new(AtomicBool::new(false)),
            expire_after_down: None,
            layout_keys: false,
            shown: crate::signin_capture::DISPLAY.into(),
            desktop: Arc::new(AtomicBool::new(false)),
        };
        (Tracked::new(sink, gate.clone(), 1000).unwrap(), gate)
    }
    #[test]
    fn only_what_a_person_does_counts_as_use() {
        let is_use = |event: serde_json::Value| {
            serde_json::from_value::<SignInEvent>(event)
                .unwrap()
                .is_use()
        };
        for sent_by_the_page in [
            serde_json::json!({"type":"keep_alive"}),
            serde_json::json!({"type":"release_all"}),
            serde_json::json!({"type":"latency_ping","id":1}),
            serde_json::json!({"type":"local_cursor","on":true}),
            serde_json::json!({"type":"fast_frames"}),
        ] {
            assert!(!is_use(sent_by_the_page));
        }
        for done_by_a_person in [
            serde_json::json!({"type":"still_here"}),
            serde_json::json!({"type":"type_text","text":"a"}),
            serde_json::json!({"type":"select_monitor","index":0}),
        ] {
            assert!(is_use(done_by_a_person));
        }
    }
    #[test]
    fn text_the_layout_has_is_typed_as_keys_and_the_rest_as_unicode() {
        let (mut state, _gate) = fixture();
        state.sink.layout_keys = true;
        state
            .process(
                1,
                &Input::TypeText {
                    text: "aA€".into()
                },
                1000,
            )
            .unwrap();
        assert!(
            state.sink.events.lock().unwrap().as_slice()
                == [
                    Event::Scan(0x1e, false, true),
                    Event::Scan(0x1e, false, false),
                    Event::Scan(0x2a, false, true),
                    Event::Scan(0x1e, false, true),
                    Event::Scan(0x1e, false, false),
                    Event::Scan(0x2a, false, false),
                    Event::Unicode(0x20ac, true),
                    Event::Unicode(0x20ac, false),
                ]
        );
        assert!(!state.held());
    }
    /// Something physically held on the sign-in desktop: a pressed mouse button (keys are always complete taps).
    fn down() -> Input {
        Input::Button {
            button: MouseButton::Left,
            down: true,
        }
    }
    fn touch(contacts: &[(u8, u32, u32, &str)]) -> Input {
        serde_json::from_value(serde_json::json!({
            "type": "touch",
            "displayId": crate::signin_capture::DISPLAY,
            "contacts": contacts.iter().map(|(id, x, y, phase)| serde_json::json!({"id": id, "x": x, "y": y, "phase": phase})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }
    fn touch_events(state: &Tracked<TestSink>) -> Vec<Vec<(u8, i32, i32, TouchPhase)>> {
        state
            .sink
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                Event::Touch(frame) => Some(frame.contacts().to_vec()),
                _ => None,
            })
            .collect()
    }
    #[test]
    fn touch_and_pen_count_from_the_corner_of_all_displays() {
        // Measured on Windows 11 with these three displays: one above the main one, and an upright one beside it.
        let on = |left, top, width, height| Layout {
            left,
            top,
            width,
            height,
            virtual_left: 0,
            virtual_top: -1339,
            virtual_width: 3000,
            virtual_height: 2419,
            ..layout()
        };
        let main = on(0, 0, 1920, 1080);
        assert_eq!(main.synthetic(300, 300).unwrap(), (300, 1639));
        let above = on(0, -1080, 1920, 1080);
        assert_eq!(above.synthetic(400, 380).unwrap(), (400, 639));
        let upright = on(1920, -1339, 1080, 1920);
        assert_eq!(upright.synthetic(780, 1639).unwrap(), (2700, 1639));
    }
    #[test]
    fn touch_frames_follow_the_fingers_held_and_are_lifted_on_release() {
        let (mut state, _gate) = fixture();
        state
            .process(1, &touch(&[(0, 10, 20, "down")]), 1001)
            .unwrap();
        state
            .process(
                2,
                &touch(&[(0, 12, 22, "move"), (1, 100, 200, "down")]),
                1002,
            )
            .unwrap();
        assert!(state.held());
        // A release lifts both fingers in one frame, at their last positions, counted from the corner of all
        // displays (1920 to the left of this one and 1080 above it).
        state.process(3, &Input::ReleaseAll, 1003).unwrap();
        assert!(!state.held());
        let frames = touch_events(&state);
        assert_eq!(
            frames.last().unwrap(),
            &vec![
                (0, 1932, 1102, TouchPhase::Up),
                (1, 2020, 1280, TouchPhase::Up)
            ]
        );
    }
    fn pen(x: u32, y: u32, phase: &str, pressure: u16) -> Input {
        serde_json::from_value(serde_json::json!({
            "type": "pen", "displayId": crate::signin_capture::DISPLAY, "x": x, "y": y, "phase": phase,
            "pressure": pressure, "tiltX": 0, "tiltY": 0, "barrel": false, "eraser": false,
        }))
        .unwrap()
    }
    fn pen_phases(state: &Tracked<TestSink>) -> Vec<(PenPhase, u16)> {
        state
            .sink
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                Event::Pen(pen) => Some((pen.phase, pen.pressure)),
                _ => None,
            })
            .collect()
    }
    #[test]
    fn a_relative_move_is_sent_as_is_and_an_empty_or_huge_one_ends_input() {
        let (mut state, _gate) = fixture();
        state
            .process(1, &Input::MoveRelative { dx: 12, dy: -7 }, 1001)
            .unwrap();
        assert!(state
            .sink
            .events
            .lock()
            .unwrap()
            .contains(&Event::Relative(12, -7)));
        assert!(state
            .process(2, &Input::MoveRelative { dx: 0, dy: 0 }, 1002)
            .is_err());
        let (mut state, _gate) = fixture();
        assert!(state
            .process(1, &Input::MoveRelative { dx: 5000, dy: 0 }, 1001)
            .is_err());
    }
    #[test]
    fn a_pen_hovers_touches_and_is_lifted_and_taken_away_on_release() {
        let (mut state, _gate) = fixture();
        state.process(1, &pen(5, 5, "hover", 0), 1001).unwrap();
        state.process(2, &pen(6, 6, "down", 512), 1002).unwrap();
        state.process(3, &pen(7, 7, "move", 900), 1003).unwrap();
        assert!(state.held());
        state.process(4, &Input::ReleaseAll, 1004).unwrap();
        assert!(!state.held());
        assert_eq!(
            pen_phases(&state),
            vec![
                (PenPhase::Hover, 0),
                (PenPhase::Down, 512),
                (PenPhase::Move, 900),
                (PenPhase::Up, 0),
                (PenPhase::Leave, 0)
            ]
        );
    }
    #[test]
    fn a_lost_pen_step_never_leaves_the_pen_down() {
        // Its first step was lost while the picture changed: nothing to move or lift.
        for first in ["move", "up", "leave"] {
            let (mut state, _gate) = fixture();
            state.process(1, &pen(1, 1, first, 1), 1001).unwrap();
            assert!(pen_phases(&state).is_empty() && !state.held());
        }
        // Its lift was lost: lifted before what comes next.
        for (next, touching) in [("down", true), ("hover", false), ("leave", false)] {
            let (mut state, _gate) = fixture();
            state.process(1, &pen(1, 1, "down", 1), 1001).unwrap();
            state.process(2, &pen(1, 1, next, 1), 1002).unwrap();
            assert_eq!(pen_phases(&state)[1].0, PenPhase::Up);
            assert_eq!(state.pen.0 == PenState::Touching, touching, "{next}");
        }
        // Pressure beyond Windows' range is refused as invalid input.
        let (mut state, _gate) = fixture();
        assert!(state.process(1, &pen(1, 1, "down", 2000), 1001).is_err());
    }
    #[test]
    fn a_lost_touch_frame_lifts_the_fingers_and_a_wrong_one_ends_input() {
        // Moving a finger that never went down (its frame was lost while the picture changed) does nothing.
        let (mut state, _gate) = fixture();
        state
            .process(1, &touch(&[(3, 1, 1, "move")]), 1001)
            .unwrap();
        assert!(touch_events(&state).is_empty() && !state.held());
        // Putting down a finger that is already down (its lift was lost): lifted, then down again.
        let (mut state, _gate) = fixture();
        state
            .process(1, &touch(&[(0, 1, 1, "down")]), 1001)
            .unwrap();
        state
            .process(2, &touch(&[(0, 1, 1, "down")]), 1002)
            .unwrap();
        let phases: Vec<_> = touch_events(&state).iter().map(|f| f[0].3).collect();
        assert_eq!(phases, [TouchPhase::Down, TouchPhase::Up, TouchPhase::Down]);
        // Leaving out a finger that is still down (Windows needs every finger in every frame).
        let (mut state, _gate) = fixture();
        state
            .process(1, &touch(&[(0, 1, 1, "down"), (1, 5, 5, "down")]), 1001)
            .unwrap();
        state
            .process(2, &touch(&[(0, 2, 2, "move")]), 1002)
            .unwrap();
        assert_eq!(touch_events(&state).last().unwrap().len(), 2);
        assert!(!state.held());
        // Off the picture, a repeated id, or too many fingers.
        let (mut state, _gate) = fixture();
        assert!(state
            .process(1, &touch(&[(0, 1920, 0, "down")]), 1001)
            .is_err());
        let (mut state, _gate) = fixture();
        assert!(state
            .process(1, &touch(&[(0, 1, 1, "down"), (0, 2, 2, "down")]), 1001)
            .is_err());
        let (mut state, _gate) = fixture();
        assert!(state
            .process(1, &touch(&[(10, 1, 1, "down")]), 1001)
            .is_err());
    }
    #[test]
    fn input_aimed_at_an_earlier_picture_is_dropped_and_a_press_waits_for_the_mouse() {
        let (mut state, _gate) = fixture();
        state.sink.shown = "signin-primary-2".into();
        let to = |id: &str| Input::MovePointer {
            display_id: id.into(),
            x: 5,
            y: 5,
        };
        // The viewer has not seen the new picture yet: its move and its press go nowhere, and the connection stays.
        state.process(1, &to("signin-primary"), 1001).unwrap();
        state.process(2, &down(), 1002).unwrap();
        state
            .process(3, &touch(&[(0, 1, 1, "down")]), 1003)
            .unwrap();
        assert!(state.sink.events.lock().unwrap().is_empty() && !state.held());
        // Then it has.
        state.process(4, &to("signin-primary-2"), 1004).unwrap();
        state.process(5, &down(), 1005).unwrap();
        assert_eq!(state.sink.events.lock().unwrap().len(), 2);
        // Something that never was a picture here is not a viewer's mistake.
        assert!(state.process(6, &to("signin-primary-x"), 1006).is_err());
    }
    #[test]
    fn across_a_desktop_switch_only_releases_are_delivered() {
        use super::{delivered_across_a_switch, Event};
        let button = beacon_remote_core::MouseButton::Left;
        assert!(delivered_across_a_switch(Event::Button(button, false)));
        assert!(delivered_across_a_switch(Event::Scan(0x1c, false, false)));
        assert!(delivered_across_a_switch(Event::Unicode(0x41, false)));
        assert!(delivered_across_a_switch(Event::Touch(super::TouchFrame {
            count: 2,
            contacts: [(0, 1, 1, TouchPhase::Up); MAX_TOUCH_CONTACTS],
        })));
        for aimed in [
            Event::Button(button, true),
            Event::Scan(0x1c, false, true),
            Event::Unicode(0x41, true),
            Event::Pointer(10, 10),
            Event::Relative(5, -5),
            Event::Scroll(120, false),
            Event::Touch(super::TouchFrame {
                count: 1,
                contacts: [(0, 1, 1, TouchPhase::Down); MAX_TOUCH_CONTACTS],
            }),
        ] {
            assert!(!delivered_across_a_switch(aimed));
        }
    }
    #[test]
    fn on_the_owners_desktop_keys_are_held_and_let_go_when_windows_leaves_it() {
        let (mut state, _gate) = fixture();
        state.sink.desktop.store(true, Ordering::Release);
        let key = |scan_code, extended, down| Input::Key {
            scan_code,
            extended,
            down,
        };
        let (alt, tab, win) = ((0x38, false), (0x0f, false), (0x5b, true));
        let mut at = 0;
        let mut press = |state: &mut Tracked<TestSink>, (scan, ext): (u16, bool), down| {
            at += 1;
            state.process(at, &key(scan, ext, down), 1000 + at).unwrap();
        };
        // The Windows key by itself; then Alt stays down while Tab is pressed twice.
        press(&mut state, win, true);
        press(&mut state, win, false);
        press(&mut state, alt, true);
        for _ in 0..2 {
            press(&mut state, tab, true);
            press(&mut state, tab, false);
        }
        assert!(state.held());
        press(&mut state, alt, false);
        assert!(!state.held());
        let scan = |(scan, ext), down| Event::Scan(scan, ext, down);
        assert!(
            std::mem::take(&mut *state.sink.events.lock().unwrap())
                == [
                    scan(win, true),
                    scan(win, false),
                    scan(alt, true),
                    scan(tab, true),
                    scan(tab, false),
                    scan(tab, true),
                    scan(tab, false),
                    scan(alt, false),
                ]
        );
        // The administrator prompt comes while Alt is down: Alt goes up before the first key there, which is one tap.
        press(&mut state, alt, true);
        state.sink.desktop.store(false, Ordering::Release);
        press(&mut state, tab, true);
        assert!(!state.held());
        press(&mut state, alt, false);
        // Back on the desktop, nothing is remembered from before.
        state.sink.desktop.store(true, Ordering::Release);
        press(&mut state, tab, true);
        press(&mut state, tab, false);
        assert!(
            state.sink.events.lock().unwrap().as_slice()
                == [
                    scan(alt, true),
                    scan(alt, false),
                    scan(alt, true),
                    scan(tab, true),
                    scan(tab, false),
                    scan(alt, false),
                    scan(tab, true),
                    scan(tab, false),
                ]
        );
        // Nothing heard for a while: whatever is held is let go.
        press(&mut state, alt, true);
        state.poll(1000 + 100 + super::IDLE);
        assert!(!state.held());
    }
    #[test]
    fn enter_is_a_complete_tap_so_nothing_is_left_held_when_signing_in_leaves_the_desktop() {
        let (mut state, _gate) = fixture();
        let enter = |down| Input::Key {
            scan_code: 0x1c,
            extended: false,
            down,
        };
        state.process(1, &enter(true), 1000).unwrap();
        assert!(!state.held());
        assert!(
            state.sink.events.lock().unwrap().as_slice()
                == [
                    Event::Scan(0x1c, false, true),
                    Event::Scan(0x1c, false, false)
                ]
        );
        // The viewer's own key-up arrives later and changes nothing.
        state.process(2, &enter(false), 1001).unwrap();
        assert_eq!(state.sink.events.lock().unwrap().len(), 2);
        // Shift is remembered, not pressed; a key under it is one step with Shift around it, and nothing stays down.
        let shift = |down| Input::Key {
            scan_code: 0x2a,
            extended: false,
            down,
        };
        let g = |down| Input::Key {
            scan_code: 0x22,
            extended: false,
            down,
        };
        state.process(3, &shift(true), 1002).unwrap();
        assert_eq!(state.sink.events.lock().unwrap().len(), 2);
        state.process(4, &g(true), 1003).unwrap();
        assert!(!state.held());
        assert!(
            state.sink.events.lock().unwrap()[2..]
                == [
                    Event::Scan(0x2a, false, true),
                    Event::Scan(0x22, false, true),
                    Event::Scan(0x22, false, false),
                    Event::Scan(0x2a, false, false)
                ]
        );
        state.process(5, &g(false), 1004).unwrap();
        state.process(6, &shift(false), 1005).unwrap();
        assert_eq!(state.sink.events.lock().unwrap().len(), 6);
        // The viewer's release (blur, Shift+Escape) sends release_all and no key-ups: Shift is forgotten.
        state.process(7, &shift(true), 1006).unwrap();
        state.process(8, &Input::ReleaseAll, 1007).unwrap();
        state.process(9, &g(true), 1008).unwrap();
        assert!(
            state.sink.events.lock().unwrap()[6..]
                == [
                    Event::Scan(0x22, false, true),
                    Event::Scan(0x22, false, false)
                ]
        );
    }

    #[test]
    fn expiry_during_a_down_event_owns_and_releases_the_partial_operation() {
        let (mut state, gate) = fixture();
        state.sink.expire_after_down = Some(gate.clone());
        assert!(state.process(1, &down(), 1000).is_err());
        assert!(!state.held() && !gate.live());
        assert!(
            state.sink.events.lock().unwrap().as_slice()
                == [
                    Event::Button(MouseButton::Left, true),
                    Event::Button(MouseButton::Left, false)
                ]
        );
    }
    #[test]
    fn message_namespace_unknown_capabilities_and_sequence_are_strict() {
        let message = serde_json::json!({"version":1,"scope":"windows:sign-in","leaseId":uuid::Uuid::new_v4().to_string(),"instanceId":uuid::Uuid::new_v4().to_string(),"consoleSessionId":2,"sequence":1,"input":{"type":"keep_alive"}});
        assert!(Command::decode(&serde_json::to_vec(&message).unwrap()).is_ok());
        for (field, value) in [
            ("scope", serde_json::json!("desktop:control")),
            ("version", serde_json::json!(2)),
            ("sequence", serde_json::json!(0)),
            ("files", serde_json::json!(true)),
        ] {
            let mut invalid = message.clone();
            invalid[field] = value;
            assert!(Command::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
        }
        assert!(Command::decode(&[b' '; MAX_MESSAGE + 1]).is_err());
        let mut attention = message;
        attention["input"] = serde_json::json!({"type":"secure_attention"});
        assert!(matches!(
            Command::decode(&serde_json::to_vec(&attention).unwrap())
                .unwrap()
                .input,
            SignInEvent::Attention(_)
        ));
        assert!(serde_json::from_value::<Input>(attention["input"].clone()).is_err());
        attention["input"]["command"] = serde_json::json!("anything");
        assert!(Command::decode(&serde_json::to_vec(&attention).unwrap()).is_err());
    }
    #[test]
    fn a_latency_ping_is_an_attention_input_with_an_id_and_nothing_else() {
        let mut message = serde_json::json!({"version":1,"scope":"windows:sign-in","leaseId":uuid::Uuid::new_v4().to_string(),"instanceId":uuid::Uuid::new_v4().to_string(),"consoleSessionId":2,"sequence":1,"input":{"type":"latency_ping","id":7}});
        assert!(matches!(
            Command::decode(&serde_json::to_vec(&message).unwrap())
                .unwrap()
                .input,
            SignInEvent::Attention(AttentionInput::LatencyPing { id: 7 })
        ));
        message["input"]["extra"] = serde_json::json!(1);
        assert!(Command::decode(&serde_json::to_vec(&message).unwrap()).is_err());
    }
    #[test]
    fn idle_cleanup_releases_remote_state_without_restoring_or_extending_authority() {
        let (mut state, gate) = fixture();
        state.process(1, &down(), 1000).unwrap();
        state
            .process(
                2,
                &Input::Button {
                    button: MouseButton::Right,
                    down: true,
                },
                1001,
            )
            .unwrap();
        assert!(!state.poll(1001 + IDLE));
        assert!(!state.held());
        assert!(state.ended.is_none() && gate.live());
        let events = state.sink.events.lock().unwrap();
        assert!(
            events.as_slice()
                == [
                    Event::Button(MouseButton::Left, true),
                    Event::Button(MouseButton::Right, true),
                    Event::Button(MouseButton::Left, false),
                    Event::Button(MouseButton::Right, false)
                ]
        );
        drop(events);
        state.process(3, &down(), 1002 + IDLE).unwrap();
        gate.live.store(false, Ordering::Release);
        assert!(state.poll(1003 + IDLE));
        assert!(!state.held());
        gate.live.store(true, Ordering::Release);
        assert!(state.process(4, &down(), 1004 + IDLE).is_err());
    }
    #[test]
    fn ended_scope_never_sends_keyups_to_another_desktop_and_preserves_failed_cleanup() {
        let (mut state, gate) = fixture();
        state.process(1, &down(), 1000).unwrap();
        gate.live.store(false, Ordering::Release);
        gate.cleanup.store(false, Ordering::Release);
        assert!(!state.poll(2000));
        assert!(state.poll(2000 + CLEANUP));
        assert!(state.held());
        assert!(
            state.sink.events.lock().unwrap().as_slice()
                == [Event::Button(MouseButton::Left, true)]
        );
        gate.cleanup.store(true, Ordering::Release);
        state.sink.fail_up.store(true, Ordering::Release);
        assert!(state.poll(2001 + CLEANUP));
        assert!(state.held());
        state.sink.fail_up.store(false, Ordering::Release);
        assert!(state.poll(2002 + CLEANUP));
        assert!(!state.held());
        assert!(state.sink.events.lock().unwrap()[1..]
            .iter()
            .all(|event| *event == Event::Button(MouseButton::Left, false)));
    }
    #[test]
    fn unicode_failure_and_replayed_sequence_end_the_scope_and_release_only_held_state() {
        let (mut state, gate) = fixture();
        state.sink.fail_up.store(true, Ordering::Release);
        assert!(state
            .process(1, &Input::TypeText { text: "A".into() }, 1000)
            .is_err());
        assert!(!gate.live() && state.unicode.contains(&65));
        state.sink.fail_up.store(false, Ordering::Release);
        assert!(state.poll(1001));
        assert!(!state.held());
        assert!(state.sink.events.lock().unwrap()[1..]
            .iter()
            .all(|event| *event == Event::Unicode(65, false)));
        let (mut replay, gate) = fixture();
        replay.process(1, &down(), 1000).unwrap();
        assert!(replay.process(1, &Input::KeepAlive, 1001).is_err());
        assert!(!gate.live() && !replay.held());
    }
    #[test]
    fn clipboard_layout_change_and_silent_input_lane_cannot_keep_control_alive() {
        let (mut state, gate) = fixture();
        assert!(state.process(1, &Input::ClipboardRead, 1000).is_err());
        assert!(!gate.live() && state.sink.events.lock().unwrap().is_empty());
        let (mut changed, gate) = fixture();
        changed.process(1, &down(), 1000).unwrap();
        changed.sink.layout.rotation = 2;
        assert!(changed.process(2, &Input::KeepAlive, 1001).is_err());
        assert!(!gate.live() && !changed.held());
        let (mut silent, gate) = fixture();
        assert!(silent.poll(1000 + SILENCE));
        assert!(!gate.live());
    }
    #[test]
    fn absolute_pointer_bins_cover_physical_pixels_and_negative_virtual_origins() {
        for size in [1, 2, 3, 1920, 3840, 65536] {
            for pixel in 0..size {
                let absolute = axis(pixel as i64, size).unwrap();
                assert!((0..=65535).contains(&absolute));
                assert_eq!(absolute as i64 * size as i64 / 65536, pixel as i64);
            }
        }
        let layout = layout();
        let (x, y) = layout.pointer(0, 0).unwrap();
        assert_eq!(x as i64 * layout.virtual_width as i64 / 65536, 1920);
        assert_eq!(y as i64 * layout.virtual_height as i64 / 65536, 1080);
        assert!(layout.pointer(1920, 0).is_err());
        assert!(axis(-1, 1920).is_err() && axis(1, 0).is_err() && axis(0, 65537).is_err());
    }
    #[test]
    fn lease_without_peer_cannot_create_an_os_input_adapter() {
        let scope = SignInScope::new(
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            2,
            signin_scope::tick() + 10_000 * T,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(SignInInput::start(scope.clone()).is_err());
        assert!(scope.expired());
    }
}
