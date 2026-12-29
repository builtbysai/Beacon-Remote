//! Tells the owner's phone that a program here asks something while nobody is at the computer (ADR 0103): a message box
//! that came up after the last key or mouse movement and has been waiting for a minute.
//!
//! Only its program's name and its title are told, never what it says. Nothing here answers it: the owner does, over
//! their own connection. A key or a mouse movement means that somebody has seen it, here or from afar.
use crate::HostError;
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    System::{
        SystemInformation::GetTickCount,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, IsWindowEnabled, LASTINPUTINFO},
        WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GetClassNameW, GetWindowLongPtrW, GetWindowTextW,
            GetWindowThreadProcessId, IsWindowVisible, GWL_STYLE, WS_THICKFRAME,
        },
    },
};

const UNANSWERED: Duration = Duration::from_secs(60);
/// The server forgets one it has not heard of for 30 seconds.
const REPEAT: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(2);

/// Whether a window that has been open this long waits for somebody who is not there.
fn unseen(open: Duration, idle: Duration) -> bool {
    open >= UNANSWERED && idle >= open
}

/// A title may name a file or a folder; then it stays here.
fn title_to_tell(title: &str) -> String {
    if title.contains(['\\', '/']) {
        String::new()
    } else {
        crate::signin_prompt::line(title)
    }
}

/// A message box has a few buttons and nothing to type into or choose from. Those that have are file dialogs, settings
/// and installers, which wait without asking.
#[derive(Default)]
struct Parts {
    buttons: u32,
    other: bool,
}
impl Parts {
    fn add(&mut self, class: &str) {
        match class.to_ascii_lowercase().as_str() {
            "button" => self.buttons += 1,
            "static" | "directuihwnd" | "ctrlnotifysink" | "syslink" | "scrollbar" => {}
            _ => self.other = true,
        }
    }
    fn asks(&self) -> bool {
        !self.other && (1..=4).contains(&self.buttons)
    }
}

unsafe fn class(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0);
    String::from_utf16_lossy(&name[..length as usize])
}

fn questions() -> Vec<isize> {
    unsafe extern "system" fn part(window: HWND, parts: LPARAM) -> i32 {
        if IsWindowVisible(window) != 0 {
            (*(parts as *mut Parts)).add(&class(window));
        }
        1
    }
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> i32 {
        if IsWindowVisible(window) == 0
            || IsWindowEnabled(window) == 0
            || GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_THICKFRAME != 0
            || class(window) != "#32770"
        {
            return 1;
        }
        let mut parts = Parts::default();
        EnumChildWindows(window, Some(part), std::ptr::from_mut(&mut parts) as LPARAM);
        if parts.asks() {
            (*(found as *mut Vec<isize>)).push(window as isize);
        }
        1
    }
    let mut found = Vec::new();
    // SAFETY: both callbacks run only during these calls, with the values they are given.
    unsafe {
        EnumWindows(Some(each), std::ptr::from_mut(&mut found) as LPARAM);
    }
    found
}

fn idle() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: Windows fills the structure, whose size it is told.
    unsafe {
        if GetLastInputInfo(&mut last) == 0 {
            return Duration::ZERO;
        }
        Duration::from_millis(u64::from(GetTickCount().wrapping_sub(last.dwTime)))
    }
}

/// What a program calls itself, else its file's name.
fn program_name(path: &Path) -> String {
    described(path)
        .filter(|name| !name.trim().is_empty())
        .or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .unwrap_or_default()
}
fn described(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the values Windows points to lie inside `data`, which outlives them, and are as long as it says.
    unsafe {
        let size = GetFileVersionInfoSizeW(file.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let ask = |name: &str| {
            let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let (mut value, mut length) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(data.as_ptr().cast(), name.as_ptr(), &mut value, &mut length) != 0
                && !value.is_null()
                && length > 0)
                .then_some((value.cast::<u16>(), length as usize))
        };
        let (language, bytes) = ask("\\VarFileInfo\\Translation")?;
        if bytes < 4 {
            return None;
        }
        let (language, page) = (language.read_unaligned(), language.add(1).read_unaligned());
        let (text, length) = ask(&format!(
            "\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription"
        ))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        Some(text.trim_end_matches('\0').to_owned())
    }
}

/// The program's name and the window's title, or nothing for Beacon's own windows: those are told in their own way.
fn describe(window: isize) -> Option<(String, String)> {
    let window = window as HWND;
    // SAFETY: a window that is gone by now only makes these calls fail.
    let (path, title) = unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        let mut path = vec![0u16; 1024];
        let mut length = path.len() as u32;
        if handle.is_null()
            || QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length) == 0
        {
            length = 0;
        }
        if !handle.is_null() {
            CloseHandle(handle);
        }
        let mut title = [0u16; 256];
        let words = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32).max(0);
        (
            std::path::PathBuf::from(String::from_utf16_lossy(&path[..length as usize])),
            String::from_utf16_lossy(&title[..words as usize]),
        )
    };
    if path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("beacon-remote"))
    {
        return None;
    }
    Some((
        crate::signin_prompt::line(&program_name(&path)),
        title_to_tell(&title),
    ))
}

struct Told {
    window: isize,
    id: String,
    program: String,
    title: String,
    at: Instant,
}

fn message(machine: &str, timestamp: u64, nonce: &str, told: Option<&Told>) -> String {
    let said = told.map_or_else(
        || "none".to_owned(),
        |told| format!("{}\n{}\n{}", told.id, told.program, told.title),
    );
    format!("beacon-remote:program-question:v1\n{machine}\n{timestamp}\n{nonce}\n{said}")
}

pub(crate) fn watch(
    client: reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: String,
    key: SigningKey,
    cancel: Arc<AtomicBool>,
) -> Result<(), HostError> {
    let route = server.join("/api/agent/question")?;
    let report = move |told: Option<&Told>| -> Result<(), HostError> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let nonce = uuid::Uuid::new_v4().to_string();
        let signature = key.sign(message(&machine, timestamp, &nonce, told).as_bytes());
        client
            .post(route.clone())
            .timeout(Duration::from_secs(5))
            .json(&serde_json::json!({
                "version": 1, "machineId": machine, "timestamp": timestamp, "nonce": nonce,
                "prompt": told.map(|told| serde_json::json!({
                    "id": told.id, "program": told.program, "publisher": told.title,
                })),
                "signature": STANDARD.encode(signature.to_bytes()),
            }))
            .send()?
            .error_for_status()?;
        Ok(())
    };
    std::thread::Builder::new()
        .name("question-watch".into())
        .spawn(move || {
            let mut open: HashMap<isize, Instant> = HashMap::new();
            let mut told: Option<Told> = None;
            while !cancel.load(Ordering::Acquire) {
                std::thread::sleep(LOOK);
                // Only the owner's unattended connection can answer it.
                let access = crate::local_access();
                let now = if access.trusted && access.allow_control {
                    questions()
                } else {
                    Vec::new()
                };
                open.retain(|window, _| now.contains(window));
                for window in now {
                    open.entry(window).or_insert_with(Instant::now);
                }
                let idle = idle();
                let waits = |window: &isize| {
                    open.get(window)
                        .is_some_and(|since| unseen(since.elapsed(), idle))
                };
                if let Some(one) = &mut told {
                    if !waits(&one.window) {
                        if report(None).is_ok() {
                            told = None;
                        }
                    } else if one.at.elapsed() >= REPEAT {
                        one.at = Instant::now();
                        let _ = report(Some(one));
                    }
                    continue;
                }
                let next = open.keys().find(|window| waits(window)).copied();
                if let Some((window, (program, title))) =
                    next.and_then(|window| Some((window, describe(window)?)))
                {
                    let one = Told {
                        window,
                        id: uuid::Uuid::new_v4().to_string(),
                        program,
                        title,
                        at: Instant::now(),
                    };
                    // Kept even if this did not arrive: the next time says it again.
                    let _ = report(Some(&one));
                    told = Some(one);
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_question_nobody_has_seen_is_told() {
        let s = Duration::from_secs;
        assert!(!unseen(s(59), s(400)), "not waiting long enough");
        assert!(unseen(s(60), s(400)));
        assert!(
            !unseen(s(300), s(100)),
            "somebody was here since it came up"
        );
    }
    #[test]
    fn a_message_box_is_told_from_other_windows_by_its_parts() {
        let asks = |classes: &[&str]| {
            let mut parts = Parts::default();
            classes.iter().for_each(|class| parts.add(class));
            parts.asks()
        };
        assert!(asks(&["Static", "Static", "Button", "Button"]));
        assert!(asks(&["DirectUIHWND", "CtrlNotifySink", "Button"]));
        assert!(!asks(&["Static"]), "nothing to answer");
        assert!(!asks(&["Button", "Edit"]), "a form");
        assert!(!asks(&["Button", "Button", "msctls_progress32"]));
        assert!(!asks(&["Button"; 5]), "settings");
    }
    #[test]
    fn a_title_with_a_path_stays_here() {
        assert_eq!(title_to_tell("Save changes?"), "Save changes?");
        assert_eq!(title_to_tell(r"C:\Users\me\letter.txt"), "");
    }
    #[test]
    fn a_program_is_called_what_it_calls_itself() {
        let windows = std::env::var("SystemRoot").unwrap();
        let name = program_name(&Path::new(&windows).join("System32\\cmd.exe"));
        assert!(name.len() > 3 && name != "cmd", "{name}");
        assert_eq!(program_name(Path::new("Z:\\none\\Tool.exe")), "Tool");
    }
}
