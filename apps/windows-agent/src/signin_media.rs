//! The sign-in worker's separate, single-peer media path. No ordinary grants,
//! capture picker, clipboard/files/audio, remote commands or peer recovery.
use crate::{
    signin_capture::SignInCapture,
    signin_fast::FastFrames,
    signin_input::SignInInput,
    signin_lane::{Direct, Lane},
    signin_rate::{relay_address, Budget, RelayRate},
    signin_scope::SignInScope,
    signin_signaling::{Candidate, Command, Event, Ready, SignInSignaling},
    HostError,
};
use beacon_remote_session::{
    encoder::Encoder,
    feedback::{is_keyframe_request, Feedback, Path as ViewerPath},
    pixels,
};
use rtc::{
    interceptor::Registry,
    media::Sample,
    media_stream::MediaStreamTrack,
    peer_connection::{
        configuration::{
            interceptor_registry::register_default_interceptors,
            media_engine::{MediaEngine, MIME_TYPE_H264},
            setting_engine::{SctpMaxMessageSize, SettingEngineBuilder},
        },
        transport::RTCIceCandidateType,
    },
    rtp_transceiver::rtp_sender::{
        RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
        RtpCodecKind,
    },
};
use std::{
    future::Future,
    os::windows::io::AsRawHandle,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};
use webrtc::{
    data_channel::{DataChannel, DataChannelEvent, RTCDataChannelInit},
    media_stream::{
        track_local::{static_sample::TrackLocalStaticSample, TrackLocal},
        track_remote::TrackRemote,
    },
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceCandidateInit, RTCIceServer, RTCIceTransportPolicy, RTCPeerConnectionIceEvent,
        RTCPeerConnectionState, RTCSessionDescription,
    },
    rtp_transceiver::{RTCRtpTransceiverDirection, RtpSender},
    runtime::TokioRuntime,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use zeroize::Zeroizing;

// Full HD, the most the sign-in display protocol allows: text on the owner's desktop was soft at 1280x720. Frames
// keep their aspect ratio (letterboxed), and the viewer maps input from the display message.
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;
const FPS: u32 = 25;
const BITRATE: u32 = 3_000_000;
pub(crate) const SSRC: u32 = 7_230_003;
const INTERVAL: Duration = Duration::from_millis(40);
/// ADR 0068: once continuing on the owner's desktop with a graphics-card encoder, the picture runs like the desktop
/// host's smooth tier instead of the sign-in screen's 25 fps.
const SMOOTH_FPS: u32 = 60;
const SMOOTH_BITRATE: u32 = 8_000_000;
const SMOOTH_INTERVAL: Duration = Duration::from_millis(16);
/// The time since the previous sample, up to one second (the first is one sign-in interval). Frames may leave closer
/// together than the usual interval (see `Pacer`); their timestamps say so, or they would run ahead of the clock.
fn sample_duration(last: &mut Option<Instant>) -> Duration {
    let now = Instant::now();
    let duration = last
        .map(|previous| now.saturating_duration_since(previous))
        .unwrap_or(INTERVAL)
        .clamp(Duration::from_millis(1), Duration::from_secs(1));
    *last = Some(now);
    duration
}
/// Keeps the average frame rate at the tier's, but lets a frame after a quiet moment be followed at once: the change a
/// key press makes used to wait up to a whole interval if anything (a blinking caret) had just been sent.
#[derive(Default)]
struct Pacer {
    /// When the frames sent so far would have ended at exactly the tier's rate.
    paid: Option<Instant>,
}
impl Pacer {
    /// One frame was sent; how long to wait before the next.
    fn sent(&mut self, now: Instant, interval: Duration) -> Duration {
        let paid = self.paid.map_or(now, |paid| paid.max(now)) + interval;
        self.paid = Some(paid);
        paid.saturating_duration_since(now + interval)
    }
}
/// Whether the connection is showing the owner's unlocked desktop now (ADR 0068): the 60 fps tier is for that. The
/// sign-in screen keeps the calmer tier, whose first Full HD frames reach the viewer sooner.
fn on_owner_desktop(scope: &Arc<SignInScope>) -> bool {
    crate::signin_worker::continuing()
        && scope.signaling_binding().is_ok_and(|(_, _, console)| {
            crate::signin_worker::owner_desktop_console(console)
                && crate::signin_worker::locked_console() != Some(console)
        })
}
/// Sharp text on the owner's desktop: with a graphics-card encoder the picture is encoded at the screen's own
/// resolution (up to 4K) instead of shrunk into Full HD, which is what made small text soft (measured: a still screen
/// does not sharpen at Full HD however long it stays). The sign-in screen stays Full HD so its first picture is quick.
const NATIVE_MAX: (u32, u32) = (3840, 2160);
const NATIVE_BITRATE_MAX: u64 = 16_000_000;
/// The encoded size now (width << 32 | height), for the display message; it changes with the tier and the monitor.
static ENCODED_SIZE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(((WIDTH as u64) << 32) | HEIGHT as u64);
fn encoded_size() -> (u32, u32) {
    let packed = ENCODED_SIZE.load(Ordering::Acquire);
    ((packed >> 32) as u32, packed as u32)
}
fn publish_size(size: (u32, u32)) {
    ENCODED_SIZE.store(
        (u64::from(size.0) << 32) | u64::from(size.1),
        Ordering::Release,
    );
}
/// The size to encode a `source`-sized picture at: Full HD (letterboxed) unless `native`, else the source's own size
/// shrunk to fit `NATIVE_MAX`, never enlarged, even on both sides.
///
/// `shown` is the space the viewer has for the picture, in its own pixels (ADR 0125): a picture that would be shrunk
/// there is made that small here. Hardly smaller is not worth the softer text of shrinking.
fn encode_size(source: Option<(u32, u32)>, native: bool, shown: Option<(u32, u32)>) -> (u32, u32) {
    let Some((width, height)) = source.filter(|&(w, h)| native && w >= 2 && h >= 2) else {
        return (WIDTH, HEIGHT);
    };
    let (num, den) = [
        (1u64, 1u64),
        (u64::from(NATIVE_MAX.0), u64::from(width)),
        (u64::from(NATIVE_MAX.1), u64::from(height)),
    ]
    .into_iter()
    .min_by(|a, b| (a.0 * b.1).cmp(&(b.0 * a.1)))
    .unwrap_or((1, 1));
    let fit = |value: u32| ((u64::from(value) * num / den) as u32) & !1;
    let size = (fit(width), fit(height));
    if size.0 < 2 || size.1 < 2 {
        return (WIDTH, HEIGHT);
    }
    let Some(shown) = shown else {
        return size;
    };
    // The smaller of the two scales is the one the viewer shows the whole picture at.
    let (num, den) =
        if u64::from(shown.0) * u64::from(size.1) <= u64::from(shown.1) * u64::from(size.0) {
            (u64::from(shown.0), u64::from(size.0))
        } else {
            (u64::from(shown.1), u64::from(size.1))
        };
    let longest = u64::from(size.0.max(size.1));
    if num * 20 >= den * 17 || longest * num < u64::from(SMALLEST_SIDE) * den {
        return size;
    }
    let fit = |value: u32| (((u64::from(value) * num / den) as u32) & !1).max(2);
    (fit(size.0), fit(size.1))
}
/// A picture shown smaller than this on its longer side (a thumbnail, a page still being laid out) decides nothing.
const SMALLEST_SIDE: u32 = 480;
/// The space the viewer has for the picture (width << 32 | height), or 0 while it has not said so.
static SHOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Whether the graphics card converted the last picture of this connection, for when the capture starts again.
static CONVERTED: AtomicBool = AtomicBool::new(false);
pub(crate) fn picture_space(space: Option<(u32, u32)>) {
    let packed = space.map_or(0, |(w, h)| (u64::from(w) << 32) | u64::from(h));
    SHOWN.store(packed, Ordering::Release);
}
fn shown() -> Option<(u32, u32)> {
    let packed = SHOWN.load(Ordering::Acquire);
    (packed != 0).then_some(((packed >> 32) as u32, packed as u32))
}
/// The tier's bitrate for an encoded size: in proportion to its pixels against Full HD, within 1 and 16 Mbit/s.
fn bitrate_for(bitrate: u32, size: (u32, u32)) -> u32 {
    if size == (WIDTH, HEIGHT) {
        return bitrate;
    }
    let pixels = u64::from(size.0) * u64::from(size.1);
    (u64::from(bitrate) * pixels / (u64::from(WIDTH) * u64::from(HEIGHT)))
        .clamp(1_000_000, NATIVE_BITRATE_MAX) as u32
}
/// The most the picture may use: the relay's share while the connection goes through it (ADR 0079), or what a direct
/// path still carries after it showed trouble; 0 for no limit.
static RELAY_RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// `PICTURE_HIDDEN` on the owner's desktop: at the lock and sign-in screens the picture is always there to be seen.
static UNSEEN: AtomicBool = AtomicBool::new(false);
/// What a picture nobody sees may use, so that a terminal works on a weak connection (ADR 0080).
const UNSEEN_RATE: u32 = 100_000;
/// ADR 0110: the viewer asked for less data, for a phone on a mobile plan.
static LESS_DATA: AtomicBool = AtomicBool::new(false);
/// 7.5 MB a minute at the most. A still screen needs next to nothing either way.
const LESS_DATA_RATE: u32 = 1_000_000;
pub(crate) fn want_less_data(on: bool) {
    if LESS_DATA.swap(on, Ordering::AcqRel) != on {
        crate::signin_worker::trace(if on {
            "rate: the viewer asked for less data"
        } else {
            "rate: the viewer no longer asks for less data"
        });
    }
}
fn less_data() -> bool {
    LESS_DATA.load(Ordering::Acquire)
}
/// The most the picture may use now, or 0 for no limit.
fn picture_limit() -> u32 {
    lowest([
        RELAY_RATE.load(Ordering::Acquire),
        if UNSEEN.load(Ordering::Acquire) {
            UNSEEN_RATE
        } else {
            0
        },
        if less_data() { LESS_DATA_RATE } else { 0 },
    ])
}
/// The lowest of several limits, where 0 is none.
fn lowest(limits: [u32; 3]) -> u32 {
    limits
        .into_iter()
        .filter(|limit| *limit > 0)
        .min()
        .unwrap_or(0)
}
/// The rate a picture is paid for at. A browser shows nothing before its second picture, and a terminal opens after that:
/// the first unseen one, a whole detailed desktop, would hold the second back for half a minute at `UNSEEN_RATE`.
fn charged_rate(first_unseen: bool, limit: u32) -> u32 {
    if first_unseen {
        RELAY_RATE.load(Ordering::Acquire)
    } else {
        limit
    }
}
fn within_limit(bitrate: u32) -> u32 {
    match picture_limit() {
        0 => bitrate,
        limit => bitrate.min(limit),
    }
}
/// The frame rate, bitrate and pacing for what is on screen now.
fn tier(smooth: bool) -> (u32, u32, Duration) {
    if smooth {
        (SMOOTH_FPS, SMOOTH_BITRATE, SMOOTH_INTERVAL)
    } else {
        (FPS, BITRATE, INTERVAL)
    }
}
pub(crate) const INPUT_CHANNEL: &str = "beacon-signin-input-v1";
/// The viewer lost a keyframe and asked for a new one (PLI or FIR): the video loop sends one, at most every
/// `KEYFRAME_GAP`, instead of leaving the picture frozen until the next periodic keyframe.
static KEYFRAME_WANTED: AtomicBool = AtomicBool::new(false);
/// Roadmap M5: the viewer asked for the computer's sound (on) or to stop it; `SOUND_CHANGED` says the peer loop has not
/// acted on it yet.
static SOUND_WANTED: AtomicBool = AtomicBool::new(false);
static SOUND_CHANGED: AtomicBool = AtomicBool::new(false);
/// Roadmap M4: the viewer shares a folder as a drive (on) or stops; `FOLDER_CHANGED` as for sound.
static FOLDER_WANTED: AtomicBool = AtomicBool::new(false);
static FOLDER_CHANGED: AtomicBool = AtomicBool::new(false);
/// Roadmap M6 (ADR 0073): the viewer turned its camera on or off; `CAMERA_CHANGED` as for sound. `CAMERA_OFFERED` is the
/// owner's side saying this computer can show it, `CAMERA_ON` that its lane is open (the notice says so).
static CAMERA_WANTED: AtomicBool = AtomicBool::new(false);
static CAMERA_CHANGED: AtomicBool = AtomicBool::new(false);
static CAMERA_OFFERED: AtomicBool = AtomicBool::new(false);
static CAMERA_ON: AtomicBool = AtomicBool::new(false);
/// The viewer turned its camera on or off.
pub(crate) fn want_camera(on: bool) {
    CAMERA_WANTED.store(on, Ordering::Release);
    CAMERA_CHANGED.store(true, Ordering::Release);
}
pub(crate) fn offer_camera(available: bool) {
    CAMERA_OFFERED.store(available, Ordering::Release);
}
pub(crate) fn camera_on(on: bool) {
    CAMERA_ON.store(on, Ordering::Release);
}
pub(crate) fn camera_is_on() -> bool {
    CAMERA_ON.load(Ordering::Acquire)
}
/// ADR 0080: the viewer asked for a terminal (on) or closed it, `TERMINAL_CHANGED` as for sound, `TERMINAL_ON` that its
/// lane is open (the notice says so), and `PICTURE_HIDDEN` that the viewer shows it instead of the picture.
static TERMINAL_WANTED: AtomicBool = AtomicBool::new(false);
static TERMINAL_CHANGED: AtomicBool = AtomicBool::new(false);
static TERMINAL_ON: AtomicBool = AtomicBool::new(false);
/// ADR 0082: the same three for the tunnels.
static PORTS_WANTED: AtomicBool = AtomicBool::new(false);
static PORTS_CHANGED: AtomicBool = AtomicBool::new(false);
static PORTS_ON: AtomicBool = AtomicBool::new(false);
/// ADR 0118: a check for what is wrong, asked for in the same way.
static CHECK_WANTED: AtomicBool = AtomicBool::new(false);
static CHECK_CHANGED: AtomicBool = AtomicBool::new(false);
static PICTURE_HIDDEN: AtomicBool = AtomicBool::new(false);
/// How often a hidden picture is sent until the connection has begun with it; then nothing is captured.
const HIDDEN_INTERVAL: Duration = Duration::from_secs(1);
/// A picture hidden this long is not captured any more. Less, and a glance at the terminal would cost a new start.
const HIDDEN_FOR: Duration = Duration::from_secs(3);
/// The viewer trusts the connection once it has shown a picture, and a browser shows none before the second.
const FIRST_PICTURES: u32 = 3;
/// Whether capturing and encoding stop until the picture is wanted again.
fn rests(hidden_for: Option<Duration>, sent: u32) -> bool {
    hidden_for.is_some_and(|hidden| hidden >= HIDDEN_FOR) && sent >= FIRST_PICTURES
}
pub(crate) fn want_terminal(on: bool) {
    TERMINAL_WANTED.store(on, Ordering::Release);
    TERMINAL_CHANGED.store(true, Ordering::Release);
}
pub(crate) fn terminal_on(on: bool) {
    TERMINAL_ON.store(on, Ordering::Release);
}
pub(crate) fn terminal_is_on() -> bool {
    TERMINAL_ON.load(Ordering::Acquire)
}
pub(crate) fn want_ports(on: bool) {
    PORTS_WANTED.store(on, Ordering::Release);
    PORTS_CHANGED.store(true, Ordering::Release);
}
pub(crate) fn ports_on(on: bool) {
    PORTS_ON.store(on, Ordering::Release);
}
pub(crate) fn ports_are_on() -> bool {
    PORTS_ON.load(Ordering::Acquire)
}
pub(crate) fn want_check(on: bool) {
    CHECK_WANTED.store(on, Ordering::Release);
    CHECK_CHANGED.store(true, Ordering::Release);
}
pub(crate) fn show_picture(on: bool) {
    PICTURE_HIDDEN.store(!on, Ordering::Release);
}
/// The display message, with `camera` only where the computer can show one (viewers refuse fields they do not know).
/// The display message: what is shown, how large, and what this computer can do. On the owner's desktop also where each
/// of its monitors is, so the viewer can draw them and offer each one.
fn display_message(
    lease: &str,
    instance: &str,
    console: u32,
    display: &beacon_remote_core::Display,
    owner_desktop: bool,
) -> serde_json::Value {
    let (width, height) = encoded_size();
    let all = crate::signin_capture::showing_all();
    let mut message = serde_json::json!({
        "type": "display", "version": 1, "scope": "windows:sign-in",
        "leaseId": lease, "instanceId": instance, "consoleSessionId": console,
        "id": display.id, "width": display.width, "height": display.height,
        "encodedWidth": width, "encodedHeight": height,
        "cursorComposited": true, "localCursor": !(owner_desktop && all),
        "touch": true, "pen": true, "relativeMouse": true, "latencyPing": true, "fastFrames": true,
        "sound": true, "terminal": true, "ports": true, "check": true, "lessData": true, "pictureSpace": true, "shareFolder": true, "shareFolderWrite": true,
        "appWindows": true, "appWindow": crate::signin_window::shown(),
    });
    if owner_desktop {
        let (monitors, monitor) = crate::signin_capture::monitor_summary();
        message["monitors"] = monitors.into();
        message["monitor"] = monitor.into();
        message["allMonitors"] = all.into();
        message["canShowAll"] = true.into();
        let places = crate::signin_capture::monitor_places();
        if places.len() == monitors {
            message["screens"] = places
                .into_iter()
                .map(|(x, y, width, height)| {
                    serde_json::json!({"x": x, "y": y, "width": width, "height": height})
                })
                .collect();
        }
    }
    message
}
fn with_camera(mut display: serde_json::Value, offered: bool) -> serde_json::Value {
    if offered {
        display["camera"] = true.into();
    }
    display
}
/// The viewer started or stopped sharing a folder.
pub(crate) fn want_folder(on: bool) {
    FOLDER_WANTED.store(on, Ordering::Release);
    FOLDER_CHANGED.store(true, Ordering::Release);
}
/// The viewer turned the computer's sound on or off.
pub(crate) fn want_sound(on: bool) {
    SOUND_WANTED.store(on, Ordering::Release);
    SOUND_CHANGED.store(true, Ordering::Release);
}
/// ADR 0071: the viewer asked for copies of small frames; the peer loop opens their lane once.
static FAST_FRAMES_WANTED: AtomicBool = AtomicBool::new(false);
pub(crate) fn want_fast_frames(on: bool) {
    FAST_FRAMES_WANTED.store(on, Ordering::Release);
}
/// Opens the lane for copies of small frames, once, when the viewer has asked. The video does without if it fails.
async fn fast_frames(fast: &mut Option<FastFrames>, lanes: &dyn Lanes, scope: &Arc<SignInScope>) {
    if fast.is_some() || !FAST_FRAMES_WANTED.swap(false, Ordering::AcqRel) {
        return;
    }
    match lanes.open(crate::signin_relay::FAST_LANE).await {
        Ok(lane) => {
            *fast = Some(FastFrames::start(lane, scope.clone()));
            crate::signin_worker::trace("video: small frames also go on their own lane");
        }
        Err(error) => crate::signin_worker::trace(&format!(
            "video: no lane of their own for small frames: {error}"
        )),
    }
}
/// The largest data channel message on this connection (Chrome accepts up to 256 KiB).
const MAX_MESSAGE: u32 = 256 * 1024;
/// Room to receive a few of the largest messages at once.
const RECEIVE_BUFFER: u32 = 1024 * 1024;
/// Bytes a data channel may hold unacknowledged before a send waits (a few file chunks in flight).
const SEND_BUFFER: usize = 1024 * 1024;
use beacon_remote_session::awake::Awake;
pub(crate) use beacon_remote_session::home;
use beacon_remote_session::local_name::look_up;
pub(crate) use beacon_remote_session::local_name::{hidden_name, MAX_LOOKUPS};
pub(crate) use beacon_remote_session::road::{Roads, MAX_WAITING};
/// How long before an unused connection ends the viewer is asked whether someone is still there.
const IDLE_WARNING: Duration = Duration::from_secs(60);
/// The way to the viewer of the connection that is open. The video loop runs on a thread of its own.
static PATH: Mutex<Option<Arc<ViewerPath>>> = Mutex::new(None);
fn path() -> Option<Arc<ViewerPath>> {
    PATH.lock().ok()?.clone()
}
fn follow_path() -> Arc<ViewerPath> {
    let path = ViewerPath::new(SSRC);
    if let Ok(mut open) = PATH.lock() {
        *open = Some(path.clone());
    }
    path
}
const KEYFRAME_GAP: Duration = Duration::from_millis(500);
/// Ends a background task when the connection it serves ends.
pub(crate) struct AbortOnDrop(pub(crate) tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
/// The input channel is open and its display message sent: the viewer has taken the input channel, so feature
/// channels may follow (the viewer refuses a feature channel that arrives before it).
static INPUT_ANNOUNCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn rejected() -> HostError {
    "Sign-in media ended or unavailable".into()
}
struct EndScope(Arc<SignInScope>);
impl Drop for EndScope {
    fn drop(&mut self) {
        self.0.stop();
    }
}

// All awaits that can start/emit media must be cancellable on local authority
// loss as well as bounded against an unresponsive transport/library.
async fn checked<T>(
    scope: &SignInScope,
    media: bool,
    future: impl Future<Output = Result<T, impl std::error::Error + Send + Sync + 'static>>,
) -> Result<T, HostError> {
    let check = || {
        if media {
            scope.authorize()
        } else {
            scope.authorize_signaling()
        }
    };
    checked_by(check, future).await
}
async fn checked_by<T>(
    check: impl Fn() -> Result<(), HostError>,
    future: impl Future<Output = Result<T, impl std::error::Error + Send + Sync + 'static>>,
) -> Result<T, HostError> {
    check()?;
    tokio::pin!(future);
    let deadline = tokio::time::sleep(Duration::from_secs(2));
    tokio::pin!(deadline);
    // The first look back is in 10 ms: it was checked just now.
    let mut tick = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_millis(10),
        Duration::from_millis(10),
    );
    loop {
        tokio::select! { biased;
            _=&mut deadline=>return Err(rejected()),
            _=tick.tick()=>check()?,
            result=&mut future=>{let value=result.map_err(|_|rejected())?;check()?;return Ok(value);}
        }
    }
}
/// How long a working connection may be without network before it ends. A phone often comes back within seconds. What
/// the person held is let go after 1.5 seconds of silence (`signin_input.rs`), and the permission ends by its own time.
const NETWORK_AWAY: std::time::Duration = std::time::Duration::from_secs(8);
struct Handler {
    /// Counts the changes of the connection, so that a wait only ends the connection if nothing changed since.
    changes: Arc<std::sync::atomic::AtomicU64>,
    scope: Arc<SignInScope>,
    candidates: mpsc::Sender<RTCIceCandidateInit>,
    roads: Roads,
}
pub(crate) fn local_candidate(
    roads: &Roads,
    event: RTCPeerConnectionIceEvent,
) -> Result<Option<RTCIceCandidateInit>, HostError> {
    let mut candidate = event.candidate.to_json().map_err(|_| rejected())?;
    if candidate.candidate.is_empty() {
        return Ok(None);
    }
    if candidate.candidate.len() > 2048 {
        return Err(rejected());
    }
    // The SDK can omit mid/index. Both m-lines share the BUNDLE transport;
    // identify its first (video) m-line instead of sending an unusable candidate.
    if candidate.sdp_mid.as_ref().is_none_or(|mid| mid.is_empty()) {
        candidate.sdp_mid = None;
        candidate.sdp_mline_index = Some(0);
    }
    candidate.candidate = roads.offered(&candidate.candidate);
    Ok(Some(candidate))
}
/// A viewer's candidate with this computer's own order of cable, Wi-Fi and VPN.
pub(crate) fn by_road(roads: &Roads, mut candidate: RTCIceCandidateInit) -> RTCIceCandidateInit {
    let (ranked, road) = roads.theirs(&candidate.candidate);
    if let Some(road) = road {
        crate::signin_worker::trace(&format!(
            "ice: the viewer has an address by {}",
            road.name()
        ));
    }
    candidate.candidate = ranked;
    candidate
}
/// Sends `candidate` with the address behind its hidden name, once Windows has found it; one through a VPN a little later.
pub(crate) async fn reveal(
    roads: Roads,
    mut candidate: RTCIceCandidateInit,
    found: mpsc::Sender<RTCIceCandidateInit>,
) {
    if hidden_name(&candidate.candidate).is_some() {
        let Some(address) = look_up(&candidate.candidate).await else {
            crate::signin_worker::trace("viewer's local name: not on this network");
            return;
        };
        crate::signin_worker::trace("viewer's local name: found on this network");
        candidate.candidate = address;
    }
    if roads.waits(&candidate.candidate) {
        roads.turn().await;
    }
    let _ = found.send(candidate).await;
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        if self.scope.authorize_signaling().is_err() {
            return;
        }
        match local_candidate(&self.roads, event) {
            Ok(None) => {}
            Ok(Some(candidate)) => {
                // Which kinds of path this computer offers (never the addresses).
                let kind = candidate
                    .candidate
                    .split_whitespace()
                    .skip_while(|part| *part != "typ")
                    .nth(1)
                    .unwrap_or("?")
                    .to_owned();
                // The kind of network only (never the address): which path a viewer could take.
                let network = candidate
                    .candidate
                    .split_whitespace()
                    .nth(4)
                    .and_then(|address| address.parse::<std::net::Ipv4Addr>().ok())
                    .map(|ip| match ip.octets() {
                        [10, 77, 0, _] => "lab cable",
                        [10, ..] | [192, 168, ..] => "private",
                        [172, b, ..] if (16..32).contains(&b) => "private",
                        [100, b, ..] if (64..128).contains(&b) => "carrier or Tailscale",
                        _ => "public",
                    })
                    .unwrap_or("not IPv4");
                crate::signin_worker::trace(&format!(
                    "ice: offering a {kind} candidate ({network})"
                ));
                if self.candidates.try_send(candidate).is_err() {
                    self.scope.stop();
                }
            }
            _ => self.scope.stop(),
        }
    }
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        use std::sync::atomic::Ordering;
        let change = self.changes.fetch_add(1, Ordering::AcqRel) + 1;
        match state {
            RTCPeerConnectionState::Connected => {
                if change > 1 {
                    crate::signin_worker::trace("the viewer's connection: connected");
                }
                if self.scope.connect_peer().is_err() {
                    self.scope.stop();
                }
            }
            RTCPeerConnectionState::Disconnected => {
                crate::signin_worker::trace("the viewer's connection: waiting for its network");
                let (scope, changes) = (self.scope.clone(), self.changes.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(NETWORK_AWAY).await;
                    if changes.load(Ordering::Acquire) == change {
                        scope.stop_because("the viewer's connection: disconnected");
                    }
                });
            }
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                self.scope
                    .stop_because(&format!("the viewer's connection: {state}"));
            }
            _ => {}
        }
    }
    async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
        // The feature channels this worker opens itself once on the owner's desktop (ADR 0068 stage 2) are reported
        // here too; they are ours, so ignore them. Any other channel was not asked for: end the scope.
        if channel
            .label()
            .await
            .is_ok_and(|label| crate::signin_relay::own_channel(&label))
        {
            return;
        }
        self.scope.stop();
        let _ = timeout(Duration::from_millis(250), channel.close()).await;
    }
    async fn on_track(&self, _track: Arc<dyn TrackRemote>) {
        self.scope.stop();
    }
}
struct Packet {
    bytes: Zeroizing<Vec<u8>>,
    /// For the latency trace: when the key or button press this frame answers reached Windows, and when its encoding
    /// finished.
    input: Option<(Instant, Instant)>,
    /// Shows the owner's desktop. The sign-in screen's pixels are not copied to a second lane.
    desktop: bool,
}
struct Completion {
    input: AtomicBool,
    video: AtomicBool,
}
impl Completion {
    fn complete(&self) -> bool {
        self.input.load(Ordering::Acquire) && self.video.load(Ordering::Acquire)
    }
}
struct VideoDone(Arc<Completion>);
impl Drop for VideoDone {
    fn drop(&mut self) {
        if !thread::panicking() {
            self.0.video.store(true, Ordering::Release);
        }
    }
}

/// Swaps in a fresh encoder (which starts with a keyframe); the old one is released after capture teardown, like a
/// failed graphics encoder, so a slow driver cannot hold the connection's end.
fn replace_encoder(encoder: &mut Encoder, retired: &mut Option<Encoder>, fresh: Encoder) {
    let old = std::mem::replace(encoder, fresh);
    if retired.is_none() {
        *retired = Some(old);
    }
}
/// A new encoded size: the frame buffer follows it, and the display message announces it.
fn resize(nv12: &mut Zeroizing<Vec<u8>>, size: &mut (u32, u32), next: (u32, u32)) {
    *size = next;
    *nv12 = Zeroizing::new(vec![0u8; (next.0 * next.1 * 3 / 2) as usize]);
    publish_size(next);
}
// This thread owns COM/encoder/DXGI resources. Only the encoder opens early; nothing of the screen starts until the
// actual peer-connected callback has opened the separate native media gate.
/// Set once this computer's encoder has refused pictures on the graphics card, so it is not asked again.
static NOT_ON_CARD: AtomicBool = AtomicBool::new(false);
/// An encoder for this connection: one that takes the picture where it is, on the graphics card, when there is one
/// (ADR 0071), otherwise one that takes it from memory.
fn open_encoder(size: (u32, u32), fps: u32, bitrate: u32) -> Result<Encoder, HostError> {
    let bitrate = within_limit(bitrate);
    if crate::signin_worker::switched_on(crate::signin_endpoint::ON_CARD_SWITCH)
        && !NOT_ON_CARD.load(Ordering::Acquire)
    {
        if let Some(card) = crate::signin_capture::card() {
            match Encoder::on_device(&card, size.0, size.1, fps, bitrate) {
                Ok(encoder) => return Ok(encoder),
                Err(error) => {
                    NOT_ON_CARD.store(true, Ordering::Release);
                    crate::signin_worker::trace(&format!(
                        "video: the encoder takes pictures from memory only ({error})"
                    ));
                }
            }
        }
    }
    Encoder::on_request(size.0, size.1, fps, bitrate)
}
/// How often a picture that has not changed for `STILL_AFTER` is sent again.
const STILL_INTERVAL: Duration = Duration::from_millis(200);
const STILL_AFTER: Duration = Duration::from_secs(2);
/// What the video loop does with this pass: encode, or wait for the next one.
#[derive(Debug, PartialEq, Eq)]
enum Pace {
    Encode,
    Wait,
}
/// A still sign-in screen produces no new frames, but the viewer still needs a steady stream (and the encoder's
/// periodic keyframes) to start and keep showing a picture. A new frame is always encoded; with none, the last image
/// is sent again, but only once there is a last image: at the frame rate while it still gets sharper and a lost packet
/// is repaired, then at `STILL_INTERVAL`. Encoding a still Full HD picture 25 times a second took most of a core.
fn pace(new_frame: bool, encoded_before: bool, since_last: Duration, settled: bool) -> Pace {
    let again = if settled { STILL_INTERVAL } else { INTERVAL };
    if new_frame || (encoded_before && since_last >= again) {
        Pace::Encode
    } else {
        Pace::Wait
    }
}
/// The capture side of the sign-in video. It reports "video stopped" to `completion` as soon as the screen capture is
/// released and no packet can be queued any more, which is what retirement must prove. The hardware encoder is
/// released after that: an asynchronous Media Foundation encoder and `MFShutdown` can take seconds to let go, and
/// waiting for them made every desktop handoff fail ("input released false") although nothing could be captured or
/// sent. Whatever the encoder still holds dies with this worker process, which its kill-on-close job ends.
fn video(
    scope: Arc<SignInScope>,
    packets: mpsc::Sender<Packet>,
    completion: Arc<Completion>,
) -> Result<(), HostError> {
    let _end = EndScope(scope.clone());
    // Opening an encoder takes a quarter to half a second, so it is done while the viewer connects. It needs nothing of
    // the screen: Full HD is the sign-in screen's size, and a different desktop opens its own below, as before.
    let (fps, bitrate, _) = tier(on_owner_desktop(&scope));
    let mut ready = open_encoder((WIDTH, HEIGHT), fps, bitrate)
        .ok()
        .map(|encoder| (encoder, fps));
    // Nothing of the screen is touched until the viewer is connected under a live lease.
    while scope.authorize().is_err() {
        scope.authorize_signaling()?;
        thread::sleep(Duration::from_millis(2));
    }
    loop {
        completion.video.store(false, Ordering::Release);
        scope.authorize()?;
        crate::signin_worker::trace("video: starting capture");
        let awake = Awake::showing();
        let mut capture = match SignInCapture::start(scope.clone()) {
            Ok(capture) => capture,
            Err(error) => {
                crate::signin_worker::trace(&format!("video: capture could not start: {error}"));
                return Err(error);
            }
        };
        scope.authorize()?;
        crate::signin_worker::trace("video: capture started, starting encoder");
        // Start at the tier for what is on screen: the sign-in screen gets the calm tier (its first picture arrives
        // sooner); a connection that is already on the owner's desktop starts smooth rather than reopening at once.
        let desktop = on_owner_desktop(&scope);
        let (fps, bitrate, _) = tier(desktop);
        let mut size = encode_size(
            capture.frame_size(),
            desktop,
            shown().filter(|_| CONVERTED.load(Ordering::Acquire)),
        );
        let mut retired_encoder = None;
        let opened = match ready.take() {
            Some((encoder, at)) if size == (WIDTH, HEIGHT) && at == fps => Ok(encoder),
            other => {
                // Closing it takes as long as opening one: after the capture, not before the first picture.
                retired_encoder = other.map(|(encoder, _)| encoder);
                open_encoder(size, fps, bitrate_for(bitrate, size))
            }
        };
        let mut encoder = match opened {
            Ok(encoder) if encoder.is_hardware() || size == (WIDTH, HEIGHT) => encoder,
            // The screen's own size is for a graphics-card encoder; software keeps Full HD.
            Ok(_) => {
                size = (WIDTH, HEIGHT);
                open_encoder(size, fps, bitrate)?
            }
            Err(error) => {
                crate::signin_worker::trace(&format!("video: encoder could not start: {error}"));
                return Err(error);
            }
        };
        publish_size(size);
        crate::signin_worker::trace(&format!("video: encoder started at {}x{}", size.0, size.1));
        let result = frames(
            &scope,
            &packets,
            &mut capture,
            &mut encoder,
            &mut retired_encoder,
            size,
        );
        if result.is_ok() {
            // Nobody looks at the picture: nothing of the screen is captured or encoded until somebody does, or until the
            // sign-in screen is up, which is always shown.
            capture.rest();
            completion.video.store(true, Ordering::Release);
            drop(awake);
            let _awake = Awake::working();
            drop(encoder);
            drop(retired_encoder);
            crate::signin_worker::trace("video: resting, the picture is not shown");
            while PICTURE_HIDDEN.load(Ordering::Acquire) && on_owner_desktop(&scope) {
                if let Err(ended) = scope.authorize() {
                    publish_size((WIDTH, HEIGHT));
                    scope.stop();
                    return Err(ended);
                }
                // Each look at the session asks Windows several things: five a second, and a picture wanted again at once.
                for _ in 0..10 {
                    if !PICTURE_HIDDEN.load(Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
            continue;
        }
        publish_size((WIDTH, HEIGHT));
        // Stop first, then release what can see or send the screen, then say so; the slow codec release comes last.
        scope.stop();
        drop(capture);
        drop(packets);
        completion.video.store(true, Ordering::Release);
        crate::signin_worker::trace("video: capture released");
        let releasing = Instant::now();
        drop(encoder);
        drop(retired_encoder);
        crate::signin_worker::trace(&format!(
            "video: encoder released after {} ms",
            releasing.elapsed().as_millis()
        ));
        return result;
    }
}

/// Sends pictures until the connection ends (an error), or until nobody has looked at them for a while.
fn frames(
    scope: &Arc<SignInScope>,
    packets: &mpsc::Sender<Packet>,
    capture: &mut SignInCapture,
    encoder: &mut Encoder,
    retired_encoder: &mut Option<Encoder>,
    mut size: (u32, u32),
) -> Result<(), HostError> {
    let mut nv12 = Zeroizing::new(vec![0u8; (size.0 * size.1 * 3 / 2) as usize]);
    // The latest picture when it stayed on the graphics card; `nv12` holds it otherwise.
    let mut on_card = None;
    // The latest picture's own size (the encoded size follows it on the owner's desktop).
    let mut source = capture.frame_size();
    // Whether the graphics card converted the last picture (also when it is read back for the encoder): only there it
    // can be made smaller without harm.
    let mut card = CONVERTED.load(Ordering::Acquire);
    let mut index = 0u64;
    // Only once in a connection: a new encoder begins `index` again.
    let mut first = true;
    let mut last_encoded = Instant::now();
    let mut last_changed = Instant::now();
    // Since when the network sender has had no room for another frame (None while it keeps up).
    let mut backed_up = None::<Instant>;
    // Already at the smooth tier if the encoder was opened for it (a graphics-card encoder on a continuing connection).
    let mut smooth = on_owner_desktop(scope) && encoder.is_hardware();
    let mut desktop_checked = Instant::now();
    let mut desktop = on_owner_desktop(scope);
    // Latency trace (timings only): injected input to the next changed frame, and encode time.
    let mut input_to_frame = Vec::<u128>::new();
    let mut encode_ms = Vec::<u128>::new();
    // The encoded size of the frame that shows an input's effect (a big change makes a big frame, which takes longer
    // to arrive than the round trip alone).
    let mut answer_bytes = Vec::<usize>::new();
    let mut answer_pending = None::<(Instant, Instant)>;
    let mut capture_to_encoded = Vec::<u128>::new();
    let mut keyframe_sent = None::<Instant>;
    let mut keyframes_asked = 0u32;
    let mut pacer = Pacer::default();
    let mut unseen = desktop && PICTURE_HIDDEN.load(Ordering::Acquire);
    UNSEEN.store(unseen, Ordering::Release);
    let mut hidden_since = unseen.then(Instant::now);
    let mut sent = 0;
    let mut rate_limit = picture_limit();
    let mut budget = Budget::default();
    loop {
        scope.authorize()?;
        let hidden = desktop && PICTURE_HIDDEN.load(Ordering::Acquire);
        if hidden != unseen {
            unseen = hidden;
            UNSEEN.store(unseen, Ordering::Release);
            hidden_since = unseen.then(Instant::now);
            // Seen again: a sharp picture at once, whatever the unseen one still owed.
            budget = Budget::default();
            if !unseen {
                KEYFRAME_WANTED.store(true, Ordering::Release);
            }
        }
        if rests(hidden_since.map(|since| since.elapsed()), sent) {
            return Ok(());
        }
        // The relay's share changed, or the picture is no longer seen: the same encoder goes on at the new rate if it
        // can, without a large keyframe.
        let limit = picture_limit();
        if limit != rate_limit {
            rate_limit = limit;
            let (fps, bitrate, _) = tier(smooth);
            let bitrate = bitrate_for(bitrate, size);
            if !encoder.set_bitrate(within_limit(bitrate)) {
                let fresh = open_encoder(size, fps, bitrate)?;
                replace_encoder(encoder, retired_encoder, fresh);
                if index > 0 {
                    capture.refresh()?;
                    index = 0;
                }
            }
        }
        // On the owner's desktop with a graphics-card encoder, switch to the smooth tier (and back if that ends). A
        // fresh encoder at the new rate also starts with a keyframe.
        // Asking Windows where the console stands costs a few calls, so look four times a second, not every frame.
        let wanted = if desktop_checked.elapsed() >= Duration::from_millis(250) {
            desktop_checked = Instant::now();
            desktop = on_owner_desktop(scope);
            desktop && encoder.is_hardware()
        } else {
            smooth
        };
        if wanted != smooth {
            let (fps, bitrate, _) = tier(wanted);
            let next = encode_size(source, wanted, None);
            if let Ok(fresh) = open_encoder(next, fps, bitrate_for(bitrate, next)) {
                if !wanted || fresh.is_hardware() {
                    replace_encoder(encoder, retired_encoder, fresh);
                    if next != size {
                        // A still screen sends no new picture by itself: take a whole one at the new size.
                        resize(&mut nv12, &mut size, next);
                        capture.refresh()?;
                    }
                    index = 0;
                    smooth = wanted;
                    crate::signin_worker::trace(&format!(
                        "video: {fps} fps tier at {}x{}",
                        next.0, next.1
                    ));
                }
            }
        }
        // The viewer has less room, or more, than the picture was made for.
        let next = encode_size(source, smooth, shown().filter(|_| card));
        if smooth && next != size {
            let (fps, bitrate, _) = tier(smooth);
            let fresh = open_encoder(next, fps, bitrate_for(bitrate, next))?;
            replace_encoder(encoder, retired_encoder, fresh);
            resize(&mut nv12, &mut size, next);
            capture.refresh()?;
            index = 0;
            crate::signin_worker::trace(&format!("video: now {}x{}", next.0, next.1));
        }
        // The line is full: what is on its way arrives sooner if nothing more follows.
        if path().is_some_and(|path| path.is_behind(Instant::now())) {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        // Within a limit, a picture that weighed more than its time is paid for before the next one is taken.
        if rate_limit > 0 && budget.spent(Instant::now()) {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        if unseen && index > 0 && last_encoded.elapsed() < HIDDEN_INTERVAL {
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        let interval = tier(smooth).2;
        // The sender still has queued frames: skip this capture rather than encode a frame that cannot be sent. A
        // slow moment lowers the frame rate instead of ending the sign-in view; only a sender stuck for 5 s ends it.
        if packets.capacity() == 0 {
            let since = *backed_up.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(5) {
                crate::signin_worker::trace("video: the network sender was stuck for 5 seconds");
                return Err(rejected());
            }
            thread::sleep(interval);
            continue;
        }
        backed_up = None;
        // The graphics card can hand over NV12 directly, at the encoder's size (ADR 0071).
        crate::signin_capture::want_nv12(
            source
                .filter(|&source| source == size || smooth)
                .map(|from| crate::signin_capture::Wanted { from, to: size }),
        );
        crate::signin_capture::want_on_card(encoder.device());
        let captured = match capture.next_frame() {
            Ok(captured) => captured,
            Err(error) => {
                crate::signin_worker::trace(&format!("video: capturing a frame failed: {error}"));
                return Err(error);
            }
        };
        if captured.is_some() || index == 0 {
            last_changed = Instant::now();
        }
        // A viewer that lost the picture does not wait for the next quiet one.
        let settled =
            last_changed.elapsed() >= STILL_AFTER && !KEYFRAME_WANTED.load(Ordering::Acquire);
        if pace(
            captured.is_some(),
            index > 0,
            last_encoded.elapsed(),
            settled,
        ) == Pace::Wait
        {
            // One monitor's capture already waited for Windows' next frame; only polling needs a pause here.
            if !crate::signin_capture::waits_for_frames() {
                thread::sleep(Duration::from_millis(5));
            }
            continue;
        }
        if let Some(mut frame) = captured {
            // A monitor switch (or every monitor at once) changes the picture's size: at the screen's own resolution
            // the encoder follows it. The fresh encoder starts with a keyframe.
            // (A picture converted on the card has the encoder's size already.)
            card = frame.nv12;
            CONVERTED.store(card, Ordering::Release);
            if !frame.nv12 {
                source = Some((frame.image.width, frame.image.height));
            }
            let next = encode_size(source, smooth, shown().filter(|_| card));
            if next != size {
                let (fps, bitrate, _) = tier(smooth);
                let fresh = open_encoder(next, fps, bitrate_for(bitrate, next))?;
                replace_encoder(encoder, retired_encoder, fresh);
                resize(&mut nv12, &mut size, next);
                index = 0;
                crate::signin_worker::trace(&format!("video: now {}x{}", next.0, next.1));
                if frame.nv12 {
                    // Converted at the size before: a still screen sends no other by itself.
                    capture.refresh()?;
                    continue;
                }
            }
            if index == 0 {
                crate::signin_worker::trace("video: first frame captured");
            }
            if let Some(input) = crate::signin_input::LAST_INPUT
                .lock()
                .ok()
                .and_then(|mut last| last.take())
            {
                input_to_frame.push(input.elapsed().as_millis());
                answer_pending = Some((input, Instant::now()));
                if input_to_frame.len() >= 20 {
                    input_to_frame.sort_unstable();
                    crate::signin_worker::trace(&format!(
                        "latency: input to changed frame median {} ms, p90 {} ms",
                        input_to_frame[10], input_to_frame[18]
                    ));
                    input_to_frame.clear();
                }
            }
            if frame.nv12 {
                // Converted on the graphics card at exactly this size; anything else is a stale picture to skip.
                if (frame.image.width, frame.image.height) != size
                    || (frame.texture.is_none() && frame.image.bgra.len() != nv12.len())
                {
                    continue;
                }
                on_card = frame.texture.take();
                if on_card.is_none() {
                    nv12.copy_from_slice(&frame.image.bgra);
                }
            } else {
                on_card = None;
                pixels::nv12(
                    &frame.image.bgra,
                    frame.image.width,
                    frame.image.height,
                    &mut nv12,
                    size.0,
                    size.1,
                )?;
            }
        }
        last_encoded = Instant::now();
        scope.authorize()?;
        // The viewer lost a keyframe: send one now rather than leave the picture frozen until the next periodic one.
        if KEYFRAME_WANTED.load(Ordering::Acquire)
            && keyframe_sent.is_none_or(|at: Instant| at.elapsed() >= KEYFRAME_GAP)
        {
            KEYFRAME_WANTED.store(false, Ordering::Release);
            // Asked while the last one is still on its way: the viewer asks again if that does not help.
            if keyframe_sent
                .is_none_or(|at| path().is_none_or(|path| path.is_through(at, Instant::now())))
            {
                keyframe_sent = Some(Instant::now());
                encoder.force_keyframe();
                keyframes_asked += 1;
                if keyframes_asked.is_power_of_two() {
                    crate::signin_worker::trace(&format!(
                        "video: keyframe sent on the viewer's request ({keyframes_asked} so far)"
                    ));
                }
            }
        }
        let encoding = Instant::now();
        // A picture on another card's device than the encoder's cannot be used: it was made for the encoder before.
        if on_card.is_some() && encoder.device().is_none() {
            on_card = None;
            capture.refresh()?;
            index = 0;
            continue;
        }
        let encoded = match &on_card {
            Some(texture) => encoder.encode_texture(texture, index),
            None => encoder.encode(&nv12, index),
        };
        let encoded = match encoded {
            Ok(encoded) => encoded,
            Err(error) if encoder.is_hardware() => {
                crate::signin_worker::trace(&format!(
                    "video: hardware encoder failed: {error}; switching to software"
                ));
                scope.authorize()?;
                let software =
                    Encoder::software_on_request(WIDTH, HEIGHT, FPS, within_limit(BITRATE))?;
                // Release the failed transform after capture teardown so a slow
                // driver cannot block acknowledgement of the desktop handoff.
                *retired_encoder = Some(std::mem::replace(encoder, software));
                // Software encodes Full HD; this frame was sized for the graphics card, so the next one starts over.
                smooth = false;
                if on_card.is_none() && size == (WIDTH, HEIGHT) {
                    scope.authorize()?;
                    encoder.encode(&nv12, index)?
                } else {
                    on_card = None;
                    resize(&mut nv12, &mut size, (WIDTH, HEIGHT));
                    capture.refresh()?;
                    index = 0;
                    continue;
                }
            }
            Err(error) => {
                crate::signin_worker::trace(&format!("video: encoding failed: {error}"));
                return Err(error);
            }
        };
        if index == 0 {
            crate::signin_worker::trace("video: first frame encoded");
        }
        encode_ms.push(encoding.elapsed().as_millis());
        let answer = answer_pending.take().map(|(input, captured)| {
            capture_to_encoded.push(captured.elapsed().as_millis());
            if capture_to_encoded.len() >= 20 {
                capture_to_encoded.sort_unstable();
                crate::signin_worker::trace(&format!(
                    "latency: captured to encoded (conversion, encode) median {} ms, p90 {} ms",
                    capture_to_encoded[10], capture_to_encoded[18]
                ));
                capture_to_encoded.clear();
            }
            (input, Instant::now())
        });
        if answer.is_some() {
            answer_bytes.push(encoded.iter().map(|frame| frame.bytes.len()).sum());
            if answer_bytes.len() >= 20 {
                answer_bytes.sort_unstable();
                crate::signin_worker::trace(&format!(
                    "latency: frame after input median {} KB, p90 {} KB",
                    answer_bytes[10] / 1024,
                    answer_bytes[18] / 1024
                ));
                answer_bytes.clear();
            }
        }
        if encode_ms.len() >= 300 {
            encode_ms.sort_unstable();
            crate::signin_worker::trace(&format!(
                "latency: encode median {} ms, p90 {} ms ({})",
                encode_ms[150],
                encode_ms[270],
                if on_card.is_some() {
                    "graphics card, picture stays on it"
                } else if encoder.is_hardware() {
                    "graphics card"
                } else {
                    "software"
                }
            ));
            encode_ms.clear();
        }
        let rate = charged_rate(unseen && first, rate_limit);
        first = false;
        sent += 1;
        if rate > 0 {
            let bytes = encoded.iter().map(|frame| frame.bytes.len()).sum();
            budget.sent(bytes, rate, Instant::now());
        }
        // Own every packet in zeroizing memory before rechecking authority.
        let encoded = encoded
            .into_iter()
            .enumerate()
            .map(|(at, frame)| Packet {
                bytes: Zeroizing::new(frame.bytes),
                input: if at == 0 { answer } else { None },
                desktop,
            })
            .collect::<Vec<_>>();
        scope.authorize()?;
        let mut dropped = false;
        for packet in encoded {
            scope.authorize()?;
            match packets.try_send(packet) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    dropped = true;
                    break;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return Err(rejected()),
            }
        }
        if dropped {
            // Part of a frame could not be queued. A fresh encoder starts with a keyframe, so the picture recovers on
            // the next frame. The old one is released after capture teardown, like a failed graphics encoder.
            let (fps, bitrate, _) = tier(smooth);
            let fresh = open_encoder(size, fps, bitrate_for(bitrate, size))?;
            replace_encoder(encoder, retired_encoder, fresh);
            index = 0;
            continue;
        }
        index = index.checked_add(1).ok_or_else(rejected)?;
        let delay = pacer.sent(Instant::now(), interval);
        if !delay.is_zero() {
            thread::sleep(delay);
        }
    }
}

/// After Stop at the computer nothing more is shown or accepted; the connection itself stays a moment longer, so that
/// the viewer hears why it ends (see `input`).
async fn word_of_stop(scope: &SignInScope) {
    if scope.stopped_here() {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn input(
    channel: Arc<dyn Lane>,
    scope: Arc<SignInScope>,
    cleanup: Arc<Completion>,
) -> Result<(), HostError> {
    let _end = EndScope(scope.clone());
    let (lease, instance, console) = scope.signaling_binding()?;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let mut adapter = None::<SignInInput>;
    let mut rate = Instant::now();
    let mut messages = 0u32;
    let mut monitors_announced = false;
    let mut sent_view = crate::signin_capture::view();
    let mut desktop_checked = Instant::now();
    // The encoded size the viewer was last told: it checks every picture against it.
    let mut sent_size = encoded_size();
    let mut sent_camera = false;
    let mut drove = true;
    let mut warned = false;
    let result=async {loop {tokio::select! {biased;
        _=tick.tick()=>{
            // Another account signed in on this console: say so before ending, so the viewer does not wait for a
            // desktop that is not the owner's (best effort; the connection ends either way).
            if crate::signin_worker::ANOTHER_USER.swap(false,Ordering::AcqRel) {
                let ended=serde_json::json!({"type":"ended","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"reason":"another-user"});
                let _=tokio::time::timeout(Duration::from_millis(500),channel.send_text(&ended.to_string())).await;
                return Err(rejected());
            }
            // Stop was pressed at the computer. The viewer must know, or it takes the end for a lost connection and comes back.
            if scope.stopped_here() {
                let ended=serde_json::json!({"type":"ended","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"reason":"stopped"});
                let _=tokio::time::timeout(Duration::from_millis(500),channel.send_text(&ended.to_string())).await;
                return Err(rejected());
            }
            scope.authorize_signaling()?;if adapter.is_some(){
            scope.authorize()?;
            // The owner chose to end a connection nobody uses: ask first, a minute before.
            let left=scope.idle_left();
            let ending=left.is_some_and(|left| left<=IDLE_WARNING);
            if left==Some(Duration::ZERO) {
                crate::signin_worker::trace("input: not used for the time the owner chose, ending");
                let ended=serde_json::json!({"type":"ended","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"reason":"idle"});
                let _=tokio::time::timeout(Duration::from_millis(500),channel.send_text(&ended.to_string())).await;
                // Time for the viewer to get it before the connection closes.
                tokio::time::sleep(Duration::from_millis(300)).await;
                return Err(rejected());
            }
            if ending!=warned {
                warned=ending;
                let seconds=left.filter(|_| ending).map_or(0,|left| left.as_secs().max(1));
                let idle=serde_json::json!({"type":"idle","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"seconds":seconds});
                checked(&scope,true,channel.send_text(&idle.to_string())).await?;
            }
            // Control moved to someone else (ADR 0076): nothing may stay pressed on their desktop.
            let drives=crate::signin_input::driving();
            if drove && !drives {adapter.as_ref().ok_or_else(rejected)?.let_go()?;}
            drove=drives;
            // Reaching the owner's desktop: tell the viewer at once (its title says Desktop without waiting for the
            // server's view of the console) along with the monitors it can switch between. Again after a relock.
            if desktop_checked.elapsed()>=Duration::from_millis(100) && crate::signin_worker::continuing() {
                desktop_checked=Instant::now();
                if !monitors_announced && on_owner_desktop(&scope) {
                    monitors_announced=true;
                    let display=adapter.as_ref().ok_or_else(rejected)?.geometry()?;
                    let geometry=display_message(&lease,&instance,console,&display,true);
                    checked(&scope,true,channel.send_text(&with_camera(geometry,sent_camera).to_string())).await?;
                } else if monitors_announced && crate::signin_worker::locked_console()==Some(console) {
                    monitors_announced=false;
                } else if monitors_announced && (encoded_size()!=sent_size || crate::signin_capture::view()!=sent_view || CAMERA_OFFERED.load(Ordering::Acquire)!=sent_camera) {
                    // The picture's size (the screen's own resolution, another monitor) or the camera offer changed: say so again.
                    sent_camera=CAMERA_OFFERED.load(Ordering::Acquire);
                    sent_view=crate::signin_capture::view();
                    let display=adapter.as_ref().ok_or_else(rejected)?.geometry()?;
                    let geometry=display_message(&lease,&instance,console,&display,true);
                    checked(&scope,true,channel.send_text(&with_camera(geometry,sent_camera).to_string())).await?;
                }
                sent_size=encoded_size();
            }
            // The pointer the viewer draws itself: its shape when it changes, or none to hide the viewer's own.
            if let Some(update)=crate::signin_capture::take_cursor_update() {
                let shape=update.map(|(image,png)| serde_json::json!({"width":image.width,"height":image.height,"hotX":image.hot_x,"hotY":image.hot_y,
                    "png":base64::Engine::encode(&base64::engine::general_purpose::STANDARD,&png)}));
                let message=serde_json::json!({"type":"cursor","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"shape":shape});
                checked(&scope,true,channel.send_text(&message.to_string())).await?;
            }
            if let Some((sequence,outcome))=scope.attention.result(crate::signin_scope::tick()) {
                let reply=serde_json::json!({"type":"secure-attention","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"sequence":sequence,"status":outcome});
                checked(&scope,true,channel.send_text(&reply.to_string())).await?;
            }
        }},
        event=channel.poll()=>match event {
            Some(DataChannelEvent::OnOpen)=>{
                if adapter.is_some(){return Err(rejected());}
                scope.authorize()?;
                cleanup.input.store(false,Ordering::Release);
                // Own the adapter before geometry/send can fail, so cleanup
                // cannot accidentally report success from the empty case.
                adapter=Some(SignInInput::start(scope.clone())?);
                let display=adapter.as_ref().ok_or_else(rejected)?.geometry()?;
                let geometry=display_message(&lease,&instance,console,&display,false);
                checked(&scope,true,channel.send_text(&with_camera(geometry,sent_camera).to_string())).await?;
                INPUT_ANNOUNCED.store(true,Ordering::Release);
            },
            Some(DataChannelEvent::OnMessage(message))=>{
                scope.authorize()?;
                if !message.is_string || message.data.len()>4096{return Err(rejected());}
                if rate.elapsed()>=Duration::from_secs(1){rate=Instant::now();messages=0;}
                messages+=1;if messages>500{return Err(rejected());}
                adapter.as_mut().ok_or_else(rejected)?.receive(message.data.to_vec())?;
                // Roadmap M7: the owner's application windows, when asked (titles only, bounded).
                if adapter.as_mut().ok_or_else(rejected)?.take_windows_asked() {
                    let windows: Vec<_> = (if crate::signin_worker::continuing() && on_owner_desktop(&scope) {crate::signin_window::list()} else {Vec::new()}).into_iter().map(|(id, title)| serde_json::json!({"id":id,"title":title})).collect();
                    let list=serde_json::json!({"type":"windows","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"windows":windows});
                    checked(&scope,true,channel.send_text(&list.to_string())).await?;
                }
                // ADR 0071: a latency ping is answered at once, on the same channel.
                if let Some(id)=adapter.as_mut().ok_or_else(rejected)?.take_pong() {
                    let pong=serde_json::json!({"type":"latency_pong","version":1,"scope":"windows:sign-in","leaseId":lease,"instanceId":instance,"consoleSessionId":console,"id":id});
                    checked(&scope,true,channel.send_text(&pong.to_string())).await?;
                }
                // A monitor switch: send the new monitor's geometry so the viewer maps the pointer to it.
                if adapter.as_mut().ok_or_else(rejected)?.take_geometry_change() {
                    let display=adapter.as_ref().ok_or_else(rejected)?.geometry()?;
                    let geometry=display_message(&lease,&instance,console,&display,true);
                    checked(&scope,true,channel.send_text(&with_camera(geometry,sent_camera).to_string())).await?;
                }
            },
            Some(DataChannelEvent::OnClose|DataChannelEvent::OnError)|None=>return Err("closed by the viewer".into()),
            _=>{},
        }
    }}}.await;
    // Input's watchdog/Drop owns bounded release on the original desktop.
    match &result {
        Err(error) => scope.stop_because(&format!("the input lane: {error}")),
        Ok(()) => scope.stop(),
    }
    if let Some(adapter) = adapter {
        let until = Instant::now() + Duration::from_millis(3100);
        while !adapter.cleanup_confirmed() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let confirmed = adapter.cleanup_confirmed();
        if !confirmed {
            crate::signin_worker::trace(&format!(
                "input cleanup not confirmed: {}",
                adapter.cleanup_summary()
            ));
        }
        cleanup.input.store(confirmed, Ordering::Release);
        drop(adapter);
    } else {
        cleanup.input.store(true, Ordering::Release);
    }
    result
}

pub(crate) fn configured_peer(
    ready: &Ready,
    home_only: bool,
    handler: Arc<dyn PeerConnectionEventHandler>,
) -> Result<(RTCRtpCodecParameters, PeerConnectionBuilder<String>), HostError> {
    let mut engine = MediaEngine::default();
    let codec = RTCRtpCodecParameters {
        rtp_codec: RTCRtpCodec {
            mime_type: MIME_TYPE_H264.into(),
            clock_rate: 90000,
            channels: 0,
            sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                .into(),
            rtcp_feedback: vec![],
        },
        payload_type: 102,
    };
    engine.register_codec(codec.clone(), RtpCodecKind::Video)?;
    let registry = register_default_interceptors(Registry::new(), &mut engine)?.with(
        rtc::interceptor::Slot::from(14_000),
        Feedback::new(follow_path()),
    );
    let ice: Vec<_> = ready
        .ice_servers
        .iter()
        .filter(|_| !home_only)
        .map(|server| RTCIceServer {
            urls: server.urls.clone(),
            username: server.username.clone().unwrap_or_default(),
            credential: server.credential.clone().unwrap_or_default(),
        })
        .collect();
    for server in &ice {
        let urls = server.urls().map_err(|_| rejected())?;
        // The selected native RTC stack currently supports TURN over UDP.
        // Reject unsupported TCP/TLS rather than silently ignoring policy.
        if urls
            .iter()
            .any(|url| url.is_secure() || url.proto.to_string() != "udp")
        {
            return Err(rejected());
        }
    }
    let config = RTCConfigurationBuilder::new()
        .with_ice_servers(ice)
        .with_ice_transport_policy(if ready.ice_transport_policy == "relay" && !home_only {
            RTCIceTransportPolicy::Relay
        } else {
            RTCIceTransportPolicy::All
        })
        .build();
    // Messages up to Chrome's own limit (256 KiB): the feature lanes relayed on this connection carry file chunks
    // (64 KiB), clipboard (64 KiB) and print jobs, and each lane checks its own size; the input lane still refuses
    // anything over 4096 bytes. At 4096 a larger message failed to send and stopped the relay.
    let settings = SettingEngineBuilder::new()
        .with_sctp_max_message_size(SctpMaxMessageSize::Bounded(MAX_MESSAGE))
        .with_sctp_max_receive_buffer_size(RECEIVE_BUFFER)
        .build();
    let builder = PeerConnectionBuilder::new()
        .with_configuration(config)
        .with_media_engine(engine)
        .with_interceptor_registry(registry)
        .with_setting_engine(settings)
        .with_data_channel_send_buffer_limit(SEND_BUFFER)
        .with_runtime(Arc::new(TokioRuntime))
        .with_handler(handler)
        // The WebRTC stack expands the wildcard into one socket per local interface, so each becomes a host candidate.
        .with_udp_addrs(if home_only {
            home::sockets().ok_or_else(rejected)?
        } else {
            vec!["0.0.0.0:0".to_owned()]
        });
    Ok((codec, builder))
}
pub(crate) fn video_track(codec: RTCRtpCodec) -> Result<Arc<TrackLocalStaticSample>, HostError> {
    Ok(Arc::new(TrackLocalStaticSample::new(
        Instant::now(),
        MediaStreamTrack::new(
            "beacon-signin".into(),
            "beacon-signin-video".into(),
            "Windows sign-in".into(),
            RtpCodecKind::Video,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(SSRC),
                    ..Default::default()
                },
                codec,
                ..Default::default()
            }],
        ),
    )?))
}
/// The video thread. A lease or signaling metadata alone cannot start capture: it opens the encoder and waits.
fn start_video(
    scope: &Arc<SignInScope>,
    packets: &mpsc::Sender<Packet>,
    cleanup: &Arc<Completion>,
) -> Result<JoinHandle<()>, HostError> {
    let (scope, packets, completion) = (scope.clone(), packets.clone(), cleanup.clone());
    Ok(thread::Builder::new()
        .name("signin-video".into())
        .spawn(move || {
            let _done = VideoDone(completion.clone());
            if let Err(error) = video(scope, packets, completion) {
                crate::signin_worker::trace(&format!("video thread ended with an error: {error}"));
            }
        })?)
}
fn join_video(video_thread: Option<JoinHandle<()>>) {
    if let Some(thread) = video_thread {
        unsafe {
            WaitForSingleObject(thread.as_raw_handle(), 500);
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
        // A stuck codec remains in this scoped worker's kill-on-close job.
    }
}
/// The computer's whole part of keystroke to picture: the press reaching Windows to its frame leaving.
#[derive(Default)]
struct SendTrace {
    sent: u64,
    input_to_sent: Vec<u128>,
    encoded_to_sent: Vec<u128>,
}
impl SendTrace {
    fn sent(&mut self, pressed: Option<(Instant, Instant)>) {
        self.sent += 1;
        if let Some((input, encoded)) = pressed {
            self.input_to_sent.push(input.elapsed().as_millis());
            self.encoded_to_sent.push(encoded.elapsed().as_millis());
            for (what, times) in [
                (
                    "encoded to sent (queue, packetising)",
                    &mut self.encoded_to_sent,
                ),
                ("input to frame sent", &mut self.input_to_sent),
            ] {
                if times.len() >= 20 {
                    times.sort_unstable();
                    crate::signin_worker::trace(&format!(
                        "latency: {what} median {} ms, p90 {} ms",
                        times[10], times[18]
                    ));
                    times.clear();
                }
            }
        }
        if self.sent == 1 || self.sent.is_multiple_of(125) {
            crate::signin_worker::trace(&format!("video: {} samples sent", self.sent));
        }
    }
}

/// Opens this connection's data channels by lane: on this process's peer connection, or through the network broker.
#[async_trait::async_trait]
trait Lanes: Sync {
    async fn open(&self, lane: u8) -> Result<Arc<dyn Lane>, HostError>;
}
struct PeerLanes<'a, P: PeerConnection> {
    pc: &'a P,
    scope: &'a SignInScope,
}
#[async_trait::async_trait]
impl<P: PeerConnection> Lanes for PeerLanes<'_, P> {
    async fn open(&self, lane: u8) -> Result<Arc<dyn Lane>, HostError> {
        let (label, options) = crate::signin_relay::lane_channel(lane).ok_or_else(rejected)?;
        let channel = checked(
            self.scope,
            false,
            self.pc.create_data_channel(label, Some(options)),
        )
        .await?;
        Ok(Arc::new(Direct(channel)))
    }
}

/// How long after the owner's program ended the worker looks for it again, and how long when it was not there.
const RELAY_ENDED: Duration = Duration::from_secs(2);
const RELAY_ABSENT: Duration = Duration::from_secs(20);
type RelayConnect =
    tokio::task::JoinHandle<Result<tokio::net::windows::named_pipe::NamedPipeClient, HostError>>;
/// ADR 0068 stage 2: the feature relay to the owner's session program, once continuing on their desktop, and the lanes
/// the viewer asks for while it runs.
#[derive(Default)]
struct Features {
    connect: Option<RelayConnect>,
    started: bool,
    /// When to look for the owner's program again, after it ended or was not there (it was closed and opened again).
    again: Option<Instant>,
    /// Permission steps to the relay, and its options and decisions back to signaling.
    steps: Option<mpsc::Sender<serde_json::Value>>,
    replies: Option<mpsc::Receiver<Command>>,
}
impl Features {
    /// Only a prompt for what the relay offered can arrive; without a relay it expires unanswered.
    fn permission(&self, step: serde_json::Value) {
        if let Some(steps) = self.steps.as_ref() {
            let _ = steps.try_send(step);
        }
    }
    /// One housekeeping turn once the viewer has answered; returns what the owner's side says to signaling.
    async fn tick(
        &mut self,
        scope: &Arc<SignInScope>,
        lanes: &dyn Lanes,
    ) -> Result<Vec<Command>, HostError> {
        use crate::signin_relay::LateLane;
        if self.again.is_some_and(|at| Instant::now() >= at) {
            self.again = None;
            self.started = false;
        }
        // Once the worker knows who is connected (an attached worker follows the desktop before that), so the relay
        // starts with the controller's name and is not refused, and once the viewer is connected and has the input
        // channel (an attached worker is on the desktop from the start, so these can come first).
        if !self.started
            && self.connect.is_none()
            && crate::signin_worker::continuing()
            && crate::signin_worker::continued_controller().is_some_and(|name| !name.is_empty())
            && scope.authorize().is_ok()
            && INPUT_ANNOUNCED.load(Ordering::Acquire)
        {
            let (_, _, console) = scope.signaling_binding()?;
            if crate::signin_worker::owner_desktop_console(console)
                && crate::signin_worker::locked_console() != Some(console)
            {
                self.connect = Some(tokio::spawn(crate::signin_relay::prepare(console)));
            }
        }
        // The viewer's sound (roadmap M5) and folder (roadmap M4), only on request and only while the relay runs (the
        // owner's own desktop).
        for (late, changed, wanted) in [
            (LateLane::Sound, &SOUND_CHANGED, &SOUND_WANTED),
            (LateLane::Folder, &FOLDER_CHANGED, &FOLDER_WANTED),
            (LateLane::Camera, &CAMERA_CHANGED, &CAMERA_WANTED),
            (LateLane::Terminal, &TERMINAL_CHANGED, &TERMINAL_WANTED),
            (LateLane::Ports, &PORTS_CHANGED, &PORTS_WANTED),
            (LateLane::Check, &CHECK_CHANGED, &CHECK_WANTED),
        ] {
            // The camera (roadmap M6) also only where the owner's side offers it.
            let offered = late != LateLane::Camera || CAMERA_OFFERED.load(Ordering::Acquire);
            let available = crate::signin_relay::late_available();
            // Asked for while the owner's side is still starting (a terminal opened with the connection): not lost, only
            // early.
            if !available && offered && wanted.load(Ordering::Acquire) {
                continue;
            }
            if self.started && changed.swap(false, Ordering::AcqRel) {
                if wanted.load(Ordering::Acquire) && offered && available {
                    let channel = lanes.open(late.number()).await?;
                    if !crate::signin_relay::attach_late(late, channel.clone()) {
                        let _ = channel.close().await;
                    }
                } else {
                    crate::signin_relay::detach_late(late);
                }
            }
        }
        if let Some(task) = self.connect.take_if(|task| task.is_finished()) {
            self.started = true;
            match task.await {
                Ok(Ok(pipe)) => {
                    let mut channels = Vec::new();
                    for index in 0..crate::signin_relay::FEATURE_LABELS.len() {
                        channels.push(lanes.open(index as u8 + 1).await?);
                    }
                    let relay_scope = scope.clone();
                    let (steps, to_owner) = mpsc::channel(8);
                    let (from_owner, replies) = mpsc::channel(8);
                    crate::signin_relay::set_control(Some(steps.clone()));
                    self.steps = Some(steps);
                    self.replies = Some(replies);
                    tokio::spawn(async move {
                        if let Err(error) = crate::signin_relay::run(
                            pipe,
                            channels,
                            relay_scope,
                            to_owner,
                            from_owner,
                        )
                        .await
                        {
                            crate::signin_worker::trace(&format!("relay ended: {error}"));
                        }
                    });
                }
                Ok(Err(error)) => {
                    crate::signin_worker::trace(&format!("relay unavailable: {error}"));
                    self.again = Some(Instant::now() + RELAY_ABSENT);
                }
                Err(_) => crate::signin_worker::trace("relay unavailable"),
            }
        }
        let mut said = Vec::new();
        if let Some(replies) = self.replies.as_mut() {
            while said.len() < 8 {
                match replies.try_recv() {
                    Ok(command) => said.push(command),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        self.replies = None;
                        self.steps = None;
                        self.again = Some(Instant::now() + RELAY_ENDED);
                        break;
                    }
                }
            }
        }
        Ok(said)
    }
}
async fn peer(
    signaling: &SignInSignaling,
    scope: Arc<SignInScope>,
    ready: Ready,
    cleanup: Arc<Completion>,
) -> Result<(), HostError> {
    scope.authorize_signaling()?;
    let (candidates, mut candidate_receiver) = mpsc::channel(MAX_WAITING);
    let roads = Roads::here();
    // Read anew for each connection; an unreadable mark counts as set (ADR 0109).
    let home_only = crate::signin_endpoint::home_only();
    let (codec, builder) = configured_peer(
        &ready,
        home_only,
        Arc::new(Handler {
            changes: Arc::default(),
            scope: scope.clone(),
            candidates,
            roads: roads.clone(),
        }),
    )?;
    let pc = checked(&scope, false, builder.build()).await?;
    let result=async {
        let track=video_track(codec.rtp_codec)?;
        let sender=checked(&scope,false,pc.add_track(track.clone() as Arc<dyn TrackLocal>)).await?;
        // The viewer's keyframe requests (a lost keyframe): the video loop answers them.
        KEYFRAME_WANTED.store(false,Ordering::Release);
        // The owner drives when they connect; the server says when that changes.
        crate::signin_input::set_driving(true);
        let requests=track.clone();
        let keyframe_task=tokio::spawn(async move {
            while let Some(event)=requests.poll().await {
                if let webrtc::media_stream::track_local::TrackLocalEvent::OnRtcpPacket(packets)=event {
                    if packets.iter().any(|packet| is_keyframe_request(packet.as_ref())) {KEYFRAME_WANTED.store(true,Ordering::Release);}
                }
            }
        });
        let _keyframe_task=AbortOnDrop(keyframe_task);
        let transceivers=checked(&scope,false,async {Ok::<_,std::io::Error>(pc.get_transceivers().await)}).await?;
        for transceiver in transceivers {checked(&scope,false,transceiver.set_direction(RTCRtpTransceiverDirection::Sendonly)).await?;}
        let channel=checked(&scope,false,pc.create_data_channel(INPUT_CHANNEL,Some(RTCDataChannelInit{ordered:true,..Default::default()}))).await?;
        let input_task=tokio::spawn(input(Arc::new(Direct(channel)),scope.clone(),cleanup.clone()));
        // Joining input is part of teardown even if any subsequent setup fails.
        let cycle=async {
            let offer=checked(&scope,false,pc.create_offer(None)).await?;
            checked(&scope,false,pc.set_local_description(offer)).await?;
            let description=checked(&scope,false,async {Ok::<_,std::io::Error>(pc.local_description().await)}).await?.ok_or_else(rejected)?;
            signaling.send(Command::Offer{sdp:description.sdp})?;
            let (reveals,mut revealed_candidates)=mpsc::channel(MAX_LOOKUPS);let mut lookups=0;
            let mut answered=false;let mut remote=Vec::<RTCIceCandidateInit>::new();
            let (packets,mut receiver)=mpsc::channel::<Packet>(2);
            let mut video_thread=None::<JoinHandle<()>>;
            let mut trace=SendTrace::default();
            let mut payload_type=None;
            // Each sample's duration is the real time since the previous one, so RTP timestamps follow the actual frame
            // rate (25 fps on the sign-in screen, up to 60 on the owner's desktop) instead of running ahead of it.
            let mut last_sample=None::<Instant>;
            let mut features=Features::default();
            let mut fast=None::<FastFrames>;
            let mut tick=tokio::time::interval(Duration::from_millis(10));
            // The relay's share (ADR 0079): which way the connection goes, and how much the picture may use there. A direct
            // connection gets the same rate without a share, so a filling path lowers the picture instead of freezing it.
            RELAY_RATE.store(0,Ordering::Release);
            // Every viewer says for itself whether it wants less.
            want_less_data(false);
            picture_space(None);
            CONVERTED.store(false,Ordering::Release);
            let mut relays=Vec::<(String,u16)>::new();
            let mut route=None::<bool>;
            let mut relay_rate=None::<RelayRate>;
            let mut route_checked=Instant::now();
            let result=async {loop {tokio::select! {biased;
                // A finished frame goes out before the 10 ms housekeeping below (ADR 0071): it used to wait behind it.
                packet=receiver.recv()=>{
                    let packet=packet.ok_or_else(rejected)?;
                    if let Err(error)=scope.authorize(){crate::signin_worker::trace(&format!("peer loop: authority check before sending failed: {error}"));word_of_stop(&scope).await;return Err(error);}
                    // The negotiated payload type does not change during the connection: read it once.
                    let payload=match payload_type {Some(known)=>known,None=>{
                        let parameters=checked(&scope,true,sender.get_parameters()).await?;
                        let found=parameters.rtp_parameters.codecs.first().ok_or_else(rejected)?.payload_type;
                        payload_type=Some(found);found
                    }};
                    // Bytes owns zeroizing storage, including while buffered in RTP.
                    let pressed=packet.input;
                    let (bytes,small)=match fast.as_mut() {Some(fast)=>fast.number(packet.bytes),None=>(packet.bytes,false)};
                    let data=bytes::Bytes::from_owner(PacketBytes(bytes));
                    let copy=(small && packet.desktop).then(||data.clone());
                    checked(&scope,true,track.sample_writer(SSRC,payload).write_sample(&Sample{data,duration:sample_duration(&mut last_sample),..Sample::new(Instant::now())})).await?;
                    trace.sent(pressed);
                    if let (Some(fast),Some(copy))=(fast.as_mut(),copy.filter(|_|!less_data())) {fast.copy(copy);}
                },

                _=tick.tick()=>{
                    if let Err(error)=scope.authorize_signaling(){crate::signin_worker::trace(&format!("peer loop: authority check failed: {error}"));word_of_stop(&scope).await;return Err(error);}
                    if signaling.ended(){crate::signin_worker::trace("peer loop: signaling has ended");return Err(rejected());}
                    if answered {
                        let lanes=PeerLanes{pc:&pc,scope:&scope};
                        for command in features.tick(&scope,&lanes).await? {signaling.send(command)?;}
                        fast_frames(&mut fast,&lanes,&scope).await;
                        if route_checked.elapsed()>=Duration::from_secs(1) {
                            route_checked=Instant::now();
                            let found=timeout(Duration::from_millis(100),relayed(&sender,&relays)).await.ok().flatten();
                            if found.is_some() && found!=route {
                                route=found;
                                let through=found==Some(true);
                                crate::signin_worker::trace(if through {"route: through the relay"} else {"route: direct"});
                                if !through {relay_rate=Some(RelayRate::direct(Instant::now()));RELAY_RATE.store(0,Ordering::Release);}
                                signaling.send(Command::Route{relayed:through})?;
                            }
                            if let Some(rate)=relay_rate.as_mut() {
                                if let Some(carried)=path().and_then(|path|path.take_carried()) {rate.full(carried,Instant::now());}
                                if let Ok(Some((loss,trip)))=timeout(Duration::from_millis(100),report(&sender)).await {rate.observe(loss,trip,Instant::now());}
                                let limit=rate.limit();
                                if RELAY_RATE.swap(limit,Ordering::AcqRel)!=limit {
                                    crate::signin_worker::trace(&if limit==0 {"rate: picture no longer limited".to_owned()} else {format!("rate: picture at most {} kbit/s",limit/1000)});
                                }
                            }
                        }
                    }
                    // A lease or signaling metadata alone cannot start capture: the thread opens the encoder and waits.
                    if video_thread.is_none() {
                        video_thread=Some(start_video(&scope,&packets,&cleanup)?);
                    }
                    if video_thread.as_ref().is_some_and(|thread|thread.is_finished()){crate::signin_worker::trace("peer loop: the video thread finished");return Err(rejected());}
                    // Bound each poll batch; queue overflow independently ends signaling.
                    for _ in 0..16 {let Some(event)=signaling.try_event()? else {break;};match event {
                        Event::Answer(sdp)=>{
                            if answered{return Err(rejected());}
                            let sdp=if home_only {home::answer(&sdp)} else {sdp};
                            checked(&scope,false,pc.set_remote_description(RTCSessionDescription::answer(sdp)?)).await?;
                            answered=true;
                            for candidate in remote.drain(..){checked(&scope,false,pc.add_ice_candidate(by_road(&roads,candidate))).await?;}
                        },
                        Event::Candidate(candidate)=>{
                            if candidate.candidate.is_empty(){continue;}
                            if relays.len()<16 {relays.extend(relay_address(&candidate.candidate));}
                            let candidate=RTCIceCandidateInit{candidate:candidate.candidate,sdp_mid:candidate.sdp_mid,sdp_mline_index:candidate.sdp_m_line_index,..Default::default()};
                            if (roads.waits(&candidate.candidate) || hidden_name(&candidate.candidate).is_some()) && lookups<MAX_LOOKUPS {
                                lookups+=1;
                                tokio::spawn(reveal(roads.clone(),candidate,reveals.clone()));
                                continue;
                            }
                            if home_only && !home::allows(&candidate.candidate) {continue;}
                            if answered {checked(&scope,false,pc.add_ice_candidate(by_road(&roads,candidate))).await?;}
                            else {if remote.len()>=MAX_WAITING{return Err(rejected());}remote.push(candidate);}
                        },
                        // Only a prompt for what the relay offered can arrive; without a relay it expires unanswered.
                        Event::Permission(step)=>{
                            features.permission(step);
                        },
                        Event::Driver(driving)=>crate::signin_input::set_driving(driving),
                        // Taken over at the next look above; the connection may have become direct in the meantime.
                        Event::Bandwidth(share)=>if route==Some(true) {
                            match relay_rate.as_mut() {Some(rate)=>rate.share(share),None=>relay_rate=Some(RelayRate::new(share,Instant::now()))}
                        },
                        other=>{crate::signin_worker::trace(&format!("peer loop: unexpected signaling event ({})",match other {Event::Ready(_)=>"ready",Event::PeerReady=>"peer-ready",_=>"other"}));return Err(rejected());},
                    }}
                },
                Some(candidate)=revealed_candidates.recv()=>{
                    if home_only && !home::allows(&candidate.candidate) {continue;}
                    if answered {checked(&scope,false,pc.add_ice_candidate(by_road(&roads,candidate))).await?;}
                    else {if remote.len()>=MAX_WAITING{return Err(rejected());}remote.push(candidate);}
                },
                candidate=candidate_receiver.recv()=>{
                    let candidate=candidate.ok_or_else(rejected)?;
                    signaling.send(Command::Candidate(Candidate{candidate:candidate.candidate,sdp_mid:candidate.sdp_mid,sdp_m_line_index:candidate.sdp_mline_index}))?;
                },
            }}}.await;
            scope.stop();
            crate::signin_privacy::clear();
            receiver.close();while receiver.try_recv().is_ok(){}
            // Close transport before waiting for encoder/input cleanup. No
            // queued video may be sent during a potentially slow key release.
            let _=timeout(Duration::from_millis(250),pc.close()).await;
            join_video(video_thread);
            result
        }.await;
        scope.stop();
        // Also covers setup failures after the input lane was created.
        let _=timeout(Duration::from_millis(250),pc.close()).await;
        // Input cleanup is independent of network availability and may take 3s.
        if !matches!(timeout(Duration::from_millis(3700),input_task).await,Ok(Ok(_))) {
            cleanup.input.store(false,Ordering::Release);
        }
        cycle
    }.await;
    scope.stop();
    let _ = timeout(Duration::from_millis(500), pc.close()).await;
    result
}
/// Whether the connection goes through the relay now; None until a path is chosen. `relays` are the viewer's own relayed
/// addresses: one of those can also be found by a check first, and then says nothing about being a relay.
async fn relayed(sender: &Arc<dyn RtpSender>, relays: &[(String, u16)]) -> Option<bool> {
    let transport = sender.transport().await.ok()??;
    let pair = transport
        .ice_transport()
        .get_selected_candidate_pair()
        .await
        .ok()??;
    let (local, remote) = (pair.local(), pair.remote());
    Some(
        local.typ == RTCIceCandidateType::Relay
            || remote.typ == RTCIceCandidateType::Relay
            || relays
                .iter()
                .any(|(address, port)| *address == remote.address && *port == remote.port),
    )
}
/// The part of the packets that got lost by the viewer's last report, and the path's last round trip in seconds. The
/// library leaves the round trip out of the viewer's report; the connection's own checks measure it.
async fn report(sender: &Arc<dyn RtpSender>) -> Option<(f64, f64)> {
    use webrtc::peer_connection::RTCStatsReportEntry as Entry;
    let report = sender.get_stats(Instant::now()).await.ok()?;
    let loss = report.iter().find_map(|entry| match entry {
        Entry::RemoteInboundRtp(stats) => Some(stats.fraction_lost),
        _ => None,
    })?;
    // A path left behind keeps its last number, which must not hold the picture down.
    let trip = report
        .iter()
        .filter_map(|entry| match entry {
            Entry::IceCandidatePair(pair) if pair.nominated => Some(pair.current_round_trip_time),
            _ => None,
        })
        .min_by(f64::total_cmp);
    Some((loss, trip.unwrap_or(0.0)))
}
struct LinkLanes<'a> {
    link: &'a crate::broker_link::Link,
    scope: &'a SignInScope,
}
#[async_trait::async_trait]
impl Lanes for LinkLanes<'_> {
    async fn open(&self, lane: u8) -> Result<Arc<dyn Lane>, HostError> {
        checked(self.scope, false, self.link.open(lane)).await
    }
}
/// ADR 0069 stage 4b: the same connection with its network side in the broker process. Capture, input, the relay and
/// all authority stay here; the broker only carries what this loop hands it.
async fn brokered(
    pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    start: crate::broker_wire::Start,
    scope: Arc<SignInScope>,
    cleanup: Arc<Completion>,
) -> Result<(), HostError> {
    let _end = EndScope(scope.clone());
    scope.authorize_signaling()?;
    KEYFRAME_WANTED.store(false, Ordering::Release);
    crate::signin_input::set_driving(true);
    let gate = scope.clone();
    let (mut link, lane) =
        crate::broker_link::Link::start(pipe, start, move || gate.connect_peer().is_ok())?;
    let input_task = tokio::spawn(input(lane, scope.clone(), cleanup.clone()));
    let (packets, mut receiver) = mpsc::channel::<Packet>(2);
    let mut video_thread = None::<JoinHandle<()>>;
    let mut trace = SendTrace::default();
    let mut last_sample = None::<Instant>;
    let mut features = Features::default();
    let mut fast = None::<FastFrames>;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let result = async {
        loop {
            tokio::select! { biased;
                packet = receiver.recv() => {
                    let packet = packet.ok_or_else(rejected)?;
                    let (bytes, small) = match fast.as_mut() {
                        Some(fast) => fast.number(packet.bytes),
                        None => (packet.bytes, false),
                    };
                    checked(&scope, true, link.video(sample_duration(&mut last_sample), &bytes)).await?;
                    trace.sent(packet.input);
                    if let Some(fast) = fast.as_mut().filter(|_| small && packet.desktop) {
                        fast.copy(bytes::Bytes::from_owner(PacketBytes(bytes)));
                    }
                }
                _ = tick.tick() => {
                    scope.authorize_signaling()?;
                    if let Some(reason) = link.ended() {
                        crate::signin_worker::trace(&format!("network broker: {reason}"));
                        return Err(rejected());
                    }
                    if link.take_keyframe_request() {
                        KEYFRAME_WANTED.store(true, Ordering::Release);
                    }
                    // The thread opens the encoder and waits for the viewer before it touches the screen.
                    if video_thread.is_none() {
                        video_thread = Some(start_video(&scope, &packets, &cleanup)?);
                    }
                    if scope.authorize().is_ok() {
                        let lanes = LinkLanes { link: &link, scope: &scope };
                        for command in features.tick(&scope, &lanes).await? {
                            link.answer(&command)?;
                        }
                        fast_frames(&mut fast, &lanes, &scope).await;
                    }
                    if video_thread.as_ref().is_some_and(|thread| thread.is_finished()) {
                        crate::signin_worker::trace("network broker: the video thread finished");
                        return Err(rejected());
                    }
                    while let Ok(step) = link.permissions.try_recv() {
                        features.permission(step);
                    }
                }
            }
        }
    }
    .await;
    scope.stop();
    crate::signin_privacy::clear();
    receiver.close();
    while receiver.try_recv().is_ok() {}
    // As in `peer`: the transport ends before the slower encoder and input cleanup.
    link.stop().await;
    join_video(video_thread);
    if !matches!(
        timeout(Duration::from_millis(3700), input_task).await,
        Ok(Ok(_))
    ) {
        cleanup.input.store(false, Ordering::Release);
    }
    result
}
// Bytes retains this owner rather than copying encoded pixels into untracked
// storage. The final Bytes clone dropping zeroizes its complete allocation.
struct PacketBytes(Zeroizing<Vec<u8>>);
impl AsRef<[u8]> for PacketBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

async fn run(
    signaling: SignInSignaling,
    scope: Arc<SignInScope>,
    cleanup: Arc<Completion>,
) -> Result<(), HostError> {
    let _end = EndScope(scope.clone());
    let mut ready = None;
    let started = Instant::now();
    loop {
        scope.authorize_signaling()?;
        if started.elapsed() > Duration::from_secs(10) {
            crate::signin_worker::trace("signaling: the viewer was not ready within 10 seconds");
            return Err(rejected());
        }
        let event = match signaling.try_event() {
            Ok(event) => event,
            Err(error) => {
                crate::signin_worker::trace(&format!("signaling ended: {error}"));
                return Err(error);
            }
        };
        match event {
            Some(Event::Ready(config)) if ready.is_none() => {
                crate::signin_worker::trace("signaling: ready");
                ready = Some(config)
            }
            Some(Event::PeerReady) => {
                crate::signin_worker::trace("signaling: the viewer is ready");
                return peer(
                    &signaling,
                    scope.clone(),
                    ready.take().ok_or_else(rejected)?,
                    cleanup,
                )
                .await;
            }
            Some(_) => {
                crate::signin_worker::trace(
                    "signaling: unexpected event before the viewer was ready",
                );
                return Err(rejected());
            }
            None => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
}
pub(crate) struct SignInMedia {
    scope: Arc<SignInScope>,
    thread: Option<JoinHandle<()>>,
    cleanup: Arc<Completion>,
    joined: bool,
}
impl SignInMedia {
    pub(crate) fn start(
        signaling: SignInSignaling,
        scope: Arc<SignInScope>,
    ) -> Result<Self, HostError> {
        Self::start_with(scope, move |scope, cleanup| run(signaling, scope, cleanup))
    }
    /// ADR 0069 stage 4b: the network side in the broker, which ends with this connection.
    pub(crate) fn start_brokered(
        mut broker: crate::broker_sandbox::Broker,
        start: crate::broker_wire::Start,
        scope: Arc<SignInScope>,
    ) -> Result<Self, HostError> {
        Self::start_with(scope, move |scope, cleanup| async move {
            let pipe = broker.take_pipe()?;
            brokered(pipe, start, scope, cleanup).await
        })
    }
    fn start_with<F>(
        scope: Arc<SignInScope>,
        runner: impl FnOnce(Arc<SignInScope>, Arc<Completion>) -> F + Send + 'static,
    ) -> Result<Self, HostError>
    where
        F: Future<Output = Result<(), HostError>>,
    {
        scope.authorize_signaling()?;
        let owned = scope.clone();
        let cleanup = Arc::new(Completion {
            input: AtomicBool::new(true),
            video: AtomicBool::new(true),
        });
        let owned_cleanup = cleanup.clone();
        let thread = thread::Builder::new()
            .name("signin-media".into())
            .spawn(move || {
                let _end = EndScope(owned.clone());
                if let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    match runtime.block_on(runner(owned, owned_cleanup)) {
                        Ok(()) => crate::signin_worker::trace("media runner finished"),
                        Err(error) => crate::signin_worker::trace(&format!(
                            "media runner ended with an error: {error}"
                        )),
                    }
                    runtime.shutdown_timeout(Duration::from_millis(500));
                }
            })
            .map_err(|_| {
                scope.stop();
                rejected()
            })?;
        Ok(Self {
            scope,
            thread: Some(thread),
            cleanup,
            joined: false,
        })
    }
    pub(crate) fn ended(&self) -> bool {
        self.scope.authorize_signaling().is_err()
            || self
                .thread
                .as_ref()
                .is_none_or(|thread| thread.is_finished())
    }
    pub(crate) fn stop_and_cleanup(&mut self) -> bool {
        self.scope.stop();
        // Privacy mode and a monitor choice never outlive the connection.
        crate::signin_privacy::clear();
        crate::signin_capture::reset_monitor();
        crate::signin_capture::set_local_cursor(false);
        INPUT_ANNOUNCED.store(false, Ordering::Release);
        want_fast_frames(false);
        want_terminal(false);
        terminal_on(false);
        want_ports(false);
        ports_on(false);
        want_check(false);
        show_picture(true);
        let Some(thread) = self.thread.take() else {
            return self.joined && self.cleanup.complete();
        };
        let waiting = Instant::now();
        unsafe {
            WaitForSingleObject(thread.as_raw_handle(), 3500);
        }
        if !thread.is_finished() {
            crate::signin_worker::trace("media cleanup: the media thread did not finish in 3.5 s");
            return false;
        }
        self.joined = thread.join().is_ok();
        crate::signin_worker::trace(&format!(
            "media cleanup: joined {} after {} ms, input released {}, video stopped {}",
            self.joined,
            waiting.elapsed().as_millis(),
            self.cleanup.input.load(Ordering::Acquire),
            self.cleanup.video.load(Ordering::Acquire)
        ));
        self.joined && self.cleanup.complete()
    }
    /// Poll without holding up private lifecycle replies or the Retry window.
    /// None means owned media teardown is still running, never confirmation.
    pub(crate) fn poll_cleanup(&mut self) -> Option<bool> {
        self.scope.stop();
        if self
            .thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
        {
            return None;
        }
        Some(self.stop_and_cleanup())
    }
}
impl Drop for SignInMedia {
    fn drop(&mut self) {
        let _ = self.stop_and_cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    #[test]
    fn the_lowest_limit_counts_and_none_is_no_limit() {
        assert_eq!(lowest([0, 0, 0]), 0);
        assert_eq!(lowest([0, 0, LESS_DATA_RATE]), LESS_DATA_RATE);
        // A relay that can carry less than that still decides, and so does a picture nobody sees.
        assert_eq!(lowest([400_000, 0, LESS_DATA_RATE]), 400_000);
        assert_eq!(
            lowest([16_000_000, UNSEEN_RATE, LESS_DATA_RATE]),
            UNSEEN_RATE
        );
    }
    #[test]
    fn nothing_is_captured_once_the_picture_has_been_hidden_for_a_while() {
        let long = Some(HIDDEN_FOR);
        assert!(rests(long, FIRST_PICTURES));
        assert!(!rests(None, 1000), "a picture somebody sees goes on");
        assert!(
            !rests(Some(Duration::from_secs(1)), 1000),
            "a glance at the terminal"
        );
        assert!(!rests(long, 2), "the connection has not begun yet");
    }
    #[test]
    fn a_terminal_does_not_wait_for_the_weight_of_the_first_unseen_picture() {
        let start = Instant::now() + Duration::from_secs(10);
        let after = |first: bool| {
            let mut budget = Budget::default();
            let rate = charged_rate(first, UNSEEN_RATE);
            if rate > 0 {
                budget.sent(300_000, rate, start);
            }
            budget.spent(start + HIDDEN_INTERVAL)
        };
        assert!(!after(true), "the second picture may follow");
        assert!(after(false), "every later one is paid for");
    }
    #[test]
    fn the_owners_desktop_is_encoded_at_its_own_resolution_and_the_sign_in_screen_at_full_hd() {
        // The sign-in screen (not native): Full HD, letterboxed, whatever the screen.
        assert_eq!(encode_size(Some((2736, 1824)), false, None), (1920, 1080));
        assert_eq!(encode_size(None, true, None), (1920, 1080));
        // The owner's desktop: its own size, even.
        assert_eq!(encode_size(Some((2736, 1824)), true, None), (2736, 1824));
        assert_eq!(encode_size(Some((1366, 767)), true, None), (1366, 766));
        // Larger than 4K (every monitor at once, a 5K screen): shrunk to fit, keeping its shape.
        let (width, height) = encode_size(Some((5120, 2880)), true, None);
        assert!(width <= 3840 && height <= 2160 && width % 2 == 0 && height % 2 == 0);
        assert!((width as f64 / height as f64 - 5120.0 / 2880.0).abs() < 0.01);
        // Bitrate follows the pixels within bounds.
        assert_eq!(bitrate_for(8_000_000, (1920, 1080)), 8_000_000);
        assert!(bitrate_for(8_000_000, (2736, 1824)) > 8_000_000);
        assert_eq!(bitrate_for(8_000_000, (3840, 2160)), 16_000_000);
        assert_eq!(bitrate_for(3_000_000, (640, 360)), 1_000_000);
    }
    #[test]
    fn the_picture_is_no_larger_than_the_viewer_can_show() {
        let laptop = |shown| encode_size(Some((2736, 1824)), true, Some(shown));
        // A window 1348 wide and 780 high: the height decides.
        assert_eq!(laptop((1348, 780)), (1170, 780));
        assert_eq!(laptop((1000, 2000)), (1000, 666));
        // Full screen on a larger or nearly as large one, and zoomed in: the screen's own size.
        for shown in [(3840, 2160), (2736, 1824), (2560, 1600), (9000, 6000)] {
            assert_eq!(laptop(shown), (2736, 1824), "{shown:?}");
        }
        // A thumbnail decides nothing, and the sign-in screen keeps its one size.
        assert_eq!(laptop((160, 100)), (2736, 1824));
        assert_eq!(
            encode_size(Some((2736, 1824)), false, Some((1000, 700))),
            (1920, 1080)
        );
        let wanted = crate::signin_capture::Wanted {
            from: (5120, 2880),
            to: (1170, 780),
        };
        crate::signin_capture::want_nv12(Some(wanted));
        assert_eq!(crate::signin_capture::wanted_nv12(), Some(wanted));
        crate::signin_capture::want_nv12(None);
        assert_eq!(crate::signin_capture::wanted_nv12(), None);
    }
    #[test]
    fn a_still_screen_repeats_the_last_image_at_the_frame_rate_but_never_before_the_first() {
        let late = INTERVAL + Duration::from_millis(1);
        // A new frame is always encoded, first or not.
        assert_eq!(pace(true, false, Duration::ZERO, false), Pace::Encode);
        assert_eq!(pace(true, true, Duration::ZERO, true), Pace::Encode);
        // No new frame: nothing to repeat before the first one.
        assert_eq!(pace(false, false, late, false), Pace::Wait);
        // After the first, wait out the interval, then repeat.
        assert_eq!(pace(false, true, Duration::ZERO, false), Pace::Wait);
        assert_eq!(pace(false, true, late, false), Pace::Encode);
        // Unchanged for a while: seldom, but never not at all.
        assert_eq!(pace(false, true, INTERVAL, true), Pace::Wait);
        assert_eq!(pace(false, true, STILL_INTERVAL, true), Pace::Encode);
    }
    #[test]
    fn pending_media_cleanup_can_be_polled_without_blocking_or_reauthorizing() {
        let scope = SignInScope::new(
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            1,
            crate::signin_scope::tick() + 10_000 * crate::signin_scope::TICKS_PER_MILLISECOND,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let completion = Arc::new(Completion {
            input: AtomicBool::new(true),
            video: AtomicBool::new(true),
        });
        let (release, wait) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            wait.recv().unwrap();
        });
        let mut media = SignInMedia {
            scope: scope.clone(),
            thread: Some(thread),
            cleanup: completion,
            joined: false,
        };
        assert_eq!(media.poll_cleanup(), None);
        assert!(scope.expired());
        release.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while media
            .thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
        {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        assert_eq!(media.poll_cleanup(), Some(true));
        assert_eq!(media.poll_cleanup(), Some(true));
        assert!(scope.expired());
    }
    #[test]
    fn a_panicking_video_thread_cannot_confirm_cleanup() {
        let completion = Arc::new(Completion {
            input: AtomicBool::new(true),
            video: AtomicBool::new(false),
        });
        let owned = completion.clone();
        let thread = thread::spawn(move || {
            let _done = VideoDone(owned);
            panic!("synthetic codec failure");
        });
        assert!(thread.join().is_err());
        assert!(!completion.complete());
    }
    struct NoDesktop;
    #[async_trait::async_trait]
    impl PeerConnectionEventHandler for NoDesktop {}
    fn ready_fixture() -> Ready {
        serde_json::from_value(serde_json::json!({
            "scope":"windows:sign-in","leaseId":uuid::Uuid::new_v4().to_string(),"instanceId":uuid::Uuid::new_v4().to_string(),
            "consoleSessionId":1,"workerPublicKey":"fixture","iceServers":[],"iceTransportPolicy":"all",
            "files":false,"clipboard":false,"audio":false,"recording":false,"automation":false
        })).unwrap()
    }
    #[tokio::test]
    async fn real_peer_offer_is_send_only_h264_with_one_bounded_ordered_input_lane() {
        // Real RTC initialization/SDP on a loopback socket, with no scope,
        // capture/input adapter, remote server, STUN or privileged identity.
        timeout(Duration::from_secs(5), async {
            let ready = ready_fixture();
            let (codec, builder) = configured_peer(&ready, false, Arc::new(NoDesktop)).unwrap();
            let pc = builder
                .with_udp_addrs(vec!["127.0.0.1:0".to_owned()])
                .build()
                .await
                .unwrap();
            let track = video_track(codec.rtp_codec).unwrap();
            pc.add_track(track as Arc<dyn TrackLocal>).await.unwrap();
            for transceiver in pc.get_transceivers().await {
                transceiver
                    .set_direction(RTCRtpTransceiverDirection::Sendonly)
                    .await
                    .unwrap();
            }
            let channel = pc
                .create_data_channel(
                    INPUT_CHANNEL,
                    Some(RTCDataChannelInit {
                        ordered: true,
                        ..Default::default()
                    }),
                )
                .await
                .unwrap();
            assert_eq!(channel.label().await.unwrap(), INPUT_CHANNEL);
            assert!(channel.ordered().await.unwrap());
            let offer = pc.create_offer(None).await.unwrap();
            assert!(offer.sdp.contains("m=video "));
            assert!(offer.sdp.contains("a=sendonly"));
            assert!(offer.sdp.contains("H264/90000"));
            assert!(offer.sdp.contains("m=application "));
            // The connection allows the feature lanes up to Chrome limit; the input lane bounds itself to 4096 bytes.
            assert!(offer
                .sdp
                .contains(&format!("a=max-message-size:{MAX_MESSAGE}")));
            assert!(!offer.sdp.contains("m=audio "));
            assert!(!offer.sdp.contains("VP8/"));
            pc.close().await.unwrap();
        })
        .await
        .unwrap();
    }
    struct Loopback {
        candidates: mpsc::Sender<RTCIceCandidateInit>,
        channels: mpsc::Sender<Arc<dyn DataChannel>>,
    }
    #[async_trait::async_trait]
    impl PeerConnectionEventHandler for Loopback {
        async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
            if let Some(candidate) = local_candidate(&Roads::here(), event).unwrap() {
                self.candidates.try_send(candidate).unwrap();
            }
        }
        async fn on_data_channel(&self, channel: Arc<dyn DataChannel>) {
            self.channels.try_send(channel).unwrap();
        }
    }
    #[test]
    fn a_frame_after_a_quiet_moment_is_followed_at_once_but_the_rate_holds() {
        let interval = Duration::from_millis(16);
        let mut pacer = super::Pacer::default();
        let mut now = Instant::now();
        // A caret blinks, then a key is pressed: no wait after the first frame, a whole one after the second.
        assert_eq!(pacer.sent(now, interval), Duration::ZERO);
        assert_eq!(pacer.sent(now, interval), interval);
        // A screen that always has something new still gets the tier's rate.
        let from = now;
        for _ in 0..100 {
            now += pacer.sent(now, interval);
        }
        assert!(now - from >= interval * 100);
        // However long it was quiet, only one frame comes early.
        now += Duration::from_secs(10);
        assert_eq!(pacer.sent(now, interval), Duration::ZERO);
        assert_eq!(pacer.sent(now, interval), interval);
    }
    #[test]
    fn sample_timestamps_follow_the_real_frame_rate() {
        let mut last = None;
        assert_eq!(super::sample_duration(&mut last), super::INTERVAL);
        // Back to back: the timestamp still moves on, but not ahead of the clock by a whole frame.
        assert!(super::sample_duration(&mut last) < super::SMOOTH_INTERVAL);
        last = Some(Instant::now() - Duration::from_millis(33));
        let measured = super::sample_duration(&mut last);
        assert!(measured >= Duration::from_millis(33) && measured < Duration::from_millis(60));
        last = Some(Instant::now() - Duration::from_secs(5));
        assert_eq!(super::sample_duration(&mut last), Duration::from_secs(1));
        assert_eq!(super::tier(true).0, 60);
        assert_eq!(super::tier(false).0, 25);
    }
    #[tokio::test]
    async fn real_loopback_peers_exchange_scoped_input_bytes_without_os_input() {
        timeout(Duration::from_secs(10),async {
            let (host_candidates,mut from_host)=mpsc::channel(16);
            let (viewer_candidates,mut from_viewer)=mpsc::channel(16);
            let (channels,mut opened)=mpsc::channel(2);
            let ready=ready_fixture();
            let (codec,host)=configured_peer(&ready,false,Arc::new(Loopback{candidates:host_candidates,channels:channels.clone()})).unwrap();
            let (_,viewer)=configured_peer(&ready,false,Arc::new(Loopback{candidates:viewer_candidates,channels})).unwrap();
            let host=Arc::new(host.with_udp_addrs(vec!["127.0.0.1:0".to_owned()]).build().await.unwrap());
            let viewer=Arc::new(viewer.with_udp_addrs(vec!["127.0.0.1:0".to_owned()]).build().await.unwrap());
            host.add_track(video_track(codec.rtp_codec).unwrap() as Arc<dyn TrackLocal>).await.unwrap();
            for transceiver in host.get_transceivers().await {transceiver.set_direction(RTCRtpTransceiverDirection::Sendonly).await.unwrap();}
            let channel=host.create_data_channel(INPUT_CHANNEL,Some(RTCDataChannelInit{ordered:true,..Default::default()})).await.unwrap();
            let offer=host.create_offer(None).await.unwrap();
            host.set_local_description(offer.clone()).await.unwrap();
            viewer.set_remote_description(offer).await.unwrap();
            let answer=viewer.create_answer(None).await.unwrap();
            viewer.set_local_description(answer.clone()).await.unwrap();
            host.set_remote_description(answer).await.unwrap();
            let destination=viewer.clone();
            let to_viewer=tokio::spawn(async move {while let Some(candidate)=from_host.recv().await {destination.add_ice_candidate(candidate).await.unwrap();}});
            let destination=host.clone();
            let to_host=tokio::spawn(async move {while let Some(candidate)=from_viewer.recv().await {destination.add_ice_candidate(candidate).await.unwrap();}});
            let remote=opened.recv().await.unwrap();
            assert_eq!(remote.label().await.unwrap(),INPUT_CHANNEL);
            assert!(remote.ordered().await.unwrap());
            assert!(matches!(channel.poll().await,Some(DataChannelEvent::OnOpen)));
            assert!(matches!(remote.poll().await,Some(DataChannelEvent::OnOpen)));
            let envelope=serde_json::json!({"version":1,"scope":"windows:sign-in","leaseId":"synthetic-lease","instanceId":"synthetic-worker","consoleSessionId":1,"sequence":1,"input":{"type":"keep_alive"}}).to_string();
            remote.send_text(&envelope).await.unwrap();
            match channel.poll().await {
                Some(DataChannelEvent::OnMessage(message))=>{assert!(message.is_string);assert_eq!(message.data.as_ref(),envelope.as_bytes());},
                _=>panic!("missing loopback input envelope"),
            }
            // Neither test peer owns any native scope or input/capture adapter.
            host.close().await.unwrap();viewer.close().await.unwrap();
            to_viewer.abort();to_host.abort();
        }).await.expect("loopback RTC exchange timed out");
    }
    struct Dropped(Arc<AtomicBool>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    #[tokio::test]
    async fn stopped_authority_cancels_a_blocked_write_and_discards_its_owner() {
        let stopped = Arc::new(AtomicBool::new(false));
        let discarded = Arc::new(AtomicBool::new(false));
        let check_stop = stopped.clone();
        let on_drop = discarded.clone();
        let (started, ready) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            checked_by(
                move || {
                    if check_stop.load(Ordering::Acquire) {
                        Err(rejected())
                    } else {
                        Ok(())
                    }
                },
                async move {
                    let _owner = Dropped(on_drop);
                    let _ = started.send(());
                    std::future::pending::<Result<(), io::Error>>().await
                },
            )
            .await
        });
        ready.await.unwrap();
        stopped.store(true, Ordering::Release);
        assert!(timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .is_err());
        assert!(discarded.load(Ordering::Acquire));
    }
    #[tokio::test]
    async fn revocation_during_a_completed_operation_cannot_return_its_result() {
        let stopped = Arc::new(AtomicBool::new(false));
        let check_stop = stopped.clone();
        let result = checked_by(
            move || {
                if check_stop.load(Ordering::Acquire) {
                    Err(rejected())
                } else {
                    Ok(())
                }
            },
            async move {
                stopped.store(true, Ordering::Release);
                Ok::<_, io::Error>(vec![42u8; 16])
            },
        )
        .await;
        assert!(result.is_err());
    }
    #[test]
    fn a_lease_without_a_connected_peer_cannot_initialize_video_or_the_encoder() {
        let scope = SignInScope::new(
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
            1,
            crate::signin_scope::tick() + 10_000 * crate::signin_scope::TICKS_PER_MILLISECOND,
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let (packets, mut receiver) = mpsc::channel(2);
        let completion = Arc::new(Completion {
            input: AtomicBool::new(true),
            video: AtomicBool::new(false),
        });
        assert!(video(scope.clone(), packets, completion.clone()).is_err());
        assert!(scope.expired());
        assert!(receiver.try_recv().is_err());
        // Video that never started reports nothing; the thread's own guard covers it.
        assert!(!completion.video.load(Ordering::Acquire));
    }
}
