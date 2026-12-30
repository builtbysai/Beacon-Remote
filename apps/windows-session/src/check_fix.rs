//! What the check can put right (ADR 0121): a short fixed list, each only for something the last look found and offered,
//! and only when the person asked for that one. It does what they could do there themselves, as themselves: no
//! administrator, no command, no path or program that comes from the page.
use crate::check::Program;
use beacon_remote_session::drive_map::is_reparse;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GW_OWNER,
        WM_CLOSE,
    },
};

/// A temporary file neither made nor changed for this long goes.
const UNTOUCHED: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Empties the recycle bin of one drive.
    Recycle(char),
    /// Deletes this person's temporary files that nothing touched for a day.
    Temporary,
    /// Asks a program to close, as its own close button does. It may ask to save, or stay.
    Close(String),
}

/// The fix the page asks for, if the last look offered exactly that one.
pub fn asked(body: &Value, findings: &Value) -> Option<Fix> {
    let (fix, name) = (body["fix"].as_str()?, body["name"].as_str()?);
    let offered = findings["findings"].as_array()?.iter().any(|found| {
        found["name"] == name
            && found["fixes"]
                .as_array()
                .is_some_and(|fixes| fixes.iter().any(|one| one == fix))
    });
    if !offered {
        return None;
    }
    match fix {
        "recycle" => Some(Fix::Recycle(name.chars().next()?)),
        "temporary" => Some(Fix::Temporary),
        "close" => Some(Fix::Close(name.to_owned())),
        _ => None,
    }
}

/// Does it and says what came of it: bytes that are gone, and windows that stayed.
pub fn apply(fix: &Fix) -> Value {
    match fix {
        Fix::Recycle(letter) => {
            use windows_sys::Win32::UI::Shell::{
                SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
            };
            let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
            let before = crate::check::recycled(&root);
            unsafe {
                SHEmptyRecycleBinW(
                    std::ptr::null_mut(),
                    root.as_ptr(),
                    SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                );
            }
            let freed = before.saturating_sub(crate::check::recycled(&root));
            json!({"type": "fixed", "fix": "recycle", "freed": freed})
        }
        Fix::Temporary => {
            let freed = temporary().map_or(0, |folder| {
                let old = SystemTime::now() - UNTOUCHED;
                clear(&folder, old, Instant::now() + Duration::from_secs(60), true)
            });
            json!({"type": "fixed", "fix": "temporary", "freed": freed})
        }
        Fix::Close(name) => {
            let open = || crate::check::programs().map_or(Vec::new(), |all| windows(name, &all));
            let asked = open();
            for window in &asked {
                unsafe { PostMessageW(*window as HWND, WM_CLOSE, 0, 0) };
            }
            let until = Instant::now() + Duration::from_secs(5);
            let mut left = asked.len();
            while left > 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(200));
                left = open().len();
            }
            json!({"type": "fixed", "fix": "close", "left": left})
        }
    }
}

/// The folder Windows made for this person's temporary files. One that somebody pointed elsewhere may hold anything,
/// so that one is not touched.
pub fn temporary() -> Option<PathBuf> {
    let own = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Temp");
    let used = std::env::temp_dir().canonicalize().ok()?;
    (own.canonicalize().ok()? == used).then_some(used)
}

/// How much of it is old enough to go.
pub fn clearable(until: Instant) -> u64 {
    temporary().map_or(0, |folder| {
        clear(&folder, SystemTime::now() - UNTOUCHED, until, false)
    })
}

/// Counts what is older than `old`. With `delete` it also goes, unless it is in use, and so do folders that are empty
/// then. Links are left alone.
fn clear(folder: &Path, old: SystemTime, until: Instant, delete: bool) -> u64 {
    let mut freed = 0;
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    for entry in entries.flatten() {
        if Instant::now() > until {
            break;
        }
        let Ok(about) = entry.metadata() else {
            continue;
        };
        let before =
            about.modified().is_ok_and(|at| at < old) && about.created().is_ok_and(|at| at < old);
        if is_reparse(&about) {
            continue;
        } else if about.is_dir() {
            freed += clear(&entry.path(), old, until, delete);
            if before && delete {
                // Only an empty one goes.
                let _ = std::fs::remove_dir(entry.path());
            }
        } else if before && (!delete || std::fs::remove_file(entry.path()).is_ok()) {
            freed += about.len();
        }
    }
    freed
}

/// Whether asking it to close is the right thing: it has a window, and it is neither Windows' own desktop, which
/// would offer to shut down, nor this program.
pub fn closable(name: &str, running: &HashMap<u32, Program>) -> bool {
    let lower = name.to_lowercase();
    lower != "explorer.exe"
        && !lower.starts_with("beacon-remote")
        && !windows(name, running).is_empty()
}

/// The visible main windows of every process with this name.
fn windows(name: &str, running: &HashMap<u32, Program>) -> Vec<isize> {
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> i32 {
        if IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() {
            (*(list as *mut Vec<isize>)).push(window as isize);
        }
        1
    }
    let mut all: Vec<isize> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
    all.retain(|window| {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(*window as HWND, &mut process) };
        running
            .get(&process)
            .is_some_and(|program| program.name.eq_ignore_ascii_case(name))
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_found_and_offered_can_be_fixed() {
        let found = json!({"findings": [
            {"code": "drive", "name": "C:", "fixes": ["recycle"]},
            {"code": "processor", "name": "busy.exe", "fixes": ["close"]},
            {"code": "memory", "name": "explorer.exe", "fixes": []},
        ]});
        let ask = |fix: &str, name: &str| asked(&json!({"fix": fix, "name": name}), &found);
        assert_eq!(ask("recycle", "C:"), Some(Fix::Recycle('C')));
        assert_eq!(
            ask("close", "busy.exe"),
            Some(Fix::Close("busy.exe".into()))
        );
        for (fix, name) in [
            ("recycle", "D:"),
            ("temporary", "C:"),
            ("close", "C:"),
            ("close", "explorer.exe"),
            ("close", "other.exe"),
            ("run", "busy.exe"),
        ] {
            assert_eq!(ask(fix, name), None, "{fix} {name}");
        }
        assert_eq!(asked(&json!({"fix": "recycle"}), &found), None);
        assert_eq!(
            asked(&json!({"fix": "recycle", "name": "C:"}), &Value::Null),
            None
        );
    }

    #[test]
    fn only_old_files_go_and_nothing_behind_a_link() {
        let folder = std::env::temp_dir().join(format!("beacon-clear-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("sub/a"), "12345").unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(clear(&folder, SystemTime::now() - day, until, true), 0);
        assert!(folder.join("sub/a").is_file());
        // Changed long ago, but put here only now: somebody may just have unpacked it.
        std::fs::File::options()
            .write(true)
            .open(folder.join("sub/a"))
            .unwrap()
            .set_modified(SystemTime::now() - day * 30)
            .unwrap();
        assert_eq!(clear(&folder, SystemTime::now() - day, until, true), 0);
        assert_eq!(clear(&folder, SystemTime::now() + day, until, false), 5);
        assert!(folder.join("sub/a").is_file(), "only counted");
        assert_eq!(clear(&folder, SystemTime::now() + day, until, true), 5);
        assert!(!folder.join("sub").exists() && folder.is_dir());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
