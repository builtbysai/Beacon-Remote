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
