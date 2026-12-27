//! Sending this computer's crashes and errors to its server (ADR 0085). What is written down is in
//! `beacon_remote_core::failures`; it names no person, computer or content, and neither does the request.
use beacon_remote_core::failures;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(5 * 60);
/// At most this many in one go; the server takes ten a minute.
const AT_ONCE: usize = 8;

/// The programs a person runs. The sign-in service names its own protected folder (`watch_in`).
pub fn watch() {
    // The service's own commands write to its folder, which they only know later.
    let service = std::env::args()
        .nth(1)
        .is_some_and(|command| command.starts_with("signin-"));
    if let (false, Some(folder)) = (service, failures::user_folder()) {
        failures::watch("app", folder);
    }
}
pub(crate) fn watch_in(folder: PathBuf) {
    failures::watch("sign-in", folder);
}

/// Sends what is waiting in `folder`, now and every few minutes, until `stop`.
pub(crate) fn keep_sending(server: reqwest::Url, folder: PathBuf, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("error-reports".into())
        .spawn(move || {
            let Ok(client) = crate::client() else { return };
            while !stop.load(Ordering::Acquire) {
                send(&client, &server, &folder);
                crate::pause(&stop, EVERY);
            }
        });
}

fn send(client: &reqwest::blocking::Client, server: &reqwest::Url, folder: &std::path::Path) {
    let reports = failures::unsent(folder);
    if reports.is_empty() {
        failures::sent(folder);
        return;
    }
    let Ok(address) = server.join("/api/error-reports") else {
        return;
    };
    for report in reports.into_iter().take(AT_ONCE) {
        let sent = client
            .post(address.clone())
            .json(
                &serde_json::json!({"source":report.source,"kind":report.kind,"build":report.build,
                "message":report.message,"place":report.place}),
            )
            .send();
        // Not reachable: all of it again later (one counted twice does no harm). A refusal is final.
        match sent {
            Ok(response) if !response.status().is_server_error() => {}
            _ => return,
        }
    }
    failures::sent(folder);
}
