//! Stay reachable while plugged in (ADR 0127): when the owner turned it on for this computer and it runs on mains power,
//! the app keeps the computer from falling asleep by itself, so it can be reached with its screen off. On battery it does
//! nothing. Windows takes the request back by itself when the app ends; Sleep, a closed lid and a critical battery win.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

static WANTED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// How soon being plugged in or unplugged is noticed.
const LOOK_EVERY: Duration = Duration::from_secs(20);

/// Whether the request is held, from the owner's choice and the power source. Unknown power counts as battery.
pub fn holds(wanted: bool, mains: Option<bool>) -> bool {
    wanted && mains == Some(true)
}

/// Whether the computer runs on mains power; None when Windows cannot say.
fn on_mains() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    match status.ACLineStatus {
        1 => Some(true),
        0 => Some(false),
        _ => None,
    }
}

/// The owner's choice, as the server last said it. Starts the watch the first time.
pub fn want(on: bool) {
    WANTED.store(on, Ordering::Release);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    thread::spawn(|| {
        let mut held: Option<beacon_remote_session::awake::Awake> = None;
        loop {
            let hold = holds(WANTED.load(Ordering::Acquire), on_mains());
            if hold != held.is_some() {
                held = hold.then(beacon_remote_session::awake::Awake::working);
            }
            thread::sleep(LOOK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_only_when_chosen_and_plugged_in() {
        assert!(holds(true, Some(true)));
        assert!(!holds(true, Some(false)));
        assert!(!holds(true, None));
        assert!(!holds(false, Some(true)));
    }
}
