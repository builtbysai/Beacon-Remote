use beacon_remote_core::{ControlError, Display, ScreenCapture, Snapshot};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
};
use windows_sys::Win32::{
    Graphics::Gdi::{GetMonitorInfoW, MONITORINFO},
    System::{
        StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_IO},
        Threading::GetCurrentThreadId,
    },
    UI::{
        HiDpi::{
            GetDpiForMonitor, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
        },
        WindowsAndMessaging::{
            MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_SETFOREGROUND, MB_YESNO,
        },
    },
};

type Error = Box<dyn std::error::Error + Send + Sync>;

// UOI_IO is false when this thread's desktop no longer receives local input,
// including lock/secure-desktop switches. Never switch desktops or request
// additional rights. Any query failure denies capture and cached snapshots.
pub(crate) fn desktop_receives_input() -> bool {
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if desktop.is_null() {
        return false;
    }
    let mut receives_input: i32 = 0;
    unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_IO,
            std::ptr::from_mut(&mut receives_input).cast(),
            std::mem::size_of_val(&receives_input) as u32,
            std::ptr::null_mut(),
        ) != 0
            && receives_input != 0
    }
    // GetThreadDesktop returns a borrowed handle; it must not be closed.
}

/// Whether this process's session is in use and not locked. A UAC prompt or the Ctrl+Alt+Del screen is not a lock: the
/// person is still signed in and working. The lock picture is one, though Windows draws it on the person's own desktop
/// (`desktop_receives_input` stays true until the password prompt). Anything Windows does not answer clearly counts as
/// locked. Asking can take a millisecond, so an answer holds for 100 ms.
pub(crate) fn session_unlocked() -> bool {
    static ANSWER: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let Ok(mut answer) = ANSWER.lock() else {
        return false;
    };
    match *answer {
        Some((at, unlocked)) if at.elapsed() < Duration::from_millis(100) => unlocked,
        _ => {
            let unlocked = ask_session_unlocked();
            *answer = Some((Instant::now(), unlocked));
            unlocked
        }
    }
}
fn ask_session_unlocked() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSActive, WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
        WTS_CURRENT_SESSION, WTS_SESSIONSTATE_UNLOCK,
    };
    let (mut bytes, mut count) = (std::ptr::null_mut(), 0);
    if unsafe {
        WTSQuerySessionInformationW(
            std::ptr::null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut bytes,
            &mut count,
        )
    } == 0
        || bytes.is_null()
    {
        return false;
    }
    let unlocked = count as usize >= std::mem::size_of::<WTSINFOEXW>() && {
        // SAFETY: Windows returned at least one whole structure, and level 1 names the member read.
        let info = unsafe { &*bytes.cast::<WTSINFOEXW>() };
        info.Level == 1 && {
            let level = unsafe { &info.Data.WTSInfoExLevel1 };
            level.SessionState == WTSActive && level.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
        }
    };
    unsafe { WTSFreeMemory(bytes.cast()) };
    unlocked
}

fn displays() -> Result<Vec<Display>, Error> {
    Monitor::enumerate()?
        .iter()
        .map(|monitor| {
            let handle = monitor.as_raw_hmonitor();
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut dpi_x = 0;
            let mut dpi_y = 0;
            // The process is per-monitor DPI aware before any window/capture is created.
            if unsafe { GetMonitorInfoW(handle, &mut info) } == 0
                || unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
                    < 0
            {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Display {
                id: monitor.device_name()?,
                width: monitor.width()?,
                height: monitor.height()?,
                origin_x: info.rcMonitor.left,
                origin_y: info.rcMonitor.top,
                scale: f64::from(dpi_x) / 96.0,
            })
        })
        .collect()
}

/// Stands for every display at once, laid out as Windows arranges them, where one display's name would be.
pub(crate) const ALL_DISPLAYS: &str = "all";

/// The rectangle around all displays, as one display. The pointer moves over it like over a single one.
fn around(displays: &[Display]) -> Option<Display> {
    let left = displays.iter().map(|d| d.origin_x).min()?;
    let top = displays.iter().map(|d| d.origin_y).min()?;
    let far = |origin: i32, size: u32| i64::from(origin) + i64::from(size);
    let right = displays.iter().map(|d| far(d.origin_x, d.width)).max()?;
    let bottom = displays.iter().map(|d| far(d.origin_y, d.height)).max()?;
    Some(Display {
        id: ALL_DISPLAYS.into(),
        width: u32::try_from(right - i64::from(left)).ok()?,
        height: u32::try_from(bottom - i64::from(top)).ok()?,
        origin_x: left,
        origin_y: top,
        scale: 1.0,
    })
}

// The display a session was requested for; no id means the primary display.
pub(crate) fn display(id: Option<&str>) -> Result<Display, Error> {
    match id {
        None => primary_display(),
        Some(ALL_DISPLAYS) => {
            around(&displays()?).ok_or_else(|| "Selected display unavailable".into())
        }
        Some(id) => displays()?
            .into_iter()
            .find(|display| display.id == id)
            .ok_or_else(|| "Selected display unavailable".into()),
    }
}

// How the local consent window names the display being shared.
pub(crate) fn display_label(id: Option<&str>) -> String {
    let primary = Monitor::primary()
        .ok()
        .and_then(|monitor| monitor.device_name().ok());
    match id {
        Some(ALL_DISPLAYS) => "All displays".into(),
        Some(id) if primary.as_deref() != Some(id) => {
            format!("Display {}", id.trim_start_matches(r"\\.\DISPLAY"))
        }
        _ => "Primary display".into(),
    }
}

pub(crate) fn primary_display() -> Result<Display, Error> {
    let id = Monitor::primary()?.device_name()?;
    displays()?
        .into_iter()
        .find(|display| display.id == id)
        .ok_or_else(|| "Primary display unavailable".into())
}

pub fn dpi_awareness() -> Result<(), Error> {
    if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn list_displays() -> Result<(), Error> {
    dpi_awareness()?;
    for display in displays()? {
        println!(
            "{}: {}x{} physical pixels, origin ({}, {}), DPI scale {:.2}",
            display.id,
            display.width,
            display.height,
            display.origin_x,
            display.origin_y,
            display.scale
        );
    }
    Ok(())
}

#[derive(Default)]
struct FrameState {
    latest: Option<Snapshot>,
    frames: u64,
    /// Counts the pictures that differ from the one before. Windows also delivers one when a program redrew the same.
    version: u64,
    copy_time: Duration,
    first_frame_latency: Option<Duration>,
}

#[derive(Clone)]
struct CaptureFlags {
    state: Arc<Mutex<FrameState>>,
    active: Arc<AtomicBool>,
    session_active: Arc<AtomicBool>,
    display_id: String,
    started: Instant,
}

struct Handler {
    flags: CaptureFlags,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = CaptureFlags;
    type Error = Error;
    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { flags: ctx.flags })
    }
    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if !self.flags.active.load(Ordering::Acquire)
            || !self.flags.session_active.load(Ordering::Acquire)
            || !desktop_receives_input()
        {
            self.flags.active.store(false, Ordering::Release);
            self.flags
                .state
                .lock()
                .map_err(|_| "Capture state unavailable")?
                .latest = None;
            control.stop();
            return Ok(());
        }
        let width = frame.width();
        let height = frame.height();
        let bytes = u64::from(width) * u64::from(height) * 4;
        if bytes == 0 || bytes > 64 * 1024 * 1024 {
            return Err("Display exceeds the 64 MiB frame budget".into());
        }
        let readback = Instant::now();
        let buffer = frame.buffer()?;
        let mut padding = Vec::new();
        let pixels = buffer.as_nopadding_buffer(&mut padding);
        if pixels.len() as u64 != bytes {
            return Err("Invalid BGRA frame length".into());
        }
        let mut state = self
            .flags
            .state
            .lock()
            .map_err(|_| "Capture state unavailable")?;
        if !self.flags.active.load(Ordering::Acquire)
            || !self.flags.session_active.load(Ordering::Acquire)
            || !desktop_receives_input()
        {
            self.flags.active.store(false, Ordering::Release);
            state.latest = None;
            control.stop();
            return Ok(());
        }
        // Retain one owned frame, never an unbounded queue of screen contents.
        let latest = state.latest.get_or_insert_with(|| Snapshot {
            display_id: self.flags.display_id.clone(),
            width,
            height,
            bgra: Vec::new(),
        });
        if (latest.width, latest.height) != (width, height) || latest.bgra != pixels {
            latest.width = width;
            latest.height = height;
            latest.bgra.clear();
            latest.bgra.extend_from_slice(pixels);
            state.version += 1;
        }
        state.frames += 1;
        state.copy_time += readback.elapsed();
        state
            .first_frame_latency
            .get_or_insert_with(|| self.flags.started.elapsed());
        Ok(())
    }
    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.flags.active.store(false, Ordering::Release);
        self.flags
            .state
            .lock()
            .map_err(|_| "Capture state unavailable")?
            .latest = None;
        Ok(())
    }
}

struct CaptureSource {
    flags: CaptureFlags,
}

/// Owned attended capture. Caller must first verify authorization and consent.
pub struct DesktopCapture {
    source: CaptureSource,
    control: Option<CaptureControl<Handler, Error>>,
}
impl DesktopCapture {
    #[cfg(test)]
    pub fn start(active: Arc<AtomicBool>) -> Result<Self, Error> {
        Self::start_with_session(active.clone(), active, None)
    }
    pub fn start_with_session(
        active: Arc<AtomicBool>,
        session_active: Arc<AtomicBool>,
        display_id: Option<&str>,
    ) -> Result<Self, Error> {
        if !active.load(Ordering::Acquire)
            || !session_active.load(Ordering::Acquire)
            || !desktop_receives_input()
        {
            active.store(false, Ordering::Release);
            return Err("The local desktop is unavailable for attended sharing".into());
        }
        let monitor = match display_id {
            None => Monitor::primary()?,
            Some(id) => Monitor::enumerate()?
                .into_iter()
                .find(|monitor| monitor.device_name().is_ok_and(|name| name == id))
                .ok_or("Selected display unavailable")?,
        };
        let flags = CaptureFlags {
            state: Arc::new(Mutex::new(FrameState::default())),
            active,
            session_active,
            display_id: monitor.device_name()?,
            started: Instant::now(),
        };
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithCursor,
            DrawBorderSettings::WithBorder,
            SecondaryWindowSettings::Exclude,
            // Up to 60 updates a second, so the encoder always takes a recent picture (the 60 fps tiers need it; at
            // 30 fps it still halves how stale a frame can be when it is taken).
            MinimumUpdateIntervalSettings::Custom(Duration::from_millis(16)),
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags.clone(),
        );
        let control = Handler::start_free_threaded(settings)?;
        Ok(Self {
            source: CaptureSource { flags },
            control: Some(control),
        })
    }

    pub fn snapshot(&mut self) -> Result<Option<Snapshot>, Error> {
        if self
            .control
            .as_ref()
            .is_none_or(|control| control.is_finished())
        {
            return Err("Desktop capture ended".into());
        }
        let id = self.source.flags.display_id.clone();
        match self.source.capture_snapshot(&id) {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(ControlError::PlatformUnavailable)
                if self.source.flags.started.elapsed() < Duration::from_secs(3) =>
            {
                Ok(None)
            }
            _ => Err("Desktop frame unavailable".into()),
        }
    }
}
/// What a session shows: one display, or all of them in one picture.
pub(crate) struct Screens {
    displays: Vec<(DesktopCapture, Display)>,
    /// Set when all displays are shown: the rectangle around them.
    desktop: Option<Display>,
}
impl Screens {
    pub(crate) fn start(
        session_active: &Arc<AtomicBool>,
        display_id: Option<&str>,
    ) -> Result<Self, Error> {
        let all = display_id == Some(ALL_DISPLAYS);
        let (shown, desktop) = if all {
            let shown = displays()?;
            let desktop = around(&shown).ok_or("Selected display unavailable")?;
            (shown, Some(desktop))
        } else {
            (vec![display(display_id)?], None)
        };
        let displays = shown
            .into_iter()
            .map(|display| {
                let capture = DesktopCapture::start_with_session(
                    Arc::new(AtomicBool::new(true)),
                    session_active.clone(),
                    Some(&display.id),
                )?;
                Ok((capture, display))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self { displays, desktop })
    }

    /// Counts the changes on the displays shown.
    pub(crate) fn version(&self) -> u64 {
        self.displays
            .iter()
            .filter_map(|(capture, _)| Some(capture.source.flags.state.lock().ok()?.version))
            .sum()
    }

    /// Draws the newest picture into `nv12` of the given size. False while a display has not given its first one.
    pub(crate) fn draw(&mut self, nv12: &mut [u8], size: (u32, u32)) -> Result<bool, Error> {
        let mut frames = Vec::with_capacity(self.displays.len());
        for (capture, _) in &mut self.displays {
            match capture.snapshot()? {
                Some(frame) => frames.push(frame),
                None => return Ok(false),
            }
        }
        let Some(desktop) = &self.desktop else {
            let frame = frames.first().ok_or("Selected display unavailable")?;
            crate::pixels::nv12(&frame.bgra, frame.width, frame.height, nv12, size.0, size.1)?;
            return Ok(true);
        };
        crate::pixels::blank(nv12);
        for (frame, (_, display)) in frames.iter().zip(&self.displays) {
            crate::pixels::nv12_at(
                &frame.bgra,
                frame.width,
                frame.height,
                nv12,
                size,
                place(display, desktop, size),
            )?;
        }
        Ok(true)
    }
}

/// Where a display goes in a picture of the whole desktop, on even pixels. Neighbours share their edge, because each
/// edge is rounded by itself.
fn place(display: &Display, desktop: &Display, size: (u32, u32)) -> (u32, u32, u32, u32) {
    let edge = |at: i64, whole: u32, pixels: u32| {
        ((at.max(0) as u64 * u64::from(pixels) / u64::from(whole.max(1))) as u32 & !1).min(pixels)
    };
    let x = i64::from(display.origin_x) - i64::from(desktop.origin_x);
    let y = i64::from(display.origin_y) - i64::from(desktop.origin_y);
    let left = edge(x, desktop.width, size.0).min(size.0 - 2);
    let top = edge(y, desktop.height, size.1).min(size.1 - 2);
    let right = edge(x + i64::from(display.width), desktop.width, size.0).max(left + 2);
    let bottom = edge(y + i64::from(display.height), desktop.height, size.1).max(top + 2);
    (left, top, right - left, bottom - top)
}

impl Drop for DesktopCapture {
    fn drop(&mut self) {
        self.source.flags.active.store(false, Ordering::Release);
        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }
        if let Ok(mut state) = self.source.flags.state.lock() {
            state.latest = None;
        }
    }
}
impl ScreenCapture for CaptureSource {
    fn get_displays(&self) -> Result<Vec<Display>, ControlError> {
        displays().map_err(|_| ControlError::PlatformUnavailable)
    }
    fn capture_snapshot(&mut self, display_id: &str) -> Result<Snapshot, ControlError> {
        if !desktop_receives_input() {
            self.flags.active.store(false, Ordering::Release);
            if let Ok(mut state) = self.flags.state.lock() {
                state.latest = None;
            }
            return Err(ControlError::PlatformUnavailable);
        }
        if !self.flags.active.load(Ordering::Acquire)
            || !self.flags.session_active.load(Ordering::Acquire)
        {
            if let Ok(mut state) = self.flags.state.lock() {
                state.latest = None;
            }
            return Err(ControlError::NoLease);
        }
        if display_id != self.flags.display_id {
            return Err(ControlError::PlatformUnavailable);
        }
        let state = self
            .flags
            .state
            .lock()
            .map_err(|_| ControlError::PlatformUnavailable)?;
        let frame = state
            .latest
            .as_ref()
            .ok_or(ControlError::PlatformUnavailable)?;
        Ok(Snapshot {
            display_id: frame.display_id.clone(),
            width: frame.width,
            height: frame.height,
            bgra: frame.bgra.clone(),
        })
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn benchmark() -> Result<(), Error> {
    if !desktop_receives_input() {
        return Err("Local input desktop unavailable; capture denied".into());
    }
    dpi_awareness()?;
    let monitor = Monitor::primary()?;
    let display_id = monitor.device_name()?;
    let message = wide("Beacon Remote will capture your PRIMARY DISPLAY locally for ten seconds.\n\nA Windows capture border remains visible. Frames stay in memory: no recording, upload, or remote control.\n\nPress Ctrl+C in the console to stop early. Choose Yes to start or No to cancel.");
    let title = wide("Beacon Remote — local capture consent");
    if unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_DEFBUTTON2,
        )
    } != IDYES
    {
        println!("Capture canceled; no frames captured.");
        return Ok(());
    }
    if !desktop_receives_input() {
        return Err("Local input desktop unavailable; capture denied".into());
    }
    let flags = CaptureFlags {
        state: Arc::new(Mutex::new(FrameState::default())),
        active: Arc::new(AtomicBool::new(true)),
        session_active: Arc::new(AtomicBool::new(true)),
        display_id,
        started: Instant::now(),
    };
    let active = flags.active.clone();
    ctrlc::set_handler(move || {
        active.store(false, Ordering::Release);
    })?;
    let settings = Settings::new(
        monitor,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::WithBorder,
        SecondaryWindowSettings::Exclude,
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(33)),
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        flags.clone(),
    );
    let control = Handler::start_free_threaded(settings)?;
    let mut source = CaptureSource {
        flags: flags.clone(),
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    println!("CAPTURE ACTIVE: primary display, ten-second local benchmark. Ctrl+C stops capture.");
    while Instant::now() < deadline
        && flags.active.load(Ordering::Acquire)
        && !control.is_finished()
        && desktop_receives_input()
    {
        thread::sleep(Duration::from_millis(50));
    }
    let snapshot = source.capture_snapshot(&flags.display_id);
    flags.active.store(false, Ordering::Release); // Deny snapshot access before joining capture.
    let stopped = control.stop();
    let mut state = flags
        .state
        .lock()
        .map_err(|_| "Capture state unavailable")?;
    state.latest = None;
    stopped?;
    if let Ok(snapshot) = snapshot {
        println!(
            "Real snapshot capability: {}x{}, {} BGRA bytes (not saved).",
            snapshot.width,
            snapshot.height,
            snapshot.bgra.len()
        );
    }
    if state.frames == 0 {
        return Err("No real frames captured; no performance result available".into());
    }
    println!("Capture stopped. Frames: {}; update FPS: {:.2}; first-frame latency: {:.2} ms; mean GPU readback/copy: {:.2} ms.",
        state.frames, state.frames as f64 / flags.started.elapsed().as_secs_f64(),
        state.first_frame_latency.unwrap_or_default().as_secs_f64() * 1000.0,
        state.copy_time.as_secs_f64() * 1000.0 / state.frames as f64);
    println!("FPS reflects actual compositor updates, not a constant-video cadence. CPU/memory require a separate process sample.");
    Ok(())
}

/// The monitor layout as the display-layout diff sees it (P1-6). Physical pixels and DPI scale in percent.
pub(crate) fn layout_snapshot() -> Option<Vec<beacon_remote_session::display_layout::Monitor>> {
    let displays = displays().ok()?;
    Some(
        displays
            .into_iter()
            .map(|display| beacon_remote_session::display_layout::Monitor {
                id: display.id,
                width: display.width,
                height: display.height,
                origin_x: display.origin_x,
                origin_y: display.origin_y,
                scale_percent: (display.scale * 100.0).round() as u32,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_displays_keep_the_places_windows_gives_them() {
        let one = |id: &str, x, y, width, height| Display {
            id: id.into(),
            width,
            height,
            origin_x: x,
            origin_y: y,
            scale: 1.0,
        };
        // An upright display to the left of the main one and reaching above it.
        let list = [
            one("main", 0, 0, 1920, 1080),
            one("upright", -1080, -420, 1080, 1920),
        ];
        let desktop = around(&list).unwrap();
        assert_eq!(
            (
                desktop.origin_x,
                desktop.origin_y,
                desktop.width,
                desktop.height
            ),
            (-1080, -420, 3000, 1920)
        );
        let size = (1500, 960);
        assert_eq!(place(&list[1], &desktop, size), (0, 0, 540, 960));
        assert_eq!(place(&list[0], &desktop, size), (540, 210, 960, 540));
        assert!(around(&[]).is_none());
    }
    #[test]
    fn local_stop_denies_cached_pixels_even_when_transport_token_is_live() {
        let state = Arc::new(Mutex::new(FrameState {
            latest: Some(Snapshot {
                display_id: "test".into(),
                width: 1,
                height: 1,
                bgra: vec![0; 4],
            }),
            ..Default::default()
        }));
        let mut source = CaptureSource {
            flags: CaptureFlags {
                state: state.clone(),
                active: Arc::new(AtomicBool::new(true)),
                session_active: Arc::new(AtomicBool::new(false)),
                display_id: "test".into(),
                started: Instant::now(),
            },
        };
        assert!(source.capture_snapshot("test").is_err());
        assert!(state.lock().unwrap().latest.is_none());
    }
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, SetThreadDesktop, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS,
    };

    #[test]
    fn noninput_desktop_denies_consent_capture_and_cached_snapshot() {
        // The test creates a temporary hidden desktop on a fresh thread. It
        // never switches the visible desktop, approves consent, or captures.
        thread::spawn(|| unsafe {
            let original = GetThreadDesktop(GetCurrentThreadId());
            assert!(!original.is_null());
            let name = wide(&format!("BeaconRemoteGuardTest-{}", std::process::id()));
            let desktop = CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS,
                std::ptr::null(),
            );
            assert!(!desktop.is_null(), "{}", io::Error::last_os_error());
            let result = std::panic::catch_unwind(|| {
                assert_ne!(SetThreadDesktop(desktop), 0);
                assert!(!desktop_receives_input());
                assert!(crate::ui_bridge::declines_on_a_desktop_that_gets_no_input());

                let active = Arc::new(AtomicBool::new(true));
                assert!(crate::ui_bridge::Session::start_access(
                    active.clone(),
                    Arc::new(AtomicBool::new(false)),
                    true,
                    "guard-test@example.invalid".into(),
                    Some(Instant::now() + Duration::from_secs(1)),
                    Arc::new(AtomicBool::new(false)),
                    Arc::default(),
                    false,
                    "S-0000".into(),
                )
                .is_err());
                assert!(!active.load(Ordering::Acquire));

                let active = Arc::new(AtomicBool::new(true));
                assert!(DesktopCapture::start(active.clone()).is_err());
                assert!(!active.load(Ordering::Acquire));

                let state = Arc::new(Mutex::new(FrameState {
                    latest: Some(Snapshot {
                        display_id: "test".into(),
                        width: 1,
                        height: 1,
                        bgra: vec![0; 4],
                    }),
                    ..Default::default()
                }));
                active.store(true, Ordering::Release);
                let mut source = CaptureSource {
                    flags: CaptureFlags {
                        state: state.clone(),
                        active: active.clone(),
                        session_active: active.clone(),
                        display_id: "test".into(),
                        started: Instant::now(),
                    },
                };
                assert!(source.capture_snapshot("test").is_err());
                assert!(!active.load(Ordering::Acquire));
                assert!(state.lock().unwrap().latest.is_none());
            });
            assert_ne!(SetThreadDesktop(original), 0);
            assert_ne!(CloseDesktop(desktop), 0);
            if let Err(panic) = result {
                std::panic::resume_unwind(panic);
            }
        })
        .join()
        .unwrap();
    }
}
