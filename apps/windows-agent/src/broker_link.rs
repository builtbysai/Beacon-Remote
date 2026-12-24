//! ADR 0069 stage 4b, the worker's side of the network broker's pipe. It never trusts the broker: every frame is
//! decoded by `broker_wire`, must fit what this side knows is open, and may not exceed the lane's window. Anything
//! else ends the link, and with it the connection (fail closed). Used only in builds with the `network-broker` feature.
use crate::{
    broker_wire::{
        encode, encode_video, Decoder, Direction, Frame, Start, LANE_WINDOW, MAX_LANES,
        MAX_LANE_MESSAGE, VIDEO_WINDOW,
    },
    signin_lane::Lane,
    signin_signaling::{Command, RELAY_SCOPES},
};
use bytes::BytesMut;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, Semaphore},
    task::JoinHandle,
};
use webrtc::data_channel::{DataChannelEvent, RTCDataChannelMessage};
use zeroize::Zeroizing;

fn ended() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "The network broker's lane ended")
}

/// What a message counts for in a lane's window: its bytes and a little for itself, so empty ones are bounded too.
pub(crate) fn cost(length: usize) -> usize {
    length + 64
}

/// How much one direction of a lane may have on its way. The far side gives room back; giving back more than was taken
/// is a protocol error.
pub(crate) struct Window {
    room: Semaphore,
    used: AtomicUsize,
}
impl Window {
    pub(crate) fn new(size: usize) -> Arc<Self> {
        Arc::new(Self {
            room: Semaphore::new(size),
            used: AtomicUsize::new(0),
        })
    }
    pub(crate) async fn take(&self, amount: usize) -> io::Result<()> {
        let permits = u32::try_from(amount).map_err(|_| ended())?;
        self.room
            .acquire_many(permits)
            .await
            .map_err(|_| ended())?
            .forget();
        self.used.fetch_add(amount, Ordering::AcqRel);
        Ok(())
    }
    #[must_use]
    pub(crate) fn give(&self, amount: usize) -> bool {
        let given = self
            .used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_sub(amount)
            })
            .is_ok();
        if given {
            self.room.add_permits(amount);
        }
        given
    }
    pub(crate) fn close(&self) {
        self.room.close();
    }
}

/// Frames for the far side, written in order by one task. Unbounded on purpose: everything in it is already bounded by
/// a window, so no sender can hold up another lane.
pub(crate) type Outgoing = mpsc::UnboundedSender<Zeroizing<Vec<u8>>>;
pub(crate) fn queue(out: &Outgoing, frame: &Frame) -> io::Result<()> {
    let bytes = encode(frame).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    out.send(Zeroizing::new(bytes)).map_err(|_| ended())
}
/// Writes queued frames until the queue closes or the pipe breaks.
pub(crate) fn writer<W: AsyncWrite + Send + Unpin + 'static>(
    mut pipe: W,
    mut frames: mpsc::UnboundedReceiver<Zeroizing<Vec<u8>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(frame) = frames.recv().await {
            if pipe.write_all(&frame).await.is_err() {
                return;
            }
        }
        let _ = pipe.flush().await;
    })
}
/// Reads whole frames for one side; `each` returns false to stop. Says why it ended.
pub(crate) async fn read_frames<R: AsyncRead + Unpin>(
    mut pipe: R,
    direction: Direction,
    mut each: impl FnMut(Frame) -> bool,
) -> &'static str {
    let mut decoder = Decoder::new(direction);
    let mut buffer = Zeroizing::new(vec![0u8; 64 * 1024]);
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return "its pipe closed",
            Ok(read) => decoder.push(&buffer[..read]),
        }
        loop {
            match decoder.next_frame() {
                Ok(Some(frame)) => {
                    if !each(frame) {
                        return "it broke the protocol";
                    }
                }
                Ok(None) => break,
                Err(_) => return "it sent an invalid frame",
            }
        }
    }
}

struct Live {
    /// Which opening of the lane this is: a handle from an earlier one can do nothing to it.
    id: u64,
    opened: bool,
    events: mpsc::UnboundedSender<DataChannelEvent>,
    /// Worker to broker.
    window: Arc<Window>,
    /// Bytes from the viewer not yet taken here.
    waiting: Arc<AtomicUsize>,
}
enum Slot {
    Free,
    Live(Live),
    /// Closed here; the broker has not said so yet, and what it already sent is dropped.
    Closing,
}
struct Lanes {
    slots: [Slot; MAX_LANES as usize],
    next: u64,
    connected: bool,
}
struct Inner {
    out: Mutex<Option<Outgoing>>,
    lanes: Mutex<Lanes>,
    video: Arc<Window>,
    keyframe: AtomicBool,
    ended: Mutex<Option<&'static str>>,
}
impl Inner {
    fn queue(&self, frame: &Frame) -> io::Result<()> {
        let out = self.out.lock().map_err(|_| ended())?;
        queue(out.as_ref().ok_or_else(ended)?, frame)
    }
    fn lanes(&self) -> std::sync::MutexGuard<'_, Lanes> {
        self.lanes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    fn end(&self, reason: &'static str) {
        if let Ok(mut said) = self.ended.lock() {
            said.get_or_insert(reason);
        }
        self.video.close();
        for slot in &mut self.lanes().slots {
            if let Slot::Live(live) = std::mem::replace(slot, Slot::Free) {
                live.window.close();
                let _ = live.events.send(DataChannelEvent::OnClose);
            }
        }
    }
    fn open(self: &Arc<Self>, lane: u8, lanes: &mut Lanes) -> BrokerLane {
        let (events, receiver) = mpsc::unbounded_channel();
        let window = Window::new(LANE_WINDOW);
        let waiting = Arc::new(AtomicUsize::new(0));
        lanes.next += 1;
        let id = lanes.next;
        lanes.slots[lane as usize] = Slot::Live(Live {
            id,
            opened: false,
            events,
            window: window.clone(),
            waiting: waiting.clone(),
        });
        BrokerLane {
            lane,
            id,
            inner: self.clone(),
            events: tokio::sync::Mutex::new(receiver),
            window,
            waiting,
        }
    }
    /// One frame from the broker; false if it may not say that now.
    fn receive(
        &self,
        frame: Frame,
        connected: &(impl Fn() -> bool + Send + Sync),
        permissions: &mpsc::Sender<serde_json::Value>,
    ) -> bool {
        match frame {
            Frame::Connected => {
                let mut lanes = self.lanes();
                let first = !std::mem::replace(&mut lanes.connected, true);
                drop(lanes);
                first && connected()
            }
            Frame::Opened(lane) => {
                let mut lanes = self.lanes();
                let connected = lanes.connected;
                match &mut lanes.slots[lane as usize] {
                    Slot::Live(live) if connected && !live.opened => {
                        live.opened = true;
                        let _ = live.events.send(DataChannelEvent::OnOpen);
                        true
                    }
                    Slot::Closing => true,
                    _ => false,
                }
            }
            Frame::Received { lane, text, bytes } => match &mut self.lanes().slots[lane as usize] {
                Slot::Live(live) if live.opened => {
                    let amount = cost(bytes.len());
                    if live.waiting.fetch_add(amount, Ordering::AcqRel) + amount > LANE_WINDOW {
                        return false;
                    }
                    let _ = live
                        .events
                        .send(DataChannelEvent::OnMessage(RTCDataChannelMessage {
                            is_string: text,
                            data: BytesMut::from(&bytes[..]),
                        }));
                    true
                }
                Slot::Closing => true,
                _ => false,
            },
            Frame::LaneClosed(lane) => {
                let mut lanes = self.lanes();
                match std::mem::replace(&mut lanes.slots[lane as usize], Slot::Free) {
                    Slot::Live(live) => {
                        live.window.close();
                        let _ = live.events.send(DataChannelEvent::OnClose);
                        true
                    }
                    Slot::Closing => true,
                    Slot::Free => false,
                }
            }
            Frame::Sent { lane, bytes } => match &self.lanes().slots[lane as usize] {
                Slot::Live(live) => live.window.give(bytes as usize),
                Slot::Closing => true,
                Slot::Free => false,
            },
            Frame::VideoSent => self.video.give(1),
            Frame::Keyframe => {
                self.keyframe.store(true, Ordering::Release);
                true
            }
            Frame::Permission(step) => {
                permission_step(&step).is_some_and(|step| permissions.try_send(step).is_ok())
            }
            Frame::Stats(_) => true,
            // Closed, and kinds only the worker sends (the decoder already refused those).
            _ => false,
        }
    }
}

/// A server's permission step, rebuilt from only the fields the relay's control lane takes. The owner still decides
/// it at the computer: a compromised broker can ask, as a malicious server could, never answer.
fn permission_step(payload: &[u8]) -> Option<serde_json::Value> {
    let body: serde_json::Value = serde_json::from_slice(payload).ok()?;
    let id = body["id"].as_str()?;
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    if parsed.is_nil() || parsed.to_string() != id {
        return None;
    }
    match body["type"].as_str()? {
        "permission-prompt" => {
            let scope = body["scope"]
                .as_str()
                .filter(|scope| RELAY_SCOPES.contains(scope))?;
            let wait = body["timeoutMs"]
                .as_u64()
                .filter(|wait| (1..=30_000).contains(wait))?;
            Some(
                serde_json::json!({"type":"permission-prompt","id":id,"scope":scope,"timeoutMs":wait}),
            )
        }
        kind @ ("permission-dismiss" | "permission-commit") => {
            Some(serde_json::json!({"type":kind,"id":id}))
        }
        _ => None,
    }
}

/// The running link. Dropping it closes the pipe.
pub(crate) struct Link {
    inner: Arc<Inner>,
    pub(crate) permissions: mpsc::Receiver<serde_json::Value>,
    reader: JoinHandle<()>,
    writer: Option<JoinHandle<()>>,
}
impl Link {
    /// Hands the broker its connection. `connected` runs once, when the viewer is connected and before anything the
    /// viewer sends is passed on; it returns whether this worker's own authority allows it. Also returns the input lane.
    pub(crate) fn start<S>(
        pipe: S,
        start: Start,
        connected: impl Fn() -> bool + Send + Sync + 'static,
    ) -> io::Result<(Self, Arc<dyn Lane>)>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (input, output) = tokio::io::split(pipe);
        let (out, frames) = mpsc::unbounded_channel();
        queue(&out, &Frame::Start(start))?;
        let inner = Arc::new(Inner {
            out: Mutex::new(Some(out)),
            lanes: Mutex::new(Lanes {
                slots: std::array::from_fn(|_| Slot::Free),
                next: 0,
                connected: false,
            }),
            video: Window::new(VIDEO_WINDOW),
            keyframe: AtomicBool::new(false),
            ended: Mutex::new(None),
        });
        let lane = inner.open(0, &mut inner.lanes());
        let (steps, permissions) = mpsc::channel(64);
        let reading = inner.clone();
        let reader = tokio::spawn(async move {
            let reason = read_frames(input, Direction::ToWorker, |frame| {
                reading.receive(frame, &connected, &steps)
            })
            .await;
            reading.end(reason);
        });
        Ok((
            Self {
                inner,
                permissions,
                reader,
                writer: Some(writer(output, frames)),
            },
            Arc::new(lane),
        ))
    }
    /// Why the link ended, once it has.
    pub(crate) fn ended(&self) -> Option<&'static str> {
        self.inner.ended.lock().map_or(Some("poisoned"), |why| *why)
    }
    pub(crate) fn take_keyframe_request(&self) -> bool {
        self.inner.keyframe.swap(false, Ordering::AcqRel)
    }
    /// Opens a lane's channel to the viewer. A lane still closing is waited for, briefly.
    pub(crate) async fn open(&self, lane: u8) -> io::Result<Arc<dyn Lane>> {
        for _ in 0..200 {
            {
                let mut lanes = self.inner.lanes();
                match lanes.slots.get(lane as usize) {
                    Some(Slot::Free) if self.ended().is_none() => {
                        self.inner.queue(&Frame::OpenLane(lane))?;
                        return Ok(Arc::new(self.inner.open(lane, &mut lanes)));
                    }
                    Some(Slot::Closing) => {}
                    _ => return Err(ended()),
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Err(ended())
    }
    /// Sends one encoded frame; waits while the network has not taken the ones before.
    pub(crate) async fn video(&self, duration: Duration, encoded: &[u8]) -> io::Result<()> {
        self.inner.video.take(1).await?;
        let duration = u32::try_from(duration.as_micros()).unwrap_or(u32::MAX);
        let frame = encode_video(duration, encoded)
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let out = self.inner.out.lock().map_err(|_| ended())?;
        out.as_ref()
            .ok_or_else(ended)?
            .send(frame)
            .map_err(|_| ended())
    }
    /// The owner's permission options or decision, for the viewer's signaling.
    pub(crate) fn answer(&self, command: &Command) -> io::Result<()> {
        self.inner
            .queue(&Frame::Answer(serde_json::to_vec(command)?))
    }
    /// Tells the broker to end the connection and gives it a moment to hear it.
    pub(crate) async fn stop(&mut self) {
        let _ = self.inner.queue(&Frame::Stop);
        if let Ok(mut out) = self.inner.out.lock() {
            *out = None;
        }
        if let Some(writer) = self.writer.take() {
            let abort = writer.abort_handle();
            if tokio::time::timeout(Duration::from_millis(250), writer)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
        self.inner.end("stopped");
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.reader.abort();
        if let Some(writer) = &self.writer {
            writer.abort();
        }
        self.inner.end("stopped");
    }
}

/// One lane of the link, for as long as this opening of it lasts.
struct BrokerLane {
    lane: u8,
    id: u64,
    inner: Arc<Inner>,
    events: tokio::sync::Mutex<mpsc::UnboundedReceiver<DataChannelEvent>>,
    window: Arc<Window>,
    waiting: Arc<AtomicUsize>,
}
impl BrokerLane {
    async fn message(&self, text: bool, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > MAX_LANE_MESSAGE {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.window.take(cost(bytes.len())).await?;
        self.queue(&Frame::Send {
            lane: self.lane,
            text,
            bytes: bytes.to_vec(),
        })
    }
    /// Queues a frame about this lane, only while this opening of it is the live one.
    fn queue(&self, frame: &Frame) -> io::Result<()> {
        let lanes = self.inner.lanes();
        match &lanes.slots[self.lane as usize] {
            Slot::Live(live) if live.id == self.id => self.inner.queue(frame),
            _ => Err(ended()),
        }
    }
}
#[async_trait::async_trait]
impl Lane for BrokerLane {
    async fn send_text(&self, text: &str) -> io::Result<()> {
        self.message(true, text.as_bytes()).await
    }
    async fn send(&self, data: BytesMut) -> io::Result<()> {
        self.message(false, &data).await
    }
    async fn poll(&self) -> Option<DataChannelEvent> {
        let event = self.events.lock().await.recv().await;
        if let Some(DataChannelEvent::OnMessage(message)) = &event {
            let amount = cost(message.data.len());
            self.waiting.fetch_sub(amount, Ordering::AcqRel);
            let _ = self.queue(&Frame::Taken {
                lane: self.lane,
                bytes: amount as u32,
            });
        }
        event
    }
    async fn close(&self) -> io::Result<()> {
        let mut lanes = self.inner.lanes();
        let slot = &mut lanes.slots[self.lane as usize];
        if !matches!(slot, Slot::Live(live) if live.id == self.id) {
            return Ok(());
        }
        if let Slot::Live(live) = std::mem::replace(slot, Slot::Closing) {
            live.window.close();
            let _ = live.events.send(DataChannelEvent::OnClose);
        }
        self.inner.queue(&Frame::CloseLane(self.lane))
    }
}
