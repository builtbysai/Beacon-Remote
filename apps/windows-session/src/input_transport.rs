//! One ordered, bounded input channel per freshly approved controller.
use crate::channel::Channel;
use crate::{input::WindowsInput, renewal::remaining};
use beacon_remote_core::{ControlledDesktop, Input};
use serde::Deserialize;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use webrtc::data_channel::DataChannelEvent;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    version: u8,
    session_id: String,
    lease_id: String,
    sequence: u64,
    input: Input,
}
pub struct Authority {
    pub last_activity: Arc<AtomicU64>,
    pub session: String,
    pub display_id: Option<String>,
    pub deadline: Option<Instant>,
    pub epoch: Instant,
    pub lease: Arc<AtomicU64>,
    pub session_active: Arc<AtomicBool>,
    pub peer_active: Arc<AtomicBool>,
    pub connected: Arc<AtomicBool>,
    pub viewer_generation: Arc<AtomicU64>,
    pub generation: u64,
    pub end_session_on_input_loss: bool,
    /// Set when control ended only because the viewer is gone: the session waits for the same viewer (ADR 0021).
    pub viewer_lost: Arc<AtomicBool>,
    /// This computer finds its own way back to the server, so the server's silence is a wait too, not an end. Nothing
    /// is served meanwhile: that needs a fresh word from the server either way.
    pub returns: bool,
    /// The one console connection (ADR 0068) goes on through the lock screen, so its tools wait there and carry on once
    /// the owner's desktop is unlocked. Anywhere else, losing the desktop ends them.
    pub waits_for_unlock: bool,
}
impl Authority {
    /// The end of control always stops the picture. The session goes on only when nothing but the viewer is missing.
    fn end_input(&self) {
        if self.end_session_on_input_loss {
            if !self.viewer_lost.load(Ordering::Acquire) {
                self.session_active.store(false, Ordering::Release);
            }
            self.peer_active.store(false, Ordering::Release);
        }
    }
    /// Whether everything on this computer still stands: the approval, the server's word and a desktop in use.
    fn only_viewer_missing(&self) -> bool {
        self.session_active.load(Ordering::Acquire)
            && self.deadline.is_none_or(|end| Instant::now() < end)
            && (self.returns
                || remaining(
                    self.lease.load(Ordering::Acquire),
                    self.epoch.elapsed().as_millis() as u64,
                )
                .is_some())
            && (crate::capture::desktop_receives_input() || crate::pause::at_prompt())
    }
    fn note_lost_viewer(&self) {
        if self.only_viewer_missing() {
            self.viewer_lost.store(true, Ordering::Release);
        }
    }
    /// Whether anything may be served now: the connection holds and the desktop is in use. For the one connection that
    /// means unlocked: a UAC prompt does not interrupt its tools, as it does not interrupt the programs running there.
    pub fn live(&self) -> bool {
        self.holds()
            && if self.waits_for_unlock {
                crate::capture::session_unlocked()
            } else {
                crate::capture::desktop_receives_input()
            }
    }
    /// Whether it is over for good; when neither live nor ended, nothing is served for now: the desktop is locked, or
    /// the one connection has not been renewed for a moment (a busy computer) and goes on once it is.
    pub fn ended(&self) -> bool {
        if self.waits_for_unlock {
            let silent = (self.epoch.elapsed().as_millis() as u64)
                .saturating_sub(self.lease.load(Ordering::Acquire));
            !self.stands() || silent >= LONGEST_SILENCE_MS
        } else {
            // An administrator prompt is a pause (ADR 0096); losing the desktop to anything else ends it.
            !self.live() && !(self.holds() && crate::pause::at_prompt())
        }
    }
    fn holds(&self) -> bool {
        self.stands()
            && remaining(
                self.lease.load(Ordering::Acquire),
                self.epoch.elapsed().as_millis() as u64,
            )
            .is_some()
    }
    fn stands(&self) -> bool {
        self.session_active.load(Ordering::Acquire)
            && self.peer_active.load(Ordering::Acquire)
            && self.connected.load(Ordering::Acquire)
            && self.viewer_generation.load(Ordering::Acquire) == self.generation
            && self.deadline.is_none_or(|end| Instant::now() < end)
    }
}
/// How long the one console connection may go without a renewal before its tools end instead of waiting.
const LONGEST_SILENCE_MS: u64 = 20_000;
#[cfg(test)]
#[test]
fn a_moment_without_renewal_stops_the_tools_but_does_not_end_them() {
    let authority = |silent: u64, waits_for_unlock| Authority {
        last_activity: Arc::default(),
        session: "test".into(),
        display_id: None,
        deadline: None,
        epoch: Instant::now() - Duration::from_millis(silent + 1),
        lease: Arc::new(AtomicU64::new(1)),
        session_active: Arc::new(AtomicBool::new(true)),
        peer_active: Arc::new(AtomicBool::new(true)),
        connected: Arc::new(AtomicBool::new(true)),
        viewer_generation: Arc::new(AtomicU64::new(1)),
        generation: 1,
        end_session_on_input_loss: false,
        viewer_lost: Arc::default(),
        returns: false,
        waits_for_unlock,
    };
    let stalled = authority(5_000, true);
    assert!(!stalled.live() && !stalled.ended());
    stalled.lease.store(5_000, Ordering::Release);
    assert!(!stalled.ended());
    assert!(authority(LONGEST_SILENCE_MS, true).ended());
    // Everywhere else a lapse ends them.
    assert!(authority(5_000, false).ended());
    // The connection itself being over ends them at once.
    let over = authority(0, true);
    over.session_active.store(false, Ordering::Release);
    assert!(over.ended());
}
#[cfg(test)]
#[test]
fn only_a_lost_viewer_leaves_the_session_standing() {
    let authority = |ends: bool| Authority {
        last_activity: Arc::default(),
        session: "test".into(),
        display_id: None,
        deadline: None,
        epoch: Instant::now() - Duration::from_millis(10),
        lease: Arc::new(AtomicU64::new(1)),
        session_active: Arc::new(AtomicBool::new(true)),
        peer_active: Arc::new(AtomicBool::new(true)),
        connected: Arc::new(AtomicBool::new(false)),
        viewer_generation: Arc::new(AtomicU64::new(1)),
        generation: 1,
        end_session_on_input_loss: ends,
        viewer_lost: Arc::default(),
        returns: false,
        waits_for_unlock: false,
    };
    let session = |a: &Authority| a.session_active.load(Ordering::Acquire);
    let picture = |a: &Authority| a.peer_active.load(Ordering::Acquire);
    // The picture always stops with control; the approval stays only for a viewer that is gone.
    let gone = authority(true);
    gone.viewer_lost.store(true, Ordering::Release);
    gone.end_input();
    assert!(session(&gone) && !picture(&gone));
    let broken = authority(true);
    broken.end_input();
    assert!(!session(&broken) && !picture(&broken));
    // Stopped there, out of time, or without the server's word: never "only the viewer".
    let stopped = authority(true);
    stopped.session_active.store(false, Ordering::Release);
    let mut late = authority(true);
    late.deadline = Some(Instant::now() - Duration::from_millis(1));
    let mut silent = authority(true);
    silent.epoch = Instant::now() - Duration::from_secs(5);
    let mut returning = authority(true);
    returning.epoch = silent.epoch;
    returning.returns = true;
    assert!(!returning.live(), "nothing is served without a fresh word");
    for ended in [stopped, late, silent] {
        ended.note_lost_viewer();
        assert!(!ended.viewer_lost.load(Ordering::Acquire));
    }
}
struct EndAuthority<'a>(&'a Authority);
impl Drop for EndAuthority<'_> {
    fn drop(&mut self) {
        self.0.end_input();
    }
}
pub fn start(channel: Arc<dyn Channel>, authority: Authority) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let result = run(channel.clone(), &authority).await;
        // Cleanup is owned by run's ControlledDesktop drop. A viewer whose line was lost may come back to the same
        // approval while the server holds the session; every other end of control ends the session.
        authority.end_input();
        if !authority.end_session_on_input_loss {
            let _ = tokio::time::timeout(Duration::from_millis(500), channel.close()).await;
        }
        if result.is_err() {
            println!("Control stopped: invalid input, expired authority or unavailable desktop.");
        }
    })
}
async fn run(channel: Arc<dyn Channel>, authority: &Authority) -> Result<(), ()> {
    let display = crate::capture::display(authority.display_id.as_deref()).map_err(|_| ())?;
    let geometry = serde_json::json!({"type":"display", "id":display.id,"width":display.width,"height":display.height});
    let mut desktop = ControlledDesktop::new(WindowsInput::new(display));
    // Declared after the desktop so it revokes capture/transport before any
    // bounded backend destructor waits for a temporarily blocked release.
    let _end_authority = EndAuthority(authority);
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut opened = false;
    let mut sequence = None;
    let mut rate_start = Instant::now();
    let mut messages = 0;
    let mut last_message = Instant::now();
    let mut last_clipboard: Option<Instant> = None;
    // A viewer that goes quiet (a network blip, a phone stalling during a full-screen change) has its
    // held keys and buttons released at once, but its control continues if it comes back soon.
    let mut quiet = false;
    let mut drove = false;
    let mut was_paused = false;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                // Before channel opening allow ICE setup; after opening, any loss
                // of input authority releases held state, without waiting for input.
                if !authority.session_active.load(Ordering::Acquire) || !authority.peer_active.load(Ordering::Acquire) || authority.deadline.is_some_and(|end| Instant::now() >= end) || (opened && (authority.ended() || last_message.elapsed() >= Duration::from_secs(30))) { authority.note_lost_viewer(); return Ok(()); }
                if opened && !quiet && last_message.elapsed() >= Duration::from_millis(1500) {
                    desktop.release_held();
                    quiet = true;
                }
                // What could not be let go at a Windows prompt is let go right after it.
                let paused = crate::pause::is_paused();
                if was_paused && !paused {
                    desktop.release_held();
                }
                was_paused = paused;
                // Control moved to someone else: nothing may stay pressed on their desktop.
                if drove && !crate::driver::is_driving() {
                    desktop.release_held();
                }
                drove = crate::driver::is_driving();
                if opened {
                    let Some(lifetime) = remaining(authority.lease.load(Ordering::Acquire), authority.epoch.elapsed().as_millis() as u64) else { authority.note_lost_viewer(); return Ok(()); };
                    desktop.renew(&authority.session, &authority.session, lifetime, Instant::now()).map_err(|_| ())?;
                }
            }
            event = channel.poll() => match event {
                Some(DataChannelEvent::OnOpen) => {
                    if authority.ended() { return Err(()); }
                    let lifetime = remaining(authority.lease.load(Ordering::Acquire), authority.epoch.elapsed().as_millis() as u64).ok_or(())?;
                    desktop.start(authority.session.clone(), authority.session.clone(), lifetime, Instant::now()).map_err(|_| ())?;
                    tokio::time::timeout(Duration::from_millis(500), channel.send_text(&geometry.to_string())).await.map_err(|_| ())?.map_err(|_| ())?;
                    opened = true;
                    last_message = Instant::now();
                }
                Some(DataChannelEvent::OnMessage(message)) => {
                    if opened && authority.ended() { authority.note_lost_viewer(); return Ok(()); }
                    if !opened || !message.is_string || message.data.len() > 2048 { return Err(()); }
                    if rate_start.elapsed() >= Duration::from_secs(1) { rate_start = Instant::now(); messages = 0; }
                    messages += 1;
                    last_message = Instant::now();
                    quiet = false;
                    if messages > 500 { return Err(()); }
                    let body: Envelope = serde_json::from_slice(&message.data).map_err(|_| ())?;
                    if body.version != 1 || body.session_id != authority.session || body.lease_id != authority.session || body.sequence > 9_007_199_254_740_991 || sequence.is_some_and(|last| body.sequence <= last) { return Err(()); }
                    sequence = Some(body.sequence);
                    // While sharing is paused nothing is injected and nothing stays pressed.
                    if crate::pause::is_paused() {
                        desktop.release_held();
                        continue;
                    }
                    // Someone else drives (ADR 0076): only the sign of life counts.
                    if !crate::driver::is_driving() {
                        continue;
                    }
                    desktop.input(&body.session_id, &body.lease_id, &body.input, Instant::now()).or_else(|_| {
                        // A prompt came up under this very press.
                        if crate::pause::at_prompt() { Ok(()) } else { Err(()) }
                    })?;
                    if !matches!(body.input, Input::KeepAlive) {
                        authority.last_activity.store(authority.epoch.elapsed().as_millis() as u64,Ordering::Release);
                    }
                    // A clipboard read is answered only after the lease check above, at most once a second.
                    if matches!(body.input, Input::ClipboardRead) && last_clipboard.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                        last_clipboard = Some(Instant::now());
                        // Off means no viewer reads the clipboard at all (ADR 0060).
                        let reply = match crate::clipboard::mode() {
                            crate::clipboard::Mode::Off => serde_json::json!({"type":"clipboard","text":"","truncated":false,"unavailable":true,"reason":"off"}),
                            _ => match crate::clipboard::read_text() {
                            Some(clip) => serde_json::json!({"type":"clipboard","text":clip.text,"truncated":clip.truncated}),
                            None => serde_json::json!({"type":"clipboard","text":"","truncated":false,"unavailable":true}),
                            },
                        };
                        tokio::time::timeout(Duration::from_millis(500), channel.send_text(&reply.to_string())).await.map_err(|_| ())?.map_err(|_| ())?;
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => { authority.note_lost_viewer(); return Ok(()); }
                _ => {},
            }
        }
    }
}
