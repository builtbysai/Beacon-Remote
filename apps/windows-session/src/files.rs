//! Receiving a file from the person helping, safely (ADR 0031).
//!
//! The viewer proposes a name and a size; this computer decides where the bytes go. Nothing is written
//! outside one folder, nothing is overwritten, a half-received file never has its final name, and the
//! finished file is marked as coming from the internet so Windows warns before it is run.
#[path = "partial_name.rs"]
mod partial_name;
pub(crate) use partial_name::is_partial;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Largest single file, and the most one session may receive.
pub const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_SESSION: u64 = 4 * 1024 * 1024 * 1024;
/// Largest binary chunk the viewer may send.
pub const MAX_CHUNK: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    TooLarge,
    SessionFull,
    Busy,
    Name,
    Disk,
    Full,
}
impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::TooLarge => "too-large",
            Self::SessionFull => "session-full",
            Self::Busy => "busy",
            Self::Name => "name",
            Self::Disk => "disk",
            Self::Full => "full",
        }
    }
}

/// A file name that is safe to create on Windows: one path component, no reserved characters or device
/// names, no trailing dots or spaces, a bounded length with the extension kept.
pub fn safe_name(proposed: &str) -> Option<String> {
    let last = proposed.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !beacon_remote_session::drive_map::is_invisible_format(*c))
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned
        .trim_matches(|c: char| c == ' ' || c == '.')
        .to_string();
    if cleaned.is_empty() {
        return None;
    }
    let (stem, extension) = match cleaned.rfind('.') {
        Some(at) if at > 0 => (&cleaned[..at], &cleaned[at..]),
        _ => (cleaned.as_str(), ""),
    };
    let extension: String = extension.chars().take(16).collect();
    let stem: String = stem.chars().take(120).collect();
    let stem = stem.trim_end_matches([' ', '.']).to_string();
    if stem.is_empty() {
        return None;
    }
    let reserved = beacon_remote_session::drive_map::is_reserved_device(&stem);
    Some(if reserved {
        format!("_{stem}{extension}")
    } else {
        format!("{stem}{extension}")
    })
}

/// The partial file that goes with a final name.
pub(crate) fn part_of(target: &Path) -> PathBuf {
    let digest = Sha256::digest(target.file_name().unwrap_or_default().as_encoded_bytes());
    target.with_file_name(format!("BeaconRemote-part-{}.beaconpart", hex(&digest)))
}

/// `name`, or `name (1)`, `name (2)`… the first that neither exists in `folder` nor is being received there
/// (a part kept for a reconnecting viewer reserves its name).
pub fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let taken = |path: &Path| path.exists() || part_of(path).exists();
    let candidate = folder.join(name);
    if !taken(&candidate) {
        return candidate;
    }
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name, ""),
    };
    (1..10_000)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|path| !taken(path))
        .unwrap_or_else(|| folder.join(format!("{stem} ({}){extension}", std::process::id())))
}

/// One incoming file. Bytes go to a `.beaconpart` file; `finish` checks length and hash, renames it to the
/// final name and marks it. Dropping an unfinished receiver deletes the partial file.
pub struct Incoming {
    part: PathBuf,
    target: PathBuf,
    file: Option<File>,
    expected: u64,
    written: u64,
    hasher: Sha256,
    done: bool,
    // Kept for a reconnecting viewer instead of being deleted (see `park`).
    parked: bool,
    // When it was last changed at the sender, if that is to be kept.
    modified: Option<u64>,
    // What identifies it for a later offer of the same file: where, the safe name, the announced size.
    key: (PathBuf, String, u64),
}

/// An interrupted incoming file that stays on disk, for this session only, so the same viewer can carry on from
/// where it stopped. Only held in this process's memory: a new session never sees it, and it is deleted when the
/// session ends, sharing is paused, or the person at this computer stops sharing.
struct Parked {
    key: (PathBuf, String, u64),
    part: PathBuf,
    target: PathBuf,
    written: u64,
}
static PARKED: std::sync::Mutex<Vec<Parked>> = std::sync::Mutex::new(Vec::new());
const MAX_PARKED: usize = 4;

/// Runs `change` until Windows allows it, for at most `limit`. A virus scanner or the search index often holds a file
/// for a moment right after it is closed; that must not cost someone a complete upload.
fn when_free(limit: Duration, mut change: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION.
    const HELD: [i32; 3] = [5, 32, 33];
    let started = Instant::now();
    loop {
        match change() {
            Err(error)
                if error
                    .raw_os_error()
                    .is_some_and(|code| HELD.contains(&code))
                    && started.elapsed() < limit =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// What this user may still write in `folder`, or None if the system does not say.
#[cfg(windows)]
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    let wide = wide_path(folder);
    let mut free = 0u64;
    unsafe {
        windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(&mut free),
            None,
            None,
        )
    }
    .ok()?;
    Some(free)
}

#[cfg(not(windows))]
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    disk.f_bavail.checked_mul(disk.f_frsize)
}

/// A path the way Windows' own calls take it, NUL-terminated. Over 260 characters they need the long form, which the
/// standard library uses by itself.
#[cfg(windows)]
pub(crate) fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() >= 240 {
        let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let text: Vec<u16> = whole.as_os_str().encode_wide().collect();
        let starts = |with: &str| text.starts_with(&with.encode_utf16().collect::<Vec<_>>());
        wide = if starts(r"\\?\") || starts(r"\\.\") {
            text
        } else if starts(r"\\") {
            r"\\?\UNC"
                .encode_utf16()
                .chain(text[1..].iter().copied())
                .collect()
        } else {
            r"\\?\".encode_utf16().chain(text).collect()
        };
    }
    wide.push(0);
    wide
}

/// Renames without ever replacing a file that is already there (`fs::rename` would).
#[cfg(windows)]
pub(crate) fn move_to_new(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide_path(from), wide_path(to));
    unsafe {
        windows::Win32::Storage::FileSystem::MoveFileExW(
            windows::core::PCWSTR(from.as_ptr()),
            windows::core::PCWSTR(to.as_ptr()),
            windows::Win32::Storage::FileSystem::MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|_| io::Error::last_os_error())
}

#[cfg(not(windows))]
pub(crate) fn move_to_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some disks (FAT, network folders) cannot do it in one step; a second name for the file cannot replace one.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            fs::hard_link(from, to)?;
            fs::remove_file(from)
        }
        done => done.map_err(io::Error::from),
    }
}

/// Deletes every interrupted file kept for resuming.
pub fn discard_parked() {
    if let Ok(mut parked) = PARKED.lock() {
        for entry in parked.drain(..) {
            let _ = fs::remove_file(entry.part);
        }
    }
}

/// Deletes what a copy between two computers left in `folder`, by the copy's number.
pub fn discard_copy(folder: &Path, copy: &str) {
    let _ = fs::remove_file(part_of(&folder.join(copy)));
    crate::copy_folder::discard(folder, copy);
}

/// Deletes the interrupted copy of one file, when the viewer would rather start it again.
pub fn discard_matching(folder: &Path, proposed: &str, size: u64) {
    let Some(name) = safe_name(proposed) else {
        return;
    };
    if let Ok(mut parked) = PARKED.lock() {
        parked.retain(|entry| {
            let same = entry.key == (folder.to_path_buf(), name.clone(), size);
            if same {
                let _ = fs::remove_file(&entry.part);
            }
            !same
        });
    }
}

/// The folder under `root` that a file of a sent folder belongs in. `None` if any part is not a plain folder name, the
/// path is too deep, or something on the way is a link that could lead elsewhere.
pub fn subfolder(root: &Path, parts: &[String]) -> Option<PathBuf> {
    if parts.len() > 32 {
        return None;
    }
    let mut path = root.to_path_buf();
    for part in parts {
        if !beacon_remote_session::drive_map::safe_segment(part) {
            return None;
        }
        path.push(part);
        if fs::symlink_metadata(&path)
            .is_ok_and(|meta| beacon_remote_session::drive_map::is_reparse(&meta) || !meta.is_dir())
        {
            return None;
        }
    }
    Some(path)
}

/// Removes `.beaconpart` files older than a day, left behind if a session ended abnormally.
pub fn sweep_stale(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let metadata = entry.metadata();
        let folder = metadata.as_ref().is_ok_and(|metadata| {
            metadata.is_dir() && !beacon_remote_session::drive_map::is_reparse(metadata)
        });
        let old = metadata
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > std::time::Duration::from_secs(24 * 3600));
        if old && entry.file_name().to_str().is_some_and(is_partial) {
            // A folder that was on its way from another computer.
            let _ = if folder {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            };
        }
    }
}

impl Incoming {
    pub fn begin(folder: &Path, proposed: &str, size: u64) -> Result<Self, Refusal> {
        if size > MAX_FILE {
            return Err(Refusal::TooLarge);
        }
        let name = safe_name(proposed).ok_or(Refusal::Name)?;
        fs::create_dir_all(folder).map_err(|_| Refusal::Disk)?;
        // Said before anything is sent, not after most of it has arrived.
        if free_space(folder).is_some_and(|free| free < size) {
            return Err(Refusal::Full);
        }
        let target = unique_path(folder, &name);
        if is_partial(&name) {
            return Err(Refusal::Name);
        }
        let part = part_of(&target);
        // create_new: never reuse or overwrite anything that is already there.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(|_| Refusal::Disk)?;
        Ok(Self {
            part,
            target,
            file: Some(file),
            expected: size,
            written: 0,
            hasher: Sha256::new(),
            done: false,
            parked: false,
            modified: None,
            key: (folder.to_path_buf(), name, size),
        })
    }

    /// Picks up an interrupted copy of this same file (same folder, name and size) from this session, if there is
    /// one and it is exactly as long as it was when it was set aside. Its hash is rebuilt from what is on disk.
    pub fn resume(folder: &Path, proposed: &str, size: u64) -> Option<Self> {
        let name = safe_name(proposed)?;
        let key = (folder.to_path_buf(), name, size);
        let entry = {
            let mut parked = PARKED.lock().ok()?;
            let at = parked.iter().position(|entry| entry.key == key)?;
            parked.remove(at)
        };
        let reopen = || -> io::Result<Self> {
            let mut read = File::open(&entry.part)?;
            if read.metadata()?.len() != entry.written {
                return Err(io::Error::other("the kept part changed"));
            }
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                let count = io::Read::read(&mut read, &mut buffer)?;
                if count == 0 {
                    break;
                }
                hasher.update(&buffer[..count]);
            }
            let file = OpenOptions::new().append(true).open(&entry.part)?;
            Ok(Self {
                part: entry.part.clone(),
                target: entry.target.clone(),
                file: Some(file),
                expected: size,
                written: entry.written,
                hasher,
                done: false,
                parked: false,
                modified: None,
                key: key.clone(),
            })
        };
        match reopen() {
            Ok(incoming) => Some(incoming),
            Err(_) => {
                let _ = fs::remove_file(&entry.part);
                None
            }
        }
    }

    /// The file of a copy between two computers (ADR 0119). Its part stays when this program ends, under a name made from
    /// the copy's own number, so that the next attempt carries on. `discard` removes it. The part lies in `parts`, the
    /// whole file goes to `folder`, on the same disk.
    pub fn of_copy(
        parts: &Path,
        folder: &Path,
        proposed: &str,
        size: u64,
        copy: &str,
    ) -> Result<Self, Refusal> {
        if size > MAX_FILE {
            return Err(Refusal::TooLarge);
        }
        let name = safe_name(proposed).ok_or(Refusal::Name)?;
        if is_partial(&name) {
            return Err(Refusal::Name);
        }
        let part = part_of(&parts.join(copy));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)
            .map_err(|_| Refusal::Disk)?;
        let (mut written, mut hasher) = (0u64, Sha256::new());
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            let count = io::Read::read(&mut file, &mut buffer).map_err(|_| Refusal::Disk)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            written += count as u64;
        }
        let mut incoming = Self {
            part,
            target: unique_path(folder, &name),
            file: Some(file),
            expected: size,
            written,
            hasher,
            done: false,
            parked: true,
            modified: None,
            key: (folder.to_path_buf(), name, size),
        };
        if written > size {
            incoming.start_over().map_err(|_| Refusal::Disk)?;
        }
        // What is missing must fit.
        if free_space(folder).is_some_and(|free| free < size - incoming.written) {
            incoming.discard();
            return Err(Refusal::Full);
        }
        Ok(incoming)
    }

    /// The file keeps the date it had at the sender, if that date is one a file can have here.
    pub fn dated(&mut self, modified: Option<u64>) {
        self.modified = modified.filter(|millis| *millis <= LATEST_FILE_DATE_MS);
    }

    /// Forgets what is here and begins again, in the same part.
    pub fn start_over(&mut self) -> io::Result<()> {
        use std::io::{Seek, SeekFrom};
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("closed"))?;
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        self.hasher = Sha256::new();
        self.written = 0;
        Ok(())
    }

    /// Removes the part of a copy that will not go on.
    pub fn discard(mut self) {
        self.parked = false;
    }

    /// How much is already here and the SHA-256 of exactly those bytes, for the viewer to check against its own copy.
    pub fn resume_point(&self) -> (u64, String) {
        (self.written, hex(&self.hasher.clone().finalize()))
    }

    /// Sets an interrupted file aside for a reconnecting viewer instead of deleting it. Nothing is kept if nothing
    /// arrived yet.
    pub fn park(mut self) {
        if self.done || self.written == 0 {
            return;
        }
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
            let _ = file.sync_all();
        }
        if let Ok(mut parked) = PARKED.lock() {
            if parked.len() >= MAX_PARKED {
                let oldest = parked.remove(0);
                let _ = fs::remove_file(oldest.part);
            }
            parked.push(Parked {
                key: self.key.clone(),
                part: self.part.clone(),
                target: self.target.clone(),
                written: self.written,
            });
            self.parked = true;
        }
    }

    pub fn final_name(&self) -> String {
        self.target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("file")
            .to_string()
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    /// Appends a chunk. Fails if it would run past the announced size.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty()
            || bytes.len() > MAX_CHUNK
            || self.written + bytes.len() as u64 > self.expected
        {
            return Err(io::Error::other("chunk outside the announced size"));
        }
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("closed"))?
            .write_all(bytes)?;
        self.hasher.update(bytes);
        self.written += bytes.len() as u64;
        Ok(())
    }

    /// Completes the file when it is the announced length and matches the sender's SHA-256.
    pub fn finish(mut self, sha256_hex: &str) -> io::Result<String> {
        if self.written != self.expected {
            return Err(io::Error::other("file is shorter than announced"));
        }
        let digest = hex(&self.hasher.clone().finalize());
        if !digest.eq_ignore_ascii_case(sha256_hex) {
            return Err(io::Error::other("file did not match its checksum"));
        }
        let mut file = self.file.take().ok_or_else(|| io::Error::other("closed"))?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        when_free(Duration::from_secs(3), || {
            // A file that took this name while ours was arriving stays; ours gets the next free one.
            for _ in 0..16 {
                match move_to_new(&self.part, &self.target) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        self.target = unique_path(&self.key.0, &self.key.1);
                    }
                    moved => return moved,
                }
            }
            Err(io::Error::other("no free name"))
        })?;
        self.done = true;
        beacon_remote_session::drive_exec::mark_from_internet(&self.target);
        if let Some(modified) = self.modified {
            // Nice to have: a file with today's date is still the file.
            let _ = OpenOptions::new()
                .write(true)
                .open(&self.target)
                .and_then(|file| {
                    std::time::UNIX_EPOCH
                        .checked_add(Duration::from_millis(modified))
                        .map_or(Ok(()), |at| file.set_modified(at))
                });
        }
        note_received(&self.target);
        Ok(self.final_name())
    }
}

/// The year 3000. A sender's date past it is not kept: Windows cannot hold much later file times, and adding one panics.
const LATEST_FILE_DATE_MS: u64 = 32_503_680_000_000;

impl Drop for Incoming {
    fn drop(&mut self) {
        if !self.done && !self.parked {
            self.file.take();
            let _ = when_free(Duration::from_millis(500), || fs::remove_file(&self.part));
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Files received in the last while (roadmap M2): pasted files go on the clipboard from here, so a viewer can only
/// name files it has just sent, never any other path.
static RECEIVED: std::sync::Mutex<Vec<(PathBuf, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());
/// How long a received file may still be put on the clipboard.
pub const PASTE_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

/// Whole files this program took and gave: it serves one connection.
pub static RECEIVED_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static SENT_COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn note_received(path: &Path) {
    RECEIVED_COUNT.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    if let Ok(mut received) = RECEIVED.lock() {
        received.retain(|(_, at)| at.elapsed() < PASTE_WINDOW);
        received.push((path.to_path_buf(), std::time::Instant::now()));
        let excess = received.len().saturating_sub(64);
        received.drain(..excess);
    }
}

/// The newest `count` files received within `PASTE_WINDOW` that still exist, oldest first; empty if there are fewer.
pub fn recently_received(count: usize) -> Vec<PathBuf> {
    let Ok(received) = RECEIVED.lock() else {
        return Vec::new();
    };
    let fresh: Vec<PathBuf> = received
        .iter()
        .filter(|(path, at)| at.elapsed() < PASTE_WINDOW && path.is_file())
        .map(|(path, _)| path.clone())
        .collect();
    if count == 0 || count > fresh.len() {
        return Vec::new();
    }
    fresh[fresh.len() - count..].to_vec()
}

/// The viewer's shared folder, while it is connected as a drive (ADR 0072): the sharing window says so for as long as
/// it is.
static FOLDER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub fn set_folder(letter: Option<String>) {
    if let Ok(mut folder) = FOLDER.lock() {
        *folder = letter;
    }
}
/// The sharing window's note: the shared folder first, then what is arriving.
pub fn note() -> String {
    compose_note(
        FOLDER.lock().ok().and_then(|folder| folder.clone()),
        status(),
    )
}
fn compose_note(folder: Option<String>, status: String) -> String {
    match (folder, status) {
        (Some(letter), status) if status.is_empty() => {
            format!("Your viewer's folder is connected as {letter}")
        }
        (Some(letter), status) => format!("Viewer's folder on {letter}. {status}"),
        (None, status) => status,
    }
}

/// A short line for the sharing window: what is arriving or just arrived. Written by the transfer task,
/// read by the window's timer.
static STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
pub fn set_status(text: &str) {
    if let Ok(mut status) = STATUS.lock() {
        *status = text.to_string();
    }
}
pub fn status() -> String {
    STATUS
        .lock()
        .map(|status| status.clone())
        .unwrap_or_default()
}

/// A file the person at this computer chose to send to the helper (picked in the sharing window).
static OUTBOX: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
pub fn request_send(path: PathBuf) {
    if let Ok(mut outbox) = OUTBOX.lock() {
        *outbox = Some(path);
    }
}
pub fn take_send() -> Option<PathBuf> {
    OUTBOX.lock().ok().and_then(|mut outbox| outbox.take())
}

/// One outgoing file: read in small chunks, hashed as it goes.
pub struct Outgoing {
    file: File,
    pub name: String,
    pub size: u64,
    sent: u64,
    hasher: Sha256,
}

impl Outgoing {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_FILE {
            return Err(io::Error::other("not a sendable file"));
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(safe_name)
            .ok_or_else(|| io::Error::other("unusable file name"))?;
        Ok(Self {
            file,
            name,
            size: metadata.len(),
            sent: 0,
            hasher: Sha256::new(),
        })
    }
    pub fn sent(&self) -> u64 {
        self.sent
    }
    /// Recheck the retained prefix before sending a suffix. The caller can revoke
    /// authority between bounded reads; a changed source never yields a suffix.
    pub fn restart_at(
        &mut self,
        offset: u64,
        expected: Option<&str>,
        live: impl Fn() -> bool,
    ) -> io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        if offset > self.size || self.file.metadata()?.len() != self.size {
            return Err(io::Error::other("source changed or invalid offset"));
        }
        self.file.seek(SeekFrom::Start(0))?;
        self.hasher = Sha256::new();
        self.sent = 0;
        let mut buffer = [0u8; 16 * 1024];
        while self.sent < offset {
            if !live() {
                return Err(io::Error::other("authority ended"));
            }
            let count = ((offset - self.sent) as usize).min(buffer.len());
            self.file.read_exact(&mut buffer[..count])?;
            self.hasher.update(&buffer[..count]);
            self.sent += count as u64;
        }
        if !live()
            || expected.is_some_and(|expected| expected != hex(&self.hasher.clone().finalize()))
        {
            return Err(io::Error::other("prefix mismatch or authority ended"));
        }
        Ok(())
    }
    /// The next chunk, or None at the end of the file.
    pub fn next_chunk(&mut self) -> io::Result<Option<Vec<u8>>> {
        use std::io::Read;
        let mut buffer = vec![0u8; 16 * 1024];
        let read = self.file.read(&mut buffer)?;
        if read == 0 {
            return Ok(None);
        }
        buffer.truncate(read);
        self.hasher.update(&buffer);
        self.sent += read as u64;
        Ok(Some(buffer))
    }
    /// The SHA-256 of everything read so far, once the file is finished.
    pub fn digest(&self) -> io::Result<String> {
        if self.sent != self.size {
            return Err(io::Error::other("file changed while sending"));
        }
        Ok(hex(&self.hasher.clone().finalize()))
    }
}

/// Whether the helper's viewer says it is recording this session right now (they announce it; the sharing window shows it).
static RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_recording(on: bool) {
    RECORDING.store(on, std::sync::atomic::Ordering::Release);
}
pub fn recording() -> bool {
    RECORDING.load(std::sync::atomic::Ordering::Acquire)
}

/// Where received files go: `Downloads\Beacon Remote` in the signed-in user's profile.
pub fn received_folder() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|profile| {
        PathBuf::from(profile)
            .join("Downloads")
            .join("Beacon Remote")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_note_names_the_shared_folder_while_it_is_connected() {
        let y = || Some("Y:".to_owned());
        assert_eq!(
            compose_note(y(), String::new()),
            "Your viewer's folder is connected as Y:"
        );
        assert_eq!(
            compose_note(y(), "Received a.txt".into()),
            "Viewer's folder on Y:. Received a.txt"
        );
        assert_eq!(
            compose_note(None, "Received a.txt".into()),
            "Received a.txt"
        );
    }

    use super::*;

    fn temp() -> PathBuf {
        // Counted, not timed: two tests can start within one tick of the clock.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "beacon-files-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_for_a_moment_is_still_completed() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = temp();
        let mut incoming = Incoming::begin(&folder, "held.bin", 4).unwrap();
        incoming.write(b"data").unwrap();
        // As a virus scanner does: read it, and let nobody rename or delete it meanwhile.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&incoming.part)
            .unwrap();
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        let sha = hex(&Sha256::digest(b"data"));
        assert_eq!(incoming.finish(&sha).unwrap(), "held.bin");
        assert_eq!(fs::read(folder.join("held.bin")).unwrap(), b"data");
        scanner.join().unwrap();
        // One that is never let go still ends, and says why.
        let start = Instant::now();
        let refused = when_free(Duration::from_millis(100), || {
            Err(io::Error::from_raw_os_error(32))
        });
        assert_eq!(refused.unwrap_err().raw_os_error(), Some(32));
        assert!(start.elapsed() < Duration::from_secs(2));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_are_one_safe_path_component() {
        assert_eq!(safe_name("report.pdf").as_deref(), Some("report.pdf"));
        assert_eq!(
            safe_name("..\\..\\Windows\\evil.exe").as_deref(),
            Some("evil.exe")
        );
        assert_eq!(safe_name("C:/Users/x/a.txt").as_deref(), Some("a.txt"));
        assert_eq!(safe_name("a<b>c:d.txt").as_deref(), Some("a_b_c_d.txt"));
        assert_eq!(safe_name("trailing. . ").as_deref(), Some("trailing"));
        assert_eq!(safe_name("CON.txt").as_deref(), Some("_CON.txt"));
        assert_eq!(safe_name("com1").as_deref(), Some("_com1"));
        assert_eq!(safe_name("com0.txt").as_deref(), Some("com0.txt"));
        assert_eq!(safe_name("CON .txt").as_deref(), Some("_CON.txt"));
        assert_eq!(
            safe_name("COM\u{B2}.log").as_deref(),
            Some("_COM\u{B2}.log")
        );
        assert_eq!(safe_name("CONIN$").as_deref(), Some("_CONIN$"));
        // A right-to-left override cannot make an .exe read as a .pdf.
        assert_eq!(
            safe_name("invoice\u{202E}fdp.exe").as_deref(),
            Some("invoicefdp.exe")
        );
        assert_eq!(safe_name("bad\u{0}\u{7}name").as_deref(), Some("badname"));
        assert_eq!(safe_name(""), None);
        assert_eq!(safe_name("..."), None);
        assert_eq!(safe_name("a/").as_deref(), None);
        let long = format!("{}.tar.gz", "x".repeat(400));
        assert!(safe_name(&long).unwrap().chars().count() <= 120 + 16);
    }

    #[test]
    fn collisions_get_a_number_and_nothing_is_overwritten() {
        let folder = temp();
        fs::write(folder.join("a.txt"), "old").unwrap();
        fs::write(folder.join("a (1).txt"), "old").unwrap();
        assert_eq!(unique_path(&folder, "a.txt"), folder.join("a (2).txt"));
        assert_eq!(unique_path(&folder, "b.txt"), folder.join("b.txt"));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_good_file_arrives_whole_marked_and_under_its_final_name() {
        let folder = temp();
        let data = vec![7u8; 100_000];
        let digest = hex(&Sha256::digest(&data));
        let mut incoming = Incoming::begin(&folder, "tool.exe", data.len() as u64).unwrap();
        for chunk in data.chunks(MAX_CHUNK) {
            incoming.write(chunk).unwrap();
        }
        assert!(
            !folder.join("tool.exe").exists(),
            "no final name before the end"
        );
        assert_eq!(incoming.finish(&digest).unwrap(), "tool.exe");
        assert_eq!(fs::read(folder.join("tool.exe")).unwrap(), data);
        #[cfg(windows)]
        {
            let zone = fs::read_to_string(folder.join("tool.exe:Zone.Identifier")).unwrap();
            assert!(zone.contains("ZoneId=3"));
        }
        #[cfg(not(windows))]
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert!(fs::read_dir(&folder).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".beaconpart")));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_date_no_file_can_have_is_dropped_and_a_real_one_is_kept() {
        let folder = temp();
        let nothing = hex(&Sha256::digest([]));
        let mut wild = Incoming::begin(&folder, "wild.txt", 0).unwrap();
        wild.dated(Some(u64::MAX));
        assert_eq!(wild.modified, None);
        assert_eq!(wild.finish(&nothing).unwrap(), "wild.txt");
        let mut dated = Incoming::begin(&folder, "dated.txt", 0).unwrap();
        dated.dated(Some(1_500_000_000_000));
        assert_eq!(dated.finish(&nothing).unwrap(), "dated.txt");
        let modified = fs::metadata(folder.join("dated.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(
            modified,
            std::time::UNIX_EPOCH + Duration::from_millis(1_500_000_000_000)
        );
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn an_empty_file_arrives_and_can_be_sent() {
        let folder = temp();
        let nothing = hex(&Sha256::digest([]));
        let incoming = Incoming::begin(&folder, "empty.txt", 0).unwrap();
        assert_eq!(incoming.finish(&nothing).unwrap(), "empty.txt");
        assert_eq!(fs::read(folder.join("empty.txt")).unwrap(), b"");
        // A second one keeps the first.
        let again = Incoming::begin(&folder, "empty.txt", 0).unwrap();
        assert_eq!(again.finish(&nothing).unwrap(), "empty (1).txt");

        let mut outgoing = Outgoing::open(&folder.join("empty.txt")).unwrap();
        assert_eq!(outgoing.next_chunk().unwrap(), None);
        assert_eq!(outgoing.digest().unwrap(), nothing);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_free_space_of_a_folder_is_known_and_a_missing_one_refuses_nothing() {
        let folder = temp();
        assert!(free_space(&folder).unwrap() > 0);
        assert_eq!(free_space(&folder.join("missing")), None);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn short_long_corrupt_and_abandoned_files_leave_nothing_behind() {
        let folder = temp();
        let mut short = Incoming::begin(&folder, "s.bin", 10).unwrap();
        short.write(&[1; 4]).unwrap();
        assert!(short.finish(&hex(&Sha256::digest([1u8; 4]))).is_err());

        let mut long = Incoming::begin(&folder, "l.bin", 4).unwrap();
        assert!(long.write(&[1; 5]).is_err(), "past the announced size");
        assert!(long.write(&[]).is_err());
        drop(long);

        let mut corrupt = Incoming::begin(&folder, "c.bin", 3).unwrap();
        corrupt.write(&[1, 2, 3]).unwrap();
        assert!(corrupt.finish(&"0".repeat(64)).is_err());

        let abandoned = Incoming::begin(&folder, "x.bin", 3).unwrap();
        drop(abandoned);

        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn sizes_and_names_are_refused_up_front() {
        let folder = temp();
        assert_eq!(
            Incoming::begin(&folder, "a", MAX_FILE + 1).err(),
            Some(Refusal::TooLarge)
        );
        assert_eq!(
            Incoming::begin(&folder, "...", 5).err(),
            Some(Refusal::Name)
        );
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn an_outgoing_file_streams_whole_and_hashes_to_what_the_other_side_will_check() {
        let folder = temp();
        let data: Vec<u8> = (0..50_000u32).map(|n| (n % 251) as u8).collect();
        let path = folder.join("report.bin");
        fs::write(&path, &data).unwrap();
        let mut outgoing = Outgoing::open(&path).unwrap();
        assert_eq!(outgoing.name, "report.bin");
        assert_eq!(outgoing.size, 50_000);
        assert!(outgoing.digest().is_err(), "not finished yet");
        let mut received = Vec::new();
        while let Some(chunk) = outgoing.next_chunk().unwrap() {
            assert!(chunk.len() <= 16 * 1024);
            received.extend_from_slice(&chunk);
        }
        assert_eq!(received, data);
        assert_eq!(outgoing.digest().unwrap(), hex(&Sha256::digest(&data)));
        // Folders are refused.
        assert!(Outgoing::open(&folder).is_err());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_that_took_the_name_meanwhile_is_not_replaced() {
        let folder = std::env::temp_dir().join(format!("beacon-taken-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mut incoming = Incoming::begin(&folder, "a.txt", 4).unwrap();
        incoming.write(b"ours").unwrap();
        fs::write(folder.join("a.txt"), "theirs").unwrap();
        fs::write(folder.join("a (1).txt"), "theirs too").unwrap();
        let name = incoming.finish(&hex(&Sha256::digest(b"ours"))).unwrap();
        assert_eq!(name, "a (2).txt");
        assert_eq!(fs::read(folder.join("a.txt")).unwrap(), b"theirs");
        assert_eq!(fs::read(folder.join("a (1).txt")).unwrap(), b"theirs too");
        assert_eq!(fs::read(folder.join(name)).unwrap(), b"ours");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
        fs::remove_dir_all(folder).unwrap();
    }
}
