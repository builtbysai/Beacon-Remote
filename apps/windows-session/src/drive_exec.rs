//! Runs one P1-4 drive command under an approved mapping. Every path goes through `Grant::resolve` first, so
//! nothing outside the mapped folder, nothing behind a link, and nothing writable on a read-only grant is
//! ever touched. The viewer's JSON is parsed by the caller; this module works on typed commands only.

use crate::drive_map::{is_reparse, Grant, Refusal};
use std::path::Path;
use std::time::Instant;

/// A file or folder inside a mapping, as the viewer sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// One operation against a mapping. Paths are viewer segments relative to the mapped folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// The names in a folder, in order, from the `from`-th on: a long list goes in several answers.
    List {
        path: Vec<String>,
        from: usize,
    },
    Stat {
        path: Vec<String>,
    },
    Read {
        path: Vec<String>,
        offset: u64,
        length: usize,
    },
    Write {
        path: Vec<String>,
        offset: u64,
        data: Vec<u8>,
    },
    Mkdir {
        path: Vec<String>,
    },
    Rename {
        from: Vec<String>,
        to: Vec<String>,
    },
    Delete {
        path: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Entries(Vec<Entry>),
    Stat(Entry),
    Data(Vec<u8>),
    Done,
}

/// Largest single read or write the host performs, matching the protocol's bound.
pub const MAX_TRANSFER: usize = 1024 * 1024;

/// The largest a file may become through the viewer's writes, as for a file sent to this computer.
pub const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

/// The most a mapping's writes may add to the folder in all, as for the files sent in one session.
pub const MAX_ADDED: u64 = 4 * 1024 * 1024 * 1024;

/// The most file bytes in one answer. As base64 it must fit one message of any connection (64 KiB on the smallest): a
/// larger one cannot be sent and would end every tool on it. A viewer that asks for more gets this much and asks again.
pub const MAX_ANSWER: usize = 45 * 1024;

/// The Mark of the Web: Windows (SmartScreen, Office, the shell) treats the file as downloaded. Elsewhere there is no such
/// mark, and writing it would leave a second file; a received file is never made executable there.
pub fn mark_from_internet(path: &Path) {
    if !cfg!(windows) {
        return;
    }
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

fn entry_for(path: &Path, name: String) -> Option<Entry> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if is_reparse(&meta) {
        return None;
    }
    Some(Entry {
        name,
        is_dir: meta.is_dir(),
        size: if meta.is_dir() { 0 } else { meta.len() },
    })
}

pub fn execute(grant: &Grant, command: &Command, now: Instant) -> Result<Reply, Refusal> {
    use std::io::{Read, Seek, SeekFrom, Write};
    match command {
        Command::List { path, from } => {
            let folder = grant.resolve(path, false, now)?;
            let read = std::fs::read_dir(&folder).map_err(|_| Refusal::UnsafePath)?;
            let mut entries: Vec<Entry> = read
                .filter_map(|item| item.ok())
                .filter_map(|item| {
                    let name = item.file_name().to_string_lossy().into_owned();
                    entry_for(&item.path(), name)
                })
                .collect();
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            entries.drain(..(*from).min(entries.len()));
            Ok(Reply::Entries(entries))
        }
        Command::Stat { path } => {
            let target = grant.resolve(path, false, now)?;
            let name = path.last().cloned().unwrap_or_default();
            entry_for(&target, name)
                .map(Reply::Stat)
                .ok_or(Refusal::UnsafePath)
        }
        Command::Read {
            path,
            offset,
            length,
        } => {
            if *length > MAX_TRANSFER {
                return Err(Refusal::TooLarge);
            }
            let target = grant.resolve(path, false, now)?;
            let mut file = std::fs::File::open(&target).map_err(|_| Refusal::UnsafePath)?;
            file.seek(SeekFrom::Start(*offset))
                .map_err(|_| Refusal::UnsafePath)?;
            let mut buffer = vec![0u8; (*length).min(MAX_ANSWER)];
            let mut filled = 0;
            while filled < buffer.len() {
                let read = file
                    .read(&mut buffer[filled..])
                    .map_err(|_| Refusal::UnsafePath)?;
                if read == 0 {
                    break;
                }
                filled += read;
            }
            buffer.truncate(filled);
            Ok(Reply::Data(buffer))
        }
        Command::Write { path, offset, data } => {
            if data.len() > MAX_TRANSFER {
                return Err(Refusal::TooLarge);
            }
            let end = offset
                .checked_add(data.len() as u64)
                .filter(|end| *end <= MAX_FILE)
                .ok_or(Refusal::TooLarge)?;
            let target = grant.resolve(path, true, now)?;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&target)
                .map_err(|_| Refusal::UnsafePath)?;
            // Only what makes the file longer counts against the mapping; writing over its bytes adds nothing.
            let length = file.metadata().map_err(|_| Refusal::UnsafePath)?.len();
            if !grant.add_written(end.saturating_sub(length), MAX_ADDED) {
                return Err(Refusal::TooLarge);
            }
            file.seek(SeekFrom::Start(*offset))
                .map_err(|_| Refusal::UnsafePath)?;
            file.write_all(data).map_err(|_| Refusal::UnsafePath)?;
            // Windows treats it like a download, as it does files sent into Downloads, whether the viewer made the
            // file or changed one that was there.
            drop(file);
            mark_from_internet(&target);
            Ok(Reply::Done)
        }
        Command::Mkdir { path } => {
            let target = grant.resolve(path, true, now)?;
            std::fs::create_dir(&target).map_err(|_| Refusal::UnsafePath)?;
            Ok(Reply::Done)
        }
        Command::Rename { from, to } => {
            let source = grant.resolve(from, true, now)?;
            let destination = grant.resolve(to, true, now)?;
            // Never overwrite silently: a rename onto an existing name is refused.
            if destination.exists() {
                return Err(Refusal::UnsafePath);
            }
            std::fs::rename(&source, &destination).map_err(|_| Refusal::UnsafePath)?;
            Ok(Reply::Done)
        }
        Command::Delete { path } => {
            if path.is_empty() {
                // The mapped folder itself is never deleted.
                return Err(Refusal::UnsafePath);
            }
            let target = grant.resolve(path, true, now)?;
            let meta = std::fs::symlink_metadata(&target).map_err(|_| Refusal::UnsafePath)?;
            if meta.is_dir() {
                std::fs::remove_dir(&target).map_err(|_| Refusal::UnsafePath)?;
            } else {
                std::fs::remove_file(&target).map_err(|_| Refusal::UnsafePath)?;
            }
            Ok(Reply::Done)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive_map::Rights;
    use std::path::PathBuf;
    use std::time::Duration;

    fn setup(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("beacon-drive-exec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("hello.txt"), b"hello world").unwrap();
        root
    }

    fn segs(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn list_read_and_stat_work_inside_the_mapping() {
        let root = setup("read");
        let now = Instant::now();
        let grant = Grant::new(root.clone(), Rights::Read, Duration::from_secs(60), now).unwrap();
        let Ok(Reply::Entries(entries)) = execute(
            &grant,
            &Command::List {
                path: vec![],
                from: 0,
            },
            now,
        ) else {
            panic!("list failed");
        };
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["docs", "hello.txt"]);
        assert!(entries[0].is_dir);
        let read = execute(
            &grant,
            &Command::Read {
                path: segs(&["hello.txt"]),
                offset: 6,
                length: 100,
            },
            now,
        );
        assert_eq!(read, Ok(Reply::Data(b"world".to_vec())));
        let stat = execute(
            &grant,
            &Command::Stat {
                path: segs(&["hello.txt"]),
            },
            now,
        );
        assert_eq!(
            stat,
            Ok(Reply::Stat(Entry {
                name: "hello.txt".into(),
                is_dir: false,
                size: 11
            }))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_need_write_rights_and_stay_bounded() {
        let root = setup("write");
        let now = Instant::now();
        let read_only =
            Grant::new(root.clone(), Rights::Read, Duration::from_secs(60), now).unwrap();
        let write = Command::Write {
            path: segs(&["new.txt"]),
            offset: 0,
            data: b"x".to_vec(),
        };
        assert_eq!(execute(&read_only, &write, now), Err(Refusal::ReadOnly));
        let grant = Grant::new(root.clone(), Rights::Write, Duration::from_secs(60), now).unwrap();
        assert_eq!(execute(&grant, &write, now), Ok(Reply::Done));
        assert_eq!(std::fs::read(root.join("new.txt")).unwrap(), b"x");
        let huge = Command::Write {
            path: segs(&["big"]),
            offset: 0,
            data: vec![0; MAX_TRANSFER + 1],
        };
        assert_eq!(execute(&grant, &huge, now), Err(Refusal::TooLarge));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_cannot_make_a_file_or_the_folder_grow_without_end() {
        let root = setup("grow");
        let now = Instant::now();
        let grant = Grant::new(root.clone(), Rights::Write, Duration::from_secs(60), now).unwrap();
        let write = |name: &str, offset: u64, data: &[u8]| {
            execute(
                &grant,
                &Command::Write {
                    path: segs(&[name]),
                    offset,
                    data: data.to_vec(),
                },
                now,
            )
        };
        // Past the largest file, or so far that the end cannot be counted: refused, and nothing is made.
        assert_eq!(write("far", MAX_FILE, b"x"), Err(Refusal::TooLarge));
        assert_eq!(write("far", u64::MAX, b"x"), Err(Refusal::TooLarge));
        assert!(!root.join("far").exists());
        // Each grant has its own allowance for what writes add, shared by its copies; writing over bytes is free.
        let copy = grant.clone();
        assert!(copy.add_written(MAX_ADDED - 10, MAX_ADDED));
        assert_eq!(write("hello.txt", 0, b"HELLO"), Ok(Reply::Done));
        assert_eq!(write("new.txt", 0, b"0123456789"), Ok(Reply::Done));
        assert_eq!(write("new.txt", 5, b"abcdef"), Err(Refusal::TooLarge));
        assert_eq!(std::fs::read(root.join("new.txt")).unwrap(), b"0123456789");
        assert_eq!(
            std::fs::read(root.join("hello.txt")).unwrap(),
            b"HELLO world"
        );
        let fresh = Grant::new(root.clone(), Rights::Write, Duration::from_secs(60), now).unwrap();
        assert!(fresh.add_written(1, MAX_ADDED));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_never_overwrites_and_delete_never_removes_the_root() {
        let root = setup("rename");
        let now = Instant::now();
        let grant = Grant::new(root.clone(), Rights::Write, Duration::from_secs(60), now).unwrap();
        let clash = Command::Rename {
            from: segs(&["hello.txt"]),
            to: segs(&["docs"]),
        };
        assert_eq!(execute(&grant, &clash, now), Err(Refusal::UnsafePath));
        assert!(root.join("hello.txt").exists());
        let moved = Command::Rename {
            from: segs(&["hello.txt"]),
            to: segs(&["docs", "hi.txt"]),
        };
        assert_eq!(execute(&grant, &moved, now), Ok(Reply::Done));
        assert!(root.join("docs").join("hi.txt").exists());
        assert_eq!(
            execute(&grant, &Command::Delete { path: vec![] }, now),
            Err(Refusal::UnsafePath)
        );
        assert_eq!(
            execute(
                &grant,
                &Command::Delete {
                    path: segs(&["docs"])
                },
                now
            ),
            Err(Refusal::UnsafePath)
        );
        assert_eq!(
            execute(
                &grant,
                &Command::Delete {
                    path: segs(&["docs", "hi.txt"])
                },
                now
            ),
            Ok(Reply::Done)
        );
        assert_eq!(
            execute(
                &grant,
                &Command::Delete {
                    path: segs(&["docs"])
                },
                now
            ),
            Ok(Reply::Done)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
