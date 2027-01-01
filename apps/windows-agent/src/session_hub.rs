//! The host's end of the conversation with the capture helper (ADR 0059). The helper is headless: it reports what the
//! person must decide and what is being shared, and the host window shows it. This module reads those reports from
//! the helper's stdout, keeps the latest, and writes the person's answers and the heartbeat back to its stdin.
//!
//! Nothing here approves anything. An answer is only a message; the helper decides whether it still applies.
use beacon_remote_session::ui_protocol::{self as wire, Prompt, SessionState, ToHelper, ToHost};
use std::{
    io::{BufRead, Read, Write},
    process::{ChildStdin, ChildStdout},
    sync::{
        atomic::{AtomicIsize, Ordering},
        Arc, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};

/// What the window should show right now.
#[derive(Clone, Default, PartialEq)]
pub struct View {
    /// A request waiting for an answer, and when it was received.
    pub prompt: Option<(Prompt, Instant)>,
    /// A session in progress: the one that drives, or the first.
    pub session: Option<SessionState>,
    /// Everyone connected (ADR 0076), in the order they came, `session` among them.
    pub people: Vec<SessionState>,
}
impl View {
    pub fn active(&self) -> bool {
        self.prompt.is_some() || self.session.is_some()
    }
}

/// One connected person's helper process.
struct Helper {
    number: u32,
    prompt: Option<(Prompt, Instant)>,
    session: Option<SessionState>,
    pipe: Weak<Mutex<ChildStdin>>,
}
/// Every helper counts its own questions from one. On screen each gets a number of its own, so an answer can only
/// reach the person it was given for. The feature relay's stay below the first of these.
const QUESTIONS: u32 = 4096;
fn shown_id(helper: u32, id: u32) -> u32 {
    helper.wrapping_mul(QUESTIONS).wrapping_add(id % QUESTIONS)
}

#[derive(Default)]
struct Hub {
    helpers: Vec<Helper>,
    helper_number: u32,
    #[cfg(test)]
    seeded: Option<View>,
    /// ADR 0068 stage 2: the owner's feature relay, a second, long-lived helper that only ever asks live permission
    /// questions for the one console connection. Kept apart so a desktop session never replaces it.
    relay: Option<Weak<Mutex<ChildStdin>>>,
    relay_prompt: Option<(Prompt, Instant)>,
    relay_generation: u64,
}
static HUB: Mutex<Hub> = Mutex::new(Hub {
    helpers: Vec::new(),
    helper_number: 0,
    #[cfg(test)]
    seeded: None,
    relay: None,
    relay_prompt: None,
    relay_generation: 0,
});

fn hub() -> std::sync::MutexGuard<'static, Hub> {
    HUB.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Starts reading the feature relay's reports. Only its questions are kept; it shares nothing on its own.
pub fn attach_relay(stdout: ChildStdout, pipe: &Arc<Mutex<ChildStdin>>) {
    let generation = {
        let mut hub = hub();
        hub.relay_generation += 1;
        hub.relay_prompt = None;
        hub.relay = Some(Arc::downgrade(pipe));
        hub.relay_generation
    };
    let writer = Arc::downgrade(pipe);
    thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            let read = Read::take(&mut reader, wire::MAX_LINE as u64 + 2).read_line(&mut line);
            if !matches!(read, Ok(count) if count > 0) {
                break;
            }
            if !line.ends_with('\n') {
                if let Some(pipe) = writer.upgrade() {
                    write(&pipe, &ToHelper::Stop);
                }
                break;
            }
            let Ok(message) = wire::parse_to_host(&line) else {
                continue;
            };
            let mut hub = hub();
            if hub.relay_generation != generation {
                return;
            }
            match message {
                ToHost::Prompt(prompt) => hub.relay_prompt = Some((prompt, Instant::now())),
                ToHost::Withdraw { id } => {
                    if hub.relay_prompt.as_ref().is_some_and(|(p, _)| p.id == id) {
                        hub.relay_prompt = None;
                    }
                }
                ToHost::Copies { id, ask } => {
                    drop(hub);
                    copies(&writer, id, ask);
                }
                // A terminal running alone (ADR 0080, item 9): the server is asked on a thread of its own.
                ToHost::TerminalAlone {
                    id,
                    lease,
                    until_ms,
                } => {
                    drop(hub);
                    let writer = writer.clone();
                    thread::spawn(move || {
                        let go_on = crate::terminal_alone::ask(&lease, until_ms);
                        if let Some(pipe) = writer.upgrade() {
                            write(&pipe, &ToHelper::TerminalAlone { id, go_on });
                        }
                    });
                }
                ToHost::TerminalEnded { lease, how, code } => {
                    drop(hub);
                    thread::spawn(move || crate::terminal_alone::ended(&lease, how, code));
                }
                // The relay reports no sharing state of its own.
                ToHost::State(_) | ToHost::Known { .. } => {}
                ToHost::Ended => hub.relay_prompt = None,
            }
        }
        let mut hub = hub();
        if hub.relay_generation == generation {
            hub.relay_prompt = None;
            hub.relay = None;
        }
    });
}

/// Starts reading a new helper's reports, beside those already running. `browser` is the key this session was given
/// for, and whether it is the owner's account.
pub fn attach(stdout: ChildStdout, pipe: &Arc<Mutex<ChildStdin>>, browser: Option<(String, bool)>) {
    let number = {
        let mut hub = hub();
        // Never zero: those numbers are the feature relay's.
        hub.helper_number = hub.helper_number % (u32::MAX / QUESTIONS) + 1;
        let number = hub.helper_number;
        hub.helpers.push(Helper {
            number,
            prompt: None,
            session: None,
            pipe: Arc::downgrade(pipe),
        });
        number
    };
    let writer = Arc::downgrade(pipe);
    thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        loop {
            let mut line = String::new();
            let read = Read::take(&mut reader, wire::MAX_LINE as u64 + 2).read_line(&mut line);
            if !matches!(read, Ok(count) if count > 0) {
                break;
            }
            if !line.ends_with('\n') {
                // A report this long is not ours: end the helper rather than guess.
                if let Some(pipe) = writer.upgrade() {
                    write(&pipe, &ToHelper::Stop);
                }
                break;
            }
            let Ok(message) = wire::parse_to_host(&line) else {
                continue;
            };
            let mut hub = hub();
            let Some(helper) = hub.helpers.iter_mut().find(|h| h.number == number) else {
                return;
            };
            match message {
                ToHost::Prompt(prompt) => helper.prompt = Some((prompt, Instant::now())),
                ToHost::Withdraw { id } => {
                    if helper.prompt.as_ref().is_some_and(|(p, _)| p.id == id) {
                        helper.prompt = None;
                    }
                }
                ToHost::State(state) => {
                    #[cfg(windows)]
                    crate::support_note::saw(&state);
                    helper.session = Some(state);
                }
                ToHost::Copies { id, ask } => {
                    drop(hub);
                    copies(&writer, id, ask);
                }
                ToHost::Known { control } => {
                    if let Some((key, own)) = &browser {
                        crate::known_browsers::remember(key, *own, control);
                    }
                }
                ToHost::Ended => {
                    helper.prompt = None;
                    helper.session = None;
                }
                // Only the owner's feature relay has a terminal.
                ToHost::TerminalAlone { .. } | ToHost::TerminalEnded { .. } => {}
            }
        }
        // The helper is gone: it asks nothing and shares nothing.
        hub().helpers.retain(|helper| helper.number != number);
    });
}

/// The owner pressed Stop in the tray for the terminal that runs alone.
pub fn stop_terminal() {
    let relay = hub().relay.as_ref().and_then(Weak::upgrade);
    if let Some(pipe) = relay {
        write(&pipe, &ToHelper::TerminalStop);
    }
}

/// The owner's page asked about copies to other computers.
fn copies(writer: &Weak<Mutex<ChildStdin>>, id: u32, ask: wire::CopyAsk) {
    let answer = crate::copies::answer(ask);
    if let Some(pipe) = writer.upgrade() {
        write(&pipe, &ToHelper::Copies { id, answer });
    }
}

fn write(pipe: &Mutex<ChildStdin>, message: &ToHelper) {
    if let Ok(mut pipe) = pipe.lock() {
        let _ = pipe
            .write_all(wire::encode(message).as_bytes())
            .and_then(|()| pipe.flush());
    }
}

fn helper_pipes() -> Vec<Arc<Mutex<ChildStdin>>> {
    hub()
        .helpers
        .iter()
        .filter_map(|helper| helper.pipe.upgrade())
        .collect()
}

fn relay_pipe() -> Option<Arc<Mutex<ChildStdin>>> {
    hub().relay.as_ref().and_then(Weak::upgrade)
}

/// The latest reports: one question at a time, a person's before the relay's, and everyone connected.
pub fn view() -> View {
    let hub = hub();
    #[cfg(test)]
    if let Some(view) = &hub.seeded {
        return view.clone();
    }
    let prompt = hub.helpers.iter().find_map(|helper| {
        helper.prompt.clone().map(|(mut prompt, at)| {
            prompt.id = shown_id(helper.number, prompt.id);
            (prompt, at)
        })
    });
    let people: Vec<_> = hub
        .helpers
        .iter()
        .filter_map(|helper| helper.session.clone())
        .collect();
    View {
        prompt: prompt.or_else(|| hub.relay_prompt.clone()),
        session: people
            .iter()
            .find(|person| person.driving)
            .or(people.first())
            .cloned(),
        people,
    }
}

/// A message for every desktop-session helper: Stop, Pause and the rest mean everyone who is connected.
pub fn send(message: &ToHelper) {
    for pipe in helper_pipes() {
        write(&pipe, message);
    }
}

/// The window that shows requests and sessions, for whatever must open attached to it.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
pub fn set_window(window: isize) {
    WINDOW.store(window, Ordering::Release);
}
pub(crate) fn window() -> isize {
    WINDOW.load(Ordering::Acquire)
}

/// The host window's heartbeat, to every helper. The window's own UI thread sends it, so a hung window stops it.
pub fn alive() {
    send(&ToHelper::Alive);
    if let Some(pipe) = relay_pipe() {
        write(&pipe, &ToHelper::Alive);
    }
}

/// The person's answer to the pending request. Decline is `allow: false`.
pub fn answer(id: u32, allow: bool, control: bool, files: bool, recording: bool, audio: bool) {
    reply(ToHelper::Answer {
        id,
        allow,
        control: allow && control,
        files: allow && files,
        recording: allow && recording,
        audio: allow && audio,
        folder: None,
    });
}

/// Allows the pending request, which asked for a folder, with this one.
pub fn allow_folder(id: u32, folder: std::path::PathBuf) {
    reply(ToHelper::Answer {
        id,
        allow: true,
        control: false,
        files: false,
        recording: false,
        audio: false,
        folder: Some(folder),
    });
}

fn reply(mut answer: ToHelper) {
    let ToHelper::Answer { id, allow, .. } = answer else {
        return;
    };
    let for_relay = hub().relay_prompt.as_ref().is_some_and(|(p, _)| p.id == id);
    if for_relay {
        if let Some(pipe) = relay_pipe() {
            // The relay asks only about a feature scope; it never grants control, recording or sound.
            write(
                &pipe,
                &ToHelper::Answer {
                    id,
                    allow,
                    control: false,
                    files: false,
                    recording: false,
                    audio: false,
                    folder: None,
                },
            );
        }
        let mut hub = hub();
        if hub.relay_prompt.as_ref().is_some_and(|(p, _)| p.id == id) {
            hub.relay_prompt = None;
        }
        return;
    }
    // Only the helper that asked exactly this. The request is closed on this side now; a second click cannot answer
    // it again.
    let asked = hub().helpers.iter_mut().find_map(|helper| {
        let (prompt, _) = helper
            .prompt
            .take_if(|(prompt, _)| shown_id(helper.number, prompt.id) == id)?;
        Some((prompt.id, helper.pipe.upgrade()?))
    });
    if let Some((asked, pipe)) = asked {
        if let ToHelper::Answer { id, .. } = &mut answer {
            *id = asked;
        }
        write(&pipe, &answer);
    }
}

/// Shows a made-up state, for the preview test.
#[cfg(test)]
pub(crate) fn seed(view: View) {
    hub().seeded = Some(view);
}

/// How long is left to answer a prompt, from when it arrived.
pub fn time_left(prompt: &(Prompt, Instant)) -> Duration {
    Duration::from_millis(prompt.0.deadline_ms).saturating_sub(prompt.1.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_on_screen_has_a_number_of_its_own() {
        // Two helpers both asking their first question, and the relay's first.
        assert_ne!(shown_id(1, 1), shown_id(2, 1));
        assert!(shown_id(1, 0) >= QUESTIONS);
        assert_eq!(shown_id(3, 7), shown_id(3, 7));
    }

    #[test]
    fn time_left_counts_down_from_when_the_request_arrived() {
        let prompt = Prompt {
            id: 1,
            kind: wire::PromptKind::First,
            controller: "a@example.test".into(),
            session: "S-1".into(),
            display: "Primary display".into(),
            control: false,
            unlimited: false,
            withheld: Vec::new(),
            folder: false,
            detail: String::new(),
            deadline_ms: 5_000,
        };
        let now = Instant::now();
        let left = time_left(&(prompt.clone(), now));
        assert!(left <= Duration::from_secs(5) && left > Duration::from_secs(4));
        let old = (
            prompt,
            now.checked_sub(Duration::from_secs(9)).unwrap_or(now),
        );
        assert!(time_left(&old) <= Duration::from_secs(5));
    }
}
