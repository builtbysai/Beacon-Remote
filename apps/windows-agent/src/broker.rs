//! ADR 0069 stage 4b: the network broker, the process that faces the network for one connection. It opens the lease's
//! signaling with the proof the worker signed, holds the peer connection, and copies encoded video and data-channel
//! messages between the viewer and the worker's pipe. It decides nothing: it has no key, no desktop and no authority,
//! and it ends when the worker says Stop or its pipe closes. `broker_sandbox.rs` starts it with the least it needs.
use crate::{
    broker_link::{cost, queue, read_frames, writer, Outgoing, Window},
    broker_wire::{Direction, Frame, Start, LANE_WINDOW, MAX_LANES, VIDEO_WINDOW},
    signin_media::{
        by_road, configured_peer, hidden_name, home, local_candidate, reveal, video_track,
        AbortOnDrop, Roads, MAX_LOOKUPS, MAX_WAITING, SSRC,
    },
    signin_relay::{lane_channel, own_channel, owner_permission},
    signin_signaling::{Binding, Candidate, Command, Credential, Event, Gate, SignInSignaling},
    HostError,
};
use beacon_remote_session::feedback::is_keyframe_request;
use bytes::BytesMut;
use rtc::media::Sample;
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent},
    media_stream::{
        track_local::{TrackLocal, TrackLocalEvent},
        track_remote::TrackRemote,
    },
    peer_connection::{
        PeerConnection, PeerConnectionEventHandler, RTCIceCandidateInit, RTCPeerConnectionIceEvent,
        RTCPeerConnectionState, RTCSessionDescription,
    },
    rtp_transceiver::RTCRtpTransceiverDirection,
};

fn rejected() -> HostError {
    "The network broker's connection ended or was rejected".into()
}

/// Whether the connection goes on. The signaling client asks it before every step.
struct Going(AtomicBool);
impl Gate for Going {
    fn check(&self) -> Result<(), HostError> {
        if self.0.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(rejected())
        }
    }
    fn stop(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What the peer connection and the lanes' tasks tell the main loop.
enum Notice {
    Candidate(RTCIceCandidateInit),
    Connected,
    Lost,
    /// A lane's channel ended (its number and which opening of it).
    LaneEnded(u8, u64),
}
struct Handler(mpsc::Sender<Notice>, Roads);
impl Handler {
    /// The loop is bounded and quick; if it cannot keep up with these, the connection is not worth keeping.
    fn say(&self, notice: Notice) {
        if self.0.try_send(notice).is_err() {
            let sender = self.0.clone();
            tokio::spawn(async move {
                let _ = sender.send(Notice::Lost).await;
            });
        }
    }
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        match local_candidate(&self.1, event) {
            Ok(None) => {}
            Ok(Some(candidate)) => self.say(Notice::Candidate(candidate)),
            Err(_) => self.say(Notice::Lost),
        }
    }
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        match state {
            RTCPeerConnectionState::Connected => self.say(Notice::Connected),
            RTCPeerConnectionState::Disconnected
            | RTCPeerConnectionState::Failed
            | RTCPeerConnectionState::Closed => self.say(Notice::Lost),
            _ => {}
        }
    }
    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        // Channels this side opened are reported here too. The viewer may open none.
        if channel.label().await.is_ok_and(|label| own_channel(&label)) {
            return;
        }
        self.say(Notice::Lost);
        let _ = tokio::time::timeout(Duration::from_millis(250), channel.close()).await;
    }
    async fn on_track(&self, _track: Arc<dyn TrackRemote>) {
        self.say(Notice::Lost);
    }
}

/// The worker hears Connected once, and always before anything on a lane.
struct Announcer {
    out: Outgoing,
    connected: Mutex<bool>,
}
impl Announcer {
    fn connected(&self) {
        let mut said = self.connected.lock().unwrap_or_else(|p| p.into_inner());
        if !std::mem::replace(&mut *said, true) {
            let _ = queue(&self.out, &Frame::Connected);
        }
    }
    fn opened(&self, lane: u8) {
        self.connected();
        let _ = queue(&self.out, &Frame::Opened(lane));
    }
}

/// One open lane: a task for each direction, so a lane that stands still holds up nothing else.
struct OpenLane {
    id: u64,
    /// Worker to viewer; None once the worker asked to close it (what is queued still goes out).
    out: Option<mpsc::UnboundedSender<(bool, Vec<u8>)>>,
    closing: Option<Instant>,
    /// Bytes from the worker not yet handed to the network.
    waiting: Arc<AtomicUsize>,
    /// Viewer to worker.
    window: Arc<Window>,
    /// Cleared, under its lock, before LaneClosed is said: the tasks say nothing after that.
    live: Arc<Mutex<bool>>,
    _tasks: [AbortOnDrop; 2],
}
fn while_live(live: &Mutex<bool>, say: impl FnOnce()) -> bool {
    let live = live.lock().unwrap_or_else(|p| p.into_inner());
    if *live {
        say();
    }
    *live
}
impl OpenLane {
    fn start(
        lane: u8,
        id: u64,
        channel: Arc<dyn DataChannel>,
        announcer: Arc<Announcer>,
        notices: mpsc::Sender<Notice>,
    ) -> Self {
        let live = Arc::new(Mutex::new(true));
        let window = Window::new(LANE_WINDOW);
        let waiting = Arc::new(AtomicUsize::new(0));
        let (out, mut messages) = mpsc::unbounded_channel::<(bool, Vec<u8>)>();
        let reader = {
            let (channel, announcer, notices) =
                (channel.clone(), announcer.clone(), notices.clone());
            let (live, window) = (live.clone(), window.clone());
            tokio::spawn(async move {
                while let Some(event) = channel.poll().await {
                    match event {
                        DataChannelEvent::OnOpen => {
                            while_live(&live, || announcer.opened(lane));
                        }
                        DataChannelEvent::OnMessage(message) => {
                            if window.take(cost(message.data.len())).await.is_err() {
                                break;
                            }
                            let frame = Frame::Received {
                                lane,
                                text: message.is_string,
                                bytes: message.data.to_vec(),
                            };
                            let mut sent = Ok(());
                            while_live(&live, || sent = queue(&announcer.out, &frame));
                            if sent.is_err() {
                                break;
                            }
                        }
                        DataChannelEvent::OnClose | DataChannelEvent::OnError => break,
                        _ => {}
                    }
                }
                let _ = notices.send(Notice::LaneEnded(lane, id)).await;
            })
        };
        let sender = {
            let (live, waiting) = (live.clone(), waiting.clone());
            tokio::spawn(async move {
                while let Some((text, bytes)) = messages.recv().await {
                    let amount = cost(bytes.len());
                    let sent = if text {
                        match std::str::from_utf8(&bytes) {
                            Ok(text) => channel.send_text(text).await.is_ok(),
                            Err(_) => false,
                        }
                    } else {
                        channel.send(BytesMut::from(&bytes[..])).await.is_ok()
                    };
                    if !sent {
                        break;
                    }
                    waiting.fetch_sub(amount, Ordering::AcqRel);
                    while_live(&live, || {
                        let _ = queue(
                            &announcer.out,
                            &Frame::Sent {
                                lane,
                                bytes: amount as u32,
                            },
                        );
                    });
                }
                let _ = channel.close().await;
                let _ = notices.send(Notice::LaneEnded(lane, id)).await;
            })
        };
        Self {
            id,
            out: Some(out),
            closing: None,
            waiting,
            window,
            live,
            _tasks: [AbortOnDrop(reader), AbortOnDrop(sender)],
        }
    }
    /// A message from the worker; false if it exceeds the lane's window.
    fn send(&self, text: bool, bytes: Vec<u8>) -> bool {
        let amount = cost(bytes.len());
        if self.waiting.fetch_add(amount, Ordering::AcqRel) + amount > LANE_WINDOW {
            return false;
        }
        if let Some(out) = &self.out {
            let _ = out.send((text, bytes));
        }
        true
    }
    fn end(self, lane: u8, out: &Outgoing) {
        *self.live.lock().unwrap_or_else(|p| p.into_inner()) = false;
        let _ = queue(out, &Frame::LaneClosed(lane));
    }
}

/// Each step of setting up the connection, bounded.
async fn step<T, E>(future: impl Future<Output = Result<T, E>>) -> Result<T, HostError> {
    tokio::time::timeout(Duration::from_secs(2), future)
        .await
        .map_err(|_| rejected())?
        .map_err(|_| rejected())
}

/// Serves one connection over the worker's pipe until either side ends it.
pub(crate) async fn serve<S>(pipe: S) -> Result<(), HostError>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (input, output) = tokio::io::split(pipe);
    let (out, queued) = mpsc::unbounded_channel();
    let writing = writer(output, queued);
    // Unbounded, but every kind in it is held to its window or count below.
    let (frames, mut from_worker) = mpsc::unbounded_channel();
    let _reading = AbortOnDrop(tokio::spawn(async move {
        read_frames(input, Direction::ToBroker, |frame| {
            frames.send(frame).is_ok()
        })
        .await;
    }));
    let going = Arc::new(Going(AtomicBool::new(true)));
    // The broker may be started before there is a lease; the pipe closing ends the wait.
    let result = match from_worker.recv().await {
        Some(Frame::Start(start)) => connection(start, &mut from_worker, &out, going.clone()).await,
        _ => Err(rejected()),
    };
    going.stop();
    let _ = queue(&out, &Frame::Closed);
    drop(out);
    let _ = tokio::time::timeout(Duration::from_millis(250), writing).await;
    result
}

async fn connection(
    start: Start,
    from_worker: &mut mpsc::UnboundedReceiver<Frame>,
    out: &Outgoing,
    going: Arc<Going>,
) -> Result<(), HostError> {
    let home_only = start.home_only;
    let signaling = SignInSignaling::start_inner(
        reqwest::Url::parse(&start.server).map_err(|_| rejected())?,
        Binding {
            lease: start.lease_id,
            instance: start.instance_id,
            console: start.console_session_id,
        },
        Credential::Signed {
            proof: start.proof,
            public_key: start.worker_public_key,
        },
        going,
    )?;
    // Until the viewer is there, the worker can only say Stop.
    let started = Instant::now();
    let mut ready = None;
    loop {
        match signaling.try_event()? {
            Some(Event::Ready(config)) if ready.is_none() => ready = Some(config),
            Some(Event::PeerReady) => break,
            Some(_) => return Err(rejected()),
            None => {
                tokio::select! {
                    _ = from_worker.recv() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {}
                }
            }
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err(rejected());
        }
    }
    let ready = ready.ok_or_else(rejected)?;
    let (notices, mut heard) = mpsc::channel(64);
    let roads = Roads::here();
    let (codec, builder) = configured_peer(
        &ready,
        home_only,
        Arc::new(Handler(notices.clone(), roads.clone())),
    )?;
    let pc: Arc<dyn PeerConnection> = Arc::new(step(builder.build()).await?);
    let result = connected(
        Peer {
            pc: pc.clone(),
            codec: codec.rtp_codec,
            home_only,
            roads,
        },
        &signaling,
        from_worker,
        out,
        notices,
        &mut heard,
    )
    .await;
    let _ = tokio::time::timeout(Duration::from_millis(500), pc.close()).await;
    result
}

/// The connection to the viewer, before it is up.
struct Peer {
    pc: Arc<dyn PeerConnection>,
    codec: rtc::rtp_transceiver::rtp_sender::RTCRtpCodec,
    home_only: bool,
    roads: Roads,
}

async fn connected(
    Peer {
        pc,
        codec,
        home_only,
        roads,
    }: Peer,
    signaling: &SignInSignaling,
    from_worker: &mut mpsc::UnboundedReceiver<Frame>,
    out: &Outgoing,
    notices: mpsc::Sender<Notice>,
    heard: &mut mpsc::Receiver<Notice>,
) -> Result<(), HostError> {
    let announcer = Arc::new(Announcer {
        out: out.clone(),
        connected: Mutex::new(false),
    });
    let track = video_track(codec)?;
    let sender = step(pc.add_track(track.clone() as Arc<dyn TrackLocal>)).await?;
    for transceiver in pc.get_transceivers().await {
        step(transceiver.set_direction(RTCRtpTransceiverDirection::Sendonly)).await?;
    }
    let requests = track.clone();
    let asked = out.clone();
    let _keyframes = AbortOnDrop(tokio::spawn(async move {
        let mut last = None::<Instant>;
        while let Some(event) = requests.poll().await {
            let TrackLocalEvent::OnRtcpPacket(packets) = event else {
                continue;
            };
            // The worker spaces keyframes itself; this only keeps a flood of requests off the pipe.
            if packets.iter().any(|p| is_keyframe_request(p.as_ref()))
                && last.is_none_or(|at| at.elapsed() >= Duration::from_millis(50))
            {
                last = Some(Instant::now());
                let _ = queue(&asked, &Frame::Keyframe);
            }
        }
    }));
    // Video has its own task too: packetising a large keyframe must not hold up the input.
    let (pictures, mut to_send) = mpsc::unbounded_channel::<(Duration, Vec<u8>)>();
    let unsent = Arc::new(AtomicUsize::new(0));
    let _video = AbortOnDrop(tokio::spawn({
        let (out, unsent, notices) = (out.clone(), unsent.clone(), notices.clone());
        async move {
            let mut payload_type = None;
            while let Some((duration, bytes)) = to_send.recv().await {
                let payload = match payload_type {
                    Some(known) => known,
                    None => {
                        let found =
                            sender.get_parameters().await.ok().and_then(|p| {
                                p.rtp_parameters.codecs.first().map(|c| c.payload_type)
                            });
                        let Some(found) = found else { break };
                        payload_type = Some(found);
                        found
                    }
                };
                let sample = Sample {
                    data: bytes.into(),
                    duration,
                    ..Sample::new(Instant::now())
                };
                if track
                    .sample_writer(SSRC, payload)
                    .write_sample(&sample)
                    .await
                    .is_err()
                {
                    break;
                }
                unsent.fetch_sub(1, Ordering::AcqRel);
                let _ = queue(&out, &Frame::VideoSent);
            }
            let _ = notices.send(Notice::Lost).await;
        }
    }));

    let mut lanes: [Option<OpenLane>; MAX_LANES as usize] = std::array::from_fn(|_| None);
    let mut next = 0u64;
    let open = async |lane: u8, id: u64| -> Result<OpenLane, HostError> {
        let (label, options) = lane_channel(lane).ok_or_else(rejected)?;
        let channel = step(pc.create_data_channel(label, Some(options))).await?;
        Ok(OpenLane::start(
            lane,
            id,
            channel,
            announcer.clone(),
            notices.clone(),
        ))
    };
    // The input lane is part of the first offer.
    lanes[0] = Some(open(0, next).await?);

    let offer = step(pc.create_offer(None)).await?;
    step(pc.set_local_description(offer)).await?;
    let description = pc.local_description().await.ok_or_else(rejected)?;
    signaling.send(Command::Offer {
        sdp: description.sdp,
    })?;
    let mut answered = false;
    let mut early = Vec::<RTCIceCandidateInit>::new();
    let (reveals, mut revealed) = mpsc::channel::<RTCIceCandidateInit>(MAX_LOOKUPS);
    let mut lookups = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    loop {
        tokio::select! { biased;
            frame = from_worker.recv() => match frame {
                None | Some(Frame::Stop) => return Ok(()),
                Some(Frame::Video { duration_us, bytes }) => {
                    if unsent.fetch_add(1, Ordering::AcqRel) >= VIDEO_WINDOW {
                        return Err(rejected());
                    }
                    let _ = pictures.send((Duration::from_micros(duration_us.into()), bytes));
                }
                Some(Frame::Send { lane, text, bytes }) => {
                    // A lane the viewer closed meanwhile: the worker has not heard yet.
                    if lanes[lane as usize].as_ref().is_some_and(|open| !open.send(text, bytes)) {
                        return Err(rejected());
                    }
                }
                Some(Frame::OpenLane(lane)) => {
                    if !answered || lanes[lane as usize].is_some() {
                        return Err(rejected());
                    }
                    next += 1;
                    lanes[lane as usize] = Some(open(lane, next).await?);
                }
                Some(Frame::CloseLane(lane)) => {
                    if let Some(open) = &mut lanes[lane as usize] {
                        open.out = None;
                        open.closing.get_or_insert_with(Instant::now);
                    }
                }
                Some(Frame::Taken { lane, bytes }) => {
                    if lanes[lane as usize].as_ref().is_some_and(|open| !open.window.give(bytes as usize)) {
                        return Err(rejected());
                    }
                }
                Some(Frame::Answer(answer)) => {
                    signaling.send(owner_permission(&answer).ok_or_else(rejected)?)?;
                }
                Some(_) => return Err(rejected()),
            },
            notice = heard.recv() => match notice.ok_or_else(rejected)? {
                Notice::Connected => announcer.connected(),
                Notice::Lost => return Err(rejected()),
                Notice::LaneEnded(lane, id) => {
                    if lanes[lane as usize].as_ref().is_some_and(|open| open.id == id) {
                        if let Some(open) = lanes[lane as usize].take() {
                            open.end(lane, out);
                        }
                    }
                }
                Notice::Candidate(candidate) => signaling.send(Command::Candidate(Candidate {
                    candidate: candidate.candidate,
                    sdp_mid: candidate.sdp_mid,
                    sdp_m_line_index: candidate.sdp_mline_index,
                }))?,
            },
            Some(candidate) = revealed.recv() => {
                if home_only && !home::allows(&candidate.candidate) {
                    continue;
                }
                if answered {
                    step(pc.add_ice_candidate(by_road(&roads, candidate))).await?;
                } else if early.len() < MAX_WAITING {
                    early.push(candidate);
                }
            }
            _ = tick.tick() => {
                if signaling.ended() {
                    return Err(rejected());
                }
                for (lane, slot) in lanes.iter_mut().enumerate() {
                    // A channel that does not finish closing is dropped, so the lane can be used again.
                    if slot.as_ref().and_then(|open| open.closing).is_some_and(|since| since.elapsed() > Duration::from_secs(1)) {
                        if let Some(open) = slot.take() {
                            open.end(lane as u8, out);
                        }
                    }
                }
                for _ in 0..16 {
                    let Some(event) = signaling.try_event()? else { break };
                    match event {
                        Event::Answer(sdp) if !answered => {
                            let sdp = if home_only { home::answer(&sdp) } else { sdp };
                            step(pc.set_remote_description(RTCSessionDescription::answer(sdp)?)).await?;
                            answered = true;
                            for candidate in early.drain(..) {
                                step(pc.add_ice_candidate(by_road(&roads, candidate))).await?;
                            }
                        }
                        Event::Candidate(candidate) => {
                            if candidate.candidate.is_empty() {
                                continue;
                            }
                            let candidate = RTCIceCandidateInit {
                                candidate: candidate.candidate,
                                sdp_mid: candidate.sdp_mid,
                                sdp_mline_index: candidate.sdp_m_line_index,
                                ..Default::default()
                            };
                            if (roads.waits(&candidate.candidate)
                                || hidden_name(&candidate.candidate).is_some())
                                && lookups < MAX_LOOKUPS
                            {
                                lookups += 1;
                                tokio::spawn(reveal(roads.clone(), candidate, reveals.clone()));
                                continue;
                            }
                            if home_only && !home::allows(&candidate.candidate) {
                                continue;
                            }
                            if answered {
                                step(pc.add_ice_candidate(by_road(&roads, candidate))).await?;
                            } else if early.len() < MAX_WAITING {
                                early.push(candidate);
                            } else {
                                return Err(rejected());
                            }
                        }
                        Event::Permission(step) => {
                            queue(out, &Frame::Permission(serde_json::to_vec(&step)?))?;
                        }
                        _ => return Err(rejected()),
                    }
                }
            }
        }
    }
}

/// The broker process: `beacon-remote-agent network-broker`, started only by `broker_sandbox::launch`.
pub(crate) fn run() -> Result<(), HostError> {
    let name = crate::broker_sandbox::pipe_from_environment()?;
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let pipe = tokio::net::windows::named_pipe::ClientOptions::new().open(name)?;
            serve(pipe).await
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker_link::Link;
    use crate::signin_lane::Lane;
    use std::net::TcpListener;
    use tungstenite::Message;

    const PROOF: &str = "Beacon-SignIn c2lnbmVk";

    /// The viewer: a plain peer connection that answers, and hands over the channels and pictures it gets.
    struct Viewer {
        candidates: mpsc::UnboundedSender<RTCIceCandidateInit>,
        channels: mpsc::UnboundedSender<Arc<dyn DataChannel>>,
        packets: Arc<AtomicUsize>,
    }
    #[async_trait::async_trait]
    impl PeerConnectionEventHandler for Viewer {
        async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
            if let Ok(Some(candidate)) = local_candidate(&Roads::here(), event) {
                let _ = self.candidates.send(candidate);
            }
        }
        async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
            let _ = self.channels.send(channel);
        }
        async fn on_track(&self, track: Arc<dyn TrackRemote>) {
            let packets = self.packets.clone();
            tokio::spawn(async move {
                while let Some(event) = track.poll().await {
                    if matches!(
                        event,
                        webrtc::media_stream::track_remote::TrackRemoteEvent::OnRtpPacket(_)
                    ) {
                        packets.fetch_add(1, Ordering::AcqRel);
                    }
                }
            });
        }
    }

    fn start(server: String) -> Start {
        Start {
            lease_id: uuid::Uuid::new_v4().to_string(),
            instance_id: uuid::Uuid::new_v4().to_string(),
            console_session_id: 1,
            server,
            worker_public_key: "fixture-key".into(),
            proof: PROOF.into(),
            home_only: false,
        }
    }
    fn ready(start: &Start) -> serde_json::Value {
        serde_json::json!({"type":"ready","scope":"windows:sign-in","leaseId":start.lease_id,"instanceId":start.instance_id,
            "consoleSessionId":start.console_session_id,"workerPublicKey":start.worker_public_key,
            "iceServers":[{"urls":["stun:127.0.0.1:3478"]}],"iceTransportPolicy":"all",
            "files":false,"clipboard":false,"audio":false,"recording":false,"automation":false})
    }
    /// The signaling server for one worker: says ready, then passes text both ways.
    fn server(
        listener: TcpListener,
        first: Vec<serde_json::Value>,
    ) -> (
        std::sync::mpsc::Sender<serde_json::Value>,
        mpsc::UnboundedReceiver<serde_json::Value>,
    ) {
        let (to_worker, outgoing) = std::sync::mpsc::channel::<serde_json::Value>();
        let (incoming, from_worker) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            #[allow(clippy::result_large_err)]
            let mut socket = tungstenite::accept_hdr(
                stream,
                |request: &tungstenite::handshake::server::Request,
                 response: tungstenite::handshake::server::Response| {
                    // The broker presents exactly what the worker signed.
                    assert_eq!(request.headers()["authorization"], PROOF);
                    Ok(response)
                },
            )
            .unwrap();
            for message in first {
                socket
                    .send(Message::Text(message.to_string().into()))
                    .unwrap();
            }
            // Not a read timeout: Windows now and then reports one as another error.
            socket.get_ref().set_nonblocking(true).unwrap();
            let mut pinged = std::time::Instant::now();
            loop {
                // As the real server does: the worker gives up on one that is silent for five seconds.
                if pinged.elapsed() >= Duration::from_secs(1) {
                    pinged = std::time::Instant::now();
                    if socket.send(Message::Ping(Vec::new().into())).is_err() {
                        return;
                    }
                }
                while let Ok(message) = outgoing.try_recv() {
                    if socket
                        .send(Message::Text(message.to_string().into()))
                        .is_err()
                    {
                        return;
                    }
                }
                match socket.read() {
                    Ok(Message::Text(text)) => {
                        let _ = incoming.send(serde_json::from_str(&text).unwrap());
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(error))
                        if error.kind() == std::io::ErrorKind::WouldBlock =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            }
        });
        (to_worker, from_worker)
    }

    async fn opened(lane: &Arc<dyn Lane>) {
        let event = lane.poll().await;
        assert!(matches!(event, Some(DataChannelEvent::OnOpen)), "{event:?}");
    }
    async fn said(lane: &Arc<dyn Lane>) -> Vec<u8> {
        match lane.poll().await {
            Some(DataChannelEvent::OnMessage(message)) => message.data.to_vec(),
            _ => panic!("no message"),
        }
    }
    async fn heard(channel: &Arc<dyn DataChannel>) -> Vec<u8> {
        loop {
            match channel.poll().await {
                Some(DataChannelEvent::OnMessage(message)) => return message.data.to_vec(),
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => {
                    panic!("the viewer's channel ended")
                }
                // Opening, and its own send buffer filling and draining.
                Some(_) => {}
            }
        }
    }
    async fn next_channel(
        channels: &mut mpsc::UnboundedReceiver<Arc<dyn DataChannel>>,
        label: &str,
    ) -> Arc<dyn DataChannel> {
        loop {
            let channel = channels.recv().await.expect("a channel");
            if channel.label().await.unwrap() == label {
                return channel;
            }
        }
    }

    /// The whole path with a real viewer peer and signaling socket: the worker's link on one end of a pipe, the broker
    /// on the other. No desktop, authority or sandbox is involved.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_connection_runs_through_the_broker() {
        tokio::time::timeout(Duration::from_secs(40), async {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let start = start(format!("http://{}/", listener.local_addr().unwrap()));
            let ready = ready(&start);
            let peer_ready = serde_json::json!({"type":"peer-ready","scope":"windows:sign-in"});
            let (to_worker, mut from_worker) = server(listener, vec![ready.clone(), peer_ready]);

            let (near, far) = tokio::io::duplex(256 * 1024);
            // On a runtime of its own, as in its own process.
            let broker = tokio::task::spawn_blocking(move || {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(serve(far))
            });
            let authorized = Arc::new(AtomicBool::new(false));
            let gate = authorized.clone();
            let (mut link, input) = Link::start(near, start, move || {
                gate.store(true, Ordering::Release);
                true
            })
            .unwrap();

            let (candidates, mut viewer_candidates) = mpsc::unbounded_channel();
            let (channels, mut channel_list) = mpsc::unbounded_channel();
            let packets = Arc::new(AtomicUsize::new(0));
            let mut config = ready;
            config.as_object_mut().unwrap().remove("type");
            let (_, viewer) = configured_peer(
                &serde_json::from_value(config).unwrap(),
                false,
                Arc::new(Viewer { candidates, channels, packets: packets.clone() }),
            )
            .unwrap();
            let viewer = Arc::new(viewer.build().await.unwrap());
            let offer = from_worker.recv().await.unwrap();
            assert_eq!(offer["type"], "offer");
            viewer
                .set_remote_description(
                    RTCSessionDescription::offer(offer["sdp"].as_str().unwrap().into()).unwrap(),
                )
                .await
                .unwrap();
            let answer = viewer.create_answer(None).await.unwrap();
            viewer.set_local_description(answer.clone()).await.unwrap();
            to_worker
                .send(serde_json::json!({"type":"answer","sdp":answer.sdp,"peer":{"key":"none","expiresAtMs":0,"signature":""}}))
                .unwrap();
            let candidates_out = to_worker.clone();
            tokio::spawn(async move {
                while let Some(c) = viewer_candidates.recv().await {
                    let _ = candidates_out.send(serde_json::json!({"type":"candidate","candidate":c.candidate,"sdpMid":c.sdp_mid,"sdpMLineIndex":c.sdp_mline_index}));
                }
            });
            let (other, mut answers) = mpsc::unbounded_channel();
            let adding = viewer.clone();
            tokio::spawn(async move {
                while let Some(message) = from_worker.recv().await {
                    if message["type"] == "candidate" {
                        let _ = adding
                            .add_ice_candidate(RTCIceCandidateInit {
                                candidate: message["candidate"].as_str().unwrap().into(),
                                sdp_mid: message["sdpMid"].as_str().map(str::to_owned),
                                sdp_mline_index: message["sdpMLineIndex"].as_u64().map(|i| i as u16),
                                ..Default::default()
                            })
                            .await;
                    } else {
                        let _ = other.send(message);
                    }
                }
            });

            // Input, both ways, and only after this side was told the viewer is connected.
            opened(&input).await;
            assert!(authorized.load(Ordering::Acquire));
            let viewer_input = next_channel(&mut channel_list, "beacon-signin-input-v1").await;
            input.send_text("display").await.unwrap();
            assert_eq!(heard(&viewer_input).await, b"display");
            viewer_input.send_text("key").await.unwrap();
            assert_eq!(said(&input).await, b"key");

            // Video arrives, and more of it than may be on its way at once.
            let picture = [&[0u8, 0, 0, 1, 0x65][..], &[7u8; 5000]].concat();
            for _ in 0..20 {
                link.video(Duration::from_millis(16), &picture).await.unwrap();
            }
            while packets.load(Ordering::Acquire) < 20 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }

            // Every other lane opens, by the name the viewer knows.
            let mut lanes = Vec::new();
            for number in 1..MAX_LANES {
                let Some((label, _)) = lane_channel(number) else { continue };
                let lane = link.open(number).await.unwrap();
                opened(&lane).await;
                lanes.push((lane, next_channel(&mut channel_list, label).await));
            }
            assert_eq!(lanes.len(), MAX_LANES as usize - 1);
            assert!(link.ended().is_none(), "{:?}", link.ended());

            // A lane nobody reads fills only its own window; input still goes through.
            let (files, viewer_files) = &lanes[0];
            let flood = viewer_files.clone();
            let flooding = tokio::spawn(async move {
                for _ in 0..48 {
                    flood.send(BytesMut::from(&vec![1u8; 60_000][..])).await.unwrap();
                }
            });
            tokio::time::sleep(Duration::from_millis(500)).await;
            viewer_input.send_text("still here").await.unwrap();
            assert_eq!(said(&input).await, b"still here");
            for _ in 0..48 {
                assert_eq!(said(files).await.len(), 60_000);
            }
            flooding.await.unwrap();
            // The other way: more than a window, in order.
            let sending = files.clone();
            tokio::spawn(async move {
                for index in 0..40u8 {
                    sending.send(BytesMut::from(&vec![index; 60_000][..])).await.unwrap();
                }
            });
            for index in 0..40u8 {
                assert_eq!(heard(viewer_files).await[0], index);
            }

            // Sound off and on: the same lane again on the same connection, and the old handle can do nothing to it.
            let (sound, _) = &lanes[5];
            sound.close().await.unwrap();
            let again = link.open(6).await.unwrap();
            opened(&again).await;
            assert!(sound.send_text("late").await.is_err());
            sound.close().await.unwrap();
            let viewer_sound = next_channel(&mut channel_list, "beacon-sound-v1").await;
            again.send_text("again").await.unwrap();
            assert_eq!(heard(&viewer_sound).await, b"again");
            // Not tested here: the viewer closing it. Two peers of this library answer each other's stream resets, and
            // the last answer can close the channel opened next; a browser does not answer an answer.

            // The owner's options reach the server; its prompt reaches the owner.
            link.answer(&Command::permission_options(vec!["files".into()])).unwrap();
            let options = answers.recv().await.unwrap();
            assert_eq!(options["type"], "permission-options");
            assert_eq!(options["scopes"], serde_json::json!(["files"]));
            let id = uuid::Uuid::new_v4().to_string();
            to_worker
                .send(serde_json::json!({"type":"permission-prompt","generation":0,"id":id,"scope":"files","timeoutMs":1000}))
                .unwrap();
            let step = link.permissions.recv().await.unwrap();
            assert_eq!(step["id"], id);

            // Stop ends the broker, and every lane with it.
            link.stop().await;
            assert!(broker.await.unwrap().is_ok());
            assert!(again.send_text("after").await.is_err());
            viewer.close().await.unwrap();
        })
        .await
        .expect("the brokered connection timed out");
    }

    /// The worker's link believes nothing its state does not allow: each of these ends it.
    #[tokio::test]
    async fn a_misbehaving_broker_ends_the_link() {
        use crate::broker_wire::encode;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let received = |lane, bytes: usize| Frame::Received {
            lane,
            text: false,
            bytes: vec![0; bytes],
        };
        let open = [Frame::Connected, Frame::Opened(0)];
        let mut flood = open.to_vec();
        flood.extend((0..5).map(|_| received(0, 250_000)));
        let cases: Vec<(&str, Vec<Frame>)> = vec![
            ("a lane before the viewer", vec![Frame::Opened(0)]),
            (
                "input before its lane",
                vec![Frame::Connected, received(0, 1)],
            ),
            (
                "a lane never opened",
                [&open[..], &[received(3, 1)]].concat(),
            ),
            (
                "a lane opened twice",
                [&open[..], &[Frame::Opened(0)]].concat(),
            ),
            ("connected twice", vec![Frame::Connected, Frame::Connected]),
            ("more than the window", flood),
            (
                "room it was not given",
                [&open[..], &[Frame::Sent { lane: 0, bytes: 1 }]].concat(),
            ),
            (
                "a frame nobody sent",
                vec![Frame::Connected, Frame::VideoSent],
            ),
            (
                "an invented permission",
                vec![Frame::Permission(
                    br#"{"type":"permission-grant"}"#.to_vec(),
                )],
            ),
        ];
        for (what, frames) in cases {
            let (near, mut far) = tokio::io::duplex(4 * 1024 * 1024);
            let (link, input) =
                Link::start(near, start("http://127.0.0.1/".into()), || true).unwrap();
            for frame in frames {
                far.write_all(&encode(&frame).unwrap()).await.unwrap();
            }
            tokio::time::timeout(Duration::from_secs(5), async {
                while link.ended().is_none() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{what} was accepted"));
            assert_eq!(link.ended(), Some("it broke the protocol"), "{what}");
            assert!(input.send_text("x").await.is_err(), "{what}");
            // Nothing the broker sent was answered with anything but the start.
            drop(link);
            let mut all = Vec::new();
            far.read_to_end(&mut all).await.unwrap();
            assert_eq!(all[0], 1, "{what}");
        }
        // This worker's own authority has the last word on a connected viewer.
        let (near, mut far) = tokio::io::duplex(4096);
        let (link, _input) =
            Link::start(near, start("http://127.0.0.1/".into()), || false).unwrap();
        far.write_all(&encode(&Frame::Connected).unwrap())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while link.ended().is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a refused viewer was kept");
    }
}
