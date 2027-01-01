//! A terminal that runs on alone after its connection ended (ADR 0080, item 9). The session program keeps the shell; this
//! app holds the computer's key, so it asks the server whether the terminal may go on, tells the server how it ended for
//! the owner's alerts, and shows it in the tray with a Stop. Nothing typed or shown passes through here.
use base64::{engine::general_purpose::STANDARD, Engine};
use beacon_remote_session::ui_protocol::TerminalEnd;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Here {
    machine: String,
    server: reqwest::Url,
    key: SigningKey,
    http: reqwest::blocking::Client,
}
static HERE: OnceLock<Here> = OnceLock::new();
/// When the terminal running alone ends at the latest, and when the session program last asked about it.
static SHOWN: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
/// The session program asks every 15 seconds; after this long without a question there is none.
const SHOWN_FOR: Duration = Duration::from_secs(40);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

pub(crate) fn watch(server: &reqwest::Url, machine: &str, key: &SigningKey) {
    let Ok(http) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return;
    };
    let _ = HERE.set(Here {
        machine: machine.to_owned(),
        server: server.clone(),
        key: key.clone(),
        http,
    });
}

/// What the tray shows: minutes left, while a terminal runs alone.
pub fn shown() -> Option<u64> {
    let shown = SHOWN.lock().ok()?;
    let (until, asked) = (*shown)?;
    (asked.elapsed() < SHOWN_FOR).then(|| until.saturating_sub(now_ms()).div_ceil(60_000))
}

/// The server's answer: may it go on? None when the server could not be asked.
pub(crate) fn ask(lease: &str, until_ms: u64) -> Option<bool> {
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = Some((until_ms, Instant::now()));
    }
    let here = HERE.get()?;
    let (nonce, timestamp) = (uuid::Uuid::new_v4().to_string(), now_ms());
    let message = format!(
        "beacon-remote:terminal-linger:v1\n{}\n{timestamp}\n{nonce}\n{lease}\n{until_ms}",
        here.machine
    );
    let response = here
        .http
        .post(here.server.join("/api/agent/terminal/linger").ok()?)
        .json(&json!({
            "version": 1, "machineId": here.machine, "timestamp": timestamp, "nonce": nonce,
            "lease": lease, "untilMillis": until_ms,
            "signature": STANDARD.encode(here.key.sign(message.as_bytes()).to_bytes()),
        }))
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<serde_json::Value>().ok()?["goOn"].as_bool()
}

/// Tells the server how it ended, for the owner's alerts. Nothing depends on it, so it is not asked again.
pub(crate) fn ended(lease: &str, how: TerminalEnd, code: Option<u32>) {
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = None;
    }
    let Some(here) = HERE.get() else { return };
    let Ok(url) = here.server.join("/api/agent/terminal/ended") else {
        return;
    };
    let (nonce, timestamp) = (uuid::Uuid::new_v4().to_string(), now_ms());
    let said_code = code.map_or_else(|| "none".to_owned(), |code| code.to_string());
    let message = format!(
        "beacon-remote:terminal-ended:v1\n{}\n{timestamp}\n{nonce}\n{lease}\n{}\n{said_code}",
        here.machine,
        how.wire()
    );
    let _ = here
        .http
        .post(url)
        .json(&json!({
            "version": 1, "machineId": here.machine, "timestamp": timestamp, "nonce": nonce,
            "lease": lease, "how": how.wire(), "code": code,
            "signature": STANDARD.encode(here.key.sign(message.as_bytes()).to_bytes()),
        }))
        .send();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_shows_a_terminal_only_while_it_is_asked_about() {
        assert_eq!(shown(), None);
        *SHOWN.lock().unwrap() = Some((now_ms() + 90_000, Instant::now()));
        assert_eq!(shown(), Some(2));
        *SHOWN.lock().unwrap() = Some((now_ms() + 90_000, Instant::now() - SHOWN_FOR));
        assert_eq!(shown(), None);
        // Without a server nothing is asked, and nothing is claimed.
        assert_eq!(
            ask("5f0e3a52-6a11-4f8e-9d55-0c6a6c2b9a10", now_ms() + 60_000),
            None
        );
        assert!(shown().is_some());
        ended(
            "5f0e3a52-6a11-4f8e-9d55-0c6a6c2b9a10",
            TerminalEnd::Stopped,
            None,
        );
        assert_eq!(shown(), None);
    }
}
