//! The `beacon-folder-v1` lane on the owner's side (ADR 0072, roadmap M4): while the viewer shares a folder (the
//! worker opens this lane only then), its contents appear as a drive through `cloud_folder`. The viewer's first
//! message says whether the computer may change files there. Windows' requests become requests to the viewer; the
//! viewer's answers are checked by `folder_wire` and handed back. When the lane closes, waiting requests fail at once
//! and the drive, sync root and placeholders go; the viewer can share again later on the same connection. The same
//! happens while the owner's desktop is locked, but then the viewer is told and the drive comes back at the unlock.
use crate::channel::Channel;
use crate::cloud_folder::{Change, CloudFolder, Job};
use beacon_remote_session::folder_wire::{self, Answer, Entry, MAX_PIECE};
use std::collections::HashMap;
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use webrtc::data_channel::DataChannelEvent;

/// Requests waiting on the viewer at once.
const IN_FLIGHT: usize = 4;
/// How long a list or read may wait (the callback itself gives up after 30 s).
const ANSWER_WAIT: Duration = Duration::from_secs(35);

/// A request still waiting for the viewer, and until when.
enum Waiting {
    List(SyncSender<Option<Vec<Entry>>>, Instant),
    Read {
        reply: SyncSender<Option<Vec<u8>>>,
        offset: u64,
        bytes: Vec<u8>,
        filled: u64,
        until: Instant,
    },
    Change(SyncSender<bool>, Instant),
}
impl Waiting {
    fn until(&self) -> Instant {
        match self {
            Waiting::List(_, until) | Waiting::Read { until, .. } | Waiting::Change(_, until) => {
                *until
            }
        }
    }
    fn fail(self) {
        match self {
            Waiting::List(reply, _) => {
                let _ = reply.try_send(None);
            }
            Waiting::Read { reply, .. } => {
                let _ = reply.try_send(None);
            }
            Waiting::Change(reply, _) => {
                let _ = reply.try_send(false);
            }
        }
    }
}

fn fail_job(job: Job) {
    match job {
        Job::List { reply, .. } => {
            let _ = reply.try_send(None);
        }
        Job::Read { reply, .. } => {
            let _ = reply.try_send(None);
        }
        Job::Change { reply, .. } => {
            let _ = reply.try_send(false);
        }
    }
}

fn root() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        std::path::Path::new(&base)
            .join("Beacon Remote")
            .join("Viewer folder"),
    )
}

/// One share: from the viewer's share message until the lane closes.
struct Share {
    folder: CloudFolder,
    incoming: tokio::sync::mpsc::Receiver<Job>,
    waiting: HashMap<u32, Waiting>,
}

impl Share {
    /// Fails everything still waiting, then removes the drive and its placeholders.
    async fn end(mut self) {
        for (_, entry) in self.waiting.drain() {
            entry.fail();
        }
        self.incoming.close();
        while let Ok(job) = self.incoming.try_recv() {
            fail_job(job);
        }
        let folder = self.folder;
        let _ = tokio::task::spawn_blocking(move || drop(folder)).await;
        crate::files::set_folder(None);
        println!("The viewer's folder was disconnected.");
    }
}

/// The next job, when a share is on and fewer than `IN_FLIGHT` requests wait; otherwise never.
async fn next_job(share: &mut Option<Share>) -> Option<Job> {
    match share {
        Some(share) if share.waiting.len() < IN_FLIGHT => share.incoming.recv().await,
        _ => std::future::pending().await,
    }
}

/// Shows the viewer's folder as a drive and tells the viewer its letter, or that it could not be shown.
async fn connect(lane: &Arc<dyn Channel>, write: bool) -> Option<Share> {
    let (jobs, incoming) = tokio::sync::mpsc::channel::<Job>(16);
    let Some(root) = root() else {
        let _ = lane.send_text(r#"{"op":"unavailable"}"#).await;
        return None;
    };
    let started = tokio::task::spawn_blocking(move || CloudFolder::start(&root, jobs, write)).await;
    let error = match started {
        Ok(Ok(folder)) => {
            let letter = folder.letter();
            let shown = letter.clone().unwrap_or_else(|| "a folder".to_owned());
            println!(
                "The viewer's folder is connected as {shown}{}.",
                if write { " (read-write)" } else { "" }
            );
            crate::files::set_folder(Some(shown));
            let ready = serde_json::json!({"op": "ready", "letter": letter});
            let _ = lane.send_text(&ready.to_string()).await;
            return Some(Share {
                folder,
                incoming,
                waiting: HashMap::new(),
            });
        }
        Ok(Err(error)) => error.to_string(),
        Err(_) => "it stopped while starting".to_owned(),
    };
    println!("The viewer's folder could not be connected: {error}");
    let _ = lane.send_text(r#"{"op":"unavailable"}"#).await;
    None
}

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut share: Option<Share> = None;
        // What the viewer shares on this lane: whether the computer may change files there. Kept through a lock.
        let mut wanted: Option<bool> = None;
        let mut next_id = 1u32;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if !authority.live() {
                        let over = authority.ended();
                        if let Some(ended) = share.take() {
                            ended.end().await;
                            if !over {
                                // Locked: the viewer is told, and nothing of its folder stays here meanwhile.
                                let _ = lane.send_text(r#"{"op":"paused"}"#).await;
                            }
                        }
                        // The connection's control lapsed: the viewer may share again afterwards.
                        if over && wanted.take().is_some() {
                            let _ = lane.close().await;
                        }
                        continue;
                    }
                    // Shared, but not on the computer yet: the desktop has just been unlocked.
                    if let (None, Some(write)) = (&share, wanted) {
                        share = connect(&lane, write).await;
                        wanted = share.as_ref().map(|_| write);
                    }
                    // Answers that never came: the waiting side has given up already; tell it so and forget them.
                    if let Some(share) = share.as_mut() {
                        let now = Instant::now();
                        let late: Vec<u32> = share.waiting.iter().filter(|(_, w)| w.until() <= now).map(|(id, _)| *id).collect();
                        for id in late {
                            if let Some(entry) = share.waiting.remove(&id) {
                                entry.fail();
                            }
                        }
                    }
                }
                event = lane.poll() => match event {
                    Some(DataChannelEvent::OnMessage(message)) => {
                        let Some(current) = share.as_mut() else {
                            // Before a share: only the viewer's share message.
                            let write = message.is_string.then(|| folder_wire::parse_share(&String::from_utf8_lossy(&message.data))).flatten();
                            if let Some(write) = write {
                                wanted = Some(write);
                                // Locked: it waits for the desktop, as above.
                                if authority.live() {
                                    share = connect(&lane, write).await;
                                    wanted = share.as_ref().map(|_| write);
                                }
                            }
                            continue;
                        };
                        let waiting = &mut current.waiting;
                        if message.is_string {
                            let text = String::from_utf8_lossy(&message.data);
                            match folder_wire::parse_answer(&text) {
                                Some(Answer::List { id, entries }) => {
                                    if let Some(Waiting::List(reply, _)) = waiting.remove(&id) {
                                        let _ = reply.try_send(Some(entries));
                                    }
                                }
                                Some(Answer::Done { id }) => match waiting.remove(&id) {
                                    Some(Waiting::Change(reply, _)) => {
                                        let _ = reply.try_send(true);
                                    }
                                    Some(other) => other.fail(),
                                    None => {}
                                },
                                Some(Answer::Error { id, .. }) => {
                                    if let Some(entry) = waiting.remove(&id) {
                                        entry.fail();
                                    }
                                }
                                None => {}
                            }
                        } else if let Some((id, at, piece)) = folder_wire::parse_piece(&message.data) {
                            let mut done = false;
                            if let Some(Waiting::Read { offset, bytes, filled, .. }) = waiting.get_mut(&id) {
                                // A piece must land inside the range asked for; anything else fails the read.
                                let start = at.checked_sub(*offset).map(|start| start as usize);
                                match start.filter(|start| start + piece.len() <= bytes.len()) {
                                    Some(start) => {
                                        bytes[start..start + piece.len()].copy_from_slice(piece);
                                        *filled += piece.len() as u64;
                                        done = *filled >= bytes.len() as u64;
                                    }
                                    None => {
                                        if let Some(entry) = waiting.remove(&id) {
                                            entry.fail();
                                        }
                                    }
                                }
                            }
                            if done {
                                if let Some(Waiting::Read { reply, bytes, .. }) = waiting.remove(&id) {
                                    let _ = reply.try_send(Some(bytes));
                                }
                            }
                        }
                    }
                    // Stop sharing: this share ends; the viewer may share again on the same connection.
                    Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => {
                        wanted = None;
                        if let Some(ended) = share.take() {
                            ended.end().await;
                        }
                    }
                    None => break,
                    Some(_) => {}
                },
                // At most four requests wait on the viewer (ADR 0072); the rest stay queued, so one large file cannot
                // flood the lane while Explorer lists a folder.
                job = next_job(&mut share) => {
                    let Some(current) = share.as_mut() else { continue };
                    let Some(job) = job else { continue };
                    let id = next_id;
                    next_id = next_id.wrapping_add(1).max(1);
                    let now = Instant::now();
                    match job {
                        Job::List { path, reply } => {
                            if lane.send_text(&folder_wire::list_request(id, &path)).await.is_ok() {
                                current.waiting.insert(id, Waiting::List(reply, now + ANSWER_WAIT));
                            } else {
                                let _ = reply.try_send(None);
                            }
                        }
                        Job::Read { path, offset, length, reply } => {
                            if lane.send_text(&folder_wire::read_request(id, &path, offset, length)).await.is_ok() {
                                current.waiting.insert(id, Waiting::Read {
                                    reply,
                                    offset,
                                    bytes: vec![0; length as usize],
                                    filled: 0,
                                    until: now + ANSWER_WAIT,
                                });
                            } else {
                                let _ = reply.try_send(None);
                            }
                        }
                        Job::Change { change, reply, wait } => {
                            let text = match &change {
                                Change::Write { path, bytes } => folder_wire::write_request(id, path, bytes.len() as u64),
                                Change::Delete { path } => folder_wire::delete_request(id, path),
                                Change::Rename { path, to } => folder_wire::rename_request(id, path, to),
                                Change::Mkdir { path } => folder_wire::mkdir_request(id, path),
                            };
                            if lane.send_text(&text).await.is_err() {
                                let _ = reply.try_send(false);
                                continue;
                            }
                            current.waiting.insert(id, Waiting::Change(reply, now + wait));
                            // A file's bytes follow in pieces, then the commit, on their own so answers keep flowing.
                            if let Change::Write { bytes, .. } = change {
                                let lane = lane.clone();
                                tokio::spawn(async move {
                                    for (index, chunk) in bytes.chunks(MAX_PIECE).enumerate() {
                                        let piece = folder_wire::piece(id, (index * MAX_PIECE) as u64, chunk);
                                        if lane.send(bytes::BytesMut::from(&piece[..])).await.is_err() {
                                            return;
                                        }
                                    }
                                    let _ = lane.send_text(&folder_wire::commit_request(id)).await;
                                });
                            }
                        }
                    }
                }
            }
        }
        if let Some(ended) = share.take() {
            ended.end().await;
        }
    })
}
