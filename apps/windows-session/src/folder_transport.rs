//! The `beacon-folder-v1` lane on the owner's side (ADR 0072, roadmap M4): while the viewer shares a folder (the
//! worker opens this lane only then), its contents appear as a drive through `cloud_folder`. Windows' requests become
//! requests to the viewer; the viewer's answers are checked by `folder_wire` and handed back. When the lane closes or
//! the connection's authority ends, waiting requests fail at once and the drive, sync root and placeholders go.
use crate::channel::Channel;
use crate::cloud_folder::{CloudFolder, Job};
use beacon_remote_session::folder_wire::{self, Answer, Entry};
use std::collections::HashMap;
use std::sync::mpsc::SyncSender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use webrtc::data_channel::DataChannelEvent;

/// Requests waiting on the viewer at once.
const IN_FLIGHT: usize = 4;

/// A request still waiting for the viewer.
enum Waiting {
    List(SyncSender<Option<Vec<Entry>>>, Instant),
    Read {
        reply: SyncSender<Option<Vec<u8>>>,
        offset: u64,
        bytes: Vec<u8>,
        filled: u64,
        since: Instant,
    },
}
impl Waiting {
    fn since(&self) -> Instant {
        match self {
            Waiting::List(_, since) | Waiting::Read { since, .. } => *since,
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

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (jobs, mut incoming) = tokio::sync::mpsc::channel::<Job>(16);
        let mut folder: Option<CloudFolder> = None;
        let mut waiting: HashMap<u32, Waiting> = HashMap::new();
        let mut next_id = 1u32;
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if folder.is_some() && !authority.live() {
                        break;
                    }
                    // Answers that never came: the callback has given up already; forget them.
                    waiting.retain(|_, entry| entry.since().elapsed() < Duration::from_secs(35));
                }
                event = lane.poll() => match event {
                    Some(DataChannelEvent::OnOpen) => {
                        if folder.is_some() || !authority.live() {
                            continue;
                        }
                        let Some(root) = root() else { break };
                        let jobs = jobs.clone();
                        match tokio::task::spawn_blocking(move || CloudFolder::start(&root, jobs)).await {
                            Ok(Ok(started)) => {
                                let letter = started.letter();
                                println!("The viewer's folder is connected as {}.", letter.as_deref().unwrap_or("a folder"));
                                crate::files::set_folder(Some(letter.clone().unwrap_or_else(|| "a folder".to_owned())));
                                let ready = serde_json::json!({"op": "ready", "letter": letter});
                                let _ = lane.send_text(&ready.to_string()).await;
                                folder = Some(started);
                            }
                            Ok(Err(error)) => {
                                println!("The viewer's folder could not be connected: {error}");
                                let _ = lane.send_text(r#"{"op":"unavailable"}"#).await;
                            }
                            Err(_) => break,
                        }
                    }
                    Some(DataChannelEvent::OnMessage(message)) => {
                        if message.is_string {
                            let text = String::from_utf8_lossy(&message.data);
                            match folder_wire::parse_answer(&text) {
                                Some(Answer::List { id, entries }) => {
                                    if let Some(Waiting::List(reply, _)) = waiting.remove(&id) {
                                        let _ = reply.try_send(Some(entries));
                                    }
                                }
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
                    Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => break,
                    Some(_) => {}
                },
                // At most four requests wait on the viewer (ADR 0072); the rest stay queued, so one large file cannot
                // flood the lane while Explorer lists a folder.
                job = incoming.recv(), if waiting.len() < IN_FLIGHT => {
                    let Some(job) = job else { break };
                    let id = next_id;
                    next_id = next_id.wrapping_add(1).max(1);
                    match job {
                        Job::List { path, reply } => {
                            if lane.send_text(&folder_wire::list_request(id, &path)).await.is_ok() {
                                waiting.insert(id, Waiting::List(reply, Instant::now()));
                            } else {
                                let _ = reply.try_send(None);
                            }
                        }
                        Job::Read { path, offset, length, reply } => {
                            if lane.send_text(&folder_wire::read_request(id, &path, offset, length)).await.is_ok() {
                                waiting.insert(id, Waiting::Read {
                                    reply,
                                    offset,
                                    bytes: vec![0; length as usize],
                                    filled: 0,
                                    since: Instant::now(),
                                });
                            } else {
                                let _ = reply.try_send(None);
                            }
                        }
                    }
                }
            }
        }
        // Waiting callbacks fail at once, then the drive and its placeholders go.
        for (_, entry) in waiting.drain() {
            entry.fail();
        }
        incoming.close();
        while let Ok(job) = incoming.try_recv() {
            match job {
                Job::List { reply, .. } => {
                    let _ = reply.try_send(None);
                }
                Job::Read { reply, .. } => {
                    let _ = reply.try_send(None);
                }
            }
        }
        if let Some(folder) = folder {
            let _ = tokio::task::spawn_blocking(move || drop(folder)).await;
            println!("The viewer's folder was disconnected.");
        }
        crate::files::set_folder(None);
    })
}
