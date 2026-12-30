//! A whole folder on its way to another computer of the same person (ADR 0119): what the sender lists, and where the
//! receiver collects it.
//!
//! The receiver collects in a hidden folder named after the copy's number. It gets the folder's own name once everything
//! is there, so nobody finds half a folder, and stopping takes all of it away again. Files come in a fixed order; how
//! many are done is written down, so the next attempt carries on at the right one.
use crate::files::{part_of, safe_name, subfolder, unique_path, Incoming, Refusal, MAX_FILE};
use beacon_remote_session::drive_map::is_reparse;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// More than this in one folder is refused.
pub const MOST: usize = 100_000;
const DEEPEST: usize = 32;

/// One file of the folder, or an empty folder in it.
pub struct Item {
    /// The names from the folder down to it.
    pub at: Vec<String>,
    /// `None` for an empty folder.
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

pub struct Listing {
    pub root: PathBuf,
    pub name: String,
    pub items: Vec<Item>,
    pub size: u64,
    /// Changes when anything in the folder does.
    pub mark: String,
}

fn millis(time: SystemTime) -> Option<u64> {
    u64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

/// Everything in `root`, always in the same order. Links are left out: they could lead out of what is shared.
pub fn list(root: &Path) -> Result<Listing, &'static str> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(safe_name)
        .ok_or("name")?;
    let mut items = Vec::new();
    let mut open = vec![Vec::<String>::new()];
    while let Some(at) = open.pop() {
        let folder = at
            .iter()
            .fold(root.to_path_buf(), |path, name| path.join(name));
        let mut empty = true;
        for entry in fs::read_dir(&folder).map_err(|_| "source")? {
            let entry = entry.map_err(|_| "source")?;
            let meta = entry.metadata().map_err(|_| "source")?;
            let name = entry.file_name().into_string().map_err(|_| "name")?;
            // What Windows keeps for itself, and other copies that are arriving here.
            if is_reparse(&meta)
                || name.eq_ignore_ascii_case("Thumbs.db")
                || crate::files::is_partial(&name)
            {
                continue;
            }
            empty = false;
            let mut below = at.clone();
            below.push(name);
            if below.len() > DEEPEST || items.len() + open.len() >= MOST {
                return Err("many");
            }
            if meta.is_dir() {
                open.push(below);
            } else if meta.len() > MAX_FILE {
                return Err("size");
            } else {
                items.push(Item {
                    at: below,
                    size: Some(meta.len()),
                    modified: meta.modified().ok().and_then(millis),
                });
            }
        }
        if empty && !at.is_empty() {
            items.push(Item {
                at,
                size: None,
                modified: None,
            });
        }
    }
    items.sort_by(|one, other| one.at.cmp(&other.at));
    let mut digest = Sha256::new();
    for item in &items {
        for name in &item.at {
            digest.update(name.as_bytes());
            digest.update([0]);
        }
        digest.update(format!("{:?} {:?}\n", item.size, item.modified));
    }
    Ok(Listing {
        root: root.to_path_buf(),
        name,
        size: items.iter().filter_map(|item| item.size).sum(),
        mark: format!("{}-{}", items.len(), text(&digest.finalize())),
        items,
    })
}

fn text(bytes: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Item {
    pub fn path(&self, root: &Path) -> PathBuf {
        self.at
            .iter()
            .fold(root.to_path_buf(), |path, name| path.join(name))
    }
}

/// Where the receiver collects the folder.
pub struct Collecting {
    folder: PathBuf,
    here: PathBuf,
    /// Finished items, and their bytes.
    pub done: usize,
    pub bytes: u64,
}

fn place(folder: &Path, copy: &str) -> PathBuf {
    part_of(&folder.join(format!("{copy}-folder")))
}

impl Collecting {
    pub fn open(folder: &Path, copy: &str, size: u64) -> Result<Self, Refusal> {
        let here = place(folder, copy);
        let (mut done, mut bytes) = (0, 0);
        match fs::symlink_metadata(&here) {
            Ok(meta) if meta.is_dir() && !is_reparse(&meta) => {
                let kept = fs::read_to_string(here.join("done")).unwrap_or_default();
                let mut numbers = kept.split(' ');
                let mut number = || numbers.next().and_then(|text| text.parse::<u64>().ok());
                if let (Some(items), Some(size)) = (number(), number()) {
                    (done, bytes) = (items as usize, size);
                }
            }
            Ok(_) => return Err(Refusal::Disk),
            Err(_) => fs::create_dir(&here).map_err(|_| Refusal::Disk)?,
        }
        // What is missing must fit.
        if crate::files::free_space(folder).is_some_and(|free| free < size.saturating_sub(bytes)) {
            discard(folder, copy);
            return Err(Refusal::Full);
        }
        fs::create_dir_all(here.join("files")).map_err(|_| Refusal::Disk)?;
        Ok(Self {
            folder: folder.to_path_buf(),
            here,
            done,
            bytes,
        })
    }

    /// The folder one item belongs in, made if it is not there. Every name is made fit for this computer.
    fn within(&self, names: &[String]) -> Result<PathBuf, Refusal> {
        let names: Option<Vec<String>> = names.iter().map(|name| safe_name(name)).collect();
        let path = names
            .and_then(|names| subfolder(&self.here.join("files"), &names))
            .ok_or(Refusal::Name)?;
        fs::create_dir_all(&path).map_err(|_| Refusal::Disk)?;
        Ok(path)
    }

    /// `first`: the first one of this attempt. The app may have ended right after that file was complete and before it
    /// was counted; it comes again then, and must not be there twice.
    pub fn file(&self, at: &[String], size: u64, first: bool) -> Result<Incoming, Refusal> {
        let (name, folders) = at.split_last().ok_or(Refusal::Name)?;
        let folder = self.within(folders)?;
        if first {
            let there = folder.join(safe_name(name).ok_or(Refusal::Name)?);
            if fs::symlink_metadata(&there).is_ok_and(|meta| meta.is_file() && meta.len() == size) {
                fs::remove_file(there).map_err(|_| Refusal::Disk)?;
            }
        }
        Incoming::of_copy(&self.here, &folder, name, size, "file")
    }

    pub fn empty(&mut self, at: &[String]) -> Result<(), Refusal> {
        if at.is_empty() {
            return Err(Refusal::Name);
        }
        self.within(at)?;
        self.count(0).map_err(|_| Refusal::Disk)
    }

    /// One more is finished.
    pub fn count(&mut self, bytes: u64) -> io::Result<()> {
        self.done += 1;
        self.bytes += bytes;
        // Written beside and moved over, so a computer that goes off in between keeps the count before.
        let new = self.here.join("done.new");
        fs::write(&new, format!("{} {}", self.done, self.bytes))?;
        fs::rename(new, self.here.join("done"))
    }

    /// Everything is here: the folder gets its name, and nothing that has it already is touched.
    pub fn finish(self, name: &str) -> Result<String, Refusal> {
        let name = safe_name(name).ok_or(Refusal::Name)?;
        let from = self.here.join("files");
        let started = std::time::Instant::now();
        loop {
            let target = unique_path(&self.folder, &name);
            match crate::files::move_to_new(&from, &target) {
                Ok(()) => {
                    let _ = fs::remove_dir_all(&self.here);
                    return target
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned)
                        .ok_or(Refusal::Name);
                }
                // A virus scanner may still look at the last file.
                Err(_) if started.elapsed() < Duration::from_secs(10) => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => return Err(Refusal::Disk),
            }
        }
    }
}

/// Takes away what a stopped copy of a folder left.
pub fn discard(folder: &Path, copy: &str) {
    let here = place(folder, copy);
    if fs::symlink_metadata(&here).is_ok_and(|meta| meta.is_dir() && !is_reparse(&meta)) {
        let _ = fs::remove_dir_all(here);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_listed_the_same_way_every_time_and_a_change_shows() {
        let root = std::env::temp_dir().join(format!("beacon-list-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("a/none")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("b/two.txt"), "22").unwrap();
        fs::write(root.join("one.txt"), "1").unwrap();
        let first = list(&root).unwrap();
        let names: Vec<_> = first.items.iter().map(|item| item.at.join("/")).collect();
        assert_eq!(names, ["a/none", "b/two.txt", "one.txt"]);
        assert_eq!((first.size, first.items[0].size), (3, None));
        assert_eq!(list(&root).unwrap().mark, first.mark);
        fs::write(root.join("b/two.txt"), "222").unwrap();
        assert_ne!(list(&root).unwrap().mark, first.mark);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_from_the_other_side_stay_inside() {
        let own = std::env::temp_dir().join(format!("beacon-in-{}", uuid::Uuid::new_v4()));
        // A shared folder that is itself deep: with the names in it, more than the 260 characters Windows takes plainly.
        let folder = own.join("a folder with a long name ".repeat(5).trim_end());
        fs::create_dir_all(&folder).unwrap();
        let mut collecting = Collecting::open(&folder, "x", 1).unwrap();
        let at = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        for bad in [at(&[]), at(&["..", "a"]), at(&["a", ".."]), at(&["", "a"])] {
            assert!(collecting.file(&bad, 1, true).is_err(), "{bad:?}");
            assert!(collecting.empty(&bad).is_err(), "{bad:?}");
        }
        // Written as a path, it is only a name.
        // The second time after an end between the file and its count.
        for first in [false, true] {
            let mut file = collecting
                .file(&at(&["C:\\x", "..\\..\\evil.txt"]), 1, first)
                .unwrap();
            file.write(b"1").unwrap();
            let sum = file.resume_point().1;
            assert_eq!(file.finish(&sum).unwrap(), "evil.txt");
        }
        collecting.count(1).unwrap();
        assert_eq!(collecting.finish("..\\Trip").unwrap(), "Trip");
        assert!(folder.join("Trip/x/evil.txt").is_file());
        assert_eq!(fs::read_dir(folder.join("Trip/x")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(own).unwrap();
    }
}
