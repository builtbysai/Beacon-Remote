//! Read-write shares (ADR 0072): what someone at the computer saves into the viewer's folder goes back to the viewer.
//! Every two seconds this walks the folders Windows has already shown (never asking the viewer for more) and sends
//! the viewer any new folder, any new file and any file changed since it was last in step, once it is closed. A sent
//! file is marked in step (new ones become placeholders); a file changed again meanwhile is sent again next time.
//! Deletes and renames are not here: Windows asks `cloud_folder`'s callbacks before they happen.
use crate::cloud_folder::{Change, Job};
use beacon_remote_session::folder_wire::{valid_name, MAX_DEPTH};
use std::collections::HashMap;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::{Foundation::HANDLE, Storage::CloudFilters::*};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_BACKUP_SEMANTICS,
    WIN32_FIND_DATAW,
};

/// A file larger than this stays on the computer (it would be held in memory to send).
pub const MAX_UPLOAD: u64 = 256 * 1024 * 1024;
/// Entries looked at in one walk at most.
const MAX_WALK: usize = 20_000;
/// After a failed send, wait this long before trying the same file again.
const RETRY: Duration = Duration::from_secs(30);

/// One entry of a folder as Windows lists it.
struct Found {
    name: String,
    dir: bool,
    temporary: bool,
    state: CF_PLACEHOLDER_STATE,
}

/// The folder itself as Windows lists it (for the root: whether Windows has listed it yet).
fn found(path: &Path) -> Option<Found> {
    find(path).into_iter().next()
}

fn list(folder: &Path) -> Vec<Found> {
    find(&folder.join("*"))
}

fn find(pattern: &Path) -> Vec<Found> {
    let pattern: Vec<u16> = pattern
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let find = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data) };
    if find.is_null() || find as isize == -1 {
        return Vec::new();
    }
    let mut out = Vec::new();
    loop {
        let length = data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cFileName.len());
        let name = String::from_utf16_lossy(&data.cFileName[..length]);
        if name != "." && name != ".." {
            // The reparse tag is only meaningful for reparse points (placeholders are).
            let tag = if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                data.dwReserved0
            } else {
                0
            };
            out.push(Found {
                name,
                dir: data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                temporary: data.dwFileAttributes & FILE_ATTRIBUTE_TEMPORARY != 0,
                state: unsafe { CfGetPlaceholderStateFromAttributeTag(data.dwFileAttributes, tag) },
            });
        }
        if unsafe { FindNextFileW(find, &mut data) } == 0 {
            break;
        }
    }
    unsafe { FindClose(find) };
    out
}

fn has(state: CF_PLACEHOLDER_STATE, flag: CF_PLACEHOLDER_STATE) -> bool {
    state != CF_PLACEHOLDER_STATE_INVALID && state.0 & flag.0 != 0
}

/// What to do with one entry, from its placeholder state alone (pure, tested).
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// In step with the viewer; for a folder, look inside if Windows has listed it.
    Skip { descend: bool },
    /// A folder made here: create it on the viewer, then mark it.
    Mkdir,
    /// A file made or changed here: send it once it is closed.
    Send { new: bool },
}
pub fn plan(dir: bool, temporary: bool, state: CF_PLACEHOLDER_STATE) -> Plan {
    if state == CF_PLACEHOLDER_STATE_INVALID {
        return Plan::Skip { descend: false }; // Windows could not say: leave it for now
    }
    let placeholder = has(state, CF_PLACEHOLDER_STATE_PLACEHOLDER);
    if dir {
        return if placeholder {
            // A folder Windows has not listed yet is still partial: looking inside would ask the viewer for it.
            Plan::Skip {
                descend: !has(state, CF_PLACEHOLDER_STATE_PARTIAL),
            }
        } else {
            Plan::Mkdir
        };
    }
    if temporary || (placeholder && has(state, CF_PLACEHOLDER_STATE_IN_SYNC)) {
        Plan::Skip { descend: false }
    } else {
        Plan::Send { new: !placeholder }
    }
}

fn open(path: &Path, write: bool, dir: bool) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .share_mode(0) // nobody else has it open: a file still being saved is left for the next walk
        .custom_flags(if dir { FILE_FLAG_BACKUP_SEMANTICS } else { 0 })
        .open(path)
}

fn modified(file: &std::fs::File) -> Option<std::time::SystemTime> {
    file.metadata().ok()?.modified().ok()
}

/// Marks an entry in step: a new one becomes a placeholder (its identity is its name, as `cloud_folder` lists them).
fn mark(file: &std::fs::File, name: &str, new: bool, dir: bool) -> bool {
    let handle = HANDLE(file.as_raw_handle());
    unsafe {
        if new {
            // A folder made here is complete as it is: Windows never asks the viewer to list it.
            let _ = dir;
            CfConvertToPlaceholder(
                handle,
                Some(name.as_ptr().cast()),
                name.len() as u32,
                CF_CONVERT_FLAG_MARK_IN_SYNC,
                None,
                None,
            )
            .is_ok()
        } else {
            CfSetInSyncState(
                handle,
                CF_IN_SYNC_STATE_IN_SYNC,
                CF_SET_IN_SYNC_FLAG_NONE,
                None,
            )
            .is_ok()
        }
    }
}

/// Asks the lane task to make a change on the viewer and waits for the answer (false if none came in time).
fn ask(jobs: &tokio::sync::mpsc::Sender<Job>, change: Change, wait: Duration) -> bool {
    let (reply, answer) = sync_channel(1);
    jobs.blocking_send(Job::Change {
        change,
        reply,
        wait,
    })
    .is_ok()
        && answer
            .recv_timeout(wait + Duration::from_secs(5))
            .ok()
            .unwrap_or(false)
}

/// The walking thread; `stop` ends it within one walk.
pub fn start(
    root: PathBuf,
    jobs: tokio::sync::mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut failed: HashMap<PathBuf, Instant> = HashMap::new();
        let mut too_large: HashMap<PathBuf, u64> = HashMap::new();
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_secs(2));
            failed.retain(|_, at| at.elapsed() < RETRY);
            // Nothing to look at until Windows has listed the root (looking would ask the viewer for it).
            let listed = found(&root).is_some_and(|root| {
                root.state != CF_PLACEHOLDER_STATE_INVALID
                    && !has(root.state, CF_PLACEHOLDER_STATE_PARTIAL)
            });
            if !listed {
                continue;
            }
            let mut folders: Vec<Vec<String>> = vec![Vec::new()];
            let mut seen = 0usize;
            while let Some(path) = folders.pop() {
                if stop.load(Ordering::Acquire) || jobs.is_closed() {
                    return;
                }
                let local = path
                    .iter()
                    .fold(root.clone(), |at, segment| at.join(segment));
                for found in list(&local) {
                    seen += 1;
                    if seen > MAX_WALK || stop.load(Ordering::Acquire) {
                        break;
                    }
                    if !valid_name(&found.name) || path.len() >= MAX_DEPTH {
                        continue; // a name the viewer cannot have stays on the computer
                    }
                    let mut inner = path.clone();
                    inner.push(found.name.clone());
                    let at = local.join(&found.name);
                    if failed.contains_key(&at) {
                        continue;
                    }
                    match plan(found.dir, found.temporary, found.state) {
                        Plan::Skip { descend } => {
                            if descend {
                                folders.push(inner);
                            }
                        }
                        Plan::Mkdir => {
                            let done = ask(
                                &jobs,
                                Change::Mkdir {
                                    path: inner.clone(),
                                },
                                Duration::from_secs(30),
                            ) && open(&at, false, true)
                                .is_ok_and(|dir| mark(&dir, &found.name, true, true));
                            if done {
                                folders.push(inner);
                            } else {
                                failed.insert(at, Instant::now());
                            }
                        }
                        Plan::Send { new } => {
                            let Ok(mut file) = open(&at, false, false) else {
                                continue;
                            };
                            let size = file.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX);
                            if size > MAX_UPLOAD {
                                if too_large.insert(at.clone(), size) != Some(size) {
                                    crate::files::set_status(&format!(
                                        "{} is over 256 MB and stays on this computer only",
                                        found.name
                                    ));
                                }
                                continue;
                            }
                            let before = modified(&file);
                            let mut bytes = Vec::with_capacity(size as usize);
                            if std::io::Read::read_to_end(&mut file, &mut bytes).is_err() {
                                failed.insert(at, Instant::now());
                                continue;
                            }
                            drop(file);
                            // About 30 s, plus time for the bytes at a slow 256 KB/s.
                            let wait = Duration::from_secs(30 + bytes.len() as u64 / (256 * 1024));
                            let sent = ask(
                                &jobs,
                                Change::Write {
                                    path: inner.clone(),
                                    bytes,
                                },
                                wait,
                            );
                            // Marked only if nobody changed it while it was on its way; otherwise the next walk sends
                            // it again.
                            let marked = sent
                                && open(&at, true, false).is_ok_and(|file| {
                                    modified(&file) == before
                                        && mark(&file, &found.name, new, false)
                                });
                            if marked {
                                crate::files::set_status(&format!(
                                    "Saved {} to the viewer's folder",
                                    found.name
                                ));
                            } else if !sent {
                                failed.insert(at, Instant::now());
                            }
                        }
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_here_is_sent() {
        let placeholder = CF_PLACEHOLDER_STATE_PLACEHOLDER;
        let in_sync = CF_PLACEHOLDER_STATE(placeholder.0 | CF_PLACEHOLDER_STATE_IN_SYNC.0);
        let partial_dir = CF_PLACEHOLDER_STATE(in_sync.0 | CF_PLACEHOLDER_STATE_PARTIAL.0);
        assert_eq!(
            plan(false, false, in_sync),
            Plan::Skip { descend: false },
            "the viewer's file, untouched"
        );
        assert_eq!(
            plan(false, false, placeholder),
            Plan::Send { new: false },
            "the viewer's file, changed here"
        );
        assert_eq!(
            plan(false, false, CF_PLACEHOLDER_STATE_NO_STATES),
            Plan::Send { new: true },
            "a new file"
        );
        assert_eq!(
            plan(false, true, CF_PLACEHOLDER_STATE_NO_STATES),
            Plan::Skip { descend: false },
            "temporary"
        );
        assert_eq!(
            plan(true, false, in_sync),
            Plan::Skip { descend: true },
            "a listed folder"
        );
        assert_eq!(
            plan(true, false, partial_dir),
            Plan::Skip { descend: false },
            "never ask the viewer to list more"
        );
        assert_eq!(
            plan(true, false, CF_PLACEHOLDER_STATE_NO_STATES),
            Plan::Mkdir,
            "a new folder"
        );
        assert_eq!(
            plan(false, false, CF_PLACEHOLDER_STATE_INVALID),
            Plan::Skip { descend: false }
        );
    }
}
