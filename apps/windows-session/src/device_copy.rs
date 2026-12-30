//! One attempt at a copy from this computer to another of the same person (ADR 0119).
//!
//! The app that holds the computer's key starts this program and stays its only contact: an order comes in on the first
//! line, then what the other computer said; out go messages for the other computer and how far the copy is. The app
//! passes those through the server. This program never learns the computer's key, and trusts the other side only once
//! its proof fits the key in the order. A broken connection ends the attempt; the part stays, and the next one carries on.
use crate::{
    channel::{rtc, Channel},
    files::{Incoming, Outgoing, Refusal},
    media::{now_millis, validate_ice_servers, IceServer},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use beacon_remote_core::{
    device_link::{Link, Side},
    peer_identity::{self as identity, Delegation, WireProof},
};
use bytes::BytesMut;
use rtc::{
    ice::mdns::MulticastDnsMode,
    peer_connection::configuration::setting_engine::SettingEngineBuilder,
};
use serde::{Deserialize, Serialize};
use std::{
    io::BufRead,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceCandidateInit, RTCIceServer, RTCPeerConnectionIceEvent, RTCPeerConnectionState,
        RTCSessionDescription,
    },
    runtime::TokioRuntime,
};

type Error = Box<dyn std::error::Error + Send + Sync>;

const CHANNEL: &str = "beacon-copy-v1";
/// Nothing at all for this long, and the attempt is over.
const SILENT: Duration = Duration::from_secs(30);
/// How long a side waits for the other to hang up after the last word.
const LAST_WORD: Duration = Duration::from_secs(3);
/// The other computer comes within this time once it was seen, or the attempt is over.
const MEETING: Duration = Duration::from_secs(45);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Order {
    /// The copy's random number, from the owner's page.
    link: String,
    /// Whether this computer has the file.
    sends: bool,
    /// The other computer's public key, from the owner's page.
    other_key: String,
    /// A key for this attempt only, and the computer's word for it.
    session_key: String,
    delegation_end: u64,
    delegation: String,
    /// The file, or the folder it goes into.
    path: PathBuf,
    /// What the file was when the copy began: the sender's size and time, the receiver's size.
    mark: Option<String>,
    /// The name it got, when it had arrived already and only the other side does not know.
    finished: Option<String>,
    /// It was stopped while no attempt was going: only take away what arrived.
    #[serde(default)]
    discard: bool,
}

/// From the app, one a line.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Heard {
    #[serde(default)]
    messages: Vec<String>,
    #[serde(default)]
    ice_servers: Vec<IceServer>,
    /// The person stopped it, here or on the page.
    #[serde(default)]
    stop: bool,
}

/// To the app, one a line.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Event {
    /// For the other computer.
    Say {
        text: String,
    },
    /// To be handed in with the next attempt.
    Mark {
        mark: String,
    },
    /// What the sender calls the file.
    Named {
        name: String,
        size: u64,
    },
    Progress {
        sent: u64,
        size: u64,
    },
    /// The whole file is here, under this name. Said before the sender hears it: whatever happens to the line now, it
    /// is not copied a second time.
    Kept {
        name: String,
    },
    Done {
        name: String,
    },
    /// Over for good.
    Ended {
        reason: &'static str,
    },
    /// This attempt broke; another one may carry on.
    Again,
}

/// Between the two computers, before they are connected.
#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Greeting {
    Hello { nonce: String },
    Offer { sdp: String, proof: WireProof },
    Answer { sdp: String, proof: WireProof },
    Ice { candidate: RTCIceCandidateInit },
}

/// Between them afterwards, beside the file's bytes.
#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Word {
    File {
        name: String,
        size: u64,
    },
    From {
        offset: u64,
        sha256: String,
    },
    /// The bytes that are there are not the file's: from the beginning.
    Fresh,
    End {
        sha256: String,
    },
    Done {
        name: String,
    },
    No {
        reason: String,
    },
}

struct Handler {
    candidates: mpsc::Sender<RTCIceCandidateInit>,
    channels: mpsc::Sender<Arc<dyn DataChannel>>,
    lost: mpsc::Sender<()>,
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        if let Ok(mut candidate) = event.candidate.to_json() {
            if !candidate.candidate.is_empty() {
                candidate.sdp_mid = None;
                candidate.sdp_mline_index = Some(0);
                let _ = self.candidates.try_send(candidate);
            }
        }
    }
    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        let _ = self.channels.try_send(channel);
    }
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if matches!(
            state,
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
        ) {
            let _ = self.lost.try_send(());
        }
    }
}

/// Why an attempt stopped.
enum Stop {
    Again,
    Ended(&'static str),
}
impl<E: Into<Error>> From<E> for Stop {
    fn from(_: E) -> Self {
        Self::Again
    }
}

pub fn run() -> Result<(), Error> {
    let mut input = std::io::stdin().lock();
    let mut line = String::new();
    input.read_line(&mut line)?;
    let order: Order = serde_json::from_str(&line)?;
    line.clear();
    drop(input);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let (tell_heard, heard) = mpsc::channel(32);
    // The app going away ends this program, and so does closing its line.
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Some(heard) = line.ok().and_then(|line| serde_json::from_str(&line).ok()) else {
                break;
            };
            if tell_heard.blocking_send(heard).is_err() {
                break;
            }
        }
    });
    let (events, mut told) = mpsc::channel::<Event>(64);
    let printer = std::thread::spawn(move || {
        while let Some(event) = told.blocking_recv() {
            println!("{}", serde_json::to_string(&event).unwrap_or_default());
        }
    });
    runtime.block_on(attempt(order, heard, events));
    let _ = printer.join();
    Ok(())
}

pub async fn attempt(order: Order, heard: mpsc::Receiver<Heard>, events: mpsc::Sender<Event>) {
    let stopped = match connect(&order, heard, &events).await {
        Ok(event) => event,
        Err(Stop::Again) => Event::Again,
        Err(Stop::Ended(reason)) => {
            if !order.sends {
                crate::files::discard_copy(&order.path, &order.link);
            }
            Event::Ended { reason }
        }
    };
    let _ = events.send(stopped).await;
}

async fn say(events: &mpsc::Sender<Event>, greeting: &Greeting) -> Result<(), Stop> {
    events
        .send(Event::Say {
            text: serde_json::to_string(greeting)?,
        })
        .await?;
    Ok(())
}

async fn connect(
    order: &Order,
    mut heard: mpsc::Receiver<Heard>,
    events: &mpsc::Sender<Event>,
) -> Result<Event, Stop> {
    if order.discard {
        return Err(Stop::Ended("stopped"));
    }
    let bad = Stop::Ended("order");
    let Ok(other_key) = identity::public_key(&order.other_key) else {
        return Err(bad);
    };
    let Some(session_key) = identity::secret_from_text(&order.session_key) else {
        return Err(bad);
    };
    let delegation = Delegation {
        session_id: order.link.clone(),
        session_key: identity::public_key_text(&session_key),
        expires_at_ms: order.delegation_end,
    };
    let link = Link {
        id: &order.link,
        attempt: 0,
        side: if order.sends {
            Side::Sends
        } else {
            Side::Receives
        },
        other_key: &other_key,
    };
    // The source is looked at first: without it there is nothing to meet for.
    let mut source = if order.sends {
        Some(open_source(order, events).await?)
    } else {
        None
    };
    let nonce = URL_SAFE_NO_PAD.encode(uuid::Uuid::new_v4().as_bytes());
    say(
        events,
        &Greeting::Hello {
            nonce: nonce.clone(),
        },
    )
    .await?;

    let (candidates, mut own) = mpsc::channel(64);
    let (channels, mut opened) = mpsc::channel(1);
    let (lost_now, mut lost) = mpsc::channel(1);
    let mut peer: Option<Arc<dyn PeerConnection>> = None;
    let mut channel: Option<Arc<dyn Channel>> = None;
    let mut copying: Option<tokio::task::JoinHandle<Result<Event, Stop>>> = None;
    let mut line: Option<Arc<dyn Channel>> = None;
    let mut early = Vec::new();
    let mut agreed = false;
    let until = tokio::time::Instant::now() + MEETING;
    let make = |servers: Vec<IceServer>| {
        let handler = Handler {
            candidates: candidates.clone(),
            channels: channels.clone(),
            lost: lost_now.clone(),
        };
        async move {
            validate_ice_servers(&order.link, "all", &servers)?;
            let config = RTCConfigurationBuilder::new()
                .with_ice_servers(
                    servers
                        .into_iter()
                        .map(|server| RTCIceServer {
                            urls: server.urls,
                            username: server.username.unwrap_or_default(),
                            credential: server.credential.unwrap_or_default(),
                        })
                        .collect(),
                )
                .build();
            let peer = PeerConnectionBuilder::new()
                .with_configuration(config)
                .with_runtime(Arc::new(TokioRuntime))
                .with_handler(Arc::new(handler))
                .with_setting_engine(
                    SettingEngineBuilder::new()
                        .with_multicast_dns_mode(MulticastDnsMode::Disabled)
                        .build(),
                )
                .with_udp_addrs(vec!["0.0.0.0:0".to_owned()])
                .build()
                .await?;
            Ok::<Arc<dyn PeerConnection>, Error>(Arc::new(peer))
        }
    };
    let mut servers = Vec::new();
    let result = 'meeting: loop {
        tokio::select! {
            _ = tokio::time::sleep_until(until), if copying.is_none() => break 'meeting Err(Stop::Again),
            done = async { copying.as_mut().expect("asked only then").await }, if copying.is_some() => {
                break 'meeting done.unwrap_or(Err(Stop::Again));
            }
            _ = lost.recv() => break 'meeting match &mut copying {
                // The other side hangs up when it has heard the last word: this one may be just about to end well.
                Some(copying) => match tokio::time::timeout(LAST_WORD, copying).await {
                    Ok(Ok(result)) => result,
                    _ => Err(Stop::Again),
                },
                None => Err(Stop::Again),
            },
            Some(candidate) = own.recv() => say(events, &Greeting::Ice { candidate }).await?,
            // The receiving side gets the channel the sending side made.
            Some(made) = opened.recv() => {
                if channel.is_none() && made.label().await.is_ok_and(|label| label == CHANNEL) {
                    channel = Some(rtc(made));
                }
            }
            next = heard.recv() => {
                let Some(next) = next else { break 'meeting Err(Stop::Again) };
                if next.stop {
                    // The other side learns it over the proven line, if there is one.
                    if let Some(line) = &line {
                        let _ = word(line, &Word::No { reason: "stopped".into() }).await;
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                    break 'meeting Err(Stop::Ended("stopped"));
                }
                if !next.ice_servers.is_empty() { servers = next.ice_servers; }
                for text in next.messages {
                    match serde_json::from_str::<Greeting>(&text)? {
                        Greeting::Hello { nonce: theirs } if order.sends && peer.is_none() => {
                            let made = make(std::mem::take(&mut servers)).await?;
                            channel = Some(rtc(made.create_data_channel(CHANNEL, None).await?));
                            made.set_local_description(made.create_offer(None).await?).await?;
                            let sdp = made.local_description().await.ok_or("No offer")?.sdp;
                            let proof = link
                                .show(&session_key, &delegation, &order.delegation, &sdp, &theirs, now_millis()?)
                                .ok_or("No proof")?;
                            say(events, &Greeting::Offer { sdp, proof }).await?;
                            peer = Some(made);
                        }
                        // The receiver answers under the nonce the sender chose: it came first.
                        Greeting::Hello { nonce: theirs } if !order.sends && early.is_empty() => {
                            early.push(theirs);
                        }
                        Greeting::Offer { sdp, proof } if !order.sends && peer.is_none() => {
                            let theirs = early.pop().ok_or("No greeting")?;
                            let now = now_millis()?;
                            if link.check(&proof, &sdp, &nonce, now).is_err() {
                                break 'meeting Err(refused(&link, &proof, now));
                            }
                            let made = make(std::mem::take(&mut servers)).await?;
                            made.set_remote_description(RTCSessionDescription::offer(sdp)?).await?;
                            made.set_local_description(made.create_answer(None).await?).await?;
                            let sdp = made.local_description().await.ok_or("No answer")?.sdp;
                            let proof = link
                                .show(&session_key, &delegation, &order.delegation, &sdp, &theirs, now_millis()?)
                                .ok_or("No proof")?;
                            say(events, &Greeting::Answer { sdp, proof }).await?;
                            peer = Some(made);
                            agreed = true;
                        }
                        Greeting::Answer { sdp, proof } if order.sends && !agreed => {
                            let now = now_millis()?;
                            if link.check(&proof, &sdp, &nonce, now).is_err() {
                                break 'meeting Err(refused(&link, &proof, now));
                            }
                            peer.as_ref().ok_or("Too early")?
                                .set_remote_description(RTCSessionDescription::answer(sdp)?).await?;
                            agreed = true;
                        }
                        Greeting::Ice { candidate } if agreed => {
                            if let Some(peer) = &peer { peer.add_ice_candidate(candidate).await?; }
                        }
                        _ => break 'meeting Err(Stop::Again),
                    }
                }
            }
        }
        if agreed && copying.is_none() {
            if let Some(channel) = channel.take() {
                line = Some(channel.clone());
                let events = events.clone();
                copying = Some(match source.take() {
                    Some(source) => tokio::spawn(send(channel, source, events)),
                    None => tokio::spawn(receive(
                        channel,
                        order.path.clone(),
                        order.link.clone(),
                        order.mark.clone(),
                        order.finished.clone(),
                        events,
                    )),
                });
            }
        }
    };
    if let Some(copying) = copying {
        copying.abort();
    }
    if let Some(peer) = peer {
        let _ = tokio::time::timeout(Duration::from_secs(2), peer.close()).await;
    }
    result
}

/// The right computer may still be answering an earlier attempt, after one of the two began again.
fn refused(link: &Link<'_>, proof: &identity::WireProof, now: u64) -> Stop {
    if link.is_the_other(proof, now) {
        Stop::Again
    } else {
        Stop::Ended("stranger")
    }
}

async fn open_source(order: &Order, events: &mpsc::Sender<Event>) -> Result<Outgoing, Stop> {
    let mark = std::fs::metadata(&order.path)
        .and_then(|now| {
            let time = now.modified()?.duration_since(std::time::UNIX_EPOCH);
            Ok(format!(
                "{}-{}",
                now.len(),
                time.map_or(0, |time| time.as_nanos())
            ))
        })
        .map_err(|_| Stop::Ended("source"))?;
    match &order.mark {
        Some(before) if *before != mark => return Err(Stop::Ended("changed")),
        Some(_) => {}
        None => events.send(Event::Mark { mark }).await?,
    }
    Outgoing::open(&order.path).map_err(|_| Stop::Ended("source"))
}

/// The last word must arrive before this side goes away: the other side hangs up when it has it.
async fn last_word(channel: &Arc<dyn Channel>, last: &Word) -> Result<(), Stop> {
    word(channel, last).await?;
    let _ = tokio::time::timeout(LAST_WORD, async {
        while let Some(event) = channel.poll().await {
            if matches!(event, DataChannelEvent::OnClose | DataChannelEvent::OnError) {
                break;
            }
        }
    })
    .await;
    Ok(())
}

async fn word(channel: &Arc<dyn Channel>, word: &Word) -> Result<(), Stop> {
    channel.send_text(&serde_json::to_string(word)?).await?;
    Ok(())
}

/// Tells the app how far it is, once a second at most.
struct Progress {
    events: mpsc::Sender<Event>,
    size: u64,
    told: Instant,
}
impl Progress {
    fn at(&mut self, sent: u64) {
        if self.told.elapsed() >= Duration::from_secs(1) {
            self.told = Instant::now();
            // A full line to the app must not hold up the copy.
            let _ = self.events.try_send(Event::Progress {
                sent,
                size: self.size,
            });
        }
    }
}

/// Reasons the other side may give. Anything else it says is shown as no reason at all.
fn known(reason: &str) -> &'static str {
    [
        "size", "name", "disk", "full", "changed", "damaged", "source", "stopped",
    ]
    .into_iter()
    .find(|known| *known == reason)
    .unwrap_or("refused")
}

async fn send(
    channel: Arc<dyn Channel>,
    mut source: Outgoing,
    events: mpsc::Sender<Event>,
) -> Result<Event, Stop> {
    let mut progress = Progress {
        events,
        size: source.size,
        told: Instant::now(),
    };
    let (mut streaming, mut full) = (false, false);
    loop {
        tokio::select! {
            event = tokio::time::timeout(SILENT, channel.poll()) => match event?.ok_or("closed")? {
                DataChannelEvent::OnOpen => {
                    channel.set_buffered_amount_low_threshold(256 * 1024).await?;
                    channel.set_buffered_amount_high_threshold(1024 * 1024).await?;
                    word(&channel, &Word::File { name: source.name.clone(), size: source.size }).await?;
                }
                DataChannelEvent::OnBufferedAmountHigh => full = true,
                DataChannelEvent::OnBufferedAmountLow => full = false,
                DataChannelEvent::OnMessage(message) if message.is_string => {
                    match serde_json::from_slice::<Word>(&message.data)? {
                        Word::From { offset, sha256 } if !streaming => {
                            if source.restart_at(offset, Some(&sha256), || true).is_err() {
                                source.restart_at(0, None, || true).map_err(|_| Stop::Ended("source"))?;
                                word(&channel, &Word::Fresh).await?;
                            }
                            streaming = true;
                        }
                        Word::Done { name } => return Ok(Event::Done { name }),
                        Word::No { reason } => return Err(Stop::Ended(known(&reason))),
                        _ => return Err(Stop::Again),
                    }
                }
                DataChannelEvent::OnMessage(_) | DataChannelEvent::OnClose | DataChannelEvent::OnError => {
                    return Err(Stop::Again);
                }
                _ => {}
            },
            _ = tokio::task::yield_now(), if streaming && !full => {
                match source.next_chunk() {
                    Ok(Some(bytes)) => {
                        channel.send(BytesMut::from(&bytes[..])).await?;
                        progress.at(source.sent());
                    }
                    Ok(None) => {
                        streaming = false;
                        let Ok(sha256) = source.digest() else {
                            word(&channel, &Word::No { reason: "changed".into() }).await?;
                            return Err(Stop::Ended("changed"));
                        };
                        word(&channel, &Word::End { sha256 }).await?;
                    }
                    Err(_) => {
                        word(&channel, &Word::No { reason: "source".into() }).await?;
                        return Err(Stop::Ended("source"));
                    }
                }
            }
        }
    }
}

async fn receive(
    channel: Arc<dyn Channel>,
    folder: PathBuf,
    copy: String,
    mut mark: Option<String>,
    finished: Option<String>,
    events: mpsc::Sender<Event>,
) -> Result<Event, Stop> {
    let mut incoming: Option<Incoming> = None;
    let mut progress = Progress {
        events: events.clone(),
        size: 0,
        told: Instant::now(),
    };
    let refuse = |reason: &'static str| {
        let channel = channel.clone();
        async move {
            let reason = reason.to_owned();
            let _ = last_word(&channel, &Word::No { reason }).await;
        }
    };
    loop {
        match tokio::time::timeout(SILENT, channel.poll())
            .await?
            .ok_or("closed")?
        {
            DataChannelEvent::OnMessage(message) if message.is_string => {
                match serde_json::from_slice::<Word>(&message.data)? {
                    Word::File { name, size } if incoming.is_none() => {
                        if let Some(name) = finished {
                            last_word(&channel, &Word::Done { name: name.clone() }).await?;
                            return Ok(Event::Done { name });
                        }
                        let now = size.to_string();
                        if mark.as_ref().is_some_and(|before| *before != now) {
                            refuse("changed").await;
                            return Err(Stop::Ended("changed"));
                        }
                        let part = match Incoming::of_copy(&folder, &name, size, &copy) {
                            Ok(part) => part,
                            Err(refusal) => {
                                refuse(why(&refusal)).await;
                                return Err(Stop::Ended(why(&refusal)));
                            }
                        };
                        if mark.is_none() {
                            events.send(Event::Mark { mark: now.clone() }).await?;
                            mark = Some(now);
                        }
                        progress.size = size;
                        events.send(Event::Named { name, size }).await?;
                        let (offset, sha256) = part.resume_point();
                        word(&channel, &Word::From { offset, sha256 }).await?;
                        incoming = Some(part);
                    }
                    Word::Fresh => {
                        incoming.as_mut().ok_or("no file")?.start_over()?;
                    }
                    Word::End { sha256 } => {
                        match incoming.take().ok_or("no file")?.finish(&sha256) {
                            Ok(name) => {
                                events.send(Event::Kept { name: name.clone() }).await?;
                                let _ = last_word(&channel, &Word::Done { name: name.clone() }).await;
                                return Ok(Event::Done { name });
                            }
                            Err(_) => {
                                refuse("damaged").await;
                                return Err(Stop::Ended("damaged"));
                            }
                        }
                    }
                    Word::No { reason } => return Err(Stop::Ended(known(&reason))),
                    _ => return Err(Stop::Again),
                }
            }
            DataChannelEvent::OnMessage(message) => {
                let part = incoming.as_mut().ok_or("no file")?;
                if part.write(&message.data).is_err() {
                    refuse("disk").await;
                    return Err(Stop::Ended("disk"));
                }
                progress.at(part.written());
            }
            DataChannelEvent::OnClose | DataChannelEvent::OnError => return Err(Stop::Again),
            _ => {}
        }
    }
}

fn why(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::Full => "full",
        Refusal::TooLarge => "size",
        Refusal::Name => "name",
        _ => "disk",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const STRANGER: Event = Event::Ended { reason: "stranger" };
    const LINK: &str = "3b0c1b54-6f7e-4a53-9f58-0d6c1c1f0a11";

    fn key(seed: u8) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
    }
    fn order(link: &str, me: u8, other: u8, sends: bool, path: &Path) -> Order {
        let session = key(me + 100);
        let end = now_millis().unwrap() + 60 * 60_000;
        let (_, delegation) = identity::delegate(&key(me), &session, link, end).unwrap();
        Order {
            link: link.into(),
            sends,
            other_key: identity::public_key_text(&key(other)),
            session_key: identity::secret_text(&session),
            delegation_end: end,
            delegation,
            path: path.into(),
            mark: None,
            finished: None,
            discard: false,
        }
    }
    fn folder() -> PathBuf {
        let path = std::env::temp_dir().join(format!("beacon-copy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// Both computers and the server between them, which only passes on what they say. Whoever meets a stranger
    /// says so at once; the stranger would wait in vain.
    async fn meet(one: Order, two: Order) -> (Vec<Event>, Vec<Event>) {
        let (to_one, one_hears) = mpsc::channel(64);
        let (to_two, two_hears) = mpsc::channel(64);
        let (one_says, mut from_one) = mpsc::channel(64);
        let (two_says, mut from_two) = mpsc::channel(64);
        let tasks = [
            tokio::spawn(attempt(one, one_hears, one_says)),
            tokio::spawn(attempt(two, two_hears, two_says)),
        ];
        let (mut first, mut second) = (Vec::new(), Vec::new());
        let (mut one_open, mut two_open) = (true, true);
        let pass = |text: String| Heard {
            messages: vec![text],
            ice_servers: vec![],
            stop: false,
        };
        while one_open || two_open {
            tokio::select! {
                event = from_one.recv(), if one_open => match event {
                    Some(Event::Say { text }) => { let _ = to_two.send(pass(text)).await; }
                    Some(event) => {
                        if event == STRANGER { tasks[1].abort(); }
                        first.push(event);
                    }
                    None => one_open = false,
                },
                event = from_two.recv(), if two_open => match event {
                    Some(Event::Say { text }) => { let _ = to_one.send(pass(text)).await; }
                    Some(event) => {
                        if event == STRANGER { tasks[0].abort(); }
                        second.push(event);
                    }
                    None => two_open = false,
                },
            }
        }
        (first, second)
    }
    fn last(events: &[Event]) -> &Event {
        events.last().expect("something was said")
    }
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_file_goes_straight_to_the_other_computer_and_replaces_nothing() {
        let (from, to) = (folder(), folder());
        let bytes: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(from.join("plan.txt"), &bytes).unwrap();
        std::fs::write(to.join("plan.txt"), b"mine").unwrap();
        let (sent, got) = meet(
            order(LINK, 1, 2, true, &from.join("plan.txt")),
            order(LINK, 2, 1, false, &to),
        )
        .await;
        let done = Event::Done {
            name: "plan (1).txt".into(),
        };
        assert_eq!((last(&sent), last(&got)), (&done, &done));
        assert_eq!(names(&to), ["plan (1).txt", "plan.txt"]);
        assert_eq!(std::fs::read(to.join("plan (1).txt")).unwrap(), bytes);
        assert!(got.contains(&Event::Named {
            name: "plan.txt".into(),
            size: 3_000_000,
        }));
        assert!(got.contains(&Event::Kept {
            name: "plan (1).txt".into(),
        }));
        // The sender did not hear that it arrived: told again, and nothing is copied twice.
        let mut again = order(LINK, 2, 1, false, &to);
        again.finished = Some("plan (1).txt".into());
        let (sent, _) = meet(order(LINK, 1, 2, true, &from.join("plan.txt")), again).await;
        assert_eq!(last(&sent), &done);
        assert_eq!(names(&to).len(), 2);
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn both_sides_hear_every_time_that_it_arrived() {
        let (from, to) = (folder(), folder());
        for n in 0..12u32 {
            let name = format!("{n}.bin");
            std::fs::write(from.join(&name), vec![7; (n * 9_000) as usize]).unwrap();
            let began = Instant::now();
            let (sent, got) = meet(
                order(LINK, 1, 2, true, &from.join(&name)),
                order(LINK, 2, 1, false, &to),
            )
            .await;
            let done = Event::Done { name };
            assert_eq!((last(&sent), last(&got)), (&done, &done), "copy {n}");
            assert!(began.elapsed() < Duration::from_secs(8), "copy {n} waited");
        }
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn only_the_computer_in_the_order_gets_or_gives_a_file() {
        let (from, to) = (folder(), folder());
        std::fs::write(from.join("plan.txt"), b"secret").unwrap();
        // The receiver is not the one the sender's order names.
        let (sent, _) = meet(
            order(LINK, 1, 2, true, &from.join("plan.txt")),
            order(LINK, 3, 1, false, &to),
        )
        .await;
        assert_eq!(last(&sent), &STRANGER);
        // The sender is not the one the receiver's order names.
        let (_, got) = meet(
            order(LINK, 3, 2, true, &from.join("plan.txt")),
            order(LINK, 2, 1, false, &to),
        )
        .await;
        assert_eq!(last(&got), &STRANGER);
        assert!(names(&to).is_empty());
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }

    /// One of the two was closed and opened again: what the other still says was meant for the attempt before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_late_word_from_the_right_computer_ends_only_this_attempt() {
        let (from, to) = (folder(), folder());
        std::fs::write(from.join("plan.txt"), b"plan").unwrap();
        for (sender, end) in [(1, Event::Again), (3, STRANGER)] {
            let (tell, hears) = mpsc::channel(8);
            let (says, mut from_sender) = mpsc::channel(64);
            let source = order(LINK, sender, 2, true, &from.join("plan.txt"));
            let sending = tokio::spawn(attempt(source, hears, says));
            let hear = |messages| Heard {
                messages,
                ice_servers: vec![],
                stop: false,
            };
            let hello = serde_json::to_string(&Greeting::Hello {
                nonce: URL_SAFE_NO_PAD.encode([9; 16]),
            });
            tell.send(hear(vec![hello.unwrap()])).await.unwrap();
            let mut late = Vec::new();
            while late.len() < 2 {
                if let Event::Say { text } = from_sender.recv().await.unwrap() {
                    late.push(text);
                }
            }
            sending.abort();
            let (tell, hears) = mpsc::channel(8);
            let (says, mut said) = mpsc::channel(64);
            tell.send(hear(late)).await.unwrap();
            attempt(order(LINK, 2, 1, false, &to), hears, says).await;
            let mut last = None;
            while let Some(event) = said.recv().await {
                last = Some(event);
            }
            assert_eq!(last, Some(end));
        }
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_part_is_carried_on_checked_and_never_mixed() {
        let (from, to) = (folder(), folder());
        let source = from.join("film.bin");
        let bytes: Vec<u8> = (0..4_000_000u32).map(|n| (n / 7 % 253) as u8).collect();
        std::fs::write(&source, &bytes).unwrap();
        let keep = |bytes: &[u8]| {
            let mut part = Incoming::of_copy(&to, "film.bin", 4_000_000, LINK).unwrap();
            for chunk in bytes.chunks(16 * 1024) {
                part.write(chunk).unwrap();
            }
        };
        let done = Event::Done {
            name: "film.bin".into(),
        };
        // Half of it is there from before.
        keep(&bytes[..2_000_000]);
        assert_eq!(names(&to).len(), 1);
        let (_, got) = meet(
            order(LINK, 1, 2, true, &source),
            order(LINK, 2, 1, false, &to),
        )
        .await;
        assert_eq!(last(&got), &done);
        assert_eq!(std::fs::read(to.join("film.bin")).unwrap(), bytes);
        // What is there is damaged: from the beginning, and still right.
        std::fs::remove_file(to.join("film.bin")).unwrap();
        keep(&[9u8; 100_000]);
        let (_, got) = meet(
            order(LINK, 1, 2, true, &source),
            order(LINK, 2, 1, false, &to),
        )
        .await;
        assert_eq!(last(&got), &done);
        assert_eq!(std::fs::read(to.join("film.bin")).unwrap(), bytes);
        // The file is another one than when the copy began: it ends, and leaves nothing.
        std::fs::remove_file(to.join("film.bin")).unwrap();
        keep(&bytes[..2_000_000]);
        let mut changed = order(LINK, 2, 1, false, &to);
        changed.mark = Some("5".into());
        let (sent, got) = meet(order(LINK, 1, 2, true, &source), changed).await;
        assert_eq!(last(&got), &Event::Ended { reason: "changed" });
        assert_eq!(last(&sent), &Event::Ended { reason: "changed" });
        assert!(names(&to).is_empty());
        let mut changed = order(LINK, 1, 2, true, &source);
        changed.mark = Some("4000000-1".into());
        let (events, mut told) = mpsc::channel(8);
        attempt(changed, mpsc::channel(1).1, events).await;
        assert_eq!(told.recv().await, Some(Event::Ended { reason: "changed" }));
        let _ = std::fs::remove_dir_all(from);
        let _ = std::fs::remove_dir_all(to);
    }
}
