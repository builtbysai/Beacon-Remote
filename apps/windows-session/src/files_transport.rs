//! The file channel for one approved session (ADR 0031). The viewer can send files, which this computer saves;
//! the person at this computer can pick a file to send to the helper, who must accept it.
//!
//! Text messages are small JSON control messages; binary messages are `4-byte big-endian id` followed by
//! file bytes. The viewer's transfer ids are odd and this computer's are even. One file per direction at a
//! time. Everything stops when the session's authority ends or sharing is paused.
use crate::channel::Channel;
use crate::{
    files::{self, Incoming, Outgoing, Refusal, MAX_CHUNK, MAX_FILE, MAX_SESSION},
    input_transport::Authority,
};
use serde::Deserialize;
use std::{
    sync::{
        atomic::{AtomicU64, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use webrtc::data_channel::DataChannelEvent;

// The `reason` the viewer may attach to a rejection is accepted (the format is strict) but not needed here.
#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum Control {
    Offer {
        id: u32,
        name: String,
        size: u64,
        // The viewer could not use a kept partial copy and wants the file started again.
        #[serde(default)]
        fresh: bool,
        // Where the file sits in the folder being sent, for example ["Photos", "2026"]. Empty for a single file.
        #[serde(default)]
        folder: Vec<String>,
    },
    End {
        id: u32,
        sha256: String,
    },
    // The viewer announces that it started or stopped recording (only valid when recording was allowed).
    Recording {
        on: bool,
    },
    Cancel {
        id: u32,
    },
    // The helper's answers to a file this computer offered.
    Accept {
        id: u32,
        #[serde(default)]
        resume: Option<Resume>,
    },
    Reject {
        id: u32,
        #[serde(default)]
        reason: Option<String>,
    },
    Done {
        id: u32,
    },
    Failed {
        id: u32,
        #[serde(default)]
        reason: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resume {
    offset: u64,
    sha256: String,
}

/// What outlasts one connection of a session: the download kept for a reconnecting viewer, and how many bytes the
/// session has received in all, so reconnecting does not start the session's limit again.
#[derive(Default)]
pub struct DownloadCache(std::sync::Mutex<Option<Outbound>>, Arc<AtomicU64>);

fn retain(authority: &Authority) -> bool {
    authority.session_active.load(Ordering::Acquire)
        && authority.deadline.is_none_or(|end| Instant::now() < end)
        && crate::renewal::remaining(
            authority.lease.load(Ordering::Acquire),
            authority.epoch.elapsed().as_millis() as u64,
        )
        .is_some()
        && !crate::pause::is_paused()
}

fn parse(message: &[u8]) -> Result<Control, ()> {
    serde_json::from_slice(message).map_err(|_| ())
}

/// The per-message decisions, separated from the channel so they can be tested.
pub(crate) struct Receiver {
    folder: std::path::PathBuf,
    current: Option<(u32, Incoming)>,
    /// Bytes received in the whole session, shared with the receivers of its other connections.
    total: Arc<AtomicU64>,
    // The last subfolder checked for old leftovers, so a folder of many files is not searched for each one.
    swept: std::path::PathBuf,
}

#[derive(Debug)]
pub(crate) enum Reply {
    Accept(u32),
    /// Accepted, carrying on from `offset` bytes whose SHA-256 is given, for the viewer to check.
    Resume(u32, u64, String),
    Reject(u32, &'static str),
    Done(u32, String),
    Failed(u32, &'static str),
    None,
}

impl Receiver {
    #[cfg(test)]
    pub(crate) fn new(folder: std::path::PathBuf) -> Self {
        Self::counting(folder, Arc::default())
    }
    /// A receiver whose files count towards `total`, the session's bytes so far.
    pub(crate) fn counting(folder: std::path::PathBuf, total: Arc<AtomicU64>) -> Self {
        Self {
            folder,
            current: None,
            total,
            swept: std::path::PathBuf::new(),
        }
    }
    pub(crate) fn active(&self) -> bool {
        self.current.is_some()
    }
    /// The connection to the viewer was lost while the session goes on: keep the partial file for a reconnecting
    /// viewer to carry on from. Pause, cancel and the end of the session delete it instead (`abort`).
    pub(crate) fn interrupted(&mut self) {
        if let Some((_, incoming)) = self.current.take() {
            files::set_status("File transfer interrupted");
            incoming.park();
        }
    }
    /// Drops any partial file (pause, cancel, the end of the session).
    pub(crate) fn abort(&mut self) {
        if self.current.take().is_some() {
            files::set_status("File transfer stopped");
        }
    }
    #[cfg(test)]
    pub(crate) fn control(&mut self, message: &[u8], paused: bool) -> Result<Reply, ()> {
        self.handle(parse(message)?, paused)
    }
    fn handle(&mut self, control: Control, paused: bool) -> Result<Reply, ()> {
        match control {
            Control::Offer {
                id,
                name,
                size,
                fresh,
                folder,
            } => {
                if paused {
                    return Ok(Reply::Reject(id, "paused"));
                }
                if self.current.is_some() {
                    return Ok(Reply::Reject(id, Refusal::Busy.code()));
                }
                if size > MAX_FILE {
                    return Ok(Reply::Reject(id, Refusal::TooLarge.code()));
                }
                if self.total.load(Ordering::Acquire).saturating_add(size) > MAX_SESSION {
                    return Ok(Reply::Reject(id, Refusal::SessionFull.code()));
                }
                let Some(destination) = files::subfolder(&self.folder, &folder) else {
                    return Ok(Reply::Reject(id, Refusal::Name.code()));
                };
                if !folder.is_empty() && self.swept != destination {
                    files::sweep_stale(&destination);
                    self.swept.clone_from(&destination);
                }
                if fresh {
                    files::discard_matching(&destination, &name, size);
                } else if let Some(incoming) = Incoming::resume(&destination, &name, size) {
                    let (offset, sha256) = incoming.resume_point();
                    files::set_status(&format!("Resuming {}", incoming.final_name()));
                    self.current = Some((id, incoming));
                    return Ok(Reply::Resume(id, offset, sha256));
                }
                match Incoming::begin(&destination, &name, size) {
                    Ok(incoming) => {
                        files::set_status(&format!("Receiving {}", incoming.final_name()));
                        self.current = Some((id, incoming));
                        Ok(Reply::Accept(id))
                    }
                    Err(refusal) => Ok(Reply::Reject(id, refusal.code())),
                }
            }
            Control::End { id, sha256 } => {
                let Some((current, incoming)) = self.current.take() else {
                    return Ok(Reply::None);
                };
                if current != id {
                    self.current = Some((current, incoming));
                    return Ok(Reply::None);
                }
                if paused {
                    drop(incoming);
                    files::set_status("File transfer stopped");
                    return Ok(Reply::Failed(id, "paused"));
                }
                let size = incoming.written();
                match incoming.finish(&sha256) {
                    Ok(name) => {
                        self.total.fetch_add(size, Ordering::AcqRel);
                        files::set_status(&format!("Received {name}"));
                        Ok(Reply::Done(id, name))
                    }
                    Err(_) => {
                        files::set_status("A file did not arrive intact and was discarded");
                        Ok(Reply::Failed(id, "incomplete"))
                    }
                }
            }
            Control::Cancel { id } => {
                if self
                    .current
                    .as_ref()
                    .is_some_and(|(current, _)| *current == id)
                {
                    self.abort();
                }
                Ok(Reply::None)
            }
            Control::Recording { .. } => Ok(Reply::None),
            // Answers about this computer's own offers are the outbound side's business.
            Control::Accept { .. }
            | Control::Reject { .. }
            | Control::Done { .. }
            | Control::Failed { .. } => Ok(Reply::None),
        }
    }
    pub(crate) fn chunk(&mut self, message: &[u8]) -> Result<Reply, ()> {
        if message.len() <= 4 || message.len() > 4 + MAX_CHUNK {
            return Err(());
        }
        let id = u32::from_be_bytes([message[0], message[1], message[2], message[3]]);
        let Some((current, incoming)) = self.current.as_mut() else {
            return Ok(Reply::None);
        };
        if *current != id {
            return Ok(Reply::None);
        }
        if incoming.write(&message[4..]).is_err() {
            self.current = None;
            files::set_status("A file could not be saved and was discarded");
            return Ok(Reply::Failed(id, "write"));
        }
        Ok(Reply::None)
    }
}

/// What goes onto the channel next.
#[derive(Debug, PartialEq)]
pub(crate) enum Frame {
    Text(serde_json::Value),
    Binary(Vec<u8>),
}

enum Stage {
    Idle,
    Offered(Outgoing, Instant),
    Streaming(Outgoing),
    Ending(Instant, Outgoing),
}

/// A file this computer is sending to the helper: offer, wait for their accept, stream, then wait for their
/// confirmation. Separated from the channel so it can be tested.
pub(crate) struct Outbound {
    stage: Stage,
    id: u32,
    announced: u64,
    token: String,
    pause_generation: u64,
}

impl Outbound {
    pub(crate) fn new() -> Self {
        Self {
            stage: Stage::Idle,
            id: 0,
            announced: 101,
            token: String::new(),
            pause_generation: crate::pause::generation(),
        }
    }
    pub(crate) fn idle(&self) -> bool {
        matches!(self.stage, Stage::Idle)
    }
    pub(crate) fn streaming(&self) -> bool {
        matches!(self.stage, Stage::Streaming(_))
    }
    pub(crate) fn start(&mut self, path: &std::path::Path) -> Option<Frame> {
        if !self.idle() {
            files::set_status("Wait for the current file to finish first");
            return None;
        }
        let outgoing = match Outgoing::open(path) {
            Ok(outgoing) => outgoing,
            Err(_) => {
                files::set_status("That file cannot be sent");
                return None;
            }
        };
        self.id = self.id.checked_add(2)?;
        self.token = uuid::Uuid::new_v4().simple().to_string();
        self.pause_generation = crate::pause::generation();
        files::set_status(&format!("Offering {} to the helper", outgoing.name));
        let frame = Frame::Text(
            serde_json::json!({"t":"send","id":self.id,"name":outgoing.name,"size":outgoing.size,"transferId":self.token}),
        );
        self.stage = Stage::Offered(outgoing, Instant::now());
        Some(frame)
    }
    fn finish(&mut self, status: &str) {
        self.stage = Stage::Idle;
        files::set_status(status);
    }
    fn current_id(&self) -> Option<u32> {
        match &self.stage {
            Stage::Offered(..) | Stage::Streaming(_) | Stage::Ending(..) => Some(self.id),
            Stage::Idle => None,
        }
    }
    fn name(&self) -> String {
        match &self.stage {
            Stage::Offered(outgoing, _) | Stage::Streaming(outgoing) => outgoing.name.clone(),
            Stage::Ending(_, outgoing) => outgoing.name.clone(),
            Stage::Idle => "the file".into(),
        }
    }
    /// The helper's answer. Returns nothing to send.
    #[cfg(test)]
    fn answer(&mut self, control: &Control) {
        let _ = self.answer_checked(control, || true);
    }
    fn answer_checked(&mut self, control: &Control, live: impl Fn() -> bool) -> Option<Frame> {
        let current = self.current_id()?;
        match control {
            Control::Accept { id, resume }
                if *id == current && matches!(self.stage, Stage::Offered(..)) =>
            {
                if let Stage::Offered(mut outgoing, _) =
                    std::mem::replace(&mut self.stage, Stage::Idle)
                {
                    let (offset, hash) = resume
                        .as_ref()
                        .map_or((0, None), |r| (r.offset, Some(r.sha256.as_str())));
                    if outgoing
                        .restart_at(offset, hash, || {
                            live() && self.pause_generation == crate::pause::generation()
                        })
                        .is_err()
                    {
                        self.finish("The source or partial copy changed; offer the file again");
                        return Some(Frame::Text(
                            serde_json::json!({"t":"failed","id":current,"reason":"resume"}),
                        ));
                    }
                    files::set_status(&format!("Sending {} · 0%", outgoing.name));
                    self.stage = Stage::Streaming(outgoing);
                }
            }
            Control::Reject { id, .. } | Control::Cancel { id } if *id == current => {
                let name = self.name();
                self.finish(&format!("The helper did not take {name}"));
            }
            Control::Done { id } if *id == current => {
                let name = self.name();
                files::SENT_COUNT.fetch_add(1, Ordering::AcqRel);
                self.finish(&format!("Sent {name}"));
            }
            Control::Failed { id, .. } if *id == current => {
                self.finish("The helper's copy did not arrive intact");
            }
            _ => {}
        }
        None
    }
    fn reoffer(&mut self) -> Option<Frame> {
        let stage = std::mem::replace(&mut self.stage, Stage::Idle);
        let outgoing = match stage {
            Stage::Offered(o, _) | Stage::Streaming(o) | Stage::Ending(_, o) => o,
            Stage::Idle => return None,
        };
        self.id = self.id.checked_add(2)?;
        let frame = Frame::Text(
            serde_json::json!({"t":"send","id":self.id,"name":outgoing.name,"size":outgoing.size,"transferId":self.token}),
        );
        self.stage = Stage::Offered(outgoing, Instant::now());
        Some(frame)
    }
    /// The next chunk, or the closing message with the checksum.
    pub(crate) fn pump(&mut self) -> Option<Frame> {
        let Stage::Streaming(outgoing) = &mut self.stage else {
            return None;
        };
        match outgoing.next_chunk() {
            Ok(Some(bytes)) => {
                let percent = outgoing.sent() * 100 / outgoing.size.max(1);
                if percent != self.announced {
                    self.announced = percent;
                    files::set_status(&format!("Sending {} · {percent}%", outgoing.name));
                }
                let mut frame = self.id.to_be_bytes().to_vec();
                frame.extend_from_slice(&bytes);
                Some(Frame::Binary(frame))
            }
            Ok(None) => match outgoing.digest() {
                Ok(sha256) => {
                    let id = self.id;
                    let Stage::Streaming(outgoing) =
                        std::mem::replace(&mut self.stage, Stage::Idle)
                    else {
                        unreachable!()
                    };
                    self.stage = Stage::Ending(Instant::now(), outgoing);
                    Some(Frame::Text(
                        serde_json::json!({"t":"end","id":id,"sha256":sha256}),
                    ))
                }
                Err(_) => {
                    let id = self.id;
                    self.finish("The file changed while it was being sent");
                    Some(Frame::Text(serde_json::json!({"t":"cancel","id":id})))
                }
            },
            Err(_) => {
                let id = self.id;
                self.finish("The file could not be read");
                Some(Frame::Text(serde_json::json!({"t":"cancel","id":id})))
            }
        }
    }
    /// Stops whatever is in flight (pause, session ending) and tells the helper.
    pub(crate) fn abort(&mut self) -> Option<Frame> {
        let id = self.current_id()?;
        self.finish("File transfer stopped");
        Some(Frame::Text(serde_json::json!({"t":"cancel","id":id})))
    }
    /// An offer nobody answers, or a finish nobody confirms, does not hold the channel forever.
    pub(crate) fn expire(&mut self) {
        let stale = match &self.stage {
            Stage::Offered(_, since) => since.elapsed() >= Duration::from_secs(60),
            Stage::Ending(since, _) => since.elapsed() >= Duration::from_secs(30),
            _ => false,
        };
        if stale {
            self.finish("The helper did not answer");
        }
    }
}

/// What the person at the computer allowed for this session on the extras channel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Permissions {
    pub files: bool,
    pub recording: bool,
}
/// Bit layout shared with the sharing window: file transfer is bit 0 and recording bit 1.
pub const FILES_BIT: u8 = 1;
pub const RECORDING_BIT: u8 = 2;
/// Drive mapping approved for this connection (P1-4); it sits beside the file and recording bits.
pub const DRIVE_BIT: u8 = 4;
/// Printing approved for this connection (P2-1), its own bit like drive.
pub const PRINT_BIT: u8 = 8;
/// Writing the clipboard approved for this connection (ADR 0060), its own bit like print.
pub const CLIPBOARD_BIT: u8 = 16;
/// Reading the screen's interface tree approved for this connection (ADR 0064), its own bit like the others.
pub const UI_TREE_BIT: u8 = 32;

/// The other approvals in the words the sharing window uses.
pub fn other_extras(bits: u8) -> Vec<String> {
    [
        (DRIVE_BIT, "shared folder"),
        (PRINT_BIT, "printing"),
        (CLIPBOARD_BIT, "clipboard"),
        (UI_TREE_BIT, "screen text"),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, word)| word.to_owned())
    .collect()
}

impl Permissions {
    pub fn from_bits(bits: u8) -> Self {
        Self {
            files: bits & FILES_BIT != 0,
            recording: bits & RECORDING_BIT != 0,
        }
    }
    pub fn bits(self) -> u8 {
        (u8::from(self.files) * FILES_BIT) | (u8::from(self.recording) * RECORDING_BIT)
    }
    pub fn read(flags: &AtomicU8) -> Self {
        Self::from_bits(flags.load(Ordering::Acquire))
    }
    /// Sets the file and recording bits and leaves the others (drive, print and clipboard approvals) as they are.
    pub fn publish(self, flags: &AtomicU8) {
        let mine = FILES_BIT | RECORDING_BIT;
        let mut old = flags.load(Ordering::Acquire);
        while let Err(current) = flags.compare_exchange_weak(
            old,
            (old & !mine) | self.bits(),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            old = current;
        }
    }
}

pub fn start(
    channel: Arc<dyn Channel>,
    authority: Authority,
    permissions: Arc<AtomicU8>,
    retain_file_parts: bool,
    downloads: Arc<DownloadCache>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let result = run(
            channel.clone(),
            &authority,
            &permissions,
            retain_file_parts,
            &downloads,
        )
        .await;
        let _ = tokio::time::timeout(Duration::from_millis(500), channel.close()).await;
        files::set_recording(false);
        if result.is_err() {
            println!("File transfer stopped: invalid message, expired authority or no folder.");
        }
    })
}

async fn send(channel: &Arc<dyn Channel>, value: serde_json::Value) -> Result<(), ()> {
    tokio::time::timeout(
        Duration::from_millis(500),
        channel.send_text(&value.to_string()),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())
}

async fn send_frame(channel: &Arc<dyn Channel>, frame: Frame) -> Result<(), ()> {
    match frame {
        Frame::Text(value) => send(channel, value).await,
        Frame::Binary(bytes) => tokio::time::timeout(
            Duration::from_millis(500),
            channel.send(bytes::BytesMut::from(&bytes[..])),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ()),
    }
}

async fn send_download(
    channel: &Arc<dyn Channel>,
    frame: Frame,
    outbound: &mut Outbound,
    downloads: &DownloadCache,
    authority: &Authority,
) -> Result<(), ()> {
    let result = send_frame(channel, frame).await;
    if result.is_err() && retain(authority) {
        *downloads.0.lock().map_err(|_| ())? = Some(std::mem::replace(outbound, Outbound::new()));
    }
    result
}

async fn run(
    channel: Arc<dyn Channel>,
    authority: &Authority,
    flags: &AtomicU8,
    retain_file_parts: bool,
    downloads: &DownloadCache,
) -> Result<(), ()> {
    let mut receiver: Option<Receiver> = None;
    let mut outbound = Outbound::new();
    let mut reported = None;
    let mut granted = Permissions::default();
    let mut initialized_files = false;
    // The browser's buffer fills when the network is slower than the disk; wait for it to drain.
    let mut blocked = false;
    let mut pump = tokio::time::interval(Duration::from_millis(2));
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut opened = false;
    let mut last_message = Instant::now();
    loop {
        let mut permissions = Permissions::read(flags);
        if granted.files && !permissions.files {
            // Revoked at this computer: stop any transfer in either direction at once.
            if let Some(receiver) = &mut receiver {
                receiver.abort();
            }
            if let Some(frame) = outbound.abort() {
                send_frame(&channel, frame).await?;
            }
        }
        if granted.recording && !permissions.recording {
            files::set_recording(false);
            send(
                &channel,
                serde_json::json!({"t":"recording","on":false,"denied":true}),
            )
            .await?;
        }
        granted = permissions;
        if permissions.files && !initialized_files {
            initialized_files = true;
            if let Some(folder) = files::received_folder() {
                files::sweep_stale(&folder);
                receiver = Some(Receiver::counting(folder, downloads.1.clone()));
                if retain_file_parts {
                    if let Some(saved) = downloads.0.lock().map_err(|_| ())?.take() {
                        outbound = saved;
                    }
                }
            }
        }
        permissions.files &= receiver.is_some();
        tokio::select! {
            _ = tick.tick() => {
                if !authority.session_active.load(Ordering::Acquire)
                    || !authority.peer_active.load(Ordering::Acquire)
                    || authority.deadline.is_some_and(|end| Instant::now() >= end)
                    || (opened && authority.ended())
                {
                    // A viewer that is only reconnecting leaves the session alive: keep what has arrived for it.
                    if retain_file_parts && retain(authority) && (!authority.peer_active.load(Ordering::Acquire) ||
                        authority.viewer_generation.load(Ordering::Acquire) != authority.generation)
                    {
                        if let Some(receiver) = &mut receiver { receiver.interrupted(); }
                        *downloads.0.lock().map_err(|_| ())? = Some(std::mem::replace(&mut outbound, Outbound::new()));
                    } else {
                        if let Some(receiver) = &mut receiver { receiver.abort(); }
                    }
                    if let Some(frame) = outbound.abort() { let _ = send_frame(&channel, frame).await; }
                    return Ok(());
                }
                // Locked counts as paused: a transfer under way stops, and new ones wait for the desktop.
                let paused = crate::pause::is_paused() || !authority.live();
                if (receiver.as_ref().is_some_and(Receiver::active) || !outbound.idle()) && (paused || outbound.pause_generation != crate::pause::generation()) {
                    if let Some(receiver) = &mut receiver { receiver.abort(); }
                    if let Some(frame) = outbound.abort() { send_frame(&channel, frame).await?; }
                    outbound.pause_generation = crate::pause::generation();
                    send(&channel, serde_json::json!({"t":"paused"})).await?;
                }
                if last_message.elapsed() >= Duration::from_secs(30) {
                    if let Some(receiver) = &mut receiver { receiver.abort(); }
                }
                if opened && authority.live() && reported != Some(permissions) {
                    let first = reported.is_none();
                    reported = Some(permissions);
                    send(&channel, serde_json::json!({"t":"ready","maxFile":MAX_FILE,"chunk":MAX_CHUNK,"folders":true,"files":permissions.files,"recording":permissions.recording,"downloadTransferId":if outbound.idle(){None}else{Some(&outbound.token)}})).await?;
                    if first {
                        if let Some(frame) = outbound.reoffer() { send_download(&channel, frame, &mut outbound, downloads, authority).await?; }
                    }
                }
                outbound.expire();
                // A file the person at this computer picked in the sharing window.
                if opened && permissions.files && outbound.idle() {
                    if let Some(path) = files::take_send() {
                        if paused {
                            files::set_status("Resume sharing before sending a file");
                        } else if let Some(frame) = outbound.start(&path) {
                            send_download(&channel, frame, &mut outbound, downloads, authority).await?;
                        }
                    }
                }
            }
            _ = pump.tick(), if outbound.streaming() && !blocked => {
                for _ in 0..16 {
                    let Some(frame) = outbound.pump() else { break };
                    let last = matches!(frame, Frame::Text(_));
                    send_download(&channel, frame, &mut outbound, downloads, authority).await?;
                    authority.last_activity.store(authority.epoch.elapsed().as_millis() as u64,Ordering::Release);
                    if last || blocked { break; }
                }
            }
            event = channel.poll() => match event {
                Some(DataChannelEvent::OnOpen) => {
                    if authority.ended() { return Err(()); }
                    if outbound.pause_generation != crate::pause::generation() || crate::pause::is_paused() { outbound.abort(); outbound.pause_generation = crate::pause::generation(); }
                    opened = true;
                    last_message = Instant::now();
                    channel.set_buffered_amount_low_threshold(256 * 1024).await.map_err(|_| ())?;
                    channel.set_buffered_amount_high_threshold(1024 * 1024).await.map_err(|_| ())?;
                }
                Some(DataChannelEvent::OnBufferedAmountHigh) => blocked = true,
                Some(DataChannelEvent::OnBufferedAmountLow) => blocked = false,
                Some(DataChannelEvent::OnMessage(message)) => {
                    if !opened || authority.ended() { return Err(()); }
                    let paused = crate::pause::is_paused() || !authority.live();
                    // Taken away while this message was waited for: it does not count any more.
                    permissions.files &= Permissions::read(flags).files;
                    permissions.recording &= Permissions::read(flags).recording;
                    if !message.is_string { authority.last_activity.store(authority.epoch.elapsed().as_millis() as u64,Ordering::Release); }
                    last_message = Instant::now();
                    let reply = if message.is_string {
                        if message.data.len() > 2048 { return Err(()); }
                        let control = parse(&message.data)?;
                        if let Control::Recording { on } = control {
                            // Only the announcement is honoured, and only when it was allowed.
                            if permissions.recording && (!on || !paused) {
                                files::set_recording(on);
                                send(&channel, serde_json::json!({"t":"recording","on":on})).await?;
                            } else {
                                send(&channel, serde_json::json!({"t":"recording","on":false,"denied":true})).await?;
                            }
                            continue;
                        }
                        if !permissions.files {
                            // Without file permission every file message ends the channel's usefulness.
                            if let Control::Offer { id, .. } = control {
                                send(&channel, serde_json::json!({"t":"reject","id":id,"reason":"disabled"})).await?;
                            }
                            continue;
                        }
                        // Even ids are this computer's own offers; odd ids are the viewer's.
                        let ours = match &control {
                            Control::Accept { .. } | Control::Reject { .. } | Control::Done { .. } | Control::Failed { .. } => true,
                            Control::Cancel { id } => id % 2 == 0,
                            _ => false,
                        };
                        if ours {
                            if let Some(frame) = outbound.answer_checked(&control, || authority.live() && !crate::pause::is_paused()) { send_frame(&channel, frame).await?; }
                            continue;
                        }
                        let Some(receiver) = &mut receiver else {continue;};
                        receiver.handle(control, paused)?
                    } else {
                        if !permissions.files { continue; }
                        let Some(receiver) = &mut receiver else {continue;};
                        if paused { receiver.abort(); continue; }
                        receiver.chunk(&message.data)?
                    };
                    match reply {
                        Reply::Accept(id) => send(&channel, serde_json::json!({"t":"accept","id":id})).await?,
                        Reply::Resume(id, offset, sha256) => send(&channel, serde_json::json!({"t":"accept","id":id,"resume":{"offset":offset,"sha256":sha256}})).await?,
                        Reply::Reject(id, reason) => send(&channel, serde_json::json!({"t":"reject","id":id,"reason":reason})).await?,
                        Reply::Done(id, name) => send(&channel, serde_json::json!({"t":"done","id":id,"name":name})).await?,
                        Reply::Failed(id, reason) => send(&channel, serde_json::json!({"t":"failed","id":id,"reason":reason})).await?,
                        Reply::None => {}
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => {
                    // The connection went; the session may not have. Keep the part for a reconnecting viewer.
                    if retain_file_parts && retain(authority) {
                        if let Some(receiver) = &mut receiver {receiver.interrupted();}
                        *downloads.0.lock().map_err(|_| ())? = Some(std::mem::replace(&mut outbound, Outbound::new()));
                    } else {
                        if let Some(receiver) = &mut receiver {receiver.abort();}
                    }
                    let _ = outbound.abort();
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn a_sent_folder_keeps_its_shape_and_never_leaves_the_receiving_folder() {
        let root = std::env::temp_dir().join(format!("beacon-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut receiver = Receiver::new(root.clone());
        let hash = Sha256::digest(b"hello")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut give = |id: u32, folder: serde_json::Value| {
            let offer =
                serde_json::json!({"t":"offer","id":id,"name":"a.txt","size":5,"folder":folder});
            let reply = receiver
                .control(offer.to_string().as_bytes(), false)
                .unwrap();
            if !matches!(reply, Reply::Accept(_)) {
                return reply;
            }
            let mut chunk = id.to_be_bytes().to_vec();
            chunk.extend_from_slice(b"hello");
            receiver.chunk(&chunk).unwrap();
            let end = serde_json::json!({"t":"end","id":id,"sha256":hash});
            receiver.control(end.to_string().as_bytes(), false).unwrap()
        };
        assert!(matches!(
            give(1, json(&["Photos", "2026"])),
            Reply::Done(1, _)
        ));
        assert_eq!(
            std::fs::read(root.join("Photos").join("2026").join("a.txt")).unwrap(),
            b"hello"
        );
        // The same folder again never overwrites.
        assert!(
            matches!(give(3, json(&["Photos", "2026"])), Reply::Done(3, name) if name == "a (1).txt")
        );
        for (id, bad) in [
            (5, vec![".."]),
            (7, vec!["Photos", ".."]),
            (9, vec!["C:"]),
            (11, vec!["a\\b"]),
            (13, vec!["NUL"]),
            (15, vec!["x"; 33]),
        ] {
            assert!(
                matches!(give(id, json(&bad)), Reply::Reject(_, "name")),
                "{bad:?}"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }
    fn json(parts: &[&str]) -> serde_json::Value {
        serde_json::json!(parts)
    }

    #[test]
    fn shared_permission_flags_round_trip_each_scope_independently() {
        let flags = AtomicU8::new(0);
        assert_eq!(Permissions::read(&flags), Permissions::default());
        Permissions {
            files: true,
            recording: false,
        }
        .publish(&flags);
        assert_eq!(
            Permissions::read(&flags),
            Permissions {
                files: true,
                recording: false
            }
        );
        Permissions {
            files: false,
            recording: true,
        }
        .publish(&flags);
        assert_eq!(
            Permissions::read(&flags),
            Permissions {
                files: false,
                recording: true
            }
        );
        Permissions {
            files: true,
            recording: true,
        }
        .publish(&flags);
        assert_eq!(flags.load(Ordering::Acquire), FILES_BIT | RECORDING_BIT);
        Permissions::default().publish(&flags);
        assert_eq!(Permissions::read(&flags), Permissions::default());
    }

    #[test]
    fn publishing_file_permissions_keeps_the_other_approvals() {
        let flags = AtomicU8::new(DRIVE_BIT | PRINT_BIT | CLIPBOARD_BIT);
        Permissions {
            files: true,
            recording: false,
        }
        .publish(&flags);
        assert_eq!(
            flags.load(Ordering::Acquire),
            DRIVE_BIT | PRINT_BIT | CLIPBOARD_BIT | FILES_BIT
        );
        Permissions::default().publish(&flags);
        assert_eq!(
            flags.load(Ordering::Acquire),
            DRIVE_BIT | PRINT_BIT | CLIPBOARD_BIT
        );
    }

    fn folder() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "beacon-ft-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
    fn chunk(id: u32, bytes: &[u8]) -> Vec<u8> {
        let mut message = id.to_be_bytes().to_vec();
        message.extend_from_slice(bytes);
        message
    }
    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn an_interrupted_upload_carries_on_from_a_verified_start_and_only_for_the_same_file() {
        let dir = folder();
        let data = b"0123456789abcdef".to_vec();
        let offer = br#"{"t":"offer","id":1,"name":"big.bin","size":16}"#;
        // Half arrives, then the connection is lost while the session goes on.
        let mut first = Receiver::new(dir.clone());
        assert!(matches!(first.control(offer, false), Ok(Reply::Accept(1))));
        first.chunk(&chunk(1, &data[..8])).unwrap();
        first.interrupted();
        // A reconnecting viewer offers the same file: it is told how much is here and the hash of exactly that.
        let mut second = Receiver::new(dir.clone());
        let again = br#"{"t":"offer","id":3,"name":"big.bin","size":16}"#;
        match second.control(again, false) {
            Ok(Reply::Resume(3, 8, sha)) => assert_eq!(sha, hex(&data[..8])),
            other => panic!("expected a resume, got {other:?}"),
        }
        second.chunk(&chunk(3, &data[8..])).unwrap();
        let end = format!(r#"{{"t":"end","id":3,"sha256":"{}"}}"#, hex(&data));
        assert!(matches!(
            second.control(end.as_bytes(), false),
            Ok(Reply::Done(3, _))
        ));
        assert_eq!(std::fs::read(dir.join("big.bin")).unwrap(), data);

        // A different size is a different file: nothing is resumed.
        let mut third = Receiver::new(dir.clone());
        assert!(matches!(third.control(offer, false), Ok(Reply::Accept(1))));
        third.chunk(&chunk(1, &data[..4])).unwrap();
        third.interrupted();
        let other = br#"{"t":"offer","id":5,"name":"big.bin","size":20}"#;
        let mut fourth = Receiver::new(dir.clone());
        assert!(matches!(fourth.control(other, false), Ok(Reply::Accept(5))));
        fourth.abort();
        // Starting again on request throws the kept part away.
        let fresh = br#"{"t":"offer","id":7,"name":"big.bin","size":16,"fresh":true}"#;
        let mut fifth = Receiver::new(dir.clone());
        assert!(matches!(fifth.control(fresh, false), Ok(Reply::Accept(7))));
        fifth.abort();
        // Pause, cancel and the end of the session delete what was kept.
        let mut sixth = Receiver::new(dir.clone());
        assert!(matches!(sixth.control(offer, false), Ok(Reply::Accept(1))));
        sixth.chunk(&chunk(1, &data[..4])).unwrap();
        sixth.interrupted();
        files::discard_parked();
        let mut seventh = Receiver::new(dir.clone());
        assert!(matches!(
            seventh.control(offer, false),
            Ok(Reply::Accept(1))
        ));
        seventh.abort();
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|entry| entry.path().extension().is_none_or(|e| e != "beaconpart")));
    }

    #[test]
    fn one_file_at_a_time_and_a_good_file_completes() {
        let dir = folder();
        let mut receiver = Receiver::new(dir.clone());
        let data = b"hello world".to_vec();
        let offer = br#"{"t":"offer","id":1,"name":"hi.txt","size":11}"#;
        assert!(matches!(
            receiver.control(offer, false),
            Ok(Reply::Accept(1))
        ));
        // A second offer while one is open is refused.
        let second = br#"{"t":"offer","id":3,"name":"two.txt","size":5}"#;
        assert!(matches!(
            receiver.control(second, false),
            Ok(Reply::Reject(3, "busy"))
        ));
        // Bytes for another id are ignored.
        assert!(matches!(receiver.chunk(&chunk(9, b"zzz")), Ok(Reply::None)));
        assert!(matches!(receiver.chunk(&chunk(1, &data)), Ok(Reply::None)));
        let end = format!(r#"{{"t":"end","id":1,"sha256":"{}"}}"#, hex(&data));
        assert!(
            matches!(receiver.control(end.as_bytes(), false), Ok(Reply::Done(1, name)) if name == "hi.txt")
        );
        assert_eq!(std::fs::read(dir.join("hi.txt")).unwrap(), data);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pause_oversize_garbage_and_cancel_leave_nothing() {
        let dir = folder();
        let mut receiver = Receiver::new(dir.clone());
        let offer = br#"{"t":"offer","id":1,"name":"a.bin","size":10}"#;
        assert!(matches!(
            receiver.control(offer, true),
            Ok(Reply::Reject(1, "paused"))
        ));
        let huge = br#"{"t":"offer","id":1,"name":"a.bin","size":99999999999}"#;
        assert!(matches!(
            receiver.control(huge, false),
            Ok(Reply::Reject(1, "too-large"))
        ));
        assert!(receiver
            .control(b"{\"t\":\"offer\",\"extra\":1}", false)
            .is_err());
        assert!(receiver.control(b"not json", false).is_err());
        assert!(matches!(
            receiver.control(offer, false),
            Ok(Reply::Accept(1))
        ));
        assert!(receiver.chunk(&chunk(1, &[1, 2, 3])).is_ok());
        assert!(
            receiver.chunk(&[0, 0, 0, 1]).is_err(),
            "an empty chunk is a protocol error"
        );
        receiver
            .control(br#"{"t":"cancel","id":1}"#, false)
            .unwrap();
        assert!(!receiver.active());
        // Windows can list a file for a moment after deleting it (a scanner or indexer still holds it open): the
        // partial file must be gone, so allow it that moment (CI failed on this once).
        let started = std::time::Instant::now();
        while std::fs::read_dir(&dir).unwrap().count() != 0
            && started.elapsed() < std::time::Duration::from_secs(2)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_cannot_receive_more_than_its_total() {
        let dir = folder();
        let mut receiver = Receiver::new(dir.clone());
        receiver.total.store(MAX_SESSION - 3, Ordering::Release);
        let offer = br#"{"t":"offer","id":1,"name":"a.bin","size":10}"#;
        assert!(matches!(
            receiver.control(offer, false),
            Ok(Reply::Reject(1, "session-full"))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reconnecting_does_not_start_the_session_total_again() {
        let dir = folder();
        let kept = DownloadCache::default();
        kept.1.store(MAX_SESSION - 15, Ordering::Release);
        let hash = Sha256::digest(b"0123456789")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let offer = |id: u32, name: &str| {
            serde_json::json!({"t":"offer","id":id,"name":name,"size":10}).to_string()
        };
        // The first connection receives a whole file.
        let mut first = Receiver::counting(dir.clone(), kept.1.clone());
        assert!(matches!(
            first.control(offer(1, "a.bin").as_bytes(), false),
            Ok(Reply::Accept(1))
        ));
        let mut chunk = 1u32.to_be_bytes().to_vec();
        chunk.extend_from_slice(b"0123456789");
        first.chunk(&chunk).unwrap();
        let end = serde_json::json!({"t":"end","id":1,"sha256":hash}).to_string();
        assert!(matches!(
            first.control(end.as_bytes(), false),
            Ok(Reply::Done(1, _))
        ));
        // The viewer comes back on a new connection of the same session: what arrived before still counts.
        let mut second = Receiver::counting(dir.clone(), kept.1.clone());
        assert!(matches!(
            second.control(offer(3, "b.bin").as_bytes(), false),
            Ok(Reply::Reject(3, "session-full"))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_offered_file_waits_for_the_helper_then_streams_and_finishes_on_their_word() {
        let dir = folder();
        let data: Vec<u8> = (0..40_000u32).map(|n| (n % 253) as u8).collect();
        let path = dir.join("log.txt");
        std::fs::write(&path, &data).unwrap();
        let mut outbound = Outbound::new();
        let Some(Frame::Text(offer)) = outbound.start(&path) else {
            panic!("an offer is expected");
        };
        assert_eq!(offer["t"], "send");
        assert_eq!(offer["name"], "log.txt");
        assert_eq!(offer["size"], 40_000);
        let id = offer["id"].as_u64().unwrap() as u32;
        assert_eq!(id % 2, 0, "this computer's ids are even");
        assert!(
            outbound.pump().is_none(),
            "nothing streams before the helper accepts"
        );
        assert!(outbound.start(&path).is_none(), "one file at a time");
        outbound.answer(&parse(format!(r#"{{"t":"accept","id":{id}}}"#).as_bytes()).unwrap());
        let mut bytes = Vec::new();
        let end = loop {
            match outbound.pump().expect("a frame while streaming") {
                Frame::Binary(frame) => {
                    assert_eq!(&frame[..4], &id.to_be_bytes());
                    bytes.extend_from_slice(&frame[4..]);
                }
                Frame::Text(end) => break end,
            }
        };
        assert_eq!(bytes, data);
        assert_eq!(end["t"], "end");
        assert_eq!(end["sha256"], hex(&data));
        assert!(
            !outbound.idle(),
            "still waiting for the helper's confirmation"
        );
        // Someone else's id changes nothing; theirs finishes it.
        outbound.answer(&parse(br#"{"t":"done","id":9}"#).unwrap());
        assert!(!outbound.idle());
        outbound.answer(&parse(format!(r#"{{"t":"done","id":{id}}}"#).as_bytes()).unwrap());
        assert!(outbound.idle());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn resumed_download_verifies_prefix_waits_for_accept_and_handles_lost_end() {
        let dir = folder();
        let path = dir.join("resume.bin");
        let data = vec![42u8; 50_000];
        std::fs::write(&path, &data).unwrap();
        let mut sender = Outbound::new();
        let Some(Frame::Text(first)) = sender.start(&path) else {
            panic!()
        };
        sender.answer(&parse(br#"{"t":"accept","id":2}"#).unwrap());
        let Some(Frame::Binary(part)) = sender.pump() else {
            panic!()
        };
        let offset = part.len() - 4;
        let Some(Frame::Text(again)) = sender.reoffer() else {
            panic!()
        };
        assert_eq!(first["transferId"], again["transferId"]);
        assert_ne!(first["id"], again["id"]);
        assert!(sender.pump().is_none());
        let accept = serde_json::json!({"t":"accept","id":4,"resume":{"offset":offset,"sha256":hex(&data[..offset])}});
        assert!(sender
            .answer_checked(&parse(accept.to_string().as_bytes()).unwrap(), || true)
            .is_none());
        let mut actual = part[4..].to_vec();
        loop {
            match sender.pump().unwrap() {
                Frame::Binary(b) => actual.extend_from_slice(&b[4..]),
                Frame::Text(end) => {
                    assert_eq!(end["sha256"], hex(&data));
                    break;
                }
            }
        }
        assert_eq!(actual, data);
        sender.reoffer().unwrap();
        let accept = serde_json::json!({"t":"accept","id":6,"resume":{"offset":data.len(),"sha256":hex(&data)}});
        sender.answer_checked(&parse(accept.to_string().as_bytes()).unwrap(), || true);
        assert!(
            matches!(sender.pump(), Some(Frame::Text(_))),
            "a full prefix needs only the end message"
        );
        sender.reoffer().unwrap();
        let bad = serde_json::json!({"t":"accept","id":8,"resume":{"offset":offset,"sha256":"0".repeat(64)}});
        assert!(matches!(
            sender.answer_checked(&parse(bad.to_string().as_bytes()).unwrap(), || true),
            Some(Frame::Text(_))
        ));
        assert!(sender.idle());
        drop(sender);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn source_changes_invalid_ranges_and_revocation_prevent_resuming() {
        let dir = folder();
        let path = dir.join("a.bin");
        std::fs::write(&path, b"original").unwrap();
        let mut file = Outgoing::open(&path).unwrap();
        assert!(file
            .restart_at(9, Some(&hex(b"original")), || true)
            .is_err());
        assert!(file.restart_at(1, Some(&hex(b"o")), || false).is_err());
        std::fs::write(&path, b"changed!").unwrap();
        assert!(file.restart_at(4, Some(&hex(b"orig")), || true).is_err());
        file.restart_at(0, None, || true).unwrap();
        assert_eq!(file.next_chunk().unwrap().unwrap(), b"changed!");
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn declining_pausing_and_unreadable_files_stop_cleanly() {
        let dir = folder();
        let path = dir.join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let mut outbound = Outbound::new();
        assert!(outbound.start(&dir.join("missing")).is_none());
        assert!(outbound.start(&dir).is_none(), "a folder is not a file");
        let Some(Frame::Text(offer)) = outbound.start(&path) else {
            panic!()
        };
        let id = offer["id"].as_u64().unwrap();
        outbound.answer(&parse(format!(r#"{{"t":"reject","id":{id}}}"#).as_bytes()).unwrap());
        assert!(outbound.idle());
        // A pause during streaming cancels and tells the helper.
        let Some(Frame::Text(second)) = outbound.start(&path) else {
            panic!()
        };
        let id = second["id"].as_u64().unwrap();
        assert_eq!(id % 2, 0);
        outbound.answer(&parse(format!(r#"{{"t":"accept","id":{id}}}"#).as_bytes()).unwrap());
        assert!(outbound.streaming());
        let Some(Frame::Text(cancel)) = outbound.abort() else {
            panic!()
        };
        assert_eq!(cancel["t"], "cancel");
        assert!(outbound.idle());
        assert!(outbound.abort().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
