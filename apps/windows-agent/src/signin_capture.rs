//! DXGI source for the separately authorized sign-in worker. Never falls back
//! to ordinary capture or duplicates a desktop from Session 0.
use crate::{
    signin_pixels::{self, Cursor, Rotation},
    signin_scope::SignInScope,
    HostError,
};
use beacon_remote_core::{Display, Snapshot};
use std::sync::Arc;
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HMODULE, LUID},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const DISPLAY: &str = "signin-primary";

/// ADR 0068, several monitors on the owner's desktop: the monitor shown (its handle; 0 is the main monitor) and a count
/// of changes, so capture reopens on the new output and input maps to it. `DISPLAY` stays the name of "the monitor
/// being shown".
/// The viewer draws the pointer itself (it asked with `local_cursor`): the picture leaves it out while its shape fits,
/// and each shape or visibility change is handed to the input loop to send, so the pointer moves with no round trip.
pub(crate) static LOCAL_CURSOR: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// The latest pointer change not yet sent: Some(image) to draw it, None for the viewer to hide its own (hidden, or
/// left in the picture because it is too large).
/// A pointer for the viewer: its image and the same image as a PNG.
pub(crate) type PointerUpdate = Option<(signin_pixels::CursorImage, Vec<u8>)>;
static CURSOR_UPDATE: std::sync::Mutex<Option<PointerUpdate>> = std::sync::Mutex::new(None);
/// What was last published (visible, shape generation, local), so a change is sent once.
static CURSOR_PUBLISHED: std::sync::Mutex<Option<(bool, u64, bool)>> = std::sync::Mutex::new(None);
/// The monitor whose pointer the viewer drew last, or 0. The same screen opened again starts from that: otherwise its
/// first picture would be one for the processor, and a size only the graphics card can make would be given up for it.
static VIEWER_DRAWS_ON: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// The largest pointer PNG sent: with its message around it, it stays under the connection's 4096-byte limit.
const POINTER_PNG_MAX: usize = 2600;
/// How long one monitor's capture waits for Windows' next frame before the video loop takes another turn (to check
/// authority, send a still screen again, or switch monitors).
pub(crate) const FRAME_WAIT_MS: u32 = 8;
/// The encoder takes a picture of the size `from` as NV12 straight from the graphics card, `to` large: the four numbers
/// (each under 65536), or 0. Set by the video loop on the owner's desktop (ADR 0071, ADR 0125).
static WANT_NV12: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub from: (u32, u32),
    pub to: (u32, u32),
}
impl Wanted {
    fn pack(self) -> u64 {
        [self.from.0, self.from.1, self.to.0, self.to.1]
            .into_iter()
            .try_fold(0u64, |all, side| {
                u16::try_from(side)
                    .ok()
                    .map(|side| all << 16 | u64::from(side))
            })
            .unwrap_or(0)
    }
    fn unpack(packed: u64) -> Option<Self> {
        let side = |at: u32| u32::from((packed >> (48 - 16 * at)) as u16);
        (packed != 0).then(|| Self {
            from: (side(0), side(1)),
            to: (side(2), side(3)),
        })
    }
}
pub(crate) fn want_nv12(wanted: Option<Wanted>) {
    let packed = wanted.map_or(0, Wanted::pack);
    WANT_NV12.store(packed, std::sync::atomic::Ordering::Release);
}
/// The graphics device whose encoder takes the picture without it leaving the card (its address, only compared), or 0.
static WANT_ON_CARD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn want_on_card(device: Option<&ID3D11Device>) {
    let address = device.map_or(0, |device| device.as_raw() as usize);
    WANT_ON_CARD.store(address, std::sync::atomic::Ordering::Release);
}
thread_local! {
    /// The graphics device of the last capture on this thread: opening the screen again (a monitor switch, a UAC prompt,
    /// the lock screen) keeps it, so the encoder working on it stays usable.
    static CARD: std::cell::RefCell<Option<(LUID, ID3D11Device, ID3D11DeviceContext)>> =
        const { std::cell::RefCell::new(None) };
}
/// The graphics device for the monitor shown now, for an encoder on it. Nothing of the screen is opened or read.
pub(crate) fn card() -> Option<ID3D11Device> {
    card_of(&primary().ok()?.adapter)
        .ok()
        .map(|(device, _)| device)
}
fn card_of(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext), HostError> {
    let luid = unsafe { adapter.GetDesc1()? }.AdapterLuid;
    let kept = CARD.with_borrow(|card| {
        card.as_ref()
            .filter(|(of, device, _)| {
                *of == luid && unsafe { device.GetDeviceRemovedReason() }.is_ok()
            })
            .map(|(_, device, context)| (device.clone(), context.clone()))
    });
    if let Some(kept) = kept {
        return Ok(kept);
    }
    let mut device = None;
    let mut context = None;
    // Video support lets the graphics card convert the picture for the encoder (ADR 0071); a driver without it
    // still captures, converting on the processor.
    let create = |flags,
                  device: &mut Option<ID3D11Device>,
                  context: &mut Option<ID3D11DeviceContext>| unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(device),
            None,
            Some(context),
        )
    };
    if create(
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        &mut device,
        &mut context,
    )
    .is_err()
    {
        device = None;
        context = None;
        create(D3D11_CREATE_DEVICE_BGRA_SUPPORT, &mut device, &mut context)?;
    }
    let device = device.ok_or("Missing sign-in graphics device")?;
    let context = context.ok_or("Missing sign-in graphics context")?;
    CARD.set(Some((luid, device.clone(), context.clone())));
    Ok((device, context))
}
pub(crate) fn wanted_nv12() -> Option<Wanted> {
    Wanted::unpack(WANT_NV12.load(std::sync::atomic::Ordering::Acquire))
}
/// Whether the current capture waits for frames itself (one monitor), so the video loop need not sleep between tries.
pub(crate) fn waits_for_frames() -> bool {
    !showing_all()
}
pub(crate) fn set_local_cursor(on: bool) {
    LOCAL_CURSOR.store(on, std::sync::atomic::Ordering::Release);
    VIEWER_DRAWS_ON.store(0, std::sync::atomic::Ordering::Release);
    if let Ok(mut published) = CURSOR_PUBLISHED.lock() {
        *published = None;
    }
}
pub(crate) fn take_cursor_update() -> Option<PointerUpdate> {
    CURSOR_UPDATE.lock().ok()?.take()
}
pub(crate) static SHOWN_MONITOR: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
pub(crate) static MONITOR_CHANGES: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// Counts what the viewer is shown: another monitor, all of them, a window, or that window at another size (ADR 0087).
/// The display message names it and the viewer's pointer input names it back, so input aimed at an earlier picture is
/// dropped instead of landing somewhere on the new one.
static VIEW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) fn view() -> u64 {
    VIEW.load(std::sync::atomic::Ordering::Acquire)
}
pub(crate) fn new_view() {
    VIEW.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
/// The name of what is shown now.
pub(crate) fn display_id() -> String {
    match view() {
        0 => DISPLAY.to_owned(),
        view => format!("{DISPLAY}-{view}"),
    }
}
/// Whether `id` could name something this computer showed earlier.
pub(crate) fn once_shown(id: &str) -> bool {
    id == DISPLAY
        || id
            .strip_prefix(DISPLAY)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|view| view.len() < 10 && view.bytes().all(|b| b.is_ascii_digit()))
}
/// The Windows name of the monitor shown. Its handle changes when any display is added, removed or resized.
static SHOWN_NAME: std::sync::Mutex<[u16; 32]> = std::sync::Mutex::new([0; 32]);
fn monitor_info(handle: isize) -> Option<windows_sys::Win32::Graphics::Gdi::MONITORINFOEXW> {
    let mut info = windows_sys::Win32::Graphics::Gdi::MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
    (unsafe {
        GetMonitorInfoW(
            handle as _,
            (&mut info as *mut windows_sys::Win32::Graphics::Gdi::MONITORINFOEXW).cast(),
        )
    } != 0)
        .then_some(info)
}
fn store_shown(value: isize) {
    if value > 0 {
        if let (Some(info), Ok(mut name)) = (monitor_info(value), SHOWN_NAME.lock()) {
            *name = info.szDevice;
        }
    }
    SHOWN_MONITOR.store(value, std::sync::atomic::Ordering::Release);
    new_view();
}
/// After the displays changed: finds the monitor shown again by its name, or goes back to the main one if it is gone.
pub(crate) fn find_shown_again() {
    let shown = SHOWN_MONITOR.load(std::sync::atomic::Ordering::Acquire);
    let list = monitors();
    if list.is_empty() || shown == 0 || (shown == ALL_MONITORS && list.len() > 1) {
        return;
    }
    if shown != ALL_MONITORS && monitor_info(shown).is_some() {
        return;
    }
    let name = SHOWN_NAME.lock().map(|name| *name).unwrap_or([0; 32]);
    let same = list
        .iter()
        .skip(1)
        .copied()
        .find(|&handle| monitor_info(handle).is_some_and(|info| info.szDevice == name));
    crate::signin_worker::trace("displays: changed; the one shown was looked up again");
    store_shown(same.unwrap_or(0));
    MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
/// The window shown was moved to another monitor: show that one, still cropped to the window.
fn follow_window(monitor: isize) {
    let main = monitors().first().copied();
    store_shown(if Some(monitor) == main { 0 } else { monitor });
    MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
/// Where each monitor is, in physical pixels and in the order of `monitors`, for the viewer's display picker.
pub(crate) fn monitor_places() -> Vec<(i32, i32, i32, i32)> {
    let _physical = crate::signin_window::Physical::new();
    monitors()
        .into_iter()
        .filter_map(monitor_info)
        .map(|info| info.monitorInfo.rcMonitor)
        .map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top))
        .collect()
}

/// The attached monitors' handles, the main one first, the rest left to right. Enumeration only.
pub(crate) fn monitors() -> Vec<isize> {
    let mut found: Vec<(bool, i32, isize)> = Vec::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    for a in 0..32 {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(a) }) else {
            break;
        };
        for o in 0..32 {
            let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else {
                break;
            };
            let Ok(desc) = (unsafe { output.GetDesc() }) else {
                continue;
            };
            let mut monitor = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !desc.AttachedToDesktop.as_bool()
                || unsafe { GetMonitorInfoW(desc.Monitor.0, &mut monitor) } == 0
            {
                continue;
            }
            let handle = desc.Monitor.0 as isize;
            if !found.iter().any(|(_, _, seen)| *seen == handle) {
                found.push((
                    monitor.dwFlags & 1 != 0,
                    desc.DesktopCoordinates.left,
                    handle,
                ));
            }
        }
    }
    found.sort_by_key(|(main, left, _)| (!*main, *left));
    found.into_iter().map(|(_, _, handle)| handle).collect()
}

/// Shows monitor `index` (0 is the main one). False when there is no such monitor.
pub(crate) fn show_monitor(index: usize) -> bool {
    let list = monitors();
    let Some(&handle) = list.get(index) else {
        return false;
    };
    let value = if index == 0 { 0 } else { handle };
    crate::signin_window::clear();
    store_shown(value);
    MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    true
}

/// Shows one application window (roadmap M7): its monitor, cropped to it. False if it is not one the owner could pick
/// now (closed, minimised, another session's).
pub(crate) fn show_window(handle: isize) -> bool {
    let Some(monitor) = crate::signin_window::show(handle) else {
        return false;
    };
    let main = monitors().first().copied();
    let value = if Some(monitor) == main { 0 } else { monitor };
    store_shown(value);
    MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    true
}

/// `SHOWN_MONITOR` for every monitor at once: one picture laid out as Windows arranges the monitors, with the pointer
/// spanning them (ADR 0068).
pub(crate) const ALL_MONITORS: isize = -1;
/// The combined picture is at most this size; larger desktops are shrunk to fit (the viewer can still show one
/// monitor at full detail).
const ALL_MAX_WIDTH: u32 = 3840;
const ALL_MAX_HEIGHT: u32 = 2160;

/// Shows every monitor at once. False with fewer than two monitors.
pub(crate) fn show_all_monitors() -> bool {
    if monitors().len() < 2 {
        return false;
    }
    crate::signin_window::clear();
    store_shown(ALL_MONITORS);
    MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    true
}

/// Whether every monitor is shown at once.
pub(crate) fn showing_all() -> bool {
    SHOWN_MONITOR.load(std::sync::atomic::Ordering::Acquire) == ALL_MONITORS
}

/// Back to the main monitor (the connection ended).
pub(crate) fn reset_monitor() {
    crate::signin_window::clear();
    if SHOWN_MONITOR.swap(0, std::sync::atomic::Ordering::AcqRel) != 0 {
        new_view();
        MONITOR_CHANGES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// How many monitors there are and which one is shown, for the display message. While every monitor is shown at once
/// the index is the count (one past the last monitor).
pub(crate) fn monitor_summary() -> (usize, usize) {
    let list = monitors();
    let shown = SHOWN_MONITOR.load(std::sync::atomic::Ordering::Acquire);
    let index = if shown == ALL_MONITORS {
        list.len()
    } else if shown == 0 {
        0
    } else {
        list.iter().position(|&handle| handle == shown).unwrap_or(0)
    };
    (list.len().max(1), index)
}

struct Primary {
    adapter: IDXGIAdapter1,
    output: IDXGIOutput,
    desc: DXGI_OUTPUT_DESC,
    rotation: Rotation,
}
// Enumeration only. Creating a duplication or acquiring pixels belongs solely
// to SignInCapture::start after the authenticated peer opens the media gate.
fn primary() -> Result<Primary, HostError> {
    let shown = SHOWN_MONITOR.load(std::sync::atomic::Ordering::Acquire);
    if shown != 0 && shown != ALL_MONITORS {
        if let Ok(chosen) = output_for(shown) {
            return Ok(chosen);
        }
    }
    output_for(0)
}
/// The output for monitor `wanted` (0: the main monitor).
fn output_for(wanted: isize) -> Result<Primary, HostError> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    for a in 0..32 {
        let adapter = match unsafe { factory.EnumAdapters1(a) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(error.into()),
        };
        for o in 0..32 {
            let output = match unsafe { adapter.EnumOutputs(o) } {
                Ok(output) => output,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(error.into()),
            };
            let desc = unsafe { output.GetDesc()? };
            let mut monitor = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !desc.AttachedToDesktop.as_bool()
                || unsafe { GetMonitorInfoW(desc.Monitor.0, &mut monitor) } == 0
                || (wanted == 0 && monitor.dwFlags & 1 == 0)
                || (wanted != 0 && desc.Monitor.0 as isize != wanted)
            {
                continue;
            }
            let rotation = Rotation::from_code(desc.Rotation.0)?;
            let _: IDXGIOutput1 = output.cast()?;
            return Ok(Primary {
                adapter,
                output,
                desc,
                rotation,
            });
        }
    }
    Err("No supported primary sign-in display is available".into())
}
/// Every attached output with its monitor's rectangle in physical pixels (the frames' own scale; this thread is made
/// DPI-aware just for the question, since the worker itself is not).
fn all_outputs() -> Result<Vec<(Primary, windows_sys::Win32::Foundation::RECT)>, HostError> {
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let result = (|| {
        let mut found = Vec::new();
        for handle in monitors() {
            let chosen = output_for(handle)?;
            let mut monitor = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(chosen.desc.Monitor.0, &mut monitor) } == 0 {
                return Err::<_, HostError>("A monitor went away".into());
            }
            found.push((chosen, monitor.rcMonitor));
        }
        Ok(found)
    })();
    if !previous.is_null() {
        unsafe {
            SetThreadDpiAwarenessContext(previous);
        }
    }
    result
}
/// A monitor's place on the combined picture: left, top, width, height.
type Place = (u32, u32, u32, u32);
/// A monitor's upright picture, its width and height, and whether protected content was masked out.
/// A monitor's picture, its size, whether protected content was masked, and whether it is NV12 already (converted on
/// the graphics card at the size the encoder asked for) rather than BGRA.
type Grabbed = (
    Zeroizing<Vec<u8>>,
    u32,
    u32,
    bool,
    bool,
    Option<ID3D11Texture2D>,
);
/// Where each monitor goes on the combined picture: its rectangle relative to the virtual screen, shrunk by one scale
/// so the whole fits `ALL_MAX_WIDTH` x `ALL_MAX_HEIGHT`. Returns the canvas size and each placement.
pub(crate) fn combined_layout(rects: &[(i32, i32, i32, i32)]) -> Option<((u32, u32), Vec<Place>)> {
    let left = rects.iter().map(|r| r.0).min()?;
    let top = rects.iter().map(|r| r.1).min()?;
    let right = rects.iter().map(|r| r.2).max()?;
    let bottom = rects.iter().map(|r| r.3).max()?;
    let (width, height) = (
        u64::try_from(right.checked_sub(left)?).ok()?,
        u64::try_from(bottom.checked_sub(top)?).ok()?,
    );
    if width == 0 || height == 0 {
        return None;
    }
    // One scale for all, as a fraction (num/den), never enlarging.
    let (num, den) = [
        (1u64, 1u64),
        (ALL_MAX_WIDTH as u64, width),
        (ALL_MAX_HEIGHT as u64, height),
    ]
    .into_iter()
    .min_by(|a, b| (a.0 * b.1).cmp(&(b.0 * a.1)))?;
    let scale = |value: u64| u32::try_from(value * num / den).ok();
    // Even sizes, which every encoder accepts.
    let canvas = (scale(width)? & !1, scale(height)? & !1);
    if canvas.0 == 0 || canvas.1 == 0 {
        return None;
    }
    let places = rects
        .iter()
        .map(|r| {
            let x = scale(u64::try_from(r.0 - left).ok()?)?;
            let y = scale(u64::try_from(r.1 - top).ok()?)?;
            let w = scale(u64::try_from(r.2 - left).ok()?)?.checked_sub(x)?;
            let h = scale(u64::try_from(r.3 - top).ok()?)?.checked_sub(y)?;
            Some((x, y, w, h))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((canvas, places))
}
pub(crate) fn preflight(console: u32) -> Result<(), HostError> {
    // The sign-in desktop, or (an attached worker) the owner's desktop it follows.
    if !crate::signin_worker::on_console_desktop(console) {
        return Err("The sign-in desktop changed during preflight".into());
    }
    let _primary = primary()?;
    if !crate::signin_worker::on_console_desktop(console) {
        return Err("The sign-in desktop changed during preflight".into());
    }
    Ok(())
}

struct Acquired {
    duplication: Option<IDXGIOutputDuplication>,
    info: DXGI_OUTDUPL_FRAME_INFO,
}
impl Drop for Acquired {
    fn drop(&mut self) {
        if let Some(duplication) = self.duplication.take() {
            unsafe {
                let _ = duplication.ReleaseFrame();
            }
        }
    }
}
impl Acquired {
    fn finish(mut self) -> Result<(), HostError> {
        if let Some(duplication) = self.duplication.take() {
            unsafe {
                duplication.ReleaseFrame()?;
            }
        }
        Ok(())
    }
}
struct Mapped<'a> {
    context: &'a ID3D11DeviceContext,
    texture: &'a ID3D11Texture2D,
}
impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        unsafe {
            self.context.Unmap(self.texture, 0);
        }
    }
}
struct Device {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput,
    duplication: IDXGIOutputDuplication,
    desc: DXGI_OUTPUT_DESC,
    rotation: Rotation,
    raw_width: u32,
    raw_height: u32,
    cursor: Cursor,
    /// The viewer draws the current pointer (so the picture leaves it out).
    viewer_cursor: bool,
    staging: Option<ID3D11Texture2D>,
    pending: Option<Acquired>,
    /// The graphics-card conversion, once made; `gpu_failed` keeps a card that could not do it on the processor path.
    converter: Option<crate::signin_gpu::Converter>,
    gpu_failed: bool,
}

/// A frame remains memory-only and must be discarded if the surrounding scope
/// is revoked before encoding/sending. Separate DXGI pointers are already
/// composited into the image; a viewer must not draw that pointer a second time.
pub struct SignInFrame {
    /// BGRA, or NV12 at the encoder's size when `nv12` is set.
    pub image: Snapshot,
    pub nv12: bool,
    /// The same picture as an NV12 texture for the encoder on this graphics card; `image` then holds no pixels.
    pub(crate) texture: Option<ID3D11Texture2D>,
    pub cursor_visible: bool,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub protected_content_masked: bool,
}
impl Drop for SignInFrame {
    fn drop(&mut self) {
        self.image.bgra.zeroize();
    }
}
/// One monitor of the combined picture: its capture, where it goes, and its latest upright picture (pointer not drawn).
struct Part {
    device: Device,
    place: (u32, u32, u32, u32),
    picture: Option<(Zeroizing<Vec<u8>>, u32, u32)>,
    /// The pointer as last drawn on this monitor (visible, x, y, shape generation).
    pointer: Option<(bool, i32, i32, u64)>,
    masked: bool,
    /// Its picture or pointer changed since it was last drawn on the canvas.
    dirty: bool,
}
/// Every monitor at once (ADR 0068): one capture per monitor drawn onto one canvas; a monitor is redrawn only when its
/// picture or pointer changed.
struct Combined {
    parts: Vec<Part>,
    canvas: Zeroizing<Vec<u8>>,
    width: u32,
    height: u32,
    /// The virtual screen in physical pixels (what the viewer's pointer maps to).
    desktop: (i32, i32, u32, u32),
}
pub struct SignInCapture {
    scope: Arc<SignInScope>,
    inner: Option<Device>,
    /// Every monitor at once, instead of `inner`.
    all: Option<Combined>,
    /// Re-opens in a row after a desktop change (ADR 0068); a real fault keeps failing and ends the scope.
    reopened: u32,
    /// The monitor choice this capture was opened for (`MONITOR_CHANGES`).
    monitor_changes: u64,
    /// Let go on purpose while nobody looks at the picture (ADR 0104): the connection goes on without it.
    resting: bool,
}
const MAX_REOPENS: u32 = 5;
/// How long a computer may take to switch its screen on.
const WAKING: std::time::Duration = std::time::Duration::from_secs(6);
/// The pointer one step to the side and back, which wakes a screen as a person's own mouse does. Asking Windows for the
/// display (`ES_DISPLAY_REQUIRED`) does not wake a laptop in modern standby (seen on the lab laptop, December 30).
fn nudge() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    let step = |dx| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    };
    let steps = [step(1), step(-1)];
    // SAFETY: two whole events and their size.
    unsafe { SendInput(2, steps.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}
impl SignInCapture {
    /// Opens what is shown now: one monitor, or every monitor at once.
    fn open_current(&mut self) -> Result<(), HostError> {
        self.inner = None;
        self.all = None;
        if showing_all() {
            self.all = Some(Self::open_all(&self.scope)?);
            // The pointer is part of the combined picture: the viewer stops drawing its own.
            if let Ok(mut update) = CURSOR_UPDATE.lock() {
                *update = Some(None);
            }
        } else {
            self.inner = Some(Self::open(&self.scope)?);
        }
        Ok(())
    }
    fn open_all(scope: &Arc<SignInScope>) -> Result<Combined, HostError> {
        scope.authorize()?;
        let outputs = all_outputs()?;
        let rects: Vec<_> = outputs
            .iter()
            .map(|(_, r)| (r.left, r.top, r.right, r.bottom))
            .collect();
        let ((width, height), places) =
            combined_layout(&rects).ok_or("The monitors' layout is not usable")?;
        let desktop = (
            rects.iter().map(|r| r.0).min().unwrap_or(0),
            rects.iter().map(|r| r.1).min().unwrap_or(0),
            rects
                .iter()
                .map(|r| r.2)
                .max()
                .unwrap_or(0)
                .abs_diff(rects.iter().map(|r| r.0).min().unwrap_or(0)),
            rects
                .iter()
                .map(|r| r.3)
                .max()
                .unwrap_or(0)
                .abs_diff(rects.iter().map(|r| r.1).min().unwrap_or(0)),
        );
        let (_, length) = signin_pixels::dimensions(width, height, width * 4)?;
        let mut parts = Vec::with_capacity(outputs.len());
        for ((output, _), place) in outputs.into_iter().zip(places) {
            parts.push(Part {
                device: Self::open_output(scope, output)?,
                place,
                picture: None,
                pointer: None,
                masked: false,
                dirty: false,
            });
        }
        Ok(Combined {
            parts,
            canvas: Zeroizing::new(vec![0u8; length]),
            width,
            height,
            desktop,
        })
    }
    pub fn start(scope: Arc<SignInScope>) -> Result<Self, HostError> {
        let result = Self::start_inner(scope.clone());
        if result.is_err() {
            scope.stop();
        }
        result
    }
    fn start_inner(scope: Arc<SignInScope>) -> Result<Self, HostError> {
        let monitor_changes = MONITOR_CHANGES.load(std::sync::atomic::Ordering::Acquire);
        let mut capture = Self {
            scope,
            inner: None,
            all: None,
            reopened: 0,
            monitor_changes,
            resting: false,
        };
        let first = capture.open_current();
        if first.is_err() {
            // Asleep with its network on, or only its screen is off: there is no picture until the screen is on.
            nudge();
            let until = std::time::Instant::now() + WAKING;
            while let Err(error) = capture.open_current() {
                capture.scope.authorize()?;
                if std::time::Instant::now() >= until {
                    return Err(error);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            crate::signin_worker::trace("video: the screen was off and is on now");
        }
        Ok(capture)
    }
    /// A continuing worker's capture failed, most likely because Windows switched desktops and another check had
    /// already moved this thread (so `follow` saw no switch): open the screen again on the current desktop.
    fn reopen(&mut self) -> bool {
        if !crate::signin_worker::continuing()
            || self.reopened >= MAX_REOPENS
            || self.scope.authorize().is_err()
        {
            return false;
        }
        self.reopened += 1;
        // While displays are added, removed or resized Windows has none to give for a moment: keep trying.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            find_shown_again();
            self.monitor_changes = MONITOR_CHANGES.load(std::sync::atomic::Ordering::Acquire);
            if self.open_current().is_ok() {
                return true;
            }
            if std::time::Instant::now() >= until || self.scope.authorize().is_err() {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    /// ADR 0068: Windows switched the console's desktop (sign-in, the owner's desktop, UAC). Duplication is bound to
    /// the desktop it was made on, so a continuing worker moves this thread to the new input desktop and opens the
    /// screen again there, instead of ending. True when it switched (the caller shows no frame this pass).
    fn follow(&mut self) -> Result<bool, HostError> {
        if !crate::signin_worker::continuing() || !crate::signin_worker::follow_input_desktop() {
            return Ok(false);
        }
        self.open_current()?;
        Ok(true)
    }
    fn open(scope: &Arc<SignInScope>) -> Result<Device, HostError> {
        // Reject before any graphics enumeration/device/capture is attempted.
        scope.authorize()?;
        let chosen = primary()?;
        Self::open_output(scope, chosen)
    }
    fn open_output(scope: &Arc<SignInScope>, chosen: Primary) -> Result<Device, HostError> {
        let Primary {
            adapter,
            output,
            desc,
            rotation,
            ..
        } = chosen;
        scope.authorize()?;
        let (device, context) = card_of(&adapter)?;
        scope.authorize()?;
        let duplication = unsafe { output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)? };
        scope.authorize()?;
        // The real surface size comes from the duplication itself. The output's desktop coordinates are scaled
        // down for a process that is not DPI-aware (this worker is not), so they do not match the frames.
        let mode = unsafe { duplication.GetDesc() };
        let (raw_width, raw_height) = (mode.ModeDesc.Width, mode.ModeDesc.Height);
        signin_pixels::dimensions(
            raw_width,
            raw_height,
            raw_width.checked_mul(4).ok_or("Invalid sign-in width")?,
        )?;
        let viewer_cursor =
            VIEWER_DRAWS_ON.load(std::sync::atomic::Ordering::Acquire) == desc.Monitor.0 as isize;
        Ok(Device {
            device,
            context,
            output,
            duplication,
            desc,
            rotation,
            raw_width,
            raw_height,
            cursor: Cursor::default(),
            viewer_cursor,
            staging: None,
            pending: None,
            converter: None,
            gpu_failed: false,
        })
        .inspect(|_| {
            // A fresh capture starts its pointer over: publish it again.
            if let Ok(mut published) = CURSOR_PUBLISHED.lock() {
                *published = None;
            }
        })
    }
    /// Opens the screen again so the next picture is a whole one, even if nothing on it changes (the encoder was
    /// replaced at another size and has nothing to start from).
    pub fn refresh(&mut self) -> Result<(), HostError> {
        self.open_current().inspect_err(|_| self.scope.stop())
    }
    /// Lets go of the screen while nobody looks at the picture. Any other end of a capture ends the connection too.
    pub(crate) fn rest(mut self) {
        self.resting = true;
    }
    /// The size of the pictures this capture hands out (upright), before the first one arrives.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        if let Some(all) = &self.all {
            return Some((all.width, all.height));
        }
        let device = self.inner.as_ref()?;
        Some(device.rotation.size(device.raw_width, device.raw_height))
    }
    pub fn display(&self) -> Result<Display, HostError> {
        self.scope.authorize()?;
        if let Some(all) = &self.all {
            let (left, top, width, height) = all.desktop;
            return Ok(Display {
                id: DISPLAY.into(),
                width,
                height,
                origin_x: left,
                origin_y: top,
                scale: 1.0,
            });
        }
        let rect = self
            .inner
            .as_ref()
            .ok_or("Sign-in capture ended")?
            .desc
            .DesktopCoordinates;
        Ok(Display {
            id: DISPLAY.into(),
            width: rect.right.abs_diff(rect.left),
            height: rect.bottom.abs_diff(rect.top),
            origin_x: rect.left,
            origin_y: rect.top,
            scale: 1.0,
        })
    }
    /// One monitor waits up to `FRAME_WAIT_MS` for Windows' next frame (so a change is taken the moment it is drawn,
    /// ADR 0071) and for its GPU copy; every monitor at once polls each without waiting, and GPU work still in flight
    /// then returns None, never an old CPU frame. Access loss/layout changes end the scope; fresh authorization is
    /// required rather than switching desktops or automatically recovering.
    pub fn next_frame(&mut self) -> Result<Option<SignInFrame>, HostError> {
        // The viewer picked another monitor: open that output instead (no frame this pass).
        let changes = MONITOR_CHANGES.load(std::sync::atomic::Ordering::Acquire);
        if changes != self.monitor_changes {
            self.monitor_changes = changes;
            return match self.open_current() {
                Ok(()) => Ok(None),
                Err(error) => {
                    self.scope.stop();
                    Err(error)
                }
            };
        }
        match self.follow() {
            Ok(true) => return Ok(None),
            Ok(false) => {}
            Err(error) => {
                self.scope.stop();
                self.inner.take();
                self.all.take();
                return Err(error);
            }
        }
        let result = if self.all.is_some() {
            self.next_combined()
        } else {
            self.next_single()
        };
        if result.is_err() {
            // A desktop switch between the check above and this frame: open the screen on the new desktop.
            if let Ok(true) = self.follow() {
                return Ok(None);
            }
            if self.reopen() {
                return Ok(None);
            }
            self.scope.stop();
            self.inner.take();
            self.all.take();
        } else if matches!(result, Ok(Some(_))) {
            self.reopened = 0;
        }
        result
    }
    /// Every monitor at once: take each monitor's new picture, redraw the ones that changed (picture or pointer) onto
    /// the canvas, and hand out the canvas when anything did.
    fn next_combined(&mut self) -> Result<Option<SignInFrame>, HostError> {
        let scope = self.scope.clone();
        let all = self.all.as_mut().ok_or("Sign-in capture ended")?;
        for part in &mut all.parts {
            scope.authorize()?;
            if let Some((pixels, width, height, masked, ..)) =
                grab(&mut part.device, &scope, 0, None)?
            {
                part.picture = Some((pixels, width, height));
                part.masked = masked;
                part.dirty = true;
            }
            let (visible, x, y) = part.device.cursor.state();
            let pointer = Some((visible, x, y, part.device.cursor.generation()));
            if pointer != part.pointer {
                part.pointer = pointer;
                part.dirty = true;
            }
        }
        let mut changed = false;
        for part in &mut all.parts {
            let Some((pixels, width, height)) = part.picture.as_ref().filter(|_| part.dirty) else {
                continue;
            };
            let mut shown = Zeroizing::new(pixels.to_vec());
            part.device.cursor.compose(&mut shown, *width, *height)?;
            let (left, top, place_width, place_height) = part.place;
            signin_pixels::place_scaled(
                &shown,
                *width,
                *height,
                &mut all.canvas,
                all.width,
                left,
                top,
                place_width,
                place_height,
            )?;
            part.dirty = false;
            changed = true;
        }
        if !changed {
            return Ok(None);
        }
        scope.authorize()?;
        // The pointer, in canvas pixels, from the monitor it is on.
        let (cursor_visible, cursor_x, cursor_y) = all
            .parts
            .iter()
            .find_map(|part| {
                let (visible, x, y) = part.device.cursor.state();
                let (_, width, height) = part.picture.as_ref()?;
                let (left, top, place_width, place_height) = part.place;
                visible.then(|| {
                    (
                        true,
                        left as i32
                            + (x as i64 * place_width as i64 / (*width).max(1) as i64) as i32,
                        top as i32
                            + (y as i64 * place_height as i64 / (*height).max(1) as i64) as i32,
                    )
                })
            })
            .unwrap_or((false, 0, 0));
        Ok(Some(SignInFrame {
            image: Snapshot {
                display_id: DISPLAY.into(),
                width: all.width,
                height: all.height,
                bgra: all.canvas.to_vec(),
            },
            cursor_visible,
            cursor_x,
            cursor_y,
            nv12: false,
            texture: None,
            protected_content_masked: all.parts.iter().any(|part| part.masked),
        }))
    }
    /// One monitor: its next picture with the pointer published to the viewer or drawn into it.
    fn next_single(&mut self) -> Result<Option<SignInFrame>, HostError> {
        {
            self.scope.authorize()?;
            let inner = self.inner.as_mut().ok_or("Sign-in capture ended")?;
            // Straight to NV12 on the graphics card when the viewer draws the pointer (nothing to draw into the picture).
            // (Not while one window is shown: the card would hand over the whole monitor.)
            let nv12 = (inner.viewer_cursor
                && LOCAL_CURSOR.load(std::sync::atomic::Ordering::Acquire)
                && crate::signin_window::shown().is_none())
            .then(wanted_nv12)
            .flatten();
            let Some((mut pixels, width, height, masked, converted, texture)) =
                grab(inner, &self.scope, FRAME_WAIT_MS, nv12)?
            else {
                return Ok(None);
            };
            // The viewer draws the pointer when it asked to and the shape fits; otherwise it is in the picture.
            let local = LOCAL_CURSOR.load(std::sync::atomic::Ordering::Acquire);
            let key = (inner.cursor.visible(), inner.cursor.generation(), local);
            let mut drawn_by_viewer = false;
            if let Ok(mut published) = CURSOR_PUBLISHED.lock() {
                if *published != Some(key) {
                    // As a PNG small enough for one message (halved until it fits), or left in the picture.
                    let image = (local && key.0)
                        .then(|| inner.cursor.image())
                        .flatten()
                        .and_then(|image| {
                            // The message keeps the pointer's real size and hotspot; the PNG may be smaller.
                            let mut smaller = image.clone();
                            loop {
                                let png = signin_pixels::png(&smaller);
                                if png.len() <= POINTER_PNG_MAX {
                                    break Some((image, png));
                                }
                                if smaller.width <= 16 && smaller.height <= 16 {
                                    break None;
                                }
                                smaller = signin_pixels::halve(&smaller);
                            }
                        });
                    // A hidden pointer (Windows hides it while somebody types) needs no drawing at all.
                    drawn_by_viewer = local && (image.is_some() || !key.0);
                    if local {
                        crate::signin_worker::trace(&format!(
                            "pointer: {}",
                            match (&image, key.0) {
                                (Some((image, png)), _) => format!(
                                    "{}x{} drawn by the viewer ({} bytes)",
                                    image.width,
                                    image.height,
                                    png.len()
                                ),
                                (None, true) => "in the picture (too large or no shape)".to_owned(),
                                (None, false) => "hidden".to_owned(),
                            }
                        ));
                    }
                    if local {
                        if let Ok(mut update) = CURSOR_UPDATE.lock() {
                            *update = Some(image);
                        }
                    }
                    *published = Some(key);
                    inner.viewer_cursor = drawn_by_viewer;
                    VIEWER_DRAWS_ON.store(
                        if drawn_by_viewer {
                            inner.desc.Monitor.0 as isize
                        } else {
                            0
                        },
                        std::sync::atomic::Ordering::Release,
                    );
                } else {
                    drawn_by_viewer = inner.viewer_cursor;
                }
            }
            // A converted picture cannot take the pointer; the next one goes the processor way if it must.
            if !drawn_by_viewer && !converted {
                inner.cursor.compose(&mut pixels, width, height)?;
            }
            let (cursor_visible, cursor_x, cursor_y) = inner.cursor.state();
            // One application window (roadmap M7): cut it out of the monitor, following it as it moves; when it has
            // gone (closed, minimised, another monitor), back to the whole monitor.
            let (mut width, mut height) = (width, height);
            if crate::signin_window::shown().is_some() && !converted {
                use crate::signin_window::Place;
                match crate::signin_window::follow(inner.desc.Monitor.0 as isize, width, height) {
                    Place::Here(crop) => {
                        let cut = Zeroizing::new(crate::signin_window::cut(&pixels, width, crop));
                        pixels.zeroize();
                        pixels = cut;
                        width = crop.2;
                        height = crop.3;
                    }
                    // On another monitor now: its picture comes with the next frame.
                    Place::Elsewhere(monitor) => {
                        follow_window(monitor);
                        return Ok(None);
                    }
                    Place::Gone => crate::signin_window::clear(),
                }
            }
            self.scope.authorize()?;
            Ok(Some(SignInFrame {
                image: Snapshot {
                    display_id: DISPLAY.into(),
                    width,
                    height,
                    bgra: std::mem::take(&mut *pixels),
                },
                nv12: converted,
                texture,
                cursor_visible,
                cursor_x,
                cursor_y,
                protected_content_masked: masked,
            }))
        }
    }
}
/// One monitor's next upright picture, if Windows has one: acquired, copied, mapped and released, with its pointer
/// state updated. None while nothing changed or the copy is still in flight. The pointer is not drawn.
fn grab(
    inner: &mut Device,
    scope: &SignInScope,
    wait_ms: u32,
    nv12: Option<Wanted>,
) -> Result<Option<Grabbed>, HostError> {
    let current = unsafe { inner.output.GetDesc()? };
    if !same_output(&inner.desc, &current) {
        return Err("Sign-in display changed".into());
    }
    if inner.pending.is_none() {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe {
            inner
                .duplication
                .AcquireNextFrame(wait_ms, &mut info, &mut resource)
        } {
            Ok(()) => (),
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        // Own frame cleanup immediately, including every later error.
        let acquired = Acquired {
            duplication: Some(inner.duplication.clone()),
            info,
        };
        let texture: ID3D11Texture2D = resource.ok_or("Missing sign-in frame resource")?.cast()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut desc);
        }
        // A monitor turned a quarter (portrait) reports its mode upright but delivers frames in the panel's
        // own orientation, which the rotation step turns upright. Taken once, from the first frame.
        if inner.staging.is_none()
            && matches!(
                inner.rotation,
                Rotation::Clockwise90 | Rotation::Clockwise270
            )
            && desc.Width == inner.raw_height
            && desc.Height == inner.raw_width
            && desc.Width != desc.Height
        {
            std::mem::swap(&mut inner.raw_width, &mut inner.raw_height);
        }
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.Width != inner.raw_width
            || desc.Height != inner.raw_height
            || desc.MipLevels != 1
            || desc.ArraySize != 1
            || desc.SampleDesc.Count != 1
        {
            return Err(format!(
                "Sign-in frame geometry changed ({}x{} format {} for a {}x{} mode)",
                desc.Width, desc.Height, desc.Format.0, inner.raw_width, inner.raw_height
            )
            .into());
        }
        signin_pixels::dimensions(
            desc.Width,
            desc.Height,
            desc.Width.checked_mul(4).ok_or("Invalid sign-in width")?,
        )?;
        // ADR 0071: an upright monitor is converted on the graphics card, to the encoder's size, and only NV12 is read.
        if let Some(wanted) = nv12.filter(|wanted| {
            !inner.gpu_failed
                && matches!(inner.rotation, Rotation::Identity)
                && wanted.from == (desc.Width, desc.Height)
        }) {
            let size = wanted.to;
            if inner
                .converter
                .as_ref()
                .is_none_or(|c| (c.from, c.to) != (wanted.from, wanted.to))
            {
                inner.converter = None;
                match crate::signin_gpu::Converter::new(
                    &inner.device,
                    &inner.context,
                    wanted.from,
                    wanted.to,
                ) {
                    Ok(converter) => {
                        crate::signin_worker::trace(&format!(
                            "video: converting on the graphics card at {}x{}",
                            size.0, size.1
                        ));
                        inner.converter = Some(converter);
                    }
                    Err(error) => {
                        inner.gpu_failed = true;
                        crate::signin_worker::trace(&format!(
                            "video: no graphics-card conversion ({error}); converting on the processor"
                        ));
                    }
                }
            }
            if let Some(converter) = inner.converter.as_ref() {
                scope.authorize()?;
                let on_card = WANT_ON_CARD.load(std::sync::atomic::Ordering::Acquire)
                    == inner.device.as_raw() as usize;
                let converted = converter.convert(&texture).and_then(|converted| {
                    Ok(if on_card {
                        (Zeroizing::default(), Some(converted))
                    } else {
                        (converter.read(&converted)?, None)
                    })
                });
                match converted {
                    Ok((planes, on_card)) => {
                        update_cursor(&inner.duplication, &acquired.info, &mut inner.cursor)?;
                        let masked = acquired.info.ProtectedContentMaskedOut.as_bool();
                        acquired.finish()?;
                        return Ok(Some((planes, size.0, size.1, masked, true, on_card)));
                    }
                    Err(error) => {
                        inner.gpu_failed = true;
                        inner.converter = None;
                        crate::signin_worker::trace(&format!(
                            "video: graphics-card conversion failed ({error}); converting on the processor"
                        ));
                    }
                }
            }
        }
        if inner.staging.is_none() {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            unsafe {
                inner
                    .device
                    .CreateTexture2D(&desc, None, Some(&mut inner.staging))?;
            }
        }
        let staging = inner
            .staging
            .as_ref()
            .ok_or("Missing sign-in staging resource")?;
        scope.authorize()?;
        unsafe {
            inner.context.CopyResource(staging, &texture);
            inner.context.Flush();
        }
        inner.pending = Some(acquired);
    }
    scope.authorize()?;
    let staging = inner
        .staging
        .as_ref()
        .ok_or("Missing sign-in staging resource")?;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    match unsafe {
        inner.context.Map(
            staging,
            0,
            D3D11_MAP_READ,
            // The copy was flushed just above: wait for it (well under a millisecond) instead of coming back next pass.
            if wait_ms > 0 {
                0
            } else {
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32
            },
            Some(&mut mapped),
        )
    } {
        Ok(()) => (),
        Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let unmap = Mapped {
        context: &inner.context,
        texture: staging,
    };
    // The upright frame size, from the real surface (not the DPI-scaled desktop rectangle).
    let (width, height) = inner.rotation.size(inner.raw_width, inner.raw_height);
    let (_, length) =
        signin_pixels::dimensions(inner.raw_width, inner.raw_height, mapped.RowPitch)?;
    if mapped.pData.is_null() {
        return Err("Missing mapped sign-in frame".into());
    }
    let source = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
    // Without a card that converts: straight from the mapped picture when nothing else needs it (the rows are packed).
    // Never smaller than the screen: the processor would drop whole lines of small text.
    let direct = nv12.filter(|wanted| {
        matches!(inner.rotation, Rotation::Identity)
            && wanted.from == (width, height)
            && wanted.to == wanted.from
            && mapped.RowPitch == width * 4
    });
    let pixels = if direct.is_some() {
        let mut planes = Zeroizing::new(vec![0u8; width as usize * height as usize * 3 / 2]);
        beacon_remote_session::pixels::nv12(source, width, height, &mut planes, width, height)?;
        planes
    } else {
        signin_pixels::normalize(
            source,
            inner.raw_width,
            inner.raw_height,
            mapped.RowPitch,
            inner.rotation,
        )?
    };
    drop(unmap);
    let acquired = inner
        .pending
        .take()
        .ok_or("Missing acquired sign-in frame")?;
    update_cursor(&inner.duplication, &acquired.info, &mut inner.cursor)?;
    let masked = acquired.info.ProtectedContentMaskedOut.as_bool();
    acquired.finish()?;
    Ok(Some((
        pixels,
        width,
        height,
        masked,
        direct.is_some(),
        None,
    )))
}
impl Drop for SignInCapture {
    fn drop(&mut self) {
        if !self.resting {
            self.scope.stop();
        }
        self.inner.take();
    }
}
fn same_output(a: &DXGI_OUTPUT_DESC, b: &DXGI_OUTPUT_DESC) -> bool {
    a.Monitor == b.Monitor
        && a.AttachedToDesktop == b.AttachedToDesktop
        && a.Rotation == b.Rotation
        && a.DesktopCoordinates == b.DesktopCoordinates
        && a.DeviceName == b.DeviceName
}
fn update_cursor(
    duplication: &IDXGIOutputDuplication,
    frame: &DXGI_OUTDUPL_FRAME_INFO,
    cursor: &mut Cursor,
) -> Result<(), HostError> {
    let position = frame.PointerPosition;
    cursor.position(
        frame.LastMouseUpdateTime,
        position.Position.x,
        position.Position.y,
        position.Visible.as_bool(),
    );
    let mut size = frame.PointerShapeBufferSize;
    if size == 0 && !cursor.needs_shape() {
        return Ok(());
    }
    let mut info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
    if size == 0 {
        let query = unsafe {
            duplication.GetFramePointerShape(0, std::ptr::null_mut(), &mut size, &mut info)
        };
        if let Err(error) = query {
            if error.code() != DXGI_ERROR_MORE_DATA {
                return Err(error.into());
            }
        }
    }
    if size == 0 || size as usize > signin_pixels::MAX_CURSOR {
        return Err("Invalid sign-in pointer buffer size".into());
    }
    let mut bytes = Zeroizing::new(vec![0u8; size as usize]);
    let mut required = 0;
    unsafe {
        duplication.GetFramePointerShape(
            size,
            bytes.as_mut_ptr().cast(),
            &mut required,
            &mut info,
        )?;
    }
    if required == 0 || required > size {
        return Err("Invalid sign-in pointer buffer result".into());
    }
    bytes.truncate(required as usize);
    cursor.shape(
        info.Type,
        info.Width,
        info.Height,
        info.Pitch,
        (info.HotSpot.x.max(0) as u32, info.HotSpot.y.max(0) as u32),
        bytes,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_monitors_are_laid_out_as_windows_arranges_them_and_shrunk_to_fit() {
        // Two 1920x1080 monitors side by side: one 3840x1080 picture, nothing shrunk.
        let (canvas, places) =
            combined_layout(&[(0, 0, 1920, 1080), (1920, 0, 3840, 1080)]).unwrap();
        assert_eq!(canvas, (3840, 1080));
        assert_eq!(places, vec![(0, 0, 1920, 1080), (1920, 0, 1920, 1080)]);
        // A monitor to the left of the main one (negative coordinates) and a taller portrait one: the whole is
        // shrunk by one scale to fit 3840 wide, and each keeps its place.
        let (canvas, places) = combined_layout(&[
            (0, 0, 2736, 1824),
            (-1080, -200, 0, 1720),
            (2736, 0, 5472, 1824),
        ])
        .unwrap();
        assert!(canvas.0 <= ALL_MAX_WIDTH && canvas.1 <= ALL_MAX_HEIGHT);
        assert_eq!(canvas.0 % 2, 0);
        assert_eq!(places[1].0, 0);
        assert!(places[0].0 > places[1].0 && places[2].0 > places[0].0);
        assert_eq!(places[1].1, 0);
        assert!(places[0].1 > 0);
        // Nothing to lay out, or a monitor with no size, is refused.
        assert!(combined_layout(&[]).is_none());
        assert!(combined_layout(&[(0, 0, 0, 0)]).is_none());
    }
    #[test]
    fn preflight_rejects_noninteractive_console_ids_before_graphics_enumeration() {
        assert!(preflight(0).is_err());
        assert!(preflight(u32::MAX).is_err());
    }
    #[test]
    fn authorized_lease_without_a_peer_cannot_initialize_capture() {
        use std::sync::atomic::AtomicBool;
        let scope = SignInScope::new(
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            2,
            crate::signin_scope::tick() + 10_000 * crate::signin_scope::TICKS_PER_MILLISECOND,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(SignInCapture::start(scope.clone()).is_err());
        assert!(scope.expired());
    }
    #[test]
    fn letting_go_of_an_unseen_picture_keeps_the_connection_and_any_other_end_does_not() {
        use std::sync::atomic::AtomicBool;
        let scope = SignInScope::new(
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            2,
            crate::signin_scope::tick() + 10_000 * crate::signin_scope::TICKS_PER_MILLISECOND,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let capture = || SignInCapture {
            scope: scope.clone(),
            inner: None,
            all: None,
            reopened: 0,
            monitor_changes: 0,
            resting: false,
        };
        capture().rest();
        assert!(!scope.expired());
        drop(capture());
        assert!(scope.expired());
    }
}
