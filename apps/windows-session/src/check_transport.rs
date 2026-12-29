//! The check's lane, `beacon-check-v1` (ADR 0118), on the owner's one connection. The worker opens it only when the viewer
//! asks. Viewer to computer: `{"type":"run"}`. Computer to viewer: `working`, `waiting` (locked or paused) and `findings`.
//! What was found is never logged.
use crate::channel::Channel;
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use webrtc::data_channel::DataChannelEvent;

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    // The viewer may close it and ask again on one connection.
    tokio::spawn(async move { while serve(&lane, &authority).await {} })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve(lane: &Arc<dyn Channel>, authority: &crate::input_transport::Authority) -> bool {
    let tell = |message: Value| async move { lane.send_text(&message.to_string()).await.is_ok() };
    let (mut wanted, mut told_waiting) = (false, false);
    let mut look: Option<tokio::task::JoinHandle<Value>> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        let serving = || authority.live() && !crate::pause::is_paused();
        tokio::select! {
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnMessage(message)) => {
                    // One at a time: asked again while it looks, the answer on its way is the answer.
                    wanted |= look.is_none() && message.data.len() <= 256
                        && serde_json::from_slice::<Value>(&message.data)
                            .is_ok_and(|body| body["type"] == "run");
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => return true,
                None => return false,
                Some(_) => {}
            },
            _ = tick.tick(), if wanted => {
                if authority.ended() {
                    wanted = false;
                } else if !serving() {
                    if !told_waiting {
                        told_waiting = tell(json!({"type":"waiting"})).await;
                    }
                } else {
                    (wanted, told_waiting) = (false, false);
                    crate::relay_host::note("check started");
                    look = Some(tokio::spawn(crate::check::look()));
                    tell(json!({"type":"working"})).await;
                }
            }
            found = async { look.as_mut().expect("checked").await }, if look.is_some() => {
                look = None;
                // Locked meanwhile: nothing leaves, and it looks again after unlocking.
                match found {
                    Ok(found) if serving() => { tell(found).await; }
                    _ => wanted = true,
                }
            }
        }
    }
}
