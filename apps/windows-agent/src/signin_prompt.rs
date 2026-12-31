//! Tells the owner's phone that Windows asks for permission here (ADR 0103).
//!
//! The service looks once a second whether Windows' own prompt is up on its owner's unlocked desktop. One that nobody
//! answered for a few seconds is reported with what it says about the program. That is read by a short-lived helper on
//! the prompt's desktop, which only reads. Nothing here answers a prompt: the owner does, over their own connection.

use crate::{signin_worker, HostError};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Security::{IsWellKnownSid, WinLocalSystemSid, PSID},
    System::RemoteDesktop::{WTSEnumerateProcessesW, WTSFreeMemory, WTS_PROCESS_INFOW},
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
};

/// Someone at the computer answers sooner; their phone need not ring for it.
const UNANSWERED: Duration = Duration::from_secs(8);
/// The server forgets a prompt it has not heard of for 30 seconds.
const REPEAT: Duration = Duration::from_secs(10);
/// What the server takes, in its own count (UTF-16 units).
const MOST: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Said {
    program: String,
    publisher: String,
}

/// The process that shows Windows' prompt on this console: Windows' own, running as the system. A program of that name
/// started by a person is not one.
fn prompt_process(console: u32) -> Option<u32> {
    // SAFETY: the list below hands over a valid account id.
    processes(console, "consent.exe", |sid| unsafe {
        IsWellKnownSid(sid, WinLocalSystemSid) != 0
    })
    .first()
    .copied()
}
/// The programs called `name` in a Windows session, of an account that `accept` takes.
pub(crate) fn processes(session: u32, name: &str, accept: impl Fn(PSID) -> bool) -> Vec<u32> {
    let mut list: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows fills `list` with `count` entries, which are read before they are freed.
    unsafe {
        if WTSEnumerateProcessesW(std::ptr::null_mut(), 0, 1, &mut list, &mut count) == 0 {
            return Vec::new();
        }
        let found = std::slice::from_raw_parts(list, count as usize)
            .iter()
            .filter(|process| {
                process.SessionId == session
                    && !process.pUserSid.is_null()
                    && !process.pProcessName.is_null()
                    && name_is(process.pProcessName, name)
                    && accept(process.pUserSid)
            })
            .map(|process| process.ProcessId)
            .collect();
        WTSFreeMemory(list.cast());
        found
    }
}
unsafe fn name_is(text: *const u16, name: &str) -> bool {
    let mut length = 0;
    while length < 260 && *text.add(length) != 0 {
        length += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(text, length)).eq_ignore_ascii_case(name)
}

/// One line of at most `MOST` units, as the server takes it.
pub(crate) fn line(text: &str) -> String {
    let mut units = 0;
    text.chars()
        .filter(|c| !c.is_control())
        .take_while(|c| {
            units += c.len_utf16();
            units <= MOST
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Windows' prompt puts its question, the program and its publisher below each other, in this order in every language.
fn said(tree: &Value) -> Option<Said> {
    let children = tree["children"].as_array()?;
    let texts: Vec<&str> = children
        .iter()
        .filter(|child| child["role"] == "text")
        .filter_map(|child| child["name"].as_str())
        .collect();
    if let [_, program, publisher, ..] = texts[..] {
        return Some(Said {
            program: line(program),
            publisher: line(publisher),
        });
    }
    children.iter().find_map(said)
}

/// `beacon-remote-agent signin-prompt <machine> <console> <process>`, started only by the service below. Says what the
/// prompt says, as JSON, to the pipe it was given.
pub(crate) fn run(arguments: &[String]) -> Result<(), HostError> {
    let [_, _, machine, console, process] = arguments else {
        return Err("Invalid prompt reader invocation".into());
    };
    let (console, process) = (console.parse()?, process.parse::<u32>()?);
    signin_worker::enter_prompt_desktop(machine, console)?;
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        for window in windows_of(process) {
            let read = beacon_remote_session::ui_tree::read_window(window);
            if let Some(said) = read.ok().and_then(|(tree, _)| said(&tree)) {
                print!("{}", serde_json::json!([said.program, said.publisher]));
                return Ok(());
            }
        }
        if Instant::now() >= end {
            return Err("The prompt could not be read".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
fn windows_of(process: u32) -> Vec<isize> {
    struct Search(u32, Vec<isize>);
    unsafe extern "system" fn each(window: HWND, search: LPARAM) -> i32 {
        let search = &mut *(search as *mut Search);
        let mut owner = 0;
        GetWindowThreadProcessId(window, &mut owner);
        if owner == search.0 && IsWindowVisible(window) != 0 {
            search.1.push(window as isize);
        }
        1
    }
    let mut search = Search(process, Vec::new());
    // SAFETY: the callback runs only during this call, with the search it is given.
    unsafe {
        EnumWindows(Some(each), std::ptr::from_mut(&mut search) as LPARAM);
    }
    search.1
}

fn describe(machine: &str, console: u32, process: u32) -> Result<Said, HostError> {
    let answer = signin_worker::ask_helper(
        machine,
        console,
        &format!("signin-prompt {machine} {console} {process}"),
    )?;
    let [program, publisher] = serde_json::from_slice::<[String; 2]>(&answer)?;
    // What a program calls itself is shown to a person, so it is cut again on this side.
    Ok(Said {
        program: line(&program),
        publisher: line(&publisher),
    })
}

fn message(machine: &str, timestamp: u64, nonce: &str, prompt: Option<&(String, Said)>) -> String {
    let said = prompt.map_or_else(
        || "none".to_owned(),
        |(id, said)| format!("{id}\n{}\n{}", said.program, said.publisher),
    );
    format!("beacon-remote:signin-prompt:v1\n{machine}\n{timestamp}\n{nonce}\n{said}")
}

struct Reporter {
    http: reqwest::blocking::Client,
    server: reqwest::Url,
    machine: String,
    key: SigningKey,
}
impl Reporter {
    fn report(&self, prompt: Option<&(String, Said)>) -> Result<(), HostError> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let nonce = uuid::Uuid::new_v4().to_string();
        let message = message(&self.machine, timestamp, &nonce, prompt);
        self.http
            .post(self.server.join("/api/signin/prompt")?)
            .json(&serde_json::json!({
                "version": 1, "machineId": self.machine, "timestamp": timestamp, "nonce": nonce,
                "prompt": prompt.map(|(id, said)| serde_json::json!({
                    "id": id, "program": said.program, "publisher": said.publisher,
                })),
                "signature": STANDARD.encode(self.key.sign(message.as_bytes()).to_bytes()),
            }))
            .send()?
            .error_for_status()?;
        Ok(())
    }
}

/// What the watcher does next.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// Up long enough: say so, or say it again.
    Tell,
    /// The one that was told is gone.
    Gone,
}
fn step(up: Option<Duration>, told: Option<Duration>) -> Step {
    match (up, told) {
        (None, Some(_)) => Step::Gone,
        (Some(up), None) if up >= UNANSWERED => Step::Tell,
        (Some(_), Some(since)) if since >= REPEAT => Step::Tell,
        _ => Step::Nothing,
    }
}

pub(crate) fn watch(
    server: reqwest::Url,
    machine: String,
    key: SigningKey,
    owner: String,
    stop: Arc<AtomicBool>,
) -> Result<(), HostError> {
    let reporter = Reporter {
        http: reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
        server,
        machine,
        key,
    };
    std::thread::Builder::new()
        .name("prompt-watch".into())
        .spawn(move || {
            let mut up: Option<(u32, Instant)> = None;
            let mut told: Option<((String, Said), Instant)> = None;
            while !stop.load(Ordering::Acquire) {
                let now = signin_worker::owner_console(&owner)
                    .filter(|_| !crate::offline::chosen_by(&owner))
                    .and_then(|console| prompt_process(console).map(|process| (console, process)));
                if up.map(|(process, _)| process) != now.map(|(_, process)| process) {
                    up = now.map(|(_, process)| (process, Instant::now()));
                    // Another prompt right after the last one is a new one.
                    if up.is_some() && told.is_some() && reporter.report(None).is_ok() {
                        told = None;
                    }
                }
                match step(
                    up.map(|(_, since)| since.elapsed()),
                    told.as_ref().map(|(_, at)| at.elapsed()),
                ) {
                    Step::Nothing => {}
                    Step::Gone => {
                        if reporter.report(None).is_ok() {
                            told = None;
                        }
                    }
                    Step::Tell => {
                        if let Some((console, process)) = now {
                            let prompt =
                                told.take().map(|(prompt, _)| prompt).unwrap_or_else(|| {
                                    let said = describe(&reporter.machine, console, process)
                                        .unwrap_or_else(|error| {
                                            crate::signin_endpoint::diag(
                                                &reporter.machine,
                                                &format!(
                                                    "a Windows prompt is up; its text: {error}"
                                                ),
                                            );
                                            Said::default()
                                        });
                                    (uuid::Uuid::new_v4().to_string(), said)
                                });
                            // Kept even if this did not arrive: the next time says it again.
                            let _ = reporter.report(Some(&prompt));
                            told = Some((prompt, Instant::now()));
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_program_and_publisher_are_found_by_their_place_and_kept_to_one_line() {
        let text = |name: &str| json!({"role": "text", "name": name, "children": []});
        // As Windows 11 shows it.
        let tree = json!({"role": "window", "children": [
            text("User Account Control"),
            {"role": "button", "name": "Close", "children": []},
            {"role": "pane", "children": [
                text("Do you want to allow this app to make changes to your device?"),
                text("Setup\r\nfor everyone"),
                text("Verified publisher: Example Ltd"),
                {"role": "link", "name": "Show more details", "children": [text("Show more details")]},
            ]},
            {"role": "button", "name": "Yes", "children": []},
        ]});
        assert_eq!(
            said(&tree),
            Some(Said {
                program: "Setupfor everyone".into(),
                publisher: "Verified publisher: Example Ltd".into()
            })
        );
        assert_eq!(
            said(&json!({"role": "window", "children": [text("a"), text("b")]})),
            None
        );
        // The server counts UTF-16 units.
        assert_eq!(line(&"😀".repeat(100)).encode_utf16().count(), MOST);
    }

    #[test]
    fn a_prompt_is_told_once_it_was_left_alone_then_repeated_and_taken_back() {
        let s = |seconds| Some(Duration::from_secs(seconds));
        assert_eq!(step(None, None), Step::Nothing);
        assert_eq!(step(s(7), None), Step::Nothing);
        assert_eq!(step(s(8), None), Step::Tell);
        assert_eq!(step(s(12), s(4)), Step::Nothing);
        assert_eq!(step(s(18), s(10)), Step::Tell);
        assert_eq!(step(None, s(1)), Step::Gone);
    }

    #[test]
    fn what_is_signed_is_what_the_server_checks() {
        let prompt = (
            "id".to_owned(),
            Said {
                program: "Setup".into(),
                publisher: "Example".into(),
            },
        );
        assert_eq!(
            message("m", 5, "n", Some(&prompt)),
            "beacon-remote:signin-prompt:v1\nm\n5\nn\nid\nSetup\nExample"
        );
        assert_eq!(
            message("m", 5, "n", None),
            "beacon-remote:signin-prompt:v1\nm\n5\nn\nnone"
        );
    }
}
