//! Pause (ADR 0029): the person at the computer can stop the screen and input at once, without ending
//! the session. One helper process serves one session, so a single flag is enough. The Stop window
//! sets it; capture, input and the signaling notice to the viewer read it.
//!
//! A Windows administrator prompt pauses an attended session by itself (ADR 0096): the person is still there, and
//! nothing of the prompt is shown or can be pressed from afar. A locked computer is not a pause; it ends the session.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static PAUSED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PROMPTS_PAUSE: AtomicBool = AtomicBool::new(false);
static PROMPT_SEEN: Mutex<Option<Instant>> = Mutex::new(None);

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub fn is_paused() -> bool {
    PAUSED.load(Ordering::Acquire) || at_prompt()
}
/// An attended session pauses at Windows' own prompts. The one console connection shows them itself and never asks this.
pub fn prompts_pause() {
    PROMPTS_PAUSE.store(true, Ordering::Release);
}
/// Whether the screen belongs to a Windows prompt right now, on a computer that is in use and not locked.
pub fn at_prompt() -> bool {
    let now = PROMPTS_PAUSE.load(Ordering::Acquire)
        && prompt(
            crate::capture::desktop_receives_input(),
            crate::capture::session_unlocked,
        );
    if now {
        if let Ok(mut seen) = PROMPT_SEEN.lock() {
            *seen = Some(Instant::now());
        }
    }
    now
}
/// At a prompt, or one closed within the last second: a capture that failed because of it may start again.
pub fn settling() -> bool {
    at_prompt()
        || PROMPT_SEEN
            .lock()
            .is_ok_and(|seen| seen.is_some_and(|at| at.elapsed() < Duration::from_secs(1)))
}
fn prompt(own_desktop: bool, unlocked: impl Fn() -> bool) -> bool {
    !own_desktop && unlocked()
}
/// Sets the state the host window asked for.
pub fn set(on: bool) {
    if on != PAUSED.load(Ordering::Acquire) {
        toggle();
    }
}
/// Returns the new state.
pub fn toggle() -> bool {
    let paused = !PAUSED.fetch_xor(true, Ordering::AcqRel);
    if paused {
        GENERATION.fetch_add(1, Ordering::AcqRel);
    }
    paused
}

#[cfg(test)]
mod tests {
    use super::prompt;

    #[test]
    fn a_prompt_pauses_and_a_locked_computer_does_not() {
        assert!(!prompt(true, || true), "the person's own desktop");
        assert!(prompt(false, || true), "an administrator prompt");
        assert!(!prompt(false, || false), "locked: the session ends instead");
    }
}
