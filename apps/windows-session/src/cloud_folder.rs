//! The viewer's folder as a drive on this computer (ADR 0072, roadmap M4), through Windows Cloud Files: a sync root
//! under the owner's own profile whose placeholders Windows fills on demand by calling back here, and a drive letter
//! for this logon session only. Read-only unless the viewer allowed changes: then `folder_sync` sends what is saved
//! here, and deletes and renames (same folder) are asked of the viewer before Windows makes them. No driver, nothing as SYSTEM; the sync root, its
//! placeholders and the drive letter are removed when the share ends.
//!
//! Windows calls back on its own threads. Each callback asks the viewer through `Bridge` (the lane task answers) and
//! waits a bounded time; a missing answer fails that one open or listing, never hangs Explorer for long.
use beacon_remote_session::folder_wire::{valid_path, Entry, MAX_READ};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Duration;
use windows::{
    core::{GUID, HRESULT, PCWSTR},
    Win32::{
        Foundation::NTSTATUS,
        Storage::{
            CloudFilters::*,
            FileSystem::{
                FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
                FILE_BASIC_INFO,
            },
        },
    },
};

/// How long a callback waits for the viewer before failing that one request.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
/// Cloud Files moves data in whole 4 KiB pages (except at the end of a file).
const PAGE: u64 = 4096;
const PROVIDER: GUID = GUID::from_u128(0x6f2b0a1e_5d0c_4c8e_9a43_b1e7c0f5d201);
const STATUS_UNSUCCESSFUL: NTSTATUS = NTSTATUS(0xC000_0001_u32 as i32);
const STATUS_ACCESS_DENIED: NTSTATUS = NTSTATUS(0xC000_0022_u32 as i32);

/// A request a callback hands to the lane task, with where to put the answer.
pub enum Job {
    List {
        path: Vec<String>,
        reply: SyncSender<Option<Vec<Entry>>>,
    },
    Read {
        path: Vec<String>,
        offset: u64,
        /// Bytes wanted (already clipped to the file's end).
        length: u64,
        reply: SyncSender<Option<Vec<u8>>>,
    },
    /// A change on the viewer (read-write shares only), answered true once the viewer made it.
    Change {
        change: Change,
        reply: SyncSender<bool>,
        /// How long the lane task may wait for the viewer.
        wait: Duration,
    },
}

/// What to change in the viewer's folder.
pub enum Change {
    Write {
        path: Vec<String>,
        bytes: Vec<u8>,
    },
    Delete {
        path: Vec<String>,
    },
    /// A new name in the same folder.
    Rename {
        path: Vec<String>,
        to: String,
    },
    Mkdir {
        path: Vec<String>,
    },
}

/// What the callbacks share: the way to the lane task, and the sync root's path as Windows reports it in callbacks
/// (volume-relative, without the drive), to turn a callback's path into a path inside the viewer's folder.
struct Bridge {
    jobs: tokio::sync::mpsc::Sender<Job>,
    root_normalized: Vec<u16>,
    /// The viewer allowed changes.
    write: bool,
}

/// The connected share; dropping it ends it (disconnect, drive letter, unregister, placeholders).
pub struct CloudFolder {
    root: PathBuf,
    connection: CF_CONNECTION_KEY,
    letter: Option<[u16; 3]>,
    bridge: *mut Bridge,
    /// Read-write: the thread sending what is saved here, and its stop.
    sync: Option<(
        std::thread::JoinHandle<()>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    )>,
}
unsafe impl Send for CloudFolder {}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Milliseconds since 1970 as a Windows file time (100 ns since 1601).
fn file_time(milliseconds: u64) -> i64 {
    (milliseconds.min(i64::MAX as u64 / 10_000) as i64)
        .saturating_mul(10_000)
        .saturating_add(116_444_736_000_000_000)
}

/// The path inside the viewer's folder for a callback's normalized path, or None if it is outside the root or not a
/// path the viewer could have.
fn inside(root_normalized: &[u16], normalized: &[u16]) -> Option<Vec<String>> {
    let rest = normalized.strip_prefix(root_normalized)?;
    let text = String::from_utf16(rest).ok()?;
    let path: Vec<String> = text
        .split('\\')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    (valid_path(&path) && (rest.is_empty() || rest.first() == Some(&(b'\\' as u16))))
        .then_some(path)
}

/// A rename that keeps its folder: same parent, a different name.
fn same_folder(from: &[String], to: &[String]) -> bool {
    !from.is_empty()
        && from.len() == to.len()
        && from[..from.len() - 1] == to[..to.len() - 1]
        && from != to
}

/// The byte ranges to ask the viewer for, covering `offset..offset+length` (clipped to `size`) in reads of at most
/// `MAX_READ`, each a whole number of pages except the one that reaches the end of the file.
pub fn ranges(offset: u64, length: u64, size: u64) -> Vec<(u64, u64)> {
    if offset >= size {
        return Vec::new();
    }
    let start = offset / PAGE * PAGE;
    let end = offset.saturating_add(length).min(size);
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        let take = MAX_READ.min(size - at);
        let take = if at + take < size {
            take / PAGE * PAGE
        } else {
            take
        };
        if take == 0 {
            break;
        }
        out.push((at, take));
        at += take;
    }
    out
}

impl CloudFolder {
    /// Registers and connects the sync root at `root` (made empty first) and maps it to the first free drive letter
    /// from Z down. Callbacks reach the viewer through `jobs`.
    pub fn start(
        root: &Path,
        jobs: tokio::sync::mpsc::Sender<Job>,
        write: bool,
    ) -> windows::core::Result<Self> {
        let _ = Self::remove_root(root);
        std::fs::create_dir_all(root)
            .map_err(|_| windows::core::Error::from(HRESULT(0x8007_0005_u32 as i32)))?;
        let root_wide = wide(&root.to_string_lossy());
        let identity = b"beacon-remote-viewer-folder";
        let name = wide("Beacon Remote");
        let version = wide("1");
        let registration = CF_SYNC_REGISTRATION {
            StructSize: std::mem::size_of::<CF_SYNC_REGISTRATION>() as u32,
            ProviderName: PCWSTR(name.as_ptr()),
            ProviderVersion: PCWSTR(version.as_ptr()),
            SyncRootIdentity: identity.as_ptr().cast(),
            SyncRootIdentityLength: identity.len() as u32,
            FileIdentity: b"/".as_ptr().cast(),
            FileIdentityLength: 1,
            ProviderId: PROVIDER,
        };
        let policies = CF_SYNC_POLICIES {
            StructSize: std::mem::size_of::<CF_SYNC_POLICIES>() as u32,
            Hydration: CF_HYDRATION_POLICY {
                Primary: CF_HYDRATION_POLICY_PARTIAL,
                Modifier: CF_HYDRATION_POLICY_MODIFIER(0),
            },
            Population: CF_POPULATION_POLICY {
                Primary: CF_POPULATION_POLICY_FULL,
                Modifier: CF_POPULATION_POLICY_MODIFIER(0),
            },
            InSync: CF_INSYNC_POLICY_NONE,
            HardLink: CF_HARDLINK_POLICY(0),
            PlaceholderManagement: CF_PLACEHOLDER_MANAGEMENT_POLICY(0),
        };
        unsafe {
            CfRegisterSyncRoot(
                PCWSTR(root_wide.as_ptr()),
                &registration,
                &policies,
                CF_REGISTER_FLAG_NONE,
            )?;
        }
        // The root as Windows names it in callbacks: without the drive (for example \Users\...\Viewer folder).
        let text = root.to_string_lossy();
        let normalized = text.get(2..).unwrap_or("").to_owned();
        let walker_jobs = jobs.clone();
        let bridge = Box::into_raw(Box::new(Bridge {
            jobs,
            write,
            root_normalized: normalized.encode_utf16().collect(),
        }));
        let callbacks = [
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_FETCH_PLACEHOLDERS,
                Callback: Some(fetch_placeholders),
            },
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_FETCH_DATA,
                Callback: Some(fetch_data),
            },
            // Read-only: deleting or renaming anything of the viewer's is refused (a read-only attribute alone only
            // makes Explorer ask first).
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_NOTIFY_DELETE,
                Callback: Some(refuse_delete),
            },
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_NOTIFY_RENAME,
                Callback: Some(refuse_rename),
            },
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_NONE,
                Callback: None,
            },
        ];
        let connection = match unsafe {
            CfConnectSyncRoot(
                PCWSTR(root_wide.as_ptr()),
                callbacks.as_ptr(),
                Some(bridge as *const _),
                // Without this, callbacks carry no path (NormalizedPath is empty): every read fails and every folder
                // would list as the root.
                CF_CONNECT_FLAG_REQUIRE_FULL_FILE_PATH,
            )
        } {
            Ok(connection) => connection,
            Err(error) => {
                drop(unsafe { Box::from_raw(bridge) });
                let _ = unsafe { CfUnregisterSyncRoot(PCWSTR(root_wide.as_ptr())) };
                return Err(error);
            }
        };
        let letter = map_letter(&root_wide);
        let sync = write.then(|| {
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            (
                crate::folder_sync::start(root.to_path_buf(), walker_jobs, stop.clone()),
                stop,
            )
        });
        Ok(Self {
            root: root.to_path_buf(),
            connection,
            letter,
            bridge,
            sync,
        })
    }

    /// The drive letter shown to the owner, if one was free (for example "B:").
    pub fn letter(&self) -> Option<String> {
        self.letter
            .map(|letter| String::from_utf16_lossy(&letter[..2]))
    }

    fn remove_root(root: &Path) -> std::io::Result<()> {
        let root_wide = wide(&root.to_string_lossy());
        let _ = unsafe { CfUnregisterSyncRoot(PCWSTR(root_wide.as_ptr())) };
        // Only our own folder of placeholders: never a link (it would lead elsewhere).
        let meta = std::fs::symlink_metadata(root)?;
        if meta.file_type().is_symlink() {
            return Ok(());
        }
        std::fs::remove_dir_all(root)
    }
}

impl Drop for CloudFolder {
    fn drop(&mut self) {
        // The lane task has already failed every waiting request, so the walker stops within moments.
        if let Some((walker, stop)) = self.sync.take() {
            stop.store(true, std::sync::atomic::Ordering::Release);
            let _ = walker.join();
        }
        unsafe {
            let _ = CfDisconnectSyncRoot(self.connection);
            drop(Box::from_raw(self.bridge));
        }
        if let Some(letter) = self.letter {
            let target = wide(&self.root.to_string_lossy());
            unsafe {
                windows_sys::Win32::Storage::FileSystem::DefineDosDeviceW(
                    windows_sys::Win32::Storage::FileSystem::DDD_REMOVE_DEFINITION
                        | windows_sys::Win32::Storage::FileSystem::DDD_EXACT_MATCH_ON_REMOVE,
                    letter.as_ptr(),
                    target.as_ptr(),
                )
            };
        }
        let _ = Self::remove_root(&self.root);
    }
}

/// Maps the first free drive letter from Z down to the sync root, for this logon session only.
fn map_letter(root_wide: &[u16]) -> Option<[u16; 3]> {
    let used = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    for letter in (b'D'..=b'Z').rev() {
        if used & (1 << (letter - b'A')) != 0 {
            continue;
        }
        let device = [u16::from(letter), u16::from(b':'), 0];
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::DefineDosDeviceW(
                0,
                device.as_ptr(),
                root_wide.as_ptr(),
            )
        } != 0
        {
            return Some(device);
        }
    }
    None
}

unsafe fn bridge<'a>(info: *const CF_CALLBACK_INFO) -> Option<&'a Bridge> {
    let context = unsafe { (*info).CallbackContext } as *const Bridge;
    (!context.is_null()).then(|| unsafe { &*context })
}

fn normalized(info: &CF_CALLBACK_INFO) -> Vec<u16> {
    if info.NormalizedPath.is_null() {
        return Vec::new();
    }
    unsafe { info.NormalizedPath.as_wide() }.to_vec()
}

fn operation(info: &CF_CALLBACK_INFO, kind: CF_OPERATION_TYPE) -> CF_OPERATION_INFO {
    CF_OPERATION_INFO {
        StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
        Type: kind,
        ConnectionKey: info.ConnectionKey,
        TransferKey: info.TransferKey,
        RequestKey: info.RequestKey,
        ..Default::default()
    }
}

/// Windows wants a folder's contents: ask the viewer and create read-only placeholders for what it lists.
unsafe extern "system" fn fetch_placeholders(
    info: *const CF_CALLBACK_INFO,
    _: *const CF_CALLBACK_PARAMETERS,
) {
    let info = unsafe { &*info };
    let writable = unsafe { bridge(info) }.is_some_and(|bridge| bridge.write);
    let entries = unsafe { bridge(info) }.and_then(|bridge| {
        let path = inside(&bridge.root_normalized, &normalized(info))?;
        let (reply, answer) = sync_channel(1);
        bridge.jobs.blocking_send(Job::List { path, reply }).ok()?;
        answer.recv_timeout(ANSWER_WAIT).ok().flatten()
    });
    let names: Vec<Vec<u16>> = entries
        .iter()
        .flatten()
        .map(|entry| wide(&entry.name))
        .collect();
    let identities: Vec<Vec<u8>> = entries
        .iter()
        .flatten()
        .map(|entry| entry.name.as_bytes().to_vec())
        .collect();
    let mut placeholders: Vec<CF_PLACEHOLDER_CREATE_INFO> = entries
        .iter()
        .flatten()
        .zip(names.iter().zip(&identities))
        .map(|(entry, (name, identity))| {
            let time = file_time(entry.modified);
            CF_PLACEHOLDER_CREATE_INFO {
                RelativeFileName: PCWSTR(name.as_ptr()),
                FsMetadata: CF_FS_METADATA {
                    BasicInfo: FILE_BASIC_INFO {
                        CreationTime: time,
                        LastAccessTime: time,
                        LastWriteTime: time,
                        ChangeTime: time,
                        FileAttributes: if entry.dir {
                            FILE_ATTRIBUTE_DIRECTORY.0
                        } else {
                            FILE_ATTRIBUTE_NORMAL.0
                                | if writable {
                                    0
                                } else {
                                    FILE_ATTRIBUTE_READONLY.0
                                }
                        },
                    },
                    FileSize: if entry.dir { 0 } else { entry.size as i64 },
                },
                FileIdentity: identity.as_ptr().cast(),
                FileIdentityLength: identity.len() as u32,
                Flags: CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC
                    | if entry.dir {
                        CF_PLACEHOLDER_CREATE_FLAGS(0)
                    } else {
                        CF_PLACEHOLDER_CREATE_FLAG_DISABLE_ON_DEMAND_POPULATION
                    },
                ..Default::default()
            }
        })
        .collect();
    let operation = operation(info, CF_OPERATION_TYPE_TRANSFER_PLACEHOLDERS);
    let mut parameters = CF_OPERATION_PARAMETERS {
        ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            TransferPlaceholders: CF_OPERATION_PARAMETERS_0_4 {
                // This share does not follow changes on the viewer while it lasts: list each folder once.
                Flags: CF_OPERATION_TRANSFER_PLACEHOLDERS_FLAG_DISABLE_ON_DEMAND_POPULATION,
                CompletionStatus: if entries.is_some() {
                    NTSTATUS(0)
                } else {
                    STATUS_UNSUCCESSFUL
                },
                PlaceholderTotalCount: placeholders.len() as i64,
                PlaceholderArray: placeholders.as_mut_ptr(),
                PlaceholderCount: placeholders.len() as u32,
                EntriesProcessed: 0,
            },
        },
    };
    let _ = unsafe { CfExecute(&operation, &mut parameters) };
}

/// Asks the viewer to make a change, waiting a bounded time (false if it did not).
fn ask(bridge: &Bridge, change: Change) -> bool {
    let (reply, answer) = sync_channel(1);
    bridge
        .jobs
        .blocking_send(Job::Change {
            change,
            reply,
            wait: ANSWER_WAIT,
        })
        .is_ok()
        && answer.recv_timeout(ANSWER_WAIT).ok().unwrap_or(false)
}

/// Someone at the computer is deleting a file or folder of the viewer's: read-only shares refuse it; read-write ones
/// delete it on the viewer first (a folder only once it is empty there).
unsafe extern "system" fn refuse_delete(
    info: *const CF_CALLBACK_INFO,
    _: *const CF_CALLBACK_PARAMETERS,
) {
    let info = unsafe { &*info };
    let allowed = unsafe { bridge(info) }.is_some_and(|bridge| {
        bridge.write
            && inside(&bridge.root_normalized, &normalized(info))
                .filter(|path| !path.is_empty())
                .is_some_and(|path| ask(bridge, Change::Delete { path }))
    });
    let operation = operation(info, CF_OPERATION_TYPE_ACK_DELETE);
    let mut parameters = CF_OPERATION_PARAMETERS {
        ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            AckDelete: CF_OPERATION_PARAMETERS_0_7 {
                Flags: CF_OPERATION_ACK_DELETE_FLAG_NONE,
                CompletionStatus: if allowed {
                    NTSTATUS(0)
                } else {
                    STATUS_ACCESS_DENIED
                },
            },
        },
    };
    let _ = unsafe { CfExecute(&operation, &mut parameters) };
}

/// Someone at the computer is renaming or moving a file or folder of the viewer's: read-only shares refuse it;
/// read-write ones rename it on the viewer first if it keeps its folder (moves, also to the Recycle Bin, are refused:
/// Explorer then offers to delete instead).
unsafe extern "system" fn refuse_rename(
    info: *const CF_CALLBACK_INFO,
    parameters: *const CF_CALLBACK_PARAMETERS,
) {
    let info = unsafe { &*info };
    let target = unsafe { (*parameters).Anonymous.Rename.TargetPath };
    let allowed = unsafe { bridge(info) }.is_some_and(|bridge| {
        let from = inside(&bridge.root_normalized, &normalized(info));
        let to = (!target.is_null())
            .then(|| inside(&bridge.root_normalized, unsafe { target.as_wide() }))
            .flatten();
        match (bridge.write, from, to) {
            (true, Some(from), Some(mut to)) if same_folder(&from, &to) => {
                let name = to.pop().unwrap_or_default();
                ask(
                    bridge,
                    Change::Rename {
                        path: from,
                        to: name,
                    },
                )
            }
            _ => false,
        }
    });
    let operation = operation(info, CF_OPERATION_TYPE_ACK_RENAME);
    let mut parameters = CF_OPERATION_PARAMETERS {
        ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            AckRename: CF_OPERATION_PARAMETERS_0_6 {
                Flags: CF_OPERATION_ACK_RENAME_FLAG_NONE,
                CompletionStatus: if allowed {
                    NTSTATUS(0)
                } else {
                    STATUS_ACCESS_DENIED
                },
            },
        },
    };
    let _ = unsafe { CfExecute(&operation, &mut parameters) };
}

/// Windows wants part of a file: read it from the viewer, in pages, and hand it over.
unsafe extern "system" fn fetch_data(
    info: *const CF_CALLBACK_INFO,
    parameters: *const CF_CALLBACK_PARAMETERS,
) {
    let info = unsafe { &*info };
    let fetch = unsafe { (*parameters).Anonymous.FetchData };
    let size = info.FileSize.max(0) as u64;
    let operation = operation(info, CF_OPERATION_TYPE_TRANSFER_DATA);
    let transfer = |offset: u64, bytes: Option<&[u8]>, length: u64| {
        let mut parameters = CF_OPERATION_PARAMETERS {
            ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
            Anonymous: CF_OPERATION_PARAMETERS_0 {
                TransferData: CF_OPERATION_PARAMETERS_0_0 {
                    Flags: CF_OPERATION_TRANSFER_DATA_FLAGS(0),
                    CompletionStatus: if bytes.is_some() {
                        NTSTATUS(0)
                    } else {
                        STATUS_UNSUCCESSFUL
                    },
                    Buffer: bytes.map_or(std::ptr::null(), |bytes| bytes.as_ptr().cast()),
                    Offset: offset as i64,
                    Length: length as i64,
                },
            },
        };
        unsafe { CfExecute(&operation, &mut parameters) }.is_ok()
    };
    let path = unsafe { bridge(info) }.and_then(|bridge| {
        let identity = unsafe {
            std::slice::from_raw_parts(
                info.FileIdentity.cast::<u8>(),
                info.FileIdentityLength as usize,
            )
        };
        // The placeholder's identity is its name; its folder comes from where Windows found it.
        let mut path = inside(&bridge.root_normalized, &normalized(info))?;
        if !bridge.write && path.last().map(String::as_bytes) != Some(identity) {
            return None;
        }
        Some((bridge, std::mem::take(&mut path)))
    });
    let required = (
        fetch.RequiredFileOffset.max(0) as u64,
        fetch.RequiredLength.max(0) as u64,
    );
    let Some((bridge, path)) = path else {
        transfer(required.0, None, required.1);
        return;
    };
    for (offset, length) in ranges(required.0, required.1, size) {
        let (reply, answer) = sync_channel(1);
        let bytes = bridge
            .jobs
            .blocking_send(Job::Read {
                path: path.clone(),
                offset,
                length,
                reply,
            })
            .ok()
            .and_then(|()| answer.recv_timeout(ANSWER_WAIT).ok().flatten())
            .filter(|bytes| bytes.len() as u64 == length);
        let ok = match bytes.as_deref() {
            Some(bytes) => transfer(offset, Some(bytes), length),
            None => {
                transfer(offset, None, length);
                false
            }
        };
        if !ok {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cover_the_wanted_range_in_whole_pages_up_to_the_limit() {
        // A small file: one read of the whole file (the end of the file need not be a whole page).
        assert_eq!(ranges(0, 100, 5000), vec![(0, 5000)]);
        // An offset inside a page starts at the page.
        assert_eq!(ranges(4100, 10, 10_000), vec![(4096, 5904)]);
        // A large range: 1 MiB reads, the last up to the end of the file.
        let size = 3 * MAX_READ + 123;
        let parts = ranges(0, size, size);
        assert_eq!(parts.len(), 4);
        assert!(parts[..3].iter().all(|&(_, length)| length == MAX_READ));
        assert_eq!(parts[3], (3 * MAX_READ, 123));
        // Past the end: nothing to read.
        assert!(ranges(6000, 10, 5000).is_empty());
    }

    #[test]
    fn a_callback_path_inside_the_root_becomes_the_viewers_path() {
        let root: Vec<u16> = r"\Users\Owner\AppData\Local\Beacon Remote\Viewer folder"
            .encode_utf16()
            .collect();
        let at =
            |rest: &str| -> Vec<u16> { root.iter().copied().chain(rest.encode_utf16()).collect() };
        assert_eq!(inside(&root, &at("")), Some(vec![]));
        assert_eq!(
            inside(&root, &at(r"\Docs\a.txt")),
            Some(vec!["Docs".into(), "a.txt".into()])
        );
        assert_eq!(
            inside(&root, &at(r" 2\x")),
            None,
            "a sibling folder whose name starts the same"
        );
        assert_eq!(inside(&root, &at(r"\..\x")), None);
        assert_eq!(
            inside(&root, &r"\Windows".encode_utf16().collect::<Vec<_>>()),
            None
        );
    }

    /// Runs a real sync root under the temporary folder against a viewer kept in memory: listing, reading, a new
    /// file, a changed file, a rename and a delete. Ignored by default (it registers a sync root and maps a drive
    /// letter for a few seconds); run with `cargo test -p beacon-remote-session cloud_folder -- --ignored`.
    #[test]
    #[ignore]
    fn a_read_write_share_round_trips_on_this_computer() {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        let viewer: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::from([
            ("hello.txt".to_string(), b"hello from the viewer".to_vec()),
            ("docs/inner.txt".to_string(), b"inside a folder".to_vec()),
        ])));
        let (jobs, mut incoming) = tokio::sync::mpsc::channel::<Job>(16);
        let answering = viewer.clone();
        let changes = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = changes.clone();
        std::thread::spawn(move || {
            while let Some(job) = incoming.blocking_recv() {
                let mut files = answering.lock().unwrap();
                match job {
                    Job::List { path, reply } => {
                        // The direct children of the asked folder; a deeper file makes its folder a child.
                        let prefix: String = path.iter().map(|p| format!("{p}/")).collect();
                        let mut entries: Vec<Entry> = Vec::new();
                        for (name, bytes) in files.iter() {
                            let Some(rest) = name.strip_prefix(&prefix) else {
                                continue;
                            };
                            let (child, dir) = match rest.split_once('/') {
                                Some((folder, _)) => (folder, true),
                                None => (rest, false),
                            };
                            if !entries.iter().any(|e| e.name == child) {
                                entries.push(Entry {
                                    name: child.to_string(),
                                    dir,
                                    size: if dir { 0 } else { bytes.len() as u64 },
                                    modified: 1,
                                });
                            }
                        }
                        let _ = reply.try_send(Some(entries));
                    }
                    Job::Read {
                        path,
                        offset,
                        length,
                        reply,
                    } => {
                        let bytes = files
                            .get(&path.join("/"))
                            .map(|b| b[offset as usize..(offset + length) as usize].to_vec());
                        let _ = reply.try_send(bytes);
                    }
                    Job::Change { change, reply, .. } => {
                        let note = match change {
                            Change::Write { path, bytes } => {
                                files.insert(path.join("/"), bytes);
                                format!("write {}", path.join("/"))
                            }
                            Change::Delete { path } => {
                                files.remove(&path.join("/"));
                                format!("delete {}", path.join("/"))
                            }
                            Change::Rename { path, to } => {
                                let bytes = files.remove(&path.join("/")).unwrap_or_default();
                                files.insert(to.clone(), bytes);
                                format!("rename {} {to}", path.join("/"))
                            }
                            Change::Mkdir { path } => format!("mkdir {}", path.join("/")),
                        };
                        seen.lock().unwrap().push(note);
                        let _ = reply.try_send(true);
                    }
                }
            }
        });
        let root = std::env::temp_dir().join(format!("beacon-folder-test-{}", std::process::id()));
        let folder = CloudFolder::start(&root, jobs, true).expect("sync root");
        let wait_for = |what: &str| {
            for _ in 0..50 {
                if changes.lock().unwrap().iter().any(|c| c == what) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            panic!("no {what:?}; saw {:?}", changes.lock().unwrap());
        };
        // Cloud Files sends no callbacks for the provider's own file operations (that would re-enter it), so the
        // files are touched by another process, as Explorer or an application would.
        let outside = |script: String| {
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .expect("powershell");
            assert!(
                out.status.success(),
                "{script}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let at = |name: &str| root.join(name).to_string_lossy().replace('\'', "''");
        let names = outside(format!(
            "(Get-ChildItem -LiteralPath '{}' -Force | ForEach-Object Name) -join ','",
            root.to_string_lossy().replace('\'', "''")
        ));
        assert_eq!(names, "docs,hello.txt");
        // A folder lists its own contents, not the root's (callbacks need the full path to tell them apart).
        assert_eq!(
            outside(format!(
                "(Get-ChildItem -LiteralPath '{}' | ForEach-Object Name) -join ','",
                at("docs")
            )),
            "inner.txt"
        );
        assert_eq!(
            outside(format!(
                "[IO.File]::ReadAllText('{}')",
                at(r"docs\inner.txt")
            )),
            "inside a folder"
        );
        assert_eq!(
            outside(format!("[IO.File]::ReadAllText('{}')", at("hello.txt"))),
            "hello from the viewer"
        );
        outside(format!(
            "[IO.File]::WriteAllText('{}', 'made here')",
            at("new.txt")
        ));
        wait_for("write new.txt");
        outside(format!(
            "[IO.File]::WriteAllText('{}', 'changed here')",
            at("hello.txt")
        ));
        wait_for("write hello.txt");
        assert_eq!(viewer.lock().unwrap()["hello.txt"], b"changed here");
        std::thread::sleep(Duration::from_secs(3));
        let writes = changes
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("write hello"))
            .count();
        assert_eq!(writes, 1, "sent once, then in step");
        outside(format!(
            "[IO.File]::Move('{}', '{}')",
            at("new.txt"),
            at("renamed.txt")
        ));
        wait_for("rename new.txt renamed.txt");
        outside(format!("[IO.File]::Delete('{}')", at("renamed.txt")));
        wait_for("delete renamed.txt");
        drop(folder);
        assert!(!root.exists(), "the placeholders are gone");
    }

    #[test]
    fn only_renames_in_the_same_folder_go_to_the_viewer() {
        let p = |parts: &[&str]| parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(same_folder(&p(&["a", "x.txt"]), &p(&["a", "y.txt"])));
        assert!(
            !same_folder(&p(&["a", "x.txt"]), &p(&["b", "x.txt"])),
            "a move"
        );
        assert!(
            !same_folder(&p(&["a", "x.txt"]), &p(&["x.txt"])),
            "a move up"
        );
        assert!(!same_folder(&p(&["x.txt"]), &p(&["x.txt"])), "no change");
        assert!(!same_folder(&p(&[]), &p(&[])), "the root itself");
    }

    #[test]
    fn times_are_windows_file_times() {
        assert_eq!(file_time(0), 116_444_736_000_000_000);
        assert_eq!(file_time(1), 116_444_736_000_010_000);
    }

    /// Runs a real read-only sync root under the temporary folder against a viewer kept in memory: the root and a
    /// subfolder list their own contents, files at both levels read back, and deleting or renaming is refused.
    /// Ignored by default (it registers a sync root and maps a drive letter for a few seconds); run with
    /// `cargo test -p beacon-remote-session cloud_folder -- --ignored`.
    #[test]
    #[ignore]
    fn a_read_only_share_lists_and_reads_on_this_computer() {
        use std::collections::HashMap;
        let viewer: HashMap<String, Vec<u8>> = HashMap::from([
            ("hello.txt".to_string(), b"hello from the viewer".to_vec()),
            ("docs/inner.txt".to_string(), b"inside a folder".to_vec()),
        ]);
        let (jobs, mut incoming) = tokio::sync::mpsc::channel::<Job>(16);
        std::thread::spawn(move || {
            while let Some(job) = incoming.blocking_recv() {
                match job {
                    Job::List { path, reply } => {
                        // The direct children of the asked folder; a deeper file makes its folder a child.
                        let prefix: String = path.iter().map(|p| format!("{p}/")).collect();
                        let mut entries: Vec<Entry> = Vec::new();
                        for (name, bytes) in &viewer {
                            let Some(rest) = name.strip_prefix(&prefix) else {
                                continue;
                            };
                            let (child, dir) = match rest.split_once('/') {
                                Some((folder, _)) => (folder, true),
                                None => (rest, false),
                            };
                            if !entries.iter().any(|e| e.name == child) {
                                entries.push(Entry {
                                    name: child.to_string(),
                                    dir,
                                    size: if dir { 0 } else { bytes.len() as u64 },
                                    modified: 1,
                                });
                            }
                        }
                        let _ = reply.try_send(Some(entries));
                    }
                    Job::Read {
                        path,
                        offset,
                        length,
                        reply,
                    } => {
                        let bytes = viewer
                            .get(&path.join("/"))
                            .map(|b| b[offset as usize..(offset + length) as usize].to_vec());
                        let _ = reply.try_send(bytes);
                    }
                    // A read-only share never asks for changes; if it did, the viewer would refuse.
                    Job::Change { reply, .. } => {
                        let _ = reply.try_send(false);
                    }
                }
            }
        });
        let root = std::env::temp_dir().join(format!("beacon-folder-test-{}", std::process::id()));
        let folder = CloudFolder::start(&root, jobs, false).expect("sync root");
        // Cloud Files sends no callbacks for the provider's own file operations (that would re-enter it), so the
        // files are touched by another process, as Explorer or an application would.
        let outside = |script: String| -> Result<String, String> {
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .expect("powershell");
            if out.status.success() {
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).into_owned())
            }
        };
        let at = |name: &str| root.join(name).to_string_lossy().replace('\'', "''");
        let list = |name: &str| {
            outside(format!(
                "$ErrorActionPreference='Stop'; (Get-ChildItem -LiteralPath '{}' -Force | ForEach-Object Name) -join ','",
                at(name)
            ))
            .unwrap()
        };
        assert_eq!(list(""), "docs,hello.txt");
        assert_eq!(
            list("docs"),
            "inner.txt",
            "a folder lists its own contents, not the root's"
        );
        let read = |name: &str| outside(format!("[IO.File]::ReadAllText('{}')", at(name)));
        assert_eq!(read("hello.txt").unwrap(), "hello from the viewer");
        assert_eq!(read(r"docs\inner.txt").unwrap(), "inside a folder");
        assert!(
            outside(format!("[IO.File]::Delete('{}')", at("hello.txt"))).is_err(),
            "a delete is refused"
        );
        assert!(
            outside(format!(
                "[IO.File]::Move('{}', '{}')",
                at("hello.txt"),
                at("moved.txt")
            ))
            .is_err(),
            "a rename is refused"
        );
        assert_eq!(list(""), "docs,hello.txt");
        drop(folder);
        assert!(!root.exists(), "the placeholders are gone");
    }
}
