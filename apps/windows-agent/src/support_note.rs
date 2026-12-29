//! What happened during temporary support, told to the person when it ends (ADR 0106). It is made on this computer from
//! what its own sharing window shows, kept only in the private support folder, and gone with it. No file names.
use beacon_remote_session::ui_protocol::SessionState;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// One connection of a helper.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Visit {
    session: String,
    who: String,
    from: u64,
    to: u64,
    control: bool,
    recorded: bool,
    received: u32,
    sent: u32,
    allowed: Vec<String>,
}

/// More connections than this in one support session are counted, not described, so the file stays small.
const MOST: usize = 50;
static VISITS: Mutex<Option<Vec<Visit>>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    // `data` always goes at the end, whatever else the person keeps.
    Some(crate::support::root()?.join("data").join("note.json"))
}
fn stored() -> Vec<Visit> {
    path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|now| now.as_secs())
        .unwrap_or(0)
}

/// A helper's report from the sharing program. Only temporary support keeps a note.
pub fn saw(state: &SessionState) {
    if !crate::support::is_temporary() {
        return;
    }
    let mut visits = VISITS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let visits = visits.get_or_insert_with(stored);
    if follow(visits, state, now()) {
        // Written when something is new, so it survives a crash of this window.
        if let (Some(path), Ok(bytes)) = (path(), serde_json::to_vec(visits)) {
            let _ = fs::write(path, bytes);
        }
    }
}

/// Adds a report. True when there is something new worth writing down; the time alone counts once a minute.
fn follow(visits: &mut Vec<Visit>, state: &SessionState, now: u64) -> bool {
    if !state.connected || !state.desktop {
        return false;
    }
    let known = visits
        .iter()
        .rposition(|visit| visit.session == state.session && visit.who == state.controller);
    let index = match known {
        Some(index) => index,
        None if visits.len() >= MOST => return false,
        None => {
            visits.push(Visit {
                session: state.session.clone(),
                who: state.controller.clone(),
                from: now,
                to: now,
                ..Visit::default()
            });
            visits.len() - 1
        }
    };
    let visit = &mut visits[index];
    let before = visit.clone();
    visit.to = visit.to.max(now);
    visit.control |= state.control;
    visit.recorded |= state.recording_active;
    visit.received = visit.received.max(state.received);
    visit.sent = visit.sent.max(state.sent);
    let mut allow = |on: bool, word: &str| {
        if on && !visit.allowed.iter().any(|known| known == word) {
            visit.allowed.push(word.to_owned());
        }
    };
    allow(state.files, "files");
    allow(state.audio, "sound");
    allow(state.recording, "recording");
    for word in &state.more {
        allow(true, word);
    }
    known.is_none()
        || Visit {
            to: before.to,
            ..visit.clone()
        } != before
        || visit.to / 60 != before.to / 60
}

/// The note, or none when nobody connected.
pub fn text() -> Option<String> {
    let visits = VISITS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .unwrap_or_else(stored);
    write(&visits)
}

fn length(seconds: u64) -> String {
    match seconds / 60 {
        0 => "under a minute".into(),
        1 => "1 minute".into(),
        minutes if minutes < 60 => format!("{minutes} minutes"),
        minutes => format!("{} h {} min", minutes / 60, minutes % 60),
    }
}
fn files(count: u32) -> String {
    match count {
        1 => "1 file".into(),
        count => format!("{count} files"),
    }
}

fn write(visits: &[Visit]) -> Option<String> {
    let mut people: Vec<&str> = Vec::new();
    for visit in visits {
        if !people.contains(&visit.who.as_str()) {
            people.push(&visit.who);
        }
    }
    let parts: Vec<String> = people
        .iter()
        // The window is small; further people are counted below.
        .take(3)
        .map(|who| {
            let theirs: Vec<&Visit> = visits.iter().filter(|visit| visit.who == *who).collect();
            let time = theirs.iter().map(|visit| visit.to - visit.from).sum();
            let mut lines = vec![format!(
                "{who} saw your screen{}: {}.",
                if theirs.iter().any(|visit| visit.control) {
                    " and could control it"
                } else {
                    ""
                },
                length(time)
            )];
            let received: u32 = theirs.iter().map(|visit| visit.received).sum();
            let sent: u32 = theirs.iter().map(|visit| visit.sent).sum();
            if received > 0 {
                lines.push(format!(
                    "{} came to this computer, in Downloads\\Beacon Remote.",
                    files(received)
                ));
            }
            if sent > 0 {
                lines.push(format!("{} went to them.", files(sent)));
            }
            if theirs.iter().any(|visit| visit.recorded) {
                lines.push("They recorded the screen.".into());
            }
            let mut allowed: Vec<&str> = Vec::new();
            for word in theirs.iter().flat_map(|visit| &visit.allowed) {
                if !allowed.contains(&word.as_str()) {
                    allowed.push(word);
                }
            }
            if !allowed.is_empty() {
                lines.push(format!("You also allowed: {}.", allowed.join(", ")));
            }
            lines.join("\n")
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut text = parts.join("\n\n");
    if people.len() > 3 {
        text.push_str(&format!("\n\nAnd {} more.", people.len() - 3));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> SessionState {
        SessionState {
            controller: "helper@example.test".into(),
            session: "S-1A2B".into(),
            desktop: true,
            connected: true,
            ..Default::default()
        }
    }

    #[test]
    fn nobody_connected_means_no_note() {
        let mut visits = Vec::new();
        let waiting = SessionState {
            connected: false,
            ..state()
        };
        assert!(!follow(&mut visits, &waiting, 100));
        assert_eq!(write(&visits), None);
    }

    #[test]
    fn what_was_used_stays_in_the_note_after_it_is_turned_off() {
        let mut visits = Vec::new();
        assert!(follow(&mut visits, &state(), 600));
        assert!(!follow(&mut visits, &state(), 601));
        let busy = SessionState {
            control: true,
            files: true,
            recording_active: true,
            received: 2,
            sent: 1,
            ..state()
        };
        assert!(follow(&mut visits, &busy, 660));
        // Everything is taken back, and later the same helper connects again.
        assert!(follow(&mut visits, &state(), 720));
        let again = SessionState {
            session: "S-3C4D".into(),
            received: 1,
            ..state()
        };
        assert!(follow(&mut visits, &again, 1000));
        assert!(follow(&mut visits, &again, 1060));
        assert_eq!(
            write(&visits).unwrap(),
            "helper@example.test saw your screen and could control it: 3 minutes.\n\
             3 files came to this computer, in Downloads\\Beacon Remote.\n\
             1 file went to them.\n\
             They recorded the screen.\n\
             You also allowed: files."
        );
    }

    #[test]
    fn each_person_has_their_own_part() {
        let mut visits = Vec::new();
        follow(&mut visits, &state(), 0);
        let other = SessionState {
            controller: "second@example.test".into(),
            ..state()
        };
        follow(&mut visits, &other, 30);
        assert_eq!(
            write(&visits).unwrap(),
            "helper@example.test saw your screen: under a minute.\n\n\
             second@example.test saw your screen: under a minute."
        );
    }
}
