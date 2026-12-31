//! What a Beacon program writes down when it crashes or something it relies on fails (ADR 0085): what and where in the
//! program, never a name, an address, input, a picture or a file's content. It is kept in `errors.log` for a person to
//! read, and in `errors.new` until the program that talks to the server has sent it.
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const LOG: &str = "errors.log";
pub const OLD_LOG: &str = "errors.old.log";
pub const NEW: &str = "errors.new";
pub const SENDING: &str = "errors.sending";
/// Every file this module may leave in its folder.
pub const FILES: [&str; 4] = [LOG, OLD_LOG, NEW, SENDING];
const LOG_MAX: u64 = 64 * 1024;
/// Not sent yet, at most: a program that fails in a circle does not fill the disk.
const NEW_MAX: u64 = 16 * 1024;

/// The exact source this program was built from, in a packaged build.
pub fn build() -> &'static str {
    option_env!("BEACON_SOURCE_COMMIT").unwrap_or("development")
}

struct Target {
    program: &'static str,
    folder: PathBuf,
}
static TARGET: OnceLock<Target> = OnceLock::new();
static LAST: Mutex<String> = Mutex::new(String::new());

/// The folder of the programs a person runs.
pub fn user_folder() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|base| Path::new(&base).join("Beacon Remote"));
    }
    std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/state/beacon-remote"))
}

/// Starts writing down this program's crashes, in `folder`. `program` is one of the server's names for a source.
pub fn watch(program: &'static str, folder: PathBuf) {
    if TARGET.set(Target { program, folder }).is_err() {
        return;
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            let what = panic
                .payload()
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| panic.payload().downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let place = panic
                .location()
                .map_or(String::new(), |at| format!("{}:{}", at.file(), at.line()));
            record("crash", &what, &place);
            before(panic);
        }));
        #[cfg(windows)]
        native::watch();
    });
}

/// Something this program relies on failed. The same failure again and again is written once.
pub fn failed(message: &str, place: &str) {
    note("error", message, place);
}
/// How a connection ended.
pub fn ended(cause: &str) {
    record("ended", cause, "");
}
fn note(kind: &str, message: &str, place: &str) {
    if let Ok(mut last) = LAST.lock() {
        if *last == message {
            return;
        }
        last.clear();
        last.push_str(message);
    }
    record(kind, message, place);
}

fn record(kind: &str, message: &str, place: &str) {
    let Some(target) = TARGET.get() else { return };
    let line = line(target.program, kind, message, place);
    let _ = fs::create_dir_all(&target.folder);
    append(&target.folder, &line);
}

fn append(folder: &Path, line: &str) {
    let log = folder.join(LOG);
    if size(&log) > LOG_MAX {
        let _ = fs::rename(&log, folder.join(OLD_LOG));
    }
    write(&log, line);
    let new = folder.join(NEW);
    if size(&new) < NEW_MAX {
        write(&new, line);
    }
}
fn size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}
fn write(path: &Path, line: &str) {
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// time, program, kind, build, message, place; separated by tabs.
fn line(program: &str, kind: &str, message: &str, place: &str) -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut line = format!("{seconds}\t{program}\t{kind}\t{}", build());
    // The place is where in Beacon's own source it happened; the message can name any file.
    let message = without_paths(message);
    for (text, most) in [(message.as_str(), 280), (place, 600)] {
        let _ = write!(line, "\t{}", tidy(text, most));
    }
    line.push('\n');
    line
}

/// `text` with every Windows path that starts at a drive (`C:\...`) or a network share (`\\host\...`)
/// put as `<path>`. A quoted path ends at its closing quote; an unquoted one at a quote, a character no
/// path can hold, `": "` or the end, since a path can hold spaces.
fn without_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let before = at.checked_sub(1).map(|i| chars[i]);
        let starts = path_start(&chars, at, before);
        if !starts {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let quote = before.filter(|c| matches!(c, '"' | '\'' | '`'));
        let mut end = at;
        while end < chars.len() {
            let c = chars[end];
            let stop = match quote {
                Some(q) => c == q,
                None => {
                    // `\\?\` opens a long path; anywhere else a `?` cannot be part of one.
                    let forbidden = matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '*')
                        || (c == '?' && end > at + 3);
                    let separator = c == ':' && end > at + 1 && chars.get(end + 1) == Some(&' ');
                    forbidden || separator
                }
            };
            if stop {
                break;
            }
            end += 1;
        }
        out.push_str("<path>");
        at = end;
    }
    out
}

fn path_start(chars: &[char], at: usize, before: Option<char>) -> bool {
    let free = before.is_none_or(|c| !c.is_alphanumeric() && c != '\\' && c != '/' && c != ':');
    if !free {
        return false;
    }
    let get = |i: usize| chars.get(at + i).copied();
    let drive = get(0).is_some_and(|c| c.is_ascii_alphabetic())
        && get(1) == Some(':')
        && matches!(get(2), Some('\\' | '/'));
    let share = matches!(
        (get(0), get(1)),
        (Some('\\'), Some('\\')) | (Some('/'), Some('/'))
    ) && chars[at + 2..]
        .iter()
        .find(|c| **c != '\\' && **c != '/')
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '?' | '.'));
    drive || share
}

/// One line, without the name of the person whose folder a path goes through.
fn tidy(text: &str, most: usize) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let lower = one.to_ascii_lowercase();
    let mut out = String::new();
    let mut from = 0;
    while let Some(at) = [r"\users\", "/users/", "/home/"]
        .iter()
        .filter_map(|mark| lower[from..].find(mark).map(|at| from + at + mark.len()))
        .min()
    {
        out.push_str(&one[from..at]);
        out.push_str("<user>");
        from = one[at..]
            .find(['\\', '/'])
            .map_or(one.len(), |next| at + next);
    }
    out.push_str(&one[from..]);
    out.chars().take(most).collect()
}

/// One failure not yet sent.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub source: String,
    pub kind: String,
    pub build: String,
    pub message: String,
    pub place: String,
}

/// Takes the failures of a folder that were not sent yet. Call [`sent`] once the server has them.
pub fn unsent(folder: &Path) -> Vec<Report> {
    let sending = folder.join(SENDING);
    if !sending.exists() && fs::rename(folder.join(NEW), &sending).is_err() {
        return Vec::new();
    }
    let text = fs::read(&sending).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').skip(1).map(str::to_owned);
            Some(Report {
                source: parts.next()?,
                kind: parts.next()?,
                build: parts.next()?,
                message: parts.next().filter(|text| !text.trim().is_empty())?,
                place: parts.next()?,
            })
        })
        .collect()
}
pub fn sent(folder: &Path) {
    let _ = fs::remove_file(folder.join(SENDING));
}

/// A crash below Rust (a driver, a Windows library): its number and which file it was in.
#[cfg(windows)]
mod native {
    use std::ffi::c_void;
    #[repr(C)]
    struct Record {
        code: u32,
        flags: u32,
        next: *const Record,
        address: *mut c_void,
    }
    #[repr(C)]
    struct Pointers {
        record: *const Record,
        context: *const c_void,
    }
    type Filter = unsafe extern "system" fn(*const Pointers) -> i32;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
        fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    }
    unsafe extern "system" fn crashed(pointers: *const Pointers) -> i32 {
        // SAFETY: Windows passes the exception it is handling; both pointers are checked before use.
        unsafe {
            if let Some(record) = pointers.as_ref().and_then(|p| p.record.as_ref()) {
                let mut module = std::ptr::null_mut();
                let mut name = [0u16; 260];
                // 4 | 2: find the module an address is in, without holding it.
                let place = if GetModuleHandleExW(6, record.address, &mut module) != 0 {
                    let length = GetModuleFileNameW(module, name.as_mut_ptr(), 260) as usize;
                    let path = String::from_utf16_lossy(&name[..length.min(260)]);
                    let file = path.rsplit('\\').next().unwrap_or_default().to_owned();
                    format!("{file}+{:#x}", record.address as usize - module as usize)
                } else {
                    String::new()
                };
                super::record("crash", &format!("Windows {:#010x}", record.code), &place);
            }
        }
        // Windows carries on as it would have (its own report, the end of the program).
        0
    }
    pub(super) fn watch() {
        // SAFETY: the filter is a plain function that lives as long as the program.
        unsafe {
            SetUnhandledExceptionFilter(Some(crashed));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_kept_for_people_and_handed_over_once() {
        let folder = std::env::temp_dir().join(format!("beacon-failures-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        append(
            &folder,
            &line(
                "app",
                "crash",
                "no\tway\nout",
                r"C:\Users\Sam Smith\src\a.rs:4",
            ),
        );
        let reports = unsent(&folder);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].message, "no way out");
        assert_eq!(reports[0].place, r"C:\Users\<user>\src\a.rs:4");
        // Not reached: offered again. Sent: gone, and the log for people stays.
        assert_eq!(unsent(&folder), reports);
        sent(&folder);
        assert!(unsent(&folder).is_empty());
        assert!(folder.join(LOG).exists());
        // A program failing in a circle stops filling the queue.
        for _ in 0..2000 {
            append(&folder, &line("app", "error", "again", "b.rs:1"));
        }
        assert!(size(&folder.join(NEW)) < NEW_MAX + 1024);
        assert!(size(&folder.join(LOG)) < LOG_MAX + 1024);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_message_names_no_file_or_share_but_keeps_the_rest() {
        let message = |text: &str| {
            let line = line("app", "crash", text, "a.rs:1");
            line.split('\t').nth(4).unwrap().to_owned()
        };
        assert_eq!(
            message(r#"cannot open "D:\Clients\Acme Ltd\plan.docx": Access is denied"#),
            r#"cannot open "<path>": Access is denied"#
        );
        assert_eq!(
            message(r"copy failed for \\fileserver\finance\2026 budget.xlsx: in use"),
            "copy failed for <path>: in use"
        );
        assert_eq!(
            message(r#"Os { path: "C:\\Users\\sam\\x.txt" }"#),
            r#"Os { path: "<path>" }"#
        );
        assert_eq!(message(r"\\?\E:\Private\notes.txt was locked"), "<path>");
        assert_eq!(message("D:/Photos/2026/beach.jpg"), "<path>");
        // Ordinary text, times, addresses and source places stay.
        for kept in [
            "index out of bounds: the len is 3 but the index is 7",
            "Windows 0xc0000005",
            "took 12:30 to start",
            "https://example.test/a/b failed",
            "called `Option::unwrap()` on a `None` value",
        ] {
            assert_eq!(message(kept), kept);
        }
        let place = line("app", "crash", "x", r"C:\Users\Sam\src\a.rs:4");
        assert!(place.ends_with("\tC:\\Users\\<user>\\src\\a.rs:4\n"));
        let home = line("app", "crash", "x", "/home/sam/src/a.rs:4");
        assert!(home.ends_with("\t/home/<user>/src/a.rs:4\n"));
    }
}
