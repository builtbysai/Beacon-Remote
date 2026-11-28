//! The channel the feature transports (files, clipboard, drive, print, UI tree, input) talk through.
//!
//! ADR 0068 stage 2 carries these features over the one console connection: the sign-in worker (SYSTEM) owns the
//! WebRTC connection, but the features must run as the signed-in user, so their messages will be relayed to the
//! user's own session process over a local pipe. WebRTC's `DataChannel` trait is sealed, so a pipe cannot pose as one;
//! the transports therefore use this small interface instead, which a WebRTC data channel provides today
//! ([`rtc`]) and a relay pipe can provide next. It keeps WebRTC's own event type, so transport code is unchanged.
use bytes::BytesMut;
use std::{io, sync::Arc};
use webrtc::data_channel::{DataChannel, DataChannelEvent};

#[async_trait::async_trait]
pub trait Channel: Send + Sync + 'static {
    async fn send_text(&self, text: &str) -> io::Result<()>;
    async fn send(&self, data: BytesMut) -> io::Result<()>;
    /// The next event, or None once the channel is gone.
    async fn poll(&self) -> Option<DataChannelEvent>;
    async fn close(&self) -> io::Result<()>;
    async fn set_buffered_amount_high_threshold(&self, threshold: u32) -> io::Result<()>;
    async fn set_buffered_amount_low_threshold(&self, threshold: u32) -> io::Result<()>;
}

/// Feature channels carried over one local stream (the relay pipe from the sign-in worker, ADR 0068 stage 2). Each
/// returned channel is one numbered lane of `beacon_remote_session::relay_wire`; the far end's `Open` and `Close`
/// frames become this side's open and close events, and the end of the stream closes every lane.
// Used once the session process serves the worker's relay pipe (ADR 0068 stage 2, next step).
#[allow(dead_code)]
pub fn relayed<S>(stream: S, lanes: u8) -> Vec<Arc<Relayed>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
{
    use beacon_remote_session::relay_wire::{read_frame, Kind, MAX_CHANNELS};
    let lanes = lanes.min(MAX_CHANNELS);
    let stream: Box<dyn RelayStream> = Box::new(stream);
    let (mut input, output) = tokio::io::split(stream);
    let writer = Arc::new(tokio::sync::Mutex::new(output));
    let mut senders = Vec::new();
    let mut channels = Vec::new();
    for lane in 0..lanes {
        let (sender, receiver) = tokio::sync::mpsc::channel(64);
        senders.push(sender);
        channels.push(Arc::new(Relayed {
            lane,
            writer: writer.clone(),
            inbox: tokio::sync::Mutex::new(receiver),
        }));
    }
    tokio::spawn(async move {
        while let Ok(Some(frame)) = read_frame(&mut input).await {
            let Some(sender) = senders.get(frame.channel as usize) else {
                break;
            };
            let event = match frame.kind {
                Kind::Open => DataChannelEvent::OnOpen,
                Kind::Close => DataChannelEvent::OnClose,
                Kind::Text | Kind::Binary => {
                    DataChannelEvent::OnMessage(webrtc::data_channel::RTCDataChannelMessage {
                        is_string: frame.kind == Kind::Text,
                        data: BytesMut::from(&frame.payload[..]),
                    })
                }
            };
            if sender.send(event).await.is_err() {
                continue;
            }
        }
        // The stream ended or broke: every lane is closed.
        for sender in senders {
            let _ = sender.send(DataChannelEvent::OnClose).await;
        }
    });
    channels
}

/// One lane of a relay stream (see [`relayed`]).
// Used once the session process serves the worker's relay pipe (ADR 0068 stage 2, next step).
#[allow(dead_code)]
pub struct Relayed {
    lane: u8,
    writer: Arc<tokio::sync::Mutex<tokio::io::WriteHalf<Box<dyn RelayStream>>>>,
    inbox: tokio::sync::Mutex<tokio::sync::mpsc::Receiver<DataChannelEvent>>,
}

/// What a relay stream must be; boxed so lanes share one writer type.
// Used once the session process serves the worker's relay pipe (ADR 0068 stage 2, next step).
#[allow(dead_code)]
pub trait RelayStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> RelayStream for T {}

#[allow(dead_code)]
impl Relayed {
    /// Tells the far end this lane is open.
    pub async fn open(&self) -> io::Result<()> {
        self.frame(beacon_remote_session::relay_wire::Kind::Open, &[])
            .await
    }
    async fn frame(
        &self,
        kind: beacon_remote_session::relay_wire::Kind,
        payload: &[u8],
    ) -> io::Result<()> {
        let mut writer = self.writer.lock().await;
        beacon_remote_session::relay_wire::write_frame(&mut *writer, self.lane, kind, payload).await
    }
}

#[async_trait::async_trait]
impl Channel for Relayed {
    async fn send_text(&self, text: &str) -> io::Result<()> {
        self.frame(
            beacon_remote_session::relay_wire::Kind::Text,
            text.as_bytes(),
        )
        .await
    }
    async fn send(&self, data: BytesMut) -> io::Result<()> {
        self.frame(beacon_remote_session::relay_wire::Kind::Binary, &data)
            .await
    }
    async fn poll(&self) -> Option<DataChannelEvent> {
        self.inbox.lock().await.recv().await
    }
    async fn close(&self) -> io::Result<()> {
        self.frame(beacon_remote_session::relay_wire::Kind::Close, &[])
            .await
    }
    // A pipe write waits until it is taken, so it needs no separate buffer signals.
    async fn set_buffered_amount_high_threshold(&self, _threshold: u32) -> io::Result<()> {
        Ok(())
    }
    async fn set_buffered_amount_low_threshold(&self, _threshold: u32) -> io::Result<()> {
        Ok(())
    }
}

/// A WebRTC data channel as a transport channel.
pub fn rtc(channel: Arc<dyn DataChannel>) -> Arc<dyn Channel> {
    Arc::new(Rtc(channel))
}

struct Rtc(Arc<dyn DataChannel>);

fn failed(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

#[async_trait::async_trait]
impl Channel for Rtc {
    async fn send_text(&self, text: &str) -> io::Result<()> {
        self.0.send_text(text).await.map_err(failed)
    }
    async fn send(&self, data: BytesMut) -> io::Result<()> {
        self.0.send(data).await.map_err(failed)
    }
    async fn poll(&self) -> Option<DataChannelEvent> {
        self.0.poll().await
    }
    async fn close(&self) -> io::Result<()> {
        self.0.close().await.map_err(failed)
    }
    async fn set_buffered_amount_high_threshold(&self, threshold: u32) -> io::Result<()> {
        self.0
            .set_buffered_amount_high_threshold(threshold)
            .await
            .map_err(failed)
    }
    async fn set_buffered_amount_low_threshold(&self, threshold: u32) -> io::Result<()> {
        self.0
            .set_buffered_amount_low_threshold(threshold)
            .await
            .map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn next_text(channel: &Relayed) -> Option<String> {
        loop {
            match channel.poll().await? {
                DataChannelEvent::OnMessage(message) if message.is_string => {
                    return Some(String::from_utf8_lossy(&message.data).into_owned())
                }
                DataChannelEvent::OnClose => return None,
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn lanes_carry_messages_open_and_close_independently() {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let worker = relayed(a, 2);
        let user = relayed(b, 2);
        worker[1].open().await.unwrap();
        assert!(matches!(
            user[1].poll().await,
            Some(DataChannelEvent::OnOpen)
        ));
        worker[1].send_text("{\"type\":\"list\"}").await.unwrap();
        user[0].send_text("clipboard").await.unwrap();
        assert_eq!(
            next_text(&user[1]).await.as_deref(),
            Some("{\"type\":\"list\"}")
        );
        assert_eq!(next_text(&worker[0]).await.as_deref(), Some("clipboard"));
        worker[1]
            .send(BytesMut::from(&[1u8, 2, 3][..]))
            .await
            .unwrap();
        match user[1].poll().await {
            Some(DataChannelEvent::OnMessage(message)) => {
                assert!(!message.is_string);
                assert_eq!(&message.data[..], &[1, 2, 3]);
            }
            _ => panic!("expected a binary message"),
        }
        user[1].close().await.unwrap();
        assert!(matches!(
            worker[1].poll().await,
            Some(DataChannelEvent::OnClose)
        ));
    }

    #[tokio::test]
    async fn the_end_of_the_stream_closes_every_lane() {
        let (a, b) = tokio::io::duplex(1024);
        let user = relayed(b, 3);
        drop(a);
        for lane in &user {
            assert!(matches!(lane.poll().await, Some(DataChannelEvent::OnClose)));
        }
    }
}
