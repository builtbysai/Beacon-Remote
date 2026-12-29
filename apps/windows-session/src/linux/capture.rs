//! The screen of an X11 session (ADR 0115). The same functions as on Windows, so everything that decides who sees it is
//! the same code. Wayland gives a program no such right; there this module says so and shares nothing.
use beacon_remote_core::Display;
use std::{
    cell::{Cell, RefCell},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        damage::{self, ConnectionExt as _},
        randr::ConnectionExt as _,
        shm::ConnectionExt as _,
        xfixes::ConnectionExt as _,
        xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Window},
        Event,
    },
    rust_connection::RustConnection,
};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// One connection to the screen for questions; capture and input have their own.
fn asked<T>(question: impl Fn(&RustConnection, Window) -> Result<T, Error>) -> Result<T, Error> {
    static CONNECTION: Mutex<Option<(RustConnection, Window)>> = Mutex::new(None);
    let mut slot = CONNECTION.lock().map_err(|_| "Screen unavailable")?;
    if slot.is_none() {
        *slot = Some(connect()?);
    }
    let (connection, root) = slot.as_ref().ok_or("Screen unavailable")?;
    let answer = question(connection, *root);
    if answer.is_err() {
        *slot = None;
    }
    answer
}

pub fn connect() -> Result<(RustConnection, Window), Error> {
    if !on_x11() {
        return Err("This desktop is not an X11 session".into());
    }
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    Ok((connection, root))
}

/// Under Wayland a program that asks X11 sees an empty screen, so that must never count as the desktop.
fn on_x11() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_none()
        && std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "x11")
}

/// This session's name for the system's list of sign-ins.
fn session_id() -> Option<String> {
    std::env::var("XDG_SESSION_ID")
        .ok()
        .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

/// Whether the system says that this session is in front and not locked. No clear answer counts as locked.
fn in_use(answer: &str) -> bool {
    let says = |line: &str| answer.lines().any(|found| found.trim() == line);
    says("Active=yes") && says("LockedHint=no")
}

/// Asked once a second in the background: each question starts a program.
fn watched() -> bool {
    const FRESH: Duration = Duration::from_secs(4);
    static SEEN: OnceLock<Arc<Mutex<(Instant, bool)>>> = OnceLock::new();
    let ask = || {
        session_id().is_some_and(|id| {
            Command::new("loginctl")
                .args(["show-session", &id, "-p", "Active", "-p", "LockedHint"])
                .output()
                .is_ok_and(|output| {
                    output.status.success() && in_use(&String::from_utf8_lossy(&output.stdout))
                })
        })
    };
    let seen = SEEN.get_or_init(|| {
        let seen = Arc::new(Mutex::new((Instant::now(), ask())));
        let kept = seen.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let answer = ask();
            if let Ok(mut seen) = kept.lock() {
                *seen = (Instant::now(), answer);
            }
        });
        seen
    });
    seen.lock()
        .is_ok_and(|seen| seen.1 && seen.0.elapsed() < FRESH)
}

pub fn desktop_receives_input() -> bool {
    on_x11() && watched()
}
/// There is no separate administrator screen here as on Windows: not receiving input means locked or not in front.
pub fn session_unlocked() -> bool {
    desktop_receives_input()
}

/// The connector, in the letters the server takes. Someone may have given a display any name at all.
fn display_name(given: &[u8]) -> String {
    let name: String = given
        .iter()
        .take(31)
        .map(|&byte| match byte {
            b'.' | b'_' | b'-' => char::from(byte),
            _ if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '-',
        })
        .collect();
    if name == ALL_DISPLAYS || !name.starts_with(|first: char| first.is_ascii_alphanumeric()) {
        return format!("D{name}");
    }
    name
}

fn displays() -> Result<Vec<Display>, Error> {
    asked(|connection, root| {
        let monitors = connection.randr_get_monitors(root, true)?.reply()?.monitors;
        let mut found = Vec::with_capacity(monitors.len());
        // The primary one first.
        for wanted in [true, false] {
            for monitor in monitors.iter().filter(|monitor| monitor.primary == wanted) {
                let name = connection.get_atom_name(monitor.name)?.reply()?.name;
                found.push(Display {
                    id: display_name(&name),
                    width: monitor.width.into(),
                    height: monitor.height.into(),
                    origin_x: monitor.x.into(),
                    origin_y: monitor.y.into(),
                    scale: 1.0,
                });
            }
        }
        Ok(found)
    })
}

/// The displays as the server hears of them.
pub fn reported() -> Vec<serde_json::Value> {
    if !desktop_receives_input() {
        return Vec::new();
    }
    displays()
        .unwrap_or_default()
        .iter()
        .take(8)
        .enumerate()
        .map(|(index, display)| {
            serde_json::json!({
                "id": display.id, "width": display.width, "height": display.height,
                "x": display.origin_x, "y": display.origin_y, "primary": index == 0,
            })
        })
        .collect()
}

/// Stands for every display at once, where one display's name would be.
pub const ALL_DISPLAYS: &str = "all";

fn around(displays: &[Display]) -> Option<Display> {
    let left = displays.iter().map(|d| d.origin_x).min()?;
    let top = displays.iter().map(|d| d.origin_y).min()?;
    let right = displays.iter().map(|d| d.origin_x + d.width as i32).max()?;
    let bottom = displays
        .iter()
        .map(|d| d.origin_y + d.height as i32)
        .max()?;
    Some(Display {
        id: ALL_DISPLAYS.into(),
        width: (right - left).try_into().ok()?,
        height: (bottom - top).try_into().ok()?,
        origin_x: left,
        origin_y: top,
        scale: 1.0,
    })
}

pub fn display(id: Option<&str>) -> Result<Display, Error> {
    let mut found = displays()?;
    match id {
        Some(ALL_DISPLAYS) => around(&found),
        Some(id) => found.into_iter().find(|display| display.id == id),
        None if found.is_empty() => None,
        None => Some(found.swap_remove(0)),
    }
    .ok_or_else(|| "Selected display unavailable".into())
}

pub fn display_label(id: Option<&str>) -> String {
    match id {
        Some(ALL_DISPLAYS) => "All displays".into(),
        Some(id) => format!("Display {id}"),
        None => "Primary display".into(),
    }
}

pub fn dpi_awareness() -> Result<(), Error> {
    Ok(())
}

pub fn list_displays() -> Result<(), Error> {
    for display in displays()? {
        println!(
            "{}: {}x{}, origin ({}, {})",
            display.id, display.width, display.height, display.origin_x, display.origin_y
        );
    }
    Ok(())
}

pub fn layout_snapshot() -> Option<Vec<crate::display_layout::Monitor>> {
    Some(
        displays()
            .ok()?
            .into_iter()
            .map(|display| crate::display_layout::Monitor {
                id: display.id,
                width: display.width,
                height: display.height,
                origin_x: display.origin_x,
                origin_y: display.origin_y,
                scale_percent: 100,
            })
            .collect(),
    )
}

/// Memory the screen writes its picture into. Where it cannot (a screen on another computer), the picture is sent.
struct Shared {
    segment: u32,
    memory: memmap2::MmapMut,
}
impl Shared {
    fn new(connection: &RustConnection, size: usize) -> Result<Self, Error> {
        connection.shm_query_version()?.reply()?;
        let file = std::fs::File::from(rustix::fs::memfd_create(
            "beacon-remote-screen",
            rustix::fs::MemfdFlags::CLOEXEC,
        )?);
        file.set_len(size as u64)?;
        // SAFETY: the memory is ours; besides us only the X server, which draws the screen anyway, writes to it.
        let memory = unsafe { memmap2::MmapMut::map_mut(&file)? };
        let segment = connection.generate_id()?;
        connection.shm_attach_fd(segment, file, false)?.check()?;
        Ok(Self { segment, memory })
    }
}

/// What a session shows: one display, or all of them. An X11 screen is one picture already, so both are a part of it.
pub struct Screens {
    connection: RustConnection,
    root: Window,
    area: Display,
    shared: Option<Shared>,
    pixels: Vec<u8>,
    session_active: Arc<AtomicBool>,
    version: Cell<u64>,
    pointer: RefCell<Option<(i16, i16, u32)>>,
}
impl Screens {
    pub fn start(
        session_active: &Arc<AtomicBool>,
        display_id: Option<&str>,
    ) -> Result<Self, Error> {
        if !session_active.load(Ordering::Acquire) || !desktop_receives_input() {
            return Err("The local desktop is unavailable for attended sharing".into());
        }
        let area = display(display_id)?;
        let size = area.width as usize * area.height as usize * 4;
        if size == 0 || size > 256 * 1024 * 1024 {
            return Err("Display exceeds the frame budget".into());
        }
        let (connection, root) = connect()?;
        let setup = connection.setup();
        let screen = setup
            .roots
            .iter()
            .find(|screen| screen.root == root)
            .ok_or("Screen unavailable")?;
        let usual_colors = screen
            .allowed_depths
            .iter()
            .flat_map(|depth| &depth.visuals)
            .any(|visual| {
                visual.visual_id == screen.root_visual
                    && (visual.red_mask, visual.green_mask, visual.blue_mask)
                        == (0xff_0000, 0xff00, 0xff)
            });
        let four_bytes = setup
            .pixmap_formats
            .iter()
            .any(|format| format.depth == screen.root_depth && format.bits_per_pixel == 32);
        if !usual_colors || !four_bytes || setup.image_byte_order != ImageOrder::LSB_FIRST {
            return Err("This screen does not use 32-bit colour".into());
        }
        connection.xfixes_query_version(5, 0)?.reply()?;
        connection.damage_query_version(1, 1)?.reply()?;
        let watch = connection.generate_id()?;
        connection
            .damage_create(watch, root, damage::ReportLevel::RAW_RECTANGLES)?
            .check()?;
        let shared = connection
            .extension_information(x11rb::protocol::shm::X11_EXTENSION_NAME)?
            .and_then(|_| Shared::new(&connection, size).ok());
        Ok(Self {
            connection,
            root,
            pixels: if shared.is_some() {
                Vec::new()
            } else {
                vec![0; size]
            },
            area,
            shared,
            session_active: session_active.clone(),
            version: Cell::new(1),
            pointer: RefCell::new(None),
        })
    }

    /// Counts the changes of the part that is shown, and the pointer's moves over it.
    pub fn version(&self) -> u64 {
        let mut changed = false;
        while let Ok(Some(event)) = self.connection.poll_for_event() {
            if let Event::DamageNotify(event) = event {
                let (left, top) = (i32::from(event.area.x), i32::from(event.area.y));
                changed |= left < self.area.origin_x + self.area.width as i32
                    && top < self.area.origin_y + self.area.height as i32
                    && left + i32::from(event.area.width) > self.area.origin_x
                    && top + i32::from(event.area.height) > self.area.origin_y;
            }
        }
        if let Ok(cursor) = self.pointer_now() {
            let mut last = self.pointer.borrow_mut();
            changed |= *last != Some(cursor);
            *last = Some(cursor);
        }
        if changed {
            self.version.set(self.version.get() + 1);
        }
        self.version.get()
    }

    fn pointer_now(&self) -> Result<(i16, i16, u32), Error> {
        let at = self.connection.query_pointer(self.root)?;
        let name = self.connection.xfixes_get_cursor_image_and_name()?;
        let (at, name) = (at.reply()?, name.reply()?);
        Ok((at.root_x, at.root_y, name.cursor_serial))
    }

    /// Draws the newest picture, with the pointer, into `nv12` of the given size.
    pub fn draw(&mut self, nv12: &mut [u8], size: (u32, u32)) -> Result<bool, Error> {
        if !self.session_active.load(Ordering::Acquire) || !desktop_receives_input() {
            return Err("Desktop capture ended".into());
        }
        let (width, height) = (self.area.width as u16, self.area.height as u16);
        let (x, y) = (self.area.origin_x as i16, self.area.origin_y as i16);
        let format = u8::from(ImageFormat::Z_PIXMAP);
        if let Some(shared) = &self.shared {
            self.connection
                .shm_get_image(
                    self.root,
                    x,
                    y,
                    width,
                    height,
                    !0,
                    format,
                    shared.segment,
                    0,
                )?
                .reply()?;
        } else {
            let image = self
                .connection
                .get_image(ImageFormat::Z_PIXMAP, self.root, x, y, width, height, !0)?
                .reply()?;
            if image.data.len() != self.pixels.len() {
                return Err("Invalid picture length".into());
            }
            self.pixels.copy_from_slice(&image.data);
        }
        let cursor = self.connection.xfixes_get_cursor_image()?.reply()?;
        let pixels: &mut [u8] = match &mut self.shared {
            Some(shared) => &mut shared.memory,
            None => &mut self.pixels,
        };
        blend(
            pixels,
            (self.area.width, self.area.height),
            &cursor.cursor_image,
            cursor.width,
            (
                i32::from(cursor.x) - i32::from(cursor.xhot) - self.area.origin_x,
                i32::from(cursor.y) - i32::from(cursor.yhot) - self.area.origin_y,
            ),
        );
        crate::pixels::nv12(
            pixels,
            self.area.width,
            self.area.height,
            nv12,
            size.0,
            size.1,
        )?;
        Ok(true)
    }
}
impl Drop for Screens {
    fn drop(&mut self) {
        // Nothing of the screen stays in memory once sharing stops.
        self.pixels.fill(0);
        if let Some(shared) = &mut self.shared {
            shared.memory.fill(0);
        }
    }
}

/// Puts the pointer's picture (colours already multiplied by their opacity) onto the screen's.
fn blend(pixels: &mut [u8], size: (u32, u32), cursor: &[u32], width: u16, at: (i32, i32)) {
    if width == 0 {
        return;
    }
    for (row, line) in cursor.chunks_exact(width.into()).enumerate() {
        let y = at.1 + row as i32;
        if y < 0 || y >= size.1 as i32 {
            continue;
        }
        for (column, color) in line.iter().enumerate() {
            let x = at.0 + column as i32;
            let opacity = color >> 24;
            if x < 0 || x >= size.0 as i32 || opacity == 0 {
                continue;
            }
            let start = (y as usize * size.0 as usize + x as usize) * 4;
            for (pixel, part) in pixels[start..start + 3].iter_mut().zip(color.to_le_bytes()) {
                *pixel =
                    (u32::from(part) + u32::from(*pixel) * (255 - opacity) / 255).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_answer_means_the_desktop_is_in_use() {
        assert!(in_use("Active=yes\nLockedHint=no\n"));
        for other in [
            "",
            "Active=yes\n",
            "Active=yes\nLockedHint=yes\n",
            "Active=no\nLockedHint=no\n",
        ] {
            assert!(!in_use(other), "{other:?}");
        }
    }

    #[test]
    fn a_display_has_a_name_the_server_takes() {
        assert_eq!(display_name(b"HDMI-A-1"), "HDMI-A-1");
        assert_eq!(display_name(b"all"), "Dall");
        assert_eq!(display_name("-Büro / links".as_bytes()), "D-B--ro---links");
        assert_eq!(display_name(b""), "D");
        assert_eq!(display_name(&[b'x'; 80]).len(), 31);
    }

    #[test]
    fn the_pointer_is_drawn_and_cut_at_the_edges() {
        let mut pixels = vec![100u8; 2 * 2 * 4];
        // Solid red, clear, half black, solid white: only the last one is on the screen.
        let cursor = [0xffff_0000, 0, 0x8000_0000, 0xffff_ffff];
        blend(&mut pixels, (2, 2), &cursor, 2, (-1, -1));
        assert_eq!(pixels[..3], [255, 255, 255]);
        assert_eq!(pixels[4..7], [100, 100, 100]);
        blend(&mut pixels, (2, 2), &cursor, 2, (0, 0));
        assert_eq!(pixels[..3], [0, 0, 255]);
        assert_eq!(pixels[4..7], [100, 100, 100]);
        assert_eq!(pixels[8..11], [49, 49, 49]);
    }
}
