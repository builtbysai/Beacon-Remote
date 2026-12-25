//! The computer's sound on the one connection (roadmap M5, ADR 0044 for the capture): while the viewer has asked for
//! it (the worker opens the `beacon-sound-v1` lane only then), what the speakers play is captured by loopback, encoded
//! as 20 ms Opus packets and sent on the lane, one packet per message. It stops when the lane closes, the viewer's
//! lease lapses, sharing pauses or the owner mutes, and nothing else can start it. Microphones are never opened.
use crate::channel::Channel;
use bytes::BytesMut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use webrtc::data_channel::DataChannelEvent;

/// Packets waiting to be sent at most: a slower link drops sound rather than delaying it.
const QUEUE: usize = 8;

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    let authority = Arc::new(authority);
    // The viewer may turn sound off and on again on one connection: the lane closes and opens again.
    tokio::spawn(async move { while serve(&lane, &authority).await {} })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve(
    lane: &Arc<dyn Channel>,
    authority: &Arc<crate::input_transport::Authority>,
) -> bool {
    let open = Arc::new(AtomicBool::new(false));
    let (packets, mut outgoing) = tokio::sync::mpsc::channel::<Vec<u8>>(QUEUE);
    let mut capture: Option<tokio::task::JoinHandle<()>> = None;
    let again = loop {
        tokio::select! {
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnOpen) => {
                    if authority.ended() || open.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    println!("Sound sharing started for the viewer.");
                    let (open, packets, authority) = (open.clone(), packets.clone(), authority.clone());
                    capture = Some(tokio::task::spawn_blocking(move || {
                        let flowing = || {
                            open.load(Ordering::Acquire)
                                && authority.live()
                                && !crate::pause::is_paused()
                                && !crate::audio::muted()
                        };
                        while open.load(Ordering::Acquire) && !authority.ended() {
                            if flowing() {
                                if let Err(error) = crate::audio::run(flowing, packets.clone()) {
                                    println!("Sound sharing stopped: {error}");
                                    break;
                                }
                            } else {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }));
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => break true,
                None => break false,
                // The viewer sends nothing on this lane.
                Some(_) => {}
            },
            packet = outgoing.recv() => {
                let Some(packet) = packet else { break false };
                if !open.load(Ordering::Acquire) || !authority.live() {
                    continue;
                }
                // A slow lane drops this packet rather than holding up the next ones.
                let _ = tokio::time::timeout(
                    Duration::from_millis(40),
                    lane.send(BytesMut::from(&packet[..])),
                )
                .await;
            }
        }
    };
    open.store(false, Ordering::Release);
    if let Some(capture) = capture {
        let _ = tokio::time::timeout(Duration::from_secs(1), capture).await;
        println!("Sound sharing stopped for the viewer.");
    }
    again
}
