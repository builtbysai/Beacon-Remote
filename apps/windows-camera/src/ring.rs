//! The shared memory between the owner's session program and Windows' camera service (ADR 0073): a few NV12 pictures of
//! one fixed size. The service's side creates it, because only services may create machine-wide memory, and lets in the
//! service accounts and the one owner. Neither side trusts what the other wrote: every index is checked, and a picture
//! that changed while it was copied is never shown.
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_INVALID_DATA, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
/// One NV12 picture.
pub const PICTURE: usize = WIDTH * HEIGHT * 3 / 2;
const SLOTS: usize = 3;
/// A picture older than this is not shown any more: the camera goes black.
pub const FRESH_MS: u64 = 2000;

#[repr(C)]
struct Slot {
    /// Odd while the picture is being written.
    sequence: AtomicU32,
    _pad: u32,
    /// `GetTickCount64` when it was written.
    time: AtomicU64,
}
#[repr(C)]
struct Header {
    /// The newest picture's slot plus one; 0 before the first.
    newest: AtomicU32,
    _pad: u32,
    slots: [Slot; SLOTS],
}
const DATA: usize = 4096;
const SIZE: usize = DATA + SLOTS * PICTURE;
const _: () = assert!(std::mem::size_of::<Header>() <= DATA);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// A security identifier as text, and nothing else: it becomes part of a name and of an access list.
pub fn valid_sid(sid: &str) -> bool {
    sid.len() <= 184
        && sid.strip_prefix("S-1-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .split('-')
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
}

/// The memory's name for one owner. Machine-wide, since the camera service runs outside the owner's session; the tests
/// have no right to that and use their own session's.
pub fn name(owner: &str) -> String {
    let reach = if cfg!(test) { "Local" } else { "Global" };
    format!("{reach}\\BeaconRemoteCamera-{owner}")
}

struct Memory {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
// The view is plain memory, used through atomics and raw copies only.
unsafe impl Send for Memory {}
impl Memory {
    fn map(handle: HANDLE) -> Result<Self> {
        // The size asked for is what every access below stays inside; a smaller section fails here.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, SIZE) };
        if view.Value.is_null() {
            let error = windows::core::Error::from_thread();
            let _ = unsafe { CloseHandle(handle) };
            return Err(error);
        }
        Ok(Self { handle, view })
    }
    fn header(&self) -> &Header {
        // Mapped, page aligned, at least DATA bytes, and only atomics inside.
        unsafe { &*self.view.Value.cast::<Header>() }
    }
    fn picture(&self, slot: usize) -> *mut u8 {
        assert!(slot < SLOTS);
        unsafe { self.view.Value.cast::<u8>().add(DATA + slot * PICTURE) }
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The camera service's side.
pub struct Reader(Memory);
impl Reader {
    /// Creates the memory `name`, open to the service accounts and `owner` alone (or joins one made the same way).
    pub fn create(name: &str, owner: &str) -> Result<Self> {
        if !valid_sid(owner) {
            return Err(ERROR_INVALID_DATA.into());
        }
        // 0x6: read and write the memory, not its access list.
        let rights = wide(&format!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;0x6;;;{owner})"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(rights.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            };
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&attributes),
                PAGE_READWRITE,
                0,
                SIZE as u32,
                PCWSTR(wide(name).as_ptr()),
            );
            LocalFree(Some(HLOCAL(descriptor.0)));
            Ok(Self(Memory::map(handle?)?))
        }
    }

    /// Copies the newest picture into `into`. False when there is none from the last two seconds.
    pub fn read(&self, into: &mut [u8]) -> bool {
        assert_eq!(into.len(), PICTURE);
        let header = self.0.header();
        // A writer goes to another slot each time, so a second try nearly always finds a whole picture.
        for _ in 0..3 {
            let Some(slot) = (header.newest.load(Ordering::Acquire) as usize)
                .checked_sub(1)
                .filter(|slot| *slot < SLOTS)
            else {
                return false;
            };
            let state = &header.slots[slot];
            let before = state.sequence.load(Ordering::Acquire);
            if before % 2 == 1 {
                continue;
            }
            let age = unsafe { GetTickCount64() }.wrapping_sub(state.time.load(Ordering::Relaxed));
            unsafe {
                std::ptr::copy_nonoverlapping(self.0.picture(slot), into.as_mut_ptr(), PICTURE)
            };
            fence(Ordering::Acquire);
            if state.sequence.load(Ordering::Relaxed) == before {
                return age < FRESH_MS;
            }
        }
        false
    }
}

/// The owner's session program's side. The memory is there only while some program uses the camera.
pub struct Writer {
    name: String,
    memory: Option<Memory>,
    looked: Option<std::time::Instant>,
}
impl Writer {
    pub fn new(name: String) -> Self {
        Self {
            name,
            memory: None,
            looked: None,
        }
    }

    /// Puts one picture in the memory, fitted into the camera's own size. False when nothing uses the camera.
    pub fn show(&mut self, width: usize, height: usize, nv12: &[u8]) -> bool {
        if !(2..=WIDTH).contains(&width)
            || !(2..=HEIGHT).contains(&height)
            || width % 2 + height % 2 > 0
            || nv12.len() != width * height * 3 / 2
        {
            return false;
        }
        if self.memory.is_none() {
            // Asked for at most a few times a second, not for every picture.
            if self
                .looked
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250))
            {
                return false;
            }
            self.looked = Some(std::time::Instant::now());
            let handle = unsafe {
                OpenFileMappingW(
                    (FILE_MAP_READ | FILE_MAP_WRITE).0,
                    false,
                    PCWSTR(wide(&self.name).as_ptr()),
                )
            };
            self.memory = handle.and_then(Memory::map).ok();
        }
        let Some(memory) = &self.memory else {
            return false;
        };
        let header = memory.header();
        let slot = header.newest.load(Ordering::Relaxed) as usize % SLOTS;
        let state = &header.slots[slot];
        let sequence = state.sequence.load(Ordering::Relaxed) | 1;
        state.sequence.store(sequence, Ordering::Relaxed);
        fence(Ordering::Release);
        if (width, height) == (WIDTH, HEIGHT) {
            unsafe { std::ptr::copy_nonoverlapping(nv12.as_ptr(), memory.picture(slot), PICTURE) };
        } else {
            let fitted = fit(width, height, nv12);
            unsafe {
                std::ptr::copy_nonoverlapping(fitted.as_ptr(), memory.picture(slot), PICTURE)
            };
        }
        state
            .time
            .store(unsafe { GetTickCount64() }, Ordering::Relaxed);
        state
            .sequence
            .store(sequence.wrapping_add(1), Ordering::Release);
        header.newest.store(slot as u32 + 1, Ordering::Release);
        true
    }
}

/// Black, as the camera shows it without a picture.
pub fn black() -> Vec<u8> {
    let mut picture = vec![16u8; PICTURE];
    picture[WIDTH * HEIGHT..].fill(128);
    picture
}

/// The picture scaled into the camera's size, its shape kept, with black around it.
fn fit(width: usize, height: usize, nv12: &[u8]) -> Vec<u8> {
    let (wide, tall) = if width * HEIGHT >= height * WIDTH {
        (WIDTH, (height * WIDTH / width) & !1)
    } else {
        ((width * HEIGHT / height) & !1, HEIGHT)
    };
    let (left, top) = (((WIDTH - wide) / 2) & !1, ((HEIGHT - tall) / 2) & !1);
    let mut out = black();
    // Brightness is blended between neighbours (8-bit fractions); colour, at half size, takes the nearest.
    let spot = |at: usize, from: usize, to: usize| {
        let place = at * from * 256 / to;
        let first = (place >> 8).min(from - 1);
        (first, (first + 1).min(from - 1), place & 255)
    };
    let columns: Vec<_> = (0..wide).map(|x| spot(x, width, wide)).collect();
    for y in 0..tall {
        let (upper, lower, down) = spot(y, height, tall);
        let (upper, lower) = (
            &nv12[upper * width..][..width],
            &nv12[lower * width..][..width],
        );
        let row = &mut out[(top + y) * WIDTH + left..][..wide];
        for (pixel, &(a, b, right)) in row.iter_mut().zip(&columns) {
            let blend =
                |line: &[u8]| usize::from(line[a]) * (256 - right) + usize::from(line[b]) * right;
            *pixel = ((blend(upper) * (256 - down) + blend(lower) * down) >> 16) as u8;
        }
    }
    let (from, to) = (&nv12[width * height..], WIDTH * HEIGHT);
    for y in 0..tall / 2 {
        let line = &from[(y * height / tall).min(height / 2 - 1) * width..][..width];
        for x in 0..wide / 2 {
            let pair = (x * width / wide).min(width / 2 - 1) * 2;
            let at = to + (top / 2 + y) * WIDTH + left + x * 2;
            out[at..at + 2].copy_from_slice(&line[pair..pair + 2]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_cross_the_memory_whole_and_only_while_it_exists() {
        let name = format!("Local\\BeaconCameraRing-{}", std::process::id());
        let mut writer = Writer::new(name.clone());
        let picture = |value| vec![value; PICTURE];
        assert!(!writer.show(WIDTH, HEIGHT, &picture(1)), "nothing uses it");
        // Everyone: the test's own account opens it as the owner would.
        let reader = Reader::create(&name, "S-1-1-0").unwrap();
        let mut seen = picture(0);
        assert!(!reader.read(&mut seen), "no picture yet");
        let mut writer = Writer::new(name);
        for value in 1..=7 {
            assert!(writer.show(WIDTH, HEIGHT, &picture(value)));
            assert!(reader.read(&mut seen));
            assert!(seen.iter().all(|byte| *byte == value));
        }
        // Rubbish from the other side: a slot that does not exist, and a picture never finished.
        let header = reader.0.header();
        let newest = header.newest.swap(900, Ordering::AcqRel);
        assert!(!reader.read(&mut seen));
        header.newest.store(newest, Ordering::Release);
        assert!(reader.read(&mut seen));
        let slot = &header.slots[newest as usize - 1];
        slot.sequence.fetch_add(1, Ordering::AcqRel);
        assert!(!reader.read(&mut seen));
        slot.sequence.fetch_add(1, Ordering::AcqRel);
        slot.time.fetch_sub(FRESH_MS, Ordering::AcqRel);
        assert!(!reader.read(&mut seen), "too old");
    }

    #[test]
    fn a_smaller_picture_keeps_its_shape_with_black_beside_it() {
        let fitted = fit(640, 480, &[200u8; 640 * 480 * 3 / 2]);
        let row = &fitted[360 * WIDTH..][..WIDTH];
        assert_eq!(
            (row[159], row[160], row[1119], row[1120]),
            (16, 200, 200, 16)
        );
        assert_eq!((fitted[160], fitted[719 * WIDTH + 160]), (200, 200));
        let colour = &fitted[(HEIGHT + 180) * WIDTH..][..WIDTH];
        assert_eq!(
            (colour[158], colour[160], colour[1119], colour[1120]),
            (128, 200, 200, 128)
        );
        // Shapes at the edges of what is allowed do not read or write outside.
        for (width, height) in [(2, 720), (1280, 2), (2, 2), (1278, 718)] {
            assert_eq!(
                fit(width, height, &vec![9; width * height * 3 / 2]).len(),
                PICTURE
            );
        }
    }

    #[test]
    fn only_a_plain_identifier_reaches_the_name_and_the_access_list() {
        assert!(valid_sid("S-1-5-21-1-2-3-1001"));
        for refused in [
            "",
            "S-1-",
            "WD",
            "S-1-5-21)(A;;GA;;;WD",
            "S-1-5--1",
            "S-1-5-21-x",
        ] {
            assert!(!valid_sid(refused), "{refused}");
            assert!(Reader::create("Local\\BeaconCameraRefused", refused).is_err());
        }
    }
}
