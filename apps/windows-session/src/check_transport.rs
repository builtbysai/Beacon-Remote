//! The check's lane, `beacon-check-v1` (ADR 0118), on the owner's one connection. The worker opens it only when the viewer
//! asks. Viewer to computer: `{"type":"run"}`, and `{"type":"fix","fix":…,"name":…}` for something the last answer offered
//! (ADR 0121). Computer to viewer: `working`, `waiting` (locked or paused), `findings`, `fixing` and `fixed`; after a fix it
//! looks again. What was found is never logged, what was fixed only by its kind.
use crate::{channel::Channel, check_fix::Fix};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use webrtc::data_channel::DataChannelEvent;

pub fn start(
    lane: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
) -> tokio::task::JoinHandle<()> {
    // The viewer may close it and ask again on one connection.
    tokio::spawn(async move {
        let serving = || authority.live() && !crate::pause::is_paused();
        let fix = |fix: Fix| async move {
            let what = tokio::task::spawn_blocking(move || crate::check_fix::apply(&fix));
            what.await.unwrap_or_else(|_| json!({"type": "fixed"}))
        };
        while serve(
            &lane,
            serving,
            || authority.ended(),
            crate::check::look,
            fix,
        )
        .await
        {}
    })
}

/// Serves the lane until it closes. True if it may open again, false once the relay itself has ended.
async fn serve<
    L: std::future::Future<Output = Value> + Send + 'static,
    F: std::future::Future<Output = Value> + Send + 'static,
>(
    lane: &Arc<dyn Channel>,
    serving: impl Fn() -> bool,
    ended: impl Fn() -> bool,
    look_at_it: impl Fn() -> L,
    fix_it: impl Fn(Fix) -> F,
) -> bool {
    let tell = |message: Value| async move { lane.send_text(&message.to_string()).await.is_ok() };
    let (mut wanted, mut told_waiting) = (false, false);
    let mut look: Option<tokio::task::JoinHandle<Value>> = None;
    let mut fixing: Option<tokio::task::JoinHandle<Value>> = None;
    // The last answer. Only what it offered can be fixed, once each.
    let mut last = Value::Null;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            event = lane.poll() => match event {
                Some(DataChannelEvent::OnMessage(message)) => {
                    // One at a time: asked again while it looks, the answer on its way is the answer.
                    let body = (message.data.len() <= 512)
                        .then(|| serde_json::from_slice::<Value>(&message.data).ok())
                        .flatten()
                        .unwrap_or_default();
                    if body["type"] == "run" {
                        wanted |= look.is_none() && fixing.is_none();
                    } else if body["type"] == "fix" && look.is_none() && fixing.is_none() && serving() {
                        if let Some(fix) = crate::check_fix::asked(&body, &last) {
                            last = Value::Null;
                            crate::relay_host::note(match fix {
                                Fix::Recycle(_) => "check: recycle bin emptied",
                                Fix::Temporary => "check: temporary files cleared",
                                Fix::Close(_) => "check: a program asked to close",
                            });
                            fixing = Some(tokio::spawn(fix_it(fix)));
                            tell(json!({"type":"fixing"})).await;
                        }
                    }
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) => return true,
                None => return false,
                Some(_) => {}
            },
            fixed = async { fixing.as_mut().expect("checked").await }, if fixing.is_some() => {
                fixing = None;
                if let Ok(fixed) = fixed {
                    tell(fixed).await;
                }
                wanted = true;
            }
            _ = tick.tick(), if wanted => {
                if ended() {
                    wanted = false;
                } else if !serving() {
                    if !told_waiting {
                        told_waiting = tell(json!({"type":"waiting"})).await;
                    }
                } else {
                    (wanted, told_waiting) = (false, false);
                    crate::relay_host::note("check started");
                    look = Some(tokio::spawn(look_at_it()));
                    tell(json!({"type":"working"})).await;
                }
            }
            found = async { look.as_mut().expect("checked").await }, if look.is_some() => {
                look = None;
                // Locked meanwhile: nothing leaves, and it looks again after unlocking.
                match found {
                    Ok(found) if serving() => {
                        last.clone_from(&found);
                        tell(found).await;
                    }
                    _ => wanted = true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::BytesMut;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::mpsc;

    /// The computer's end of the lane, in memory.
    struct Pair {
        in_: tokio::sync::Mutex<mpsc::UnboundedReceiver<DataChannelEvent>>,
        out: mpsc::UnboundedSender<String>,
    }
    #[async_trait::async_trait]
    impl Channel for Pair {
        async fn send_text(&self, text: &str) -> std::io::Result<()> {
            self.out
                .send(text.to_owned())
                .map_err(|_| std::io::ErrorKind::BrokenPipe.into())
        }
        async fn send(&self, _: BytesMut) -> std::io::Result<()> {
            Ok(())
        }
        async fn poll(&self) -> Option<DataChannelEvent> {
            self.in_.lock().await.recv().await
        }
        async fn close(&self) -> std::io::Result<()> {
            Ok(())
        }
        async fn set_buffered_amount_high_threshold(&self, _: u32) -> std::io::Result<()> {
            Ok(())
        }
        async fn set_buffered_amount_low_threshold(&self, _: u32) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn it_looks_only_when_asked_once_at_a_time_and_never_while_locked() {
        let (to, in_) = mpsc::unbounded_channel();
        let (out, mut from) = mpsc::unbounded_channel();
        let lane: Arc<dyn Channel> = Arc::new(Pair {
            in_: tokio::sync::Mutex::new(in_),
            out,
        });
        let (unlocked, looks) = (
            Arc::new(AtomicBool::new(false)),
            Arc::<AtomicUsize>::default(),
        );
        let (state, count) = (unlocked.clone(), looks.clone());
        let served = tokio::spawn(async move {
            serve(
                &lane,
                || state.load(Ordering::Acquire),
                || false,
                || {
                    count.fetch_add(1, Ordering::AcqRel);
                    async {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        json!({"type":"findings","findings":[{"name":"C:","fixes":["recycle"]}]})
                    }
                },
                |fix| async move {
                    assert_eq!(fix, Fix::Recycle('C'));
                    json!({"type":"fixed"})
                },
            )
            .await
        });
        let ask = |text: &str| {
            to.send(DataChannelEvent::OnMessage(
                webrtc::data_channel::RTCDataChannelMessage {
                    is_string: true,
                    data: BytesMut::from(text),
                },
            ))
            .unwrap()
        };
        to.send(DataChannelEvent::OnOpen).unwrap();
        // Nothing was found yet, so there is nothing to put right.
        ask(r#"{"type":"fix","fix":"recycle","name":"C:"}"#);
        ask(r#"{"type":"run"}"#);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"waiting"}"#);
        assert_eq!(looks.load(Ordering::Acquire), 0);
        unlocked.store(true, Ordering::Release);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"working"}"#);
        ask(r#"{"type":"run"}"#);
        // Locked before it is done: that answer stays here, and it looks again afterwards.
        unlocked.store(false, Ordering::Release);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"waiting"}"#);
        unlocked.store(true, Ordering::Release);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"working"}"#);
        assert!(from.recv().await.unwrap().contains("findings"));
        assert_eq!(looks.load(Ordering::Acquire), 2);
        // Something else than was offered does nothing. What was offered is done, and it looks again.
        ask(r#"{"type":"fix","fix":"recycle","name":"D:"}"#);
        ask(r#"{"type":"fix","fix":"recycle","name":"C:"}"#);
        ask(r#"{"type":"fix","fix":"recycle","name":"C:"}"#);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"fixing"}"#);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"fixed"}"#);
        assert_eq!(from.recv().await.unwrap(), r#"{"type":"working"}"#);
        assert!(from.recv().await.unwrap().contains("findings"));
        assert_eq!(looks.load(Ordering::Acquire), 3);
        to.send(DataChannelEvent::OnClose).unwrap();
        assert!(served.await.unwrap(), "it may open again");
    }
}
