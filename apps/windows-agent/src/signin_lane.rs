//! One data-channel lane as the worker's input and feature code sees it: a WebRTC data channel of this process, or a
//! lane of the network broker's pipe (ADR 0069 stage 4b). WebRTC's own trait is sealed, so a pipe cannot pose as one.
use bytes::BytesMut;
use std::{io, sync::Arc};
use webrtc::data_channel::{DataChannel, DataChannelEvent};

#[async_trait::async_trait]
pub(crate) trait Lane: Send + Sync + 'static {
    async fn send_text(&self, text: &str) -> io::Result<()>;
    async fn send(&self, data: BytesMut) -> io::Result<()>;
    /// The next event, or None once the lane is gone.
    async fn poll(&self) -> Option<DataChannelEvent>;
    async fn close(&self) -> io::Result<()>;
}

/// A data channel of this process's own peer connection.
pub(crate) struct Direct(pub(crate) Arc<dyn DataChannel>);

#[async_trait::async_trait]
impl Lane for Direct {
    async fn send_text(&self, text: &str) -> io::Result<()> {
        self.0.send_text(text).await.map_err(io::Error::other)
    }
    async fn send(&self, data: BytesMut) -> io::Result<()> {
        self.0.send(data).await.map_err(io::Error::other)
    }
    async fn poll(&self) -> Option<DataChannelEvent> {
        self.0.poll().await
    }
    async fn close(&self) -> io::Result<()> {
        self.0.close().await.map_err(io::Error::other)
    }
}
