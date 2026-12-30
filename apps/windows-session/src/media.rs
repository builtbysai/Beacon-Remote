//! Bounded view-only media; desktop requires local consent and visible Stop.
use crate::encoder::Encoder;
use crate::renewal::{remaining, Renewals, MAX_AGE_MS};
use crate::share::Joined;
use beacon_remote_session::feedback::{is_keyframe_request, Feedback, Path as ViewerPath};
use beacon_remote_session::home;
use beacon_remote_session::local_name::{hidden_name, look_up, MAX_LOOKUPS};
use beacon_remote_session::road::{self, Roads};
use futures_util::{SinkExt, StreamExt};
use rtc::{
    ice::mdns::MulticastDnsMode,
    interceptor::Registry,
    media::Sample,
    media_stream::MediaStreamTrack,
    peer_connection::configuration::{
        interceptor_registry::register_default_interceptors,
        media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_OPUS},
        setting_engine::SettingEngineBuilder,
    },
    rtp_transceiver::rtp_sender::{
        RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters,
        RtpCodecKind,
    },
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{
        client::IntoClientRequest,
        protocol::{frame::coding::CloseCode, WebSocketConfig},
        Message,
    },
};
use webrtc::{
    media_stream::track_local::{static_sample::TrackLocalStaticSample, TrackLocal},
    peer_connection::{
        PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCConfigurationBuilder,
        RTCIceCandidateInit, RTCIceConnectionState, RTCIceGatheringState, RTCIceServer,
        RTCIceTransportPolicy, RTCPeerConnectionIceErrorEvent, RTCPeerConnectionIceEvent,
        RTCPeerConnectionState, RTCSessionDescription,
    },
    runtime::TokioRuntime,
};

type Error = Box<dyn std::error::Error + Send + Sync>;
/// A lost picture is sent whole again at most this often.
const KEYFRAME_GAP: Duration = Duration::from_millis(500);
/// How long a full line may hold up a picture shared with other viewers, and how long that viewer then goes alone.
const SHARED_WAIT: Duration = Duration::from_millis(250);
const ALONE: Duration = Duration::from_secs(10);
/// A viewer shares only once its line has had room for this long: joining costs it a whole picture, and so does leaving.
const FREE_LINE: Duration = Duration::from_secs(3);
// Peers replaced within one session; matches the server (ADR 0021).
const MAX_GENERATIONS: u64 = 1024;
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Grant {
    id: String,
    token: String,
    server: String,
    source: String,
    #[serde(default = "view_capability")]
    capability: String,
    controller: String,
    expires_at_millis: u64,
    #[serde(default)]
    approval_expires_at_millis: Option<u64>,
    // "policy" when the server relied on the computer's trusted-access policy (ADR 0021).
    #[serde(default)]
    approval: Option<String>,
    // Added by the local agent only when this computer's own setting also allows trusted access.
    #[serde(default)]
    local_trusted: bool,
    // Added by the local agent: this computer's own setting lets this account send files without asking.
    #[serde(default)]
    local_files: bool,
    // Added by the local agent: this account's own session, not a helper's. It may order copies (ADR 0119).
    #[serde(default)]
    local_own: bool,
    // Added by the local agent for this account's own trusted sessions: the helper is the owner.
    #[serde(default)]
    local_recording: bool,
    // Added by the local agent: this computer takes connections from its own network only (ADR 0109).
    #[serde(default)]
    local_home_only: bool,
    // The browser's own public key (ADR 0112). Without a prompt here, it has to prove it.
    #[serde(default)]
    viewer_key: Option<String>,
    // Added by the local agent: remember that browser once somebody here allowed it.
    #[serde(default)]
    local_remember: bool,
    // The display the viewer chose, from the list this computer reported. None is the primary.
    #[serde(default)]
    display_id: Option<String>,
    // What the owner lets this person use (ADR 0077). Absent means everything the person at the computer allows.
    #[serde(default)]
    tools: Option<Vec<String>>,
    // How long the server waits for the viewer to reconnect; capture stays off meanwhile.
    #[serde(default)]
    reconnect_seconds: Option<u64>,
    // Peer authentication (ADR 0061), added by the local agent: a key minted for this session and the machine
    // key's signed delegation of it. Absent from older agents; the offer is then sent unsigned.
    #[serde(default)]
    peer_session_key: Option<String>,
    #[serde(default)]
    peer_delegation_signature: Option<String>,
    #[serde(default)]
    peer_delegation_expires_at_millis: Option<u64>,
    ice_servers: Vec<IceServer>,
    ice_transport_policy: String,
}

/// What this person may use, whatever anyone answers later. A name this version does not know allows nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tools(u8);
/// What this kind of computer has at all.
#[cfg(windows)]
const SUPPORTED: Tools = Tools::ALL;
/// Files, a folder the person chooses, and the viewer recording what it sees (ADR 0115).
#[cfg(not(windows))]
const SUPPORTED: Tools = Tools(1 | 2 | 16);

impl Tools {
    const ALL: Self = Self(u8::MAX);
    fn bit(name: &str) -> u8 {
        match name {
            "files" => 1,
            "drive" => 2,
            "clipboard" => 4,
            "audio" => 8,
            "recording" => 16,
            "print" => 32,
            "ui_tree" => 64,
            _ => 0,
        }
    }
    fn from_names(names: &[String]) -> Self {
        Self(names.iter().fold(0, |bits, name| bits | Self::bit(name)))
    }
    fn may(self, name: &str) -> bool {
        // Control is the capability, decided apart from the tools.
        name == "control" || self.0 & Self::bit(name) != 0
    }
}

impl Grant {
    fn tools(&self) -> Tools {
        let allowed = self.tools.as_deref().map_or(Tools::ALL, Tools::from_names);
        Tools(allowed.0 & SUPPORTED.0)
    }
    /// Nobody here is asked: the server says "policy", and this computer's own setting and list of browsers agree.
    fn by_policy(&self) -> bool {
        self.source == "desktop" && self.approval.as_deref() == Some("policy") && self.local_trusted
    }
    /// Whether the browser named for this session made exactly this answer to exactly this offer. The server passes the
    /// answer on and could replace it, so nothing else it says about the viewer counts (ADR 0112).
    fn viewer_proven(
        &self,
        generation: u64,
        offer_nonce: Option<&str>,
        sdp: &str,
        proof: &Value,
    ) -> bool {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        use beacon_remote_core::peer_identity as peer;
        let check = || -> Option<bool> {
            let named = self.viewer_key.as_deref()?;
            if proof["key"].as_str()? != named {
                return Some(false);
            }
            let key: [u8; 32] = URL_SAFE_NO_PAD.decode(named).ok()?.try_into().ok()?;
            Some(
                peer::verify(
                    &key,
                    &peer::Statement {
                        session_id: self.id.clone(),
                        generation,
                        role: peer::Role::Viewer,
                        fingerprint: peer::sdp_fingerprint(sdp)?,
                        nonce: offer_nonce?.to_owned(),
                        expires_at_ms: proof["expiresAtMs"].as_u64()?,
                    },
                    proof["signature"].as_str()?,
                    now_millis().ok()?,
                )
                .is_ok(),
            )
        };
        check().unwrap_or(false)
    }
    /// The proof that this offer is from this computer, or `None` when the agent gave no session key.
    fn peer_proof(
        &self,
        generation: u64,
        sdp: &str,
    ) -> Option<beacon_remote_core::peer_identity::WireProof> {
        use beacon_remote_core::peer_identity as peer;
        let key = peer::secret_from_text(self.peer_session_key.as_deref()?)?;
        let delegation = peer::Delegation {
            session_id: self.id.clone(),
            session_key: peer::public_key_text(&key),
            expires_at_ms: self.peer_delegation_expires_at_millis?,
        };
        let nonce = uuid::Uuid::new_v4().into_bytes();
        peer::host_proof(
            &key,
            &delegation,
            self.peer_delegation_signature.as_deref()?,
            generation,
            sdp,
            nonce,
            now_millis().ok()?,
        )
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IceServer {
    pub(crate) urls: Vec<String>,
    pub(crate) username: Option<String>,
    pub(crate) credential: Option<String>,
}
fn view_capability() -> String {
    "desktop:view".into()
}
// A relay username is "<expiry seconds>:beacon-remote:<session id>" with a short future expiry.
fn valid_turn_username(username: &str, id: &str, now_secs: u64) -> bool {
    let Some((expiry, rest)) = username.split_once(':') else {
        return false;
    };
    let Ok(expiry) = expiry.parse::<u64>() else {
        return false;
    };
    // A computer that returned to its session gets a relay user of its own: eight more hex digits.
    let own = format!("beacon-remote:{id}");
    let named = rest.strip_prefix(own.as_str()).is_some_and(|extra| {
        extra.is_empty()
            || extra.strip_prefix(':').is_some_and(|run| {
                run.len() == 8 && run.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    });
    named && expiry + 120 > now_secs && expiry <= now_secs + 2100
}
fn validate_ice(grant: &Grant) -> Result<(), Error> {
    validate_ice_servers(&grant.id, &grant.ice_transport_policy, &grant.ice_servers)
}
pub(crate) fn validate_ice_servers(
    id: &str,
    policy: &str,
    servers: &[IceServer],
) -> Result<(), Error> {
    if !matches!(policy, "all" | "relay") || servers.len() > 2 {
        return Err("Invalid ICE policy or servers".into());
    }
    let now_secs = now_millis()? / 1000;
    let mut has_relay = false;
    for server in servers {
        if server.urls.is_empty()
            || server.urls.len() > 3
            || server.urls.iter().any(|url| url.len() > 256)
        {
            return Err("Invalid ICE URLs".into());
        }
        let stun = server.urls.iter().all(|url| url.starts_with("stun:"));
        let turn = server
            .urls
            .iter()
            .all(|url| url.starts_with("turn:") || url.starts_with("turns:"));
        if stun {
            if server.username.is_some() || server.credential.is_some() {
                return Err("STUN must not contain credentials".into());
            }
        } else if turn {
            let credential = server
                .credential
                .as_deref()
                .ok_or("Missing TURN credential")?;
            if !server
                .username
                .as_deref()
                .is_some_and(|name| valid_turn_username(name, id, now_secs))
                || credential.len() != 28
                || !credential.ends_with('=')
                || !credential[..27]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
            {
                return Err("Invalid session-bound TURN credential".into());
            }
            has_relay = true;
        } else {
            return Err("Invalid or mixed ICE schemes".into());
        }
        let urls = RTCIceServer {
            urls: server.urls.clone(),
            username: server.username.clone().unwrap_or_default(),
            credential: server.credential.clone().unwrap_or_default(),
        }
        .urls()
        .map_err(|_| "Invalid ICE URL syntax")?;
        if turn
            && urls
                .iter()
                .any(|url| url.is_secure() || url.proto.to_string() != "udp")
        {
            return Err("Native TURN requires UDP; TCP/TLS is unsupported".into());
        }
    }
    if policy == "relay" && !has_relay {
        return Err("Relay-only policy requires TURN".into());
    }
    Ok(())
}
/// A viewer's candidate with this computer's own order of cable, Wi-Fi and VPN.
fn by_road(roads: &Roads, mut candidate: RTCIceCandidateInit) -> RTCIceCandidateInit {
    candidate.candidate = roads.theirs(&candidate.candidate).0;
    candidate
}
struct Handler {
    candidates: mpsc::Sender<RTCIceCandidateInit>,
    roads: Roads,
    connected: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    started: Instant,
    generation: u64,
}
#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_candidate_error(&self, event: RTCPeerConnectionIceErrorEvent) {
        println!(
            "Native ICE error: generation {}, code {}, {} ms.",
            self.generation,
            event.error_code,
            self.started.elapsed().as_millis()
        );
    }
    async fn on_ice_connection_state_change(&self, state: RTCIceConnectionState) {
        println!(
            "Native ICE state: generation {}, {state}, {} ms.",
            self.generation,
            self.started.elapsed().as_millis()
        );
    }
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        println!(
            "Native ICE gathering: generation {}, {state}, {} ms.",
            self.generation,
            self.started.elapsed().as_millis()
        );
    }
    async fn on_ice_candidate(&self, event: RTCPeerConnectionIceEvent) {
        match event.candidate.to_json() {
            Ok(candidate) if candidate.candidate.is_empty() => {}
            Ok(mut candidate) => {
                // The prototype has one video m-line; the SDK emits an empty mid.
                candidate.sdp_mid = None;
                candidate.sdp_mline_index = Some(0);
                candidate.candidate = self.roads.offered(&candidate.candidate);
                if self.candidates.try_send(candidate).is_err() {
                    self.active.store(false, Ordering::Release);
                }
            }
            Err(_) => {
                self.active.store(false, Ordering::Release);
            }
        }
    }
    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        // State names are safe diagnostics; never log SDP, candidates or grants.
        println!(
            "Native peer connection state: generation {}, {state}, {} ms.",
            self.generation,
            self.started.elapsed().as_millis()
        );
        match state {
            RTCPeerConnectionState::Connected => {
                self.failed.store(false, Ordering::Release);
                self.disconnected.store(false, Ordering::Release);
                self.connected.store(true, Ordering::Release);
            }
            RTCPeerConnectionState::Disconnected => {
                self.connected.store(false, Ordering::Release);
                self.disconnected.store(true, Ordering::Release);
            }
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed => {
                self.failed.store(true, Ordering::Release);
                // The old peer remains unable to capture. Give the original
                // viewer a short chance to detach and request a fresh peer.
                self.connected.store(false, Ordering::Release);
                self.disconnected.store(true, Ordering::Release);
            }
            _ => {}
        }
    }
}
struct StopOnDrop(Arc<AtomicBool>);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(crate) fn now_millis() -> Result<u64, Error> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}

// Keep reading signaling while local approval is open. Never offer capture from
// a completed dialog after cancellation, expiry or an invalid join handshake.
async fn consent_while_signaling<S, E, F>(
    socket: &mut S,
    decision: F,
    deadline: Instant,
    control: bool,
) -> Result<bool, Error>
where
    S: futures_util::Stream<Item = Result<Message, E>> + Unpin,
    E: std::error::Error + Send + Sync + 'static,
    F: std::future::Future<Output = Result<bool, Error>>,
{
    tokio::pin!(decision);
    let expiry = tokio::time::sleep_until(deadline.into());
    tokio::pin!(expiry);
    let mut joined = false;
    let mut approved = false;
    loop {
        tokio::select! {
            // Already observable cancellation/expiry wins over a late click.
            biased;
            _ = &mut expiry => return Ok(false),
            message = socket.next() => {
                match message {
                    Some(Ok(Message::Text(text))) if text.len() <= 65536 => {
                        let body: Value = serde_json::from_str(&text)?;
                        // Control may move while the person here is still deciding (ADR 0076).
                        if crate::driver::hear(&body) {
                            continue;
                        }
                        match body["type"].as_str() {
                            Some("joined") if !joined && body["role"] == "machine" && body["source"] == "desktop" && (!control || body["capability"] == "desktop:control") => joined = true,
                            Some("ended") => return Ok(false),
                            _ => return Err("Unexpected signaling during local consent".into()),
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {},
                    Some(Err(error)) => return Err(error.into()),
                    None | Some(Ok(Message::Close(_))) => return Ok(false),
                    _ => return Err("Invalid signaling during local consent".into()),
                }
            }
            accepted = &mut decision, if !approved => {
                if !accepted? { return Ok(false); }
                approved = true;
            }
        }
        if joined && approved && Instant::now() < deadline {
            return Ok(true);
        }
    }
}

pub fn run() -> Result<(), Error> {
    let mut input = String::new();
    io::stdin().take(8193).read_to_string(&mut input)?;
    let active = Arc::new(AtomicBool::new(true));
    // No host window: requests decline and no session can start, because nothing could show Stop.
    crate::ui_bridge::connect_none(active.clone());
    run_grant(input, active)
}

// The host owns an anonymous child stdin pipe. No discoverable local endpoint,
// browser message or remote peer can use it to grant capture/input authority.
// Stop or EOF only revoke; the initial server grant and local consent still apply.
pub fn run_host() -> Result<(), Error> {
    let mut reader = BufReader::new(io::stdin());
    let mut input = String::new();
    Read::take(&mut reader, 8193).read_line(&mut input)?;
    if !input.ends_with('\n') {
        return Err("Missing framed host grant".into());
    }
    let active = Arc::new(AtomicBool::new(true));
    // The host window owns every piece of local UI (ADR 0059): its messages arrive on the rest of stdin, ours go out
    // on stdout. Stop, a malformed line, a silent host or pipe EOF all fail closed.
    crate::ui_bridge::connect_host(reader, active.clone())?;
    crate::pause::prompts_pause();
    run_grant(input, active)
}

fn run_grant(input: String, parent_active: Arc<AtomicBool>) -> Result<(), Error> {
    if input.len() > 8192 {
        return Err("Grant exceeds size limit".into());
    }
    let grant: Grant = serde_json::from_str(&input)?;
    if !matches!(grant.source.as_str(), "synthetic" | "desktop")
        || grant.controller.is_empty()
        || grant.controller.len() > 254
    {
        return Err("Invalid view source or controller".into());
    }
    if !matches!(
        grant.capability.as_str(),
        "desktop:view" | "desktop:control"
    ) || (grant.capability == "desktop:control" && grant.source != "desktop")
    {
        return Err("Invalid capability for this source".into());
    }
    if grant.id.len() != 36
        || !grant.id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        || grant.token.len() != 43
        || !grant
            .token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("Invalid grant".into());
    }
    let origin = url::Url::parse(&grant.server)?;
    let local = matches!(origin.host_str(), Some("127.0.0.1") | Some("localhost"));
    let now = now_millis()?;
    // expiresAtMillis 0 means no fixed expiry: the lease, not a timer, ends the session.
    let unlimited = grant.expires_at_millis == 0;
    let approval_expiry = if unlimited {
        grant
            .approval_expires_at_millis
            .ok_or("Missing approval deadline")?
    } else {
        grant.expires_at_millis
    };
    if approval_expiry <= now || approval_expiry - now > 120_000 {
        return Err("Expired or excessive grant".into());
    }
    let deadline = Instant::now() + Duration::from_millis(approval_expiry - now);
    if (origin.scheme() != "https" && !(local && origin.scheme() == "http"))
        || !origin.username().is_empty()
        || origin.password().is_some()
        || origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
    {
        return Err("Invalid server origin".into());
    }
    validate_ice(&grant)?;
    if grant.source == "desktop" {
        crate::capture::dpi_awareness()?;
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(stream(grant, deadline, parent_active))
}

async fn stream(
    grant: Grant,
    deadline: Instant,
    parent_active: Arc<AtomicBool>,
) -> Result<(), Error> {
    let desktop = grant.source == "desktop";
    let control = grant.capability == "desktop:control";
    // The absolute grant budget includes connection setup and the person's
    // response. Wall-clock changes cannot extend this monotonic deadline.
    if !parent_active.load(Ordering::Acquire)
        || Instant::now() >= deadline
        || (grant.expires_at_millis != 0 && now_millis()? >= grant.expires_at_millis)
    {
        return Err("View grant expired before connection".into());
    }
    println!(
        "{}",
        if control {
            "DESKTOP CONTROL REQUEST: explicit local mouse/keyboard approval required."
        } else if desktop {
            "DESKTOP VIEW REQUEST: local consent required. No audio, recording or input."
        } else {
            "SYNTHETIC VIDEO TEST: no screen capture, audio, recording or input."
        }
    );
    let mut url = url::Url::parse(&grant.server)?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| "Invalid signaling URL")?;
    url.set_path(&format!("/api/sessions/{}/signal", grant.id));
    url.set_query(Some("role=machine"));
    let dial = Dial {
        url: url.into(),
        token: grant.token.clone(),
        window: RETURN_WINDOW,
    };
    let mut socket = timeout(Duration::from_secs(10), dial.open()).await??;
    // The server said "policy" and this computer's own setting agrees. Sharing stays visible
    // through the Stop window below, and Stop, sign-out or revocation still end it.
    let mut control_allowed = control;
    // File transfer is only ever what the person at this computer ticked in the consent window.
    let mut files_allowed = false;
    // Recording by the helper: only what the person ticked, or this computer's own account in trusted mode.
    let mut recording_allowed = false;
    // Sound is only ever what the person ticked in the consent window; trusted sessions never carry it.
    let mut audio_allowed = false;
    let by_policy = grant.by_policy();
    if by_policy {
        files_allowed = grant.local_files;
        recording_allowed = grant.local_recording;
        println!(
            "TRUSTED ACCESS: {} connected under this computer's trusted-access setting.",
            grant.controller
        );
    }
    // What the window shows and the helper receives, set once the person has answered. The window itself opens
    // asking for the first approval and then becomes the sharing card, so one window serves the whole session.
    let active = parent_active.clone();
    let connected = Arc::new(AtomicBool::new(false));
    let indicator_control = Arc::new(AtomicBool::new(control_allowed));
    let extras = Arc::new(AtomicU8::new(0));
    let mut approval_window: Option<crate::ui_bridge::Session> = None;
    let tools = grant.tools();
    if desktop && !by_policy {
        let unlimited = grant.expires_at_millis == 0;
        let controller = grant.controller.clone();
        let pending = Arc::new(AtomicBool::new(true));
        let _cancel_prompt = StopOnDrop(pending.clone());
        let dialog_pending = pending.clone();
        let display_label = crate::capture::display_label(grant.display_id.as_deref());
        let session_label = format!(
            "S-{}",
            grant.id.chars().take(4).collect::<String>().to_uppercase()
        );
        let chosen_control = Arc::new(AtomicBool::new(false));
        let reported_control = chosen_control.clone();
        let chosen_files = Arc::new(AtomicBool::new(false));
        let reported_files = chosen_files.clone();
        let chosen_recording = Arc::new(AtomicBool::new(false));
        let reported_recording = chosen_recording.clone();
        let chosen_audio = Arc::new(AtomicBool::new(false));
        let reported_audio = chosen_audio.clone();
        // The control the viewer asked for is not active until the person allows it.
        indicator_control.store(false, Ordering::Release);
        let first = crate::ui_bridge::FirstRequest {
            control,
            unlimited,
            display: display_label,
            withheld: ["files", "recording", "audio"]
                .into_iter()
                .filter(|name| !tools.may(name))
                .map(str::to_owned)
                .collect(),
            remember: grant.local_remember,
        };
        let window = crate::ui_bridge::Session::start_for_approval(
            active.clone(),
            connected.clone(),
            desktop,
            controller,
            deadline,
            indicator_control.clone(),
            extras.clone(),
            session_label,
            first.clone(),
        )?;
        let card = window.card();
        approval_window = Some(window);
        let mut dialog = tokio::task::spawn_blocking(move || {
            let decision = card.ask_first(&first, &dialog_pending, deadline);
            reported_control.store(
                decision.decision == crate::ui_bridge::Decision::Control,
                Ordering::Release,
            );
            reported_files.store(decision.files, Ordering::Release);
            reported_recording.store(decision.recording, Ordering::Release);
            reported_audio.store(decision.audio, Ordering::Release);
            Ok::<_, Error>(decision.decision != crate::ui_bridge::Decision::Declined)
        });
        let accepted = tokio::select! {
            accepted = consent_while_signaling(&mut socket, async { (&mut dialog).await? }, deadline, control) => accepted,
            _ = async {
                while parent_active.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(50)).await; }
            } => Ok(false),
        };
        pending.store(false, Ordering::Release);
        if !dialog.is_finished() {
            // A cancelled prompt observes its flag in the native timer. Join it
            // before returning so no pending approval window is left behind.
            timeout(Duration::from_secs(3), &mut dialog).await???;
        }
        let accepted = accepted?;
        if !accepted {
            // The peer may already be closed; denial must never become media or
            // fail to close the native prompt because reporting failed.
            let _ = timeout(
                Duration::from_millis(500),
                socket.send(Message::Text(
                    json!({"type":"consent","accepted":false})
                        .to_string()
                        .into(),
                )),
            )
            .await;
            println!("Desktop request declined, cancelled or expired; nothing captured.");
            return Ok(());
        }
        if Instant::now() >= deadline
            || (grant.expires_at_millis != 0 && now_millis()? >= grant.expires_at_millis)
        {
            return Err("View grant expired during consent".into());
        }
        // The person may allow viewing without the control that was asked for.
        control_allowed = chosen_control.load(Ordering::Acquire);
        files_allowed = chosen_files.load(Ordering::Acquire);
        recording_allowed = chosen_recording.load(Ordering::Acquire);
        audio_allowed = chosen_audio.load(Ordering::Acquire);
    }
    // The owner's limit for this person holds whatever was ticked here.
    files_allowed &= tools.may("files");
    recording_allowed &= tools.may("recording");
    audio_allowed &= tools.may("audio");
    let deadline = (grant.expires_at_millis != 0).then_some(deadline);
    let _stop = StopOnDrop(active.clone());
    indicator_control.store(control_allowed, Ordering::Release);
    extras.store(
        crate::files_transport::Permissions {
            files: files_allowed,
            recording: recording_allowed,
        }
        .bits(),
        Ordering::Release,
    );
    // Refuse media if a visible local Stop control cannot be created.
    let indicator = match approval_window {
        Some(window) => {
            // The approval window carries on as the sharing card.
            window.set_audio(audio_allowed && desktop);
            window.set_deadline(deadline);
            window
        }
        None => crate::ui_bridge::Session::start_access(
            active.clone(),
            connected.clone(),
            desktop,
            grant.controller.clone(),
            deadline,
            indicator_control.clone(),
            extras.clone(),
            audio_allowed && desktop,
            format!(
                "S-{}",
                grant.id.chars().take(4).collect::<String>().to_uppercase()
            ),
        )?,
    };
    timeout(
        Duration::from_millis(500),
        socket.send(Message::Text(
            if control && !control_allowed {
                json!({"type":"consent","accepted":true,"resumable":true,"reattaches":true,"sameRunOnly":true,"control":false})
            } else {
                json!({"type":"consent","accepted":true,"resumable":true,"reattaches":true,"sameRunOnly":true})
            }
            .to_string()
            .into(),
        )),
    )
    .await??;
    let mut authorization = MediaAuthorization {
        downloads: Arc::default(),
        last_activity: Arc::new(AtomicU64::new(0)),
        control_allowed,
        indicator_control,
        files_allowed,
        recording_allowed,
        audio_allowed: audio_allowed && desktop,
        extras,
        tools: by_policy && grant.local_files,
        own: grant.local_own,
        epoch: Instant::now(),
        lease: Arc::new(AtomicU64::new(0)),
        ice: Arc::new(std::sync::Mutex::new(grant.ice_servers.clone())),
    };
    let (mut socket, signaling) = SignalSocket::start(
        socket,
        grant.expires_at_millis,
        deadline,
        active.clone(),
        (authorization.epoch, authorization.lease.clone()),
        (
            grant.id.clone(),
            grant.ice_transport_policy.clone(),
            authorization.ice.clone(),
        ),
        Some(dial),
    );
    let mut generation = 0;
    let served: Result<(), Error> = async {
        loop {
            if !media_cycle(
                &mut socket,
                &grant,
                deadline,
                active.clone(),
                connected.clone(),
                &mut authorization,
                generation,
            )
            .await?
            {
                break;
            }
            let Some(resumed) = wait_for_viewer(
                &mut socket,
                &grant,
                deadline,
                active.clone(),
                &mut authorization,
                generation,
            )
            .await?
            else {
                break;
            };
            generation = resumed;
        }
        Ok(())
    }
    .await;
    active.store(false, Ordering::Release);
    // Over here at once, whatever the network does.
    drop(indicator);
    crate::files::discard_parked();
    let _ = timeout(Duration::from_millis(500), socket.close(None)).await;
    // Without a line the server is told as soon as there is one again; until then its viewer would wait for nothing.
    let farewell = if socket.away.load(Ordering::Acquire) {
        RETURN_WINDOW
    } else {
        Duration::from_secs(1)
    };
    let _ = timeout(farewell, signaling).await;
    served?;
    println!("Viewing session ended.");
    Ok(())
}

type RawSignalSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
struct MediaAuthorization {
    downloads: Arc<crate::files_transport::DownloadCache>,
    last_activity: Arc<AtomicU64>,
    epoch: Instant,
    lease: Arc<AtomicU64>,
    // Current ICE servers. The server re-issues short relay credentials inside lease replies.
    ice: Arc<std::sync::Mutex<Vec<IceServer>>>,
    // Whether the person at the computer allowed the control that was asked for.
    control_allowed: bool,
    indicator_control: Arc<AtomicBool>,
    // Whether they also allowed the helper to send files.
    files_allowed: bool,
    // Whether they also allowed the helper to record the session.
    recording_allowed: bool,
    // Whether they also allowed the helper to hear what this computer plays.
    audio_allowed: bool,
    // Live file/recording permission for the current viewer connection. It starts as the consent
    // above on every connection and is shared with the sharing window's status and revoke controls.
    extras: Arc<AtomicU8>,
    // The owner's one-time setup: their own trusted account gets files, clipboard, the shared folder and printing
    // without a prompt per connection (`preset_tools`).
    tools: bool,
    /// The owner's own account.
    own: bool,
}

/// The owner's one-time setup ("Files and tools without asking", for their own account in trusted mode): files, the
/// clipboard, the shared folder and printing start allowed, with no prompt per connection. The folder is the one chosen
/// in advance, otherwise Downloads\Beacon Remote; the printer is the one chosen in advance, otherwise Windows' default.
/// The sharing notice and Stop are unchanged, and the owner turns the setting off on this computer.
pub(crate) fn preset_tools(
    extras: &Arc<AtomicU8>,
    drive_slot: &crate::drive_transport::GrantSlot,
    print_slot: &crate::print_transport::PrinterSlot,
) {
    use crate::files_transport::{CLIPBOARD_BIT, DRIVE_BIT, FILES_BIT, PRINT_BIT};
    let mut bits = FILES_BIT | CLIPBOARD_BIT;
    if let Ok(mut slot) = drive_slot.lock() {
        if slot.is_none() {
            if let Some(folder) = default_shared_folder() {
                *slot = crate::drive_transport::grant_for_chosen_folder(folder, Instant::now());
            }
        }
        if slot.is_some() {
            bits |= DRIVE_BIT;
        }
    }
    if let Ok(mut slot) = print_slot.lock() {
        if slot.is_empty() {
            if let Some(printer) = default_printer() {
                *slot = vec![printer];
            }
        }
        if !slot.is_empty() {
            bits |= PRINT_BIT;
        }
    }
    extras.fetch_or(bits, Ordering::AcqRel);
}

/// Downloads\Beacon Remote (where received files already go), created if missing.
fn default_shared_folder() -> Option<std::path::PathBuf> {
    let folder = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?)
        .join("Downloads")
        .join("Beacon Remote");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// Windows' default printer, if one is set.
#[cfg(windows)]
fn default_printer() -> Option<String> {
    use windows_sys::Win32::Graphics::Printing::GetDefaultPrinterW;
    let mut length = 0u32;
    unsafe { GetDefaultPrinterW(std::ptr::null_mut(), &mut length) };
    if length == 0 || length > 1024 {
        return None;
    }
    let mut name = vec![0u16; length as usize];
    if unsafe { GetDefaultPrinterW(name.as_mut_ptr(), &mut length) } == 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&name[..length.saturating_sub(1) as usize]);
    (!name.is_empty()).then_some(name)
}
#[cfg(not(windows))]
fn default_printer() -> Option<String> {
    None
}

/// Access the viewer can ask for while connected. Audio is not requested live: it needs a new media track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveScope {
    Control,
    Files,
    Recording,
    Drive,
    Print,
    Clipboard,
    UiTree,
}

impl LiveScope {
    pub(crate) fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "control" => Some(Self::Control),
            "files" => Some(Self::Files),
            "recording" => Some(Self::Recording),
            "drive" => Some(Self::Drive),
            "print" => Some(Self::Print),
            "clipboard" => Some(Self::Clipboard),
            "ui_tree" => Some(Self::UiTree),
            _ => None,
        }
    }
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Files => "files",
            Self::Recording => "recording",
            Self::Drive => "drive",
            Self::Print => "print",
            Self::Clipboard => "clipboard",
            Self::UiTree => "ui_tree",
        }
    }
    pub(crate) fn consent(self) -> crate::ui_bridge::LivePermission {
        match self {
            Self::Control => crate::ui_bridge::LivePermission::Control,
            Self::Files => crate::ui_bridge::LivePermission::Files,
            Self::Recording => crate::ui_bridge::LivePermission::Recording,
            Self::Drive => crate::ui_bridge::LivePermission::Drive,
            Self::Print => crate::ui_bridge::LivePermission::Print,
            Self::Clipboard => crate::ui_bridge::LivePermission::Clipboard,
            Self::UiTree => crate::ui_bridge::LivePermission::UiTree,
        }
    }
}

/// Snapshot used by every step of one live request: prompt, local approval and commit.
#[derive(Clone, Copy)]
struct LiveState {
    tools: Tools,
    desktop: bool,
    paused: bool,
    live: bool,
    input_busy: bool,
    files_channel: bool,
    drive_channel: bool,
    print_channel: bool,
    clipboard_channel: bool,
    clipboard_mode: crate::clipboard::Mode,
    ui_tree_channel: bool,
    extras: u8,
}

impl LiveState {
    fn allows(self, scope: LiveScope) -> bool {
        if !self.desktop || self.paused || !self.live || !self.tools.may(scope.wire()) {
            return false;
        }
        match scope {
            LiveScope::Control => !self.input_busy,
            LiveScope::Files => {
                self.files_channel && self.extras & crate::files_transport::FILES_BIT == 0
            }
            LiveScope::Recording => {
                self.files_channel && self.extras & crate::files_transport::RECORDING_BIT == 0
            }
            LiveScope::Drive => {
                self.drive_channel && self.extras & crate::files_transport::DRIVE_BIT == 0
            }
            LiveScope::Print => {
                self.print_channel && self.extras & crate::files_transport::PRINT_BIT == 0
            }
            // Asked for only in Button mode: Off allows nothing and Automatic already counts as the approval.
            LiveScope::Clipboard => {
                self.clipboard_channel
                    && self.input_busy
                    && self.clipboard_mode == crate::clipboard::Mode::Button
                    && self.extras & crate::files_transport::CLIPBOARD_BIT == 0
            }
            // Reading the screen's structure is its own approval, asked for once per connection (ADR 0064).
            LiveScope::UiTree => {
                self.ui_tree_channel && self.extras & crate::files_transport::UI_TREE_BIT == 0
            }
        }
    }
}

/// Whether a feature scope may be asked for now (the same rule `LiveState::allows` applies), for the one-connection
/// relay (ADR 0068 stage 2): the relay owns the feature channels but not input, so input counts as busy (the worker
/// has control) and the desktop is shown.
pub(crate) fn scope_allowed(
    scope: LiveScope,
    live: bool,
    channel_open: bool,
    clipboard_mode: crate::clipboard::Mode,
    extras: u8,
) -> bool {
    LiveState {
        tools: Tools::ALL, // The owner's own connection.
        desktop: true,
        paused: false,
        live,
        input_busy: true,
        files_channel: channel_open,
        drive_channel: channel_open,
        print_channel: channel_open,
        clipboard_channel: channel_open,
        clipboard_mode,
        ui_tree_channel: channel_open,
        extras,
    }
    .allows(scope)
}

/// Adds an approved feature scope (everything but control) to this connection's permissions. Shared by the desktop
/// session and the one-connection relay (ADR 0068 stage 2), so both grant exactly the same way.
pub(crate) fn apply_approved(
    scope: LiveScope,
    extras: &Arc<AtomicU8>,
    drive_slot: &crate::drive_transport::GrantSlot,
    print_slot: &crate::print_transport::PrinterSlot,
) {
    match scope {
        LiveScope::Control => {}
        LiveScope::Print => {
            // With no printer chosen in advance, the person picks one in the Windows print dialog, in a process and
            // task of their own so the connection keeps renewing meanwhile.
            let has_printer = print_slot
                .lock()
                .map(|slot| !slot.is_empty())
                .unwrap_or(false);
            if has_printer {
                extras.fetch_or(crate::files_transport::PRINT_BIT, Ordering::AcqRel);
                println!(
                    "Viewer {} permission added for this connection.",
                    scope.wire()
                );
            } else {
                let slot = print_slot.clone();
                // Held weakly while the dialog is open: when the connection ends, the dialog closes.
                let connection = Arc::downgrade(extras);
                tokio::spawn(async move {
                    if let Some(name) =
                        crate::folder_picker::pick_printer_in_child(connection.clone()).await
                    {
                        let Some(flags) = connection.upgrade() else {
                            return;
                        };
                        #[cfg(windows)]
                        let installed =
                            beacon_remote_session::printers::installed().unwrap_or_default();
                        #[cfg(not(windows))]
                        let installed: Vec<String> = Vec::new();
                        if installed.iter().any(|printer| printer == &name) {
                            if let Ok(mut slot) = slot.lock() {
                                *slot = vec![name];
                                flags.fetch_or(crate::files_transport::PRINT_BIT, Ordering::AcqRel);
                                println!("Viewer print permission added for this connection.");
                            }
                        }
                    }
                });
            }
        }
        // Approval to set the clipboard, for this connection only.
        LiveScope::Clipboard => {
            extras.fetch_or(crate::files_transport::CLIPBOARD_BIT, Ordering::AcqRel);
            println!(
                "Viewer {} permission added for this connection.",
                scope.wire()
            );
        }
        // Approval to read the screen's structure, for this connection only.
        LiveScope::UiTree => {
            extras.fetch_or(crate::files_transport::UI_TREE_BIT, Ordering::AcqRel);
            println!(
                "Viewer {} permission added for this connection.",
                scope.wire()
            );
        }
        // Drive mapping only adds its own bit; file and recording permissions are untouched. With no folder set up in
        // advance, the person picks the one to share now, in a task of its own: the connection must keep renewing
        // while the folder dialog is open. Cancelling the picker leaves drive access off.
        LiveScope::Drive => {
            let has_folder = drive_slot
                .lock()
                .map(|slot| slot.is_some())
                .unwrap_or(false);
            if has_folder {
                extras.fetch_or(crate::files_transport::DRIVE_BIT, Ordering::AcqRel);
                println!(
                    "Viewer {} permission added for this connection.",
                    scope.wire()
                );
            } else {
                let slot = drive_slot.clone();
                let connection = Arc::downgrade(extras);
                tokio::spawn(async move {
                    if let Some(folder) =
                        crate::folder_picker::pick_in_child(connection.clone()).await
                    {
                        let Some(flags) = connection.upgrade() else {
                            return;
                        };
                        if let Some(grant) =
                            crate::drive_transport::grant_for_chosen_folder(folder, Instant::now())
                        {
                            if let Ok(mut slot) = slot.lock() {
                                *slot = Some(grant);
                                flags.fetch_or(crate::files_transport::DRIVE_BIT, Ordering::AcqRel);
                                println!("Viewer drive permission added for this connection.");
                            }
                        }
                    }
                });
            }
        }
        // Only this approved scope is added; the transport reports it to the viewer.
        LiveScope::Files | LiveScope::Recording => {
            let mut granted = crate::files_transport::Permissions::read(extras);
            if scope == LiveScope::Files {
                granted.files = true;
            } else {
                granted.recording = true;
            }
            granted.publish(extras);
            println!(
                "Viewer {} permission added for this connection.",
                scope.wire()
            );
        }
    }
}

struct PermissionPrompt {
    id: uuid::Uuid,
    scope: LiveScope,
    deadline: Instant,
    open: Arc<AtomicBool>,
    dialog: Option<tokio::task::JoinHandle<Result<bool, Error>>>,
    locally_approved: bool,
}

impl PermissionPrompt {
    fn accepts_commit(&self, id: uuid::Uuid, now: Instant) -> bool {
        self.id == id && self.locally_approved && now < self.deadline
    }
}

impl Drop for PermissionPrompt {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}

async fn send_control_decision(
    socket: &mut SignalSocket,
    generation: u64,
    id: uuid::Uuid,
    approved: bool,
) -> Result<(), Error> {
    timeout(Duration::from_millis(500), socket.send(Message::Text(
        json!({"type":"permission-decision","generation":generation,"id":id.to_string(),"approved":approved}).to_string().into()
    ))).await??;
    Ok(())
}

// Renewal must not wait behind peer setup, encoder creation or peer cleanup.
// Only this task owns the WebSocket and challenge sequence for the approval.
/// How long this computer looks for its way back to a session after losing its line; the server holds it as long (ADR 0086).
const RETURN_WINDOW: Duration = Duration::from_secs(120);
const RETURN_RETRY: Duration = Duration::from_secs(2);

/// Everything needed to reach the same session again: its address and its own key.
struct Dial {
    url: String,
    token: String,
    window: Duration,
}
impl Dial {
    async fn open(&self) -> Result<RawSignalSocket, Error> {
        let mut request = self.url.as_str().into_client_request()?;
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {}", self.token).parse()?);
        let limits = WebSocketConfig::default()
            .max_message_size(Some(65536))
            .max_frame_size(Some(65536));
        let (socket, _) = connect_async_with_config(request, Some(limits), true).await?;
        Ok(socket)
    }
    /// Looks for the line until it is there, refused for good, or out of time. `rest` comes first.
    async fn find(&self, until: Instant, rest: Duration) -> Option<RawSignalSocket> {
        tokio::time::sleep(rest).await;
        while Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            match timeout(left.min(Duration::from_secs(5)), self.open()).await {
                Ok(Ok(socket)) => return Some(socket),
                Ok(Err(error)) if refused(&error) => {
                    println!("The session is over; the server does not take it back.");
                    return None;
                }
                _ => {}
            }
            tokio::time::sleep(RETURN_RETRY.min(until.saturating_duration_since(Instant::now())))
                .await;
        }
        None
    }
}
/// The server's "no" (stopped, removed, expired) is final; anything else may be the network.
fn refused(error: &Error) -> bool {
    matches!(
        error.downcast_ref::<tokio_tungstenite::tungstenite::Error>(),
        Some(tokio_tungstenite::tungstenite::Error::Http(answer))
            if matches!(answer.status().as_u16(), 401 | 403 | 404 | 410)
    )
}
/// How one line to the server came to its end.
enum Line {
    /// The server said that the session is over.
    Ended,
    /// It is over on this side.
    Stopped,
    /// Only the line is gone.
    Lost,
}

struct SignalSocket {
    // Whether a lost line is looked for again, and whether that is happening now.
    returns: bool,
    away: Arc<AtomicBool>,
    incoming: mpsc::Receiver<Result<Message, Error>>,
    outgoing: mpsc::Sender<Message>,
    viewer_generation: Arc<AtomicU64>,
    permission_requests: Arc<AtomicBool>,
}
impl SignalSocket {
    fn start(
        mut raw: RawSignalSocket,
        expires_at: u64,
        deadline: Option<Instant>,
        active: Arc<AtomicBool>,
        (epoch, lease): (Instant, Arc<AtomicU64>),
        ice: (String, String, Arc<std::sync::Mutex<Vec<IceServer>>>),
        dial: Option<Dial>,
    ) -> (Self, tokio::task::JoinHandle<()>) {
        let (incoming, receiver) = mpsc::channel(32);
        let (outgoing, mut sender) = mpsc::channel(32);
        let viewer_generation = Arc::new(AtomicU64::new(0));
        let viewer = viewer_generation.clone();
        let permission_requests = Arc::new(AtomicBool::new(false));
        let supports_permissions = permission_requests.clone();
        let returns = dial.is_some();
        let away = Arc::new(AtomicBool::new(false));
        let line_away = away.clone();
        let task = tokio::spawn(async move {
            let _stop = StopOnDrop(active.clone());
            let mut renewals = Renewals::default();
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            let mut next = Instant::now();
            let mut generation = 0;
            // What the viewer has been told about pausing; None means "tell it the current state".
            let mut told_paused: Option<(bool, bool)> = None;
            // When this line was opened, and whether the server has yet to greet a returning computer on it.
            let mut opened = 0;
            let mut greeting = false;
            // Set once the line is gone: until when it is looked for.
            let mut until = Instant::now();
            let result: Result<Line, Error> = loop {
                let line: Result<Line, Error> = async {
                loop {
                    let elapsed = epoch.elapsed().as_millis() as u64;
                    let last = lease.load(Ordering::Acquire);
                    if !active.load(Ordering::Acquire) || deadline.is_some_and(|end| Instant::now() >= end) {
                        return Ok(Line::Stopped);
                    }
                    let lapsed = |now: u64| remaining(last, now).is_none() && now.saturating_sub(opened) >= MAX_AGE_MS;
                    if lapsed(elapsed) {
                        println!("Signaling stopped: authorization renewal expired.");
                        return Ok(Line::Lost);
                    }
                    tokio::select! {
                        _ = tick.tick() => {
                            let prompt = crate::pause::at_prompt();
                            let paused = (prompt || crate::pause::is_paused(), prompt);
                            if told_paused != Some(paused) {
                                if (told_paused.is_some() || paused.0)
                                    && !sent(&mut raw, Message::Text(json!({"type":"paused","paused":paused.0,"prompt":paused.1}).to_string().into())).await {return Ok(Line::Lost);}
                                told_paused = Some(paused);
                            }
                            if Instant::now() >= next {
                                let nonce = renewals.issue(epoch.elapsed().as_millis() as u64);
                                if !sent(&mut raw, Message::Text(json!({"type":"renew","nonce":nonce}).to_string().into())).await {return Ok(Line::Lost);}
                                next = Instant::now() + Duration::from_secs(1);
                            }
                        }
                        message = sender.recv() => {
                            let Some(message) = message else {return Ok(Line::Stopped);};
                            if matches!(message, Message::Close(_)) {return Ok(Line::Stopped);}
                            if !sent(&mut raw, message).await {return Ok(Line::Lost);}
                        }
                        message = raw.next() => {
                            let Some(Ok(message)) = message else {return Ok(Line::Lost);};
                            match &message {
                                Message::Text(text) if text.len() <= 65536 => {
                                    let body: Value = serde_json::from_str(text)?;
                                    if body["type"] == "lease" {
                                        let now = epoch.elapsed().as_millis() as u64;
                                        if !active.load(Ordering::Acquire) || deadline.is_some_and(|end| Instant::now() >= end) {return Ok(Line::Stopped);}
                                        if lapsed(now) {return Ok(Line::Lost);}
                                        if body["expiresAtMillis"].as_u64() != Some(expires_at) || body["maxAgeMs"].as_u64() != Some(MAX_AGE_MS) {
                                            return Err("Invalid lease".into());
                                        }
                                        // Fresh relay credentials ride on the lease; a bad set is refused whole.
                                        if let Some(servers) = body.get("iceServers") {
                                            let servers: Vec<IceServer> = serde_json::from_value(servers.clone())?;
                                            validate_ice_servers(&ice.0, &ice.1, &servers)?;
                                            if let Ok(mut current) = ice.2.lock() {
                                                *current = servers;
                                            }
                                        }
                                        if let Some(issued) = renewals.acknowledge(body["nonce"].as_str().ok_or("Missing lease challenge")?, epoch.elapsed().as_millis() as u64) {
                                            lease.fetch_max(issued, Ordering::Release);
                                            supports_permissions.store(body["permissionsVersion"].as_u64() == Some(1), Ordering::Release);
                                        }
                                        continue;
                                    }
                                    if crate::driver::hear(&body) {continue;}
                                    if body["type"] == "ended" {return Ok(Line::Ended);}
                                    if greeting && body["type"] == "joined" {
                                        // Back in the same session: the server counted on, and gave a relay user of its own.
                                        let next = body["generation"].as_u64().filter(|next| *next > generation && *next <= MAX_GENERATIONS);
                                        generation = next.filter(|_| body["role"] == "machine").ok_or("Invalid return")?;
                                        if let Some(servers) = body.get("iceServers") {
                                            let servers: Vec<IceServer> = serde_json::from_value(servers.clone())?;
                                            validate_ice_servers(&ice.0, &ice.1, &servers)?;
                                            if let Ok(mut current) = ice.2.lock() {
                                                *current = servers;
                                            }
                                        }
                                        greeting = false;
                                        continue;
                                    }
                                    if body["type"] == "viewer-detached" {
                                        viewer.store(u64::MAX, Ordering::Release);
                                    } else if body["type"] == "viewer-resumed" {
                                        if body["generation"].as_u64() != Some(generation + 1) || generation >= MAX_GENERATIONS {return Err("Invalid recovery generation".into());}
                                        generation += 1;
                                        viewer.store(generation, Ordering::Release);
                                        told_paused = None;
                                    }
                                }
                                Message::Ping(_) | Message::Pong(_) => continue,
                                // The server ends a session with a normal close. Any other one may be a restart, or something between.
                                Message::Close(Some(close)) if close.code == CloseCode::Normal => return Ok(Line::Ended),
                                Message::Close(_) => return Ok(Line::Lost),
                                _ => return Ok(Line::Stopped),
                            }
                            // A stalled consumer must never stall renewal or
                            // retain authorization indefinitely.
                            incoming.try_send(Ok(message)).map_err(|_| "Signaling consumer stalled")?;
                        }
                    }
                }
            }.await;
                let Some(dial) = dial.as_ref().filter(|_| matches!(line, Ok(Line::Lost))) else {
                    break line;
                };
                // Everything served to the viewer stops now, and stays stopped until the server has spoken again.
                println!("The line to the server was lost; looking for it.");
                line_away.store(true, Ordering::Release);
                viewer.store(u64::MAX, Ordering::Release);
                let _ = incoming.try_send(Ok(Message::Text(
                    json!({"type":"viewer-detached"}).to_string().into(),
                )));
                // A server that takes the line and drops it before a greeting has not taken the computer back: the time
                // runs on, and it is not asked without a pause.
                let mut rest = Duration::ZERO;
                if greeting {
                    rest = RETURN_RETRY;
                } else {
                    until = Instant::now() + dial.window;
                }
                let until = deadline.map_or(until, |end| end.min(until));
                let found = {
                    let mut search = std::pin::pin!(dial.find(until, rest));
                    loop {
                        tokio::select! {
                            found = &mut search => break Some(found),
                            // What was meant for the old line is worth nothing on the next.
                            message = sender.recv() => if matches!(message, None | Some(Message::Close(_))) {break None;},
                            _ = tick.tick() => if !active.load(Ordering::Acquire) {break None;},
                        }
                    }
                };
                // Stopped here meanwhile: the server has yet to hear it.
                let Some(found) = found else {
                    break line;
                };
                // Refused, or nowhere to be found in time: the server holds the session no longer.
                let Some(found) = found else {
                    break Ok(Line::Ended);
                };
                println!("The line to the server is back.");
                raw = found;
                opened = epoch.elapsed().as_millis() as u64;
                // No word from the server yet on this line.
                lease.store(0, Ordering::Release);
                next = Instant::now();
                told_paused = None;
                greeting = true;
                line_away.store(false, Ordering::Release);
            };
            active.store(false, Ordering::Release);
            let server_knows = matches!(result, Ok(Line::Ended));
            if let Err(error) = result {
                println!("Signaling stopped: invalid message or stalled transport.");
                let _ = incoming.try_send(Err(error));
            }
            // The server waits for a computer that returns, so it is told that this one will not.
            if let Some(dial) = dial.filter(|_| !server_knows) {
                if line_away.load(Ordering::Acquire) {
                    match dial.find(until, Duration::ZERO).await {
                        Some(found) => raw = found,
                        None => return,
                    }
                }
                sent(
                    &mut raw,
                    Message::Text(json!({"type":"stop"}).to_string().into()),
                )
                .await;
            }
            let _ = timeout(Duration::from_millis(500), raw.close(None)).await;
        });
        (
            Self {
                returns,
                away,
                incoming: receiver,
                outgoing,
                viewer_generation,
                permission_requests,
            },
            task,
        )
    }

    async fn next(&mut self) -> Option<Result<Message, Error>> {
        self.incoming.recv().await
    }
    async fn send(&mut self, message: Message) -> Result<(), Error> {
        self.outgoing.send(message).await.map_err(Into::into)
    }
    async fn close(&mut self, _: Option<()>) -> Result<(), Error> {
        self.send(Message::Close(None)).await
    }
}

async fn sent(raw: &mut RawSignalSocket, message: Message) -> bool {
    matches!(
        timeout(Duration::from_millis(500), raw.send(message)).await,
        Ok(Ok(()))
    )
}

/// The viewer's line is gone, though the server may not know yet. A viewer that still hears it starts a new connection
/// at once; one that does not does so when its own line is back.
async fn lose_viewer(socket: &mut SignalSocket, generation: u64) -> Result<(), Error> {
    println!("The viewer's connection was lost; waiting for it to come back.");
    let retry = json!({"type":"retry","generation":generation}).to_string();
    timeout(
        Duration::from_millis(500),
        socket.send(Message::Text(retry.into())),
    )
    .await??;
    Ok(())
}

// Capture is fully stopped while waiting; only the original visible local
// approval survives a bounded browser reload. Stop/lock/expiry still terminate.
// Answers with the number of the viewer's new connection, or None when the session is over.
async fn wait_for_viewer(
    socket: &mut SignalSocket,
    grant: &Grant,
    deadline: Option<Instant>,
    active: Arc<AtomicBool>,
    authorization: &mut MediaAuthorization,
    last_generation: u64,
) -> Result<Option<u64>, Error> {
    let window = Duration::from_secs(grant.reconnect_seconds.unwrap_or(120).clamp(5, 900));
    let wait = || {
        deadline.map_or(Instant::now() + window, |end| {
            (Instant::now() + window).min(end)
        })
    };
    let mut until = wait();
    let epoch = authorization.epoch;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    loop {
        // The viewer cannot come while this computer is away itself; that has its own limit.
        if socket.away.load(Ordering::Acquire) {
            until = wait();
        }
        if !active.load(Ordering::Acquire)
            || Instant::now() >= until
            || (!socket.returns
                && remaining(
                    authorization.lease.load(Ordering::Acquire),
                    epoch.elapsed().as_millis() as u64,
                )
                .is_none())
        {
            return Ok(None);
        }
        tokio::select! {
            _ = tick.tick() => {},
            message = socket.next() => {
                let text = match message { Some(Ok(Message::Text(text))) if text.len() <= 65536 => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue, _ => return Ok(None) };
                let body: Value = serde_json::from_str(&text)?;
                match body["type"].as_str() {
                    Some("viewer-resumed") => return Ok(body["generation"].as_u64().filter(|next| *next > last_generation && *next <= MAX_GENERATIONS && active.load(Ordering::Acquire) && Instant::now() < until)),
                    Some("ended") => return Ok(None),
                    // Packets from the old transport cannot start capture.
                    // Nor can a question asked before the server knew that the viewer is gone; nothing is allowed here.
                    Some("candidate" | "answer" | "viewer-detached" | "permission-prompt" | "permission-commit" | "permission-dismiss") => {},
                    _ => return Err("Unexpected recovery signaling".into()),
                }
            }
        }
    }
}

async fn media_cycle(
    socket: &mut SignalSocket,
    grant: &Grant,
    deadline: Option<Instant>,
    session_active: Arc<AtomicBool>,
    indicator_connected: Arc<AtomicBool>,
    authorization: &mut MediaAuthorization,
    generation: u64,
) -> Result<bool, Error> {
    let desktop = grant.source == "desktop";
    // A tool the owner withholds from this person gets no channel at all.
    let tools = grant.tools();
    let control_allowed = authorization.control_allowed;
    let indicator_control = authorization.indicator_control.clone();
    indicator_control.store(control_allowed, Ordering::Release);
    let files_allowed = authorization.files_allowed;
    let recording_allowed = authorization.recording_allowed;
    let audio_allowed = authorization.audio_allowed;
    // A new viewer connection starts from the original consent only: anything added live is cleared.
    let extras = authorization.extras.clone();
    crate::files_transport::Permissions {
        files: files_allowed,
        recording: recording_allowed,
    }
    .publish(&extras);
    let setup_started = Instant::now();
    indicator_connected.store(false, Ordering::Release);
    let connected = Arc::new(AtomicBool::new(false));
    let active = Arc::new(AtomicBool::new(true));
    let _stop = StopOnDrop(active.clone());
    let disconnected = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let (local_candidates, mut candidate_receiver) = mpsc::channel(road::MAX_WAITING);
    let roads = Roads::here();
    let _awake = beacon_remote_session::awake::Awake::showing();
    let lease = authorization.lease.clone();
    let epoch = authorization.epoch;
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
    // Sound is negotiated only when the person agreed to share it (ADR 0044).
    let audio_codec = RTCRtpCodecParameters {
        rtp_codec: RTCRtpCodec {
            mime_type: MIME_TYPE_OPUS.into(),
            clock_rate: 48000,
            channels: 2,
            sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
            rtcp_feedback: vec![],
        },
        payload_type: 111,
    };
    if audio_allowed && desktop {
        engine.register_codec(audio_codec.clone(), RtpCodecKind::Audio)?;
    }
    let path = ViewerPath::new(7_230_001);
    let registry = register_default_interceptors(Registry::new(), &mut engine)?.with(
        rtc::interceptor::Slot::from(14_000),
        Feedback::new(path.clone()),
    );
    let home_only = grant.local_home_only;
    let config = RTCConfigurationBuilder::new()
        .with_ice_transport_policy(if grant.ice_transport_policy == "relay" && !home_only {
            RTCIceTransportPolicy::Relay
        } else {
            RTCIceTransportPolicy::All
        })
        .with_ice_servers(
            authorization
                .ice
                .lock()
                .map_err(|_| "ICE servers unavailable")?
                .clone()
                .into_iter()
                .filter(|_| !home_only)
                .map(|s| RTCIceServer {
                    urls: s.urls,
                    username: s.username.unwrap_or_default(),
                    credential: s.credential.unwrap_or_default(),
                })
                .collect(),
        )
        .build();
    let pc = PeerConnectionBuilder::new()
        .with_configuration(config)
        .with_media_engine(engine)
        .with_interceptor_registry(registry)
        .with_runtime(Arc::new(TokioRuntime))
        .with_handler(Arc::new(Handler {
            candidates: local_candidates,
            roads: roads.clone(),
            connected: connected.clone(),
            active: active.clone(),
            disconnected: disconnected.clone(),
            failed: failed.clone(),
            started: setup_started,
            generation,
        }))
        // Windows looks up a viewer's local name (local_name.rs); the stack's own listening port would raise the firewall question.
        .with_setting_engine(
            SettingEngineBuilder::new()
                .with_multicast_dns_mode(MulticastDnsMode::Disabled)
                .build(),
        )
        .with_udp_addrs(if home_only {
            home::sockets().ok_or("This computer is on no network of its own")?
        } else {
            vec!["0.0.0.0:0".to_owned()]
        })
        .build()
        .await?;
    let track = Arc::new(TrackLocalStaticSample::new(
        Instant::now(),
        MediaStreamTrack::new(
            "beacon-test-stream".into(),
            "beacon-test-video".into(),
            if desktop {
                "Desktop".into()
            } else {
                "Synthetic video — no desktop".into()
            },
            RtpCodecKind::Video,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(7_230_001),
                    ..Default::default()
                },
                codec: codec.rtp_codec,
                ..Default::default()
            }],
        ),
    )?);
    let sender = pc.add_track(track.clone() as Arc<dyn TrackLocal>).await?;
    let audio_track = if audio_allowed && desktop {
        let audio = Arc::new(TrackLocalStaticSample::new(
            Instant::now(),
            MediaStreamTrack::new(
                "beacon-test-stream".into(),
                "beacon-desktop-audio".into(),
                "Desktop sound".into(),
                RtpCodecKind::Audio,
                vec![RTCRtpEncodingParameters {
                    rtp_coding_parameters: RTCRtpCodingParameters {
                        ssrc: Some(7_230_002),
                        ..Default::default()
                    },
                    codec: audio_codec.rtp_codec.clone(),
                    ..Default::default()
                }],
            ),
        )?);
        let audio_sender = pc.add_track(audio.clone() as Arc<dyn TrackLocal>).await?;
        Some((audio, audio_sender))
    } else {
        None
    };
    let socket_generation = socket.viewer_generation.clone();
    let returns = socket.returns;
    let permission_version = socket.permission_requests.clone();
    // Control ended because the viewer's line was lost; its session waits for it.
    let viewer_lost = Arc::new(AtomicBool::new(false));
    let input_authority = |end_session_on_input_loss| crate::input_transport::Authority {
        last_activity: authorization.last_activity.clone(),
        session: grant.id.clone(),
        display_id: grant.display_id.clone(),
        deadline,
        epoch,
        lease: lease.clone(),
        session_active: session_active.clone(),
        peer_active: active.clone(),
        connected: connected.clone(),
        viewer_generation: socket_generation.clone(),
        generation,
        end_session_on_input_loss,
        viewer_lost: viewer_lost.clone(),
        returns,
        waits_for_unlock: false,
    };
    let mut input_worker = if grant.capability == "desktop:control" && control_allowed {
        let channel = pc
            .create_data_channel(
                "beacon-input-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::input_transport::start(
            crate::channel::rtc(channel),
            input_authority(true),
        ))
    } else {
        None
    };
    // The channel always serves the viewer. File and recording permissions are read from the shared
    // flags, so a later local approval takes effect without renegotiating the connection.
    let files_worker = if desktop && (tools.may("files") || tools.may("recording")) {
        let channel = pc
            .create_data_channel(
                "beacon-files-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::files_transport::start(
            crate::channel::rtc(channel),
            input_authority(false),
            extras.clone(),
            true,
            authorization.downloads.clone(),
        ))
    } else {
        None
    };
    // The shared folder: one set up in advance is used as is; otherwise the person picks it when they approve.
    let drive_slot: crate::drive_transport::GrantSlot = Arc::new(std::sync::Mutex::new(
        crate::drive_transport::configured_grant(Instant::now()),
    ));
    // Drive mapping (P1-4) gets its own channel, opened with the session and answered only while the drive
    // permission is granted for this connection.
    let drive_worker = if desktop && tools.may("drive") {
        let channel = pc
            .create_data_channel(
                "beacon-drive-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::drive_transport::start(
            crate::channel::rtc(channel),
            input_authority(false),
            extras.clone(),
            drive_slot.clone(),
            authorization.own,
        ))
    } else {
        None
    };
    // The printers this connection may use: ones chosen in advance, or the one the person picks when they approve.
    let print_slot: crate::print_transport::PrinterSlot = Arc::new(std::sync::Mutex::new(
        crate::print_transport::selected_printers(),
    ));
    if desktop && authorization.tools {
        preset_tools(&extras, &drive_slot, &print_slot);
    }
    // Printing (P2-1) gets its own channel, answered only while the print permission is granted.
    let print_worker = if desktop && tools.may("print") {
        let channel = pc
            .create_data_channel(
                "beacon-print-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::print_transport::start(
            crate::channel::rtc(channel),
            input_authority(false),
            extras.clone(),
            print_slot.clone(),
        ))
    } else {
        None
    };
    // Clipboard sharing (ADR 0060) gets its own channel, answered according to the mode the person here chose.
    let clipboard_worker = if desktop && tools.may("clipboard") {
        let channel = pc
            .create_data_channel(
                "beacon-clipboard-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::clipboard_transport::start(
            crate::channel::rtc(channel),
            input_authority(false),
            extras.clone(),
            indicator_control.clone(),
        ))
    } else {
        None
    };
    // Semantic targets (ADR 0064): a channel that answers only once the person here has approved reading the screen's structure.
    let ui_tree_worker = if desktop && tools.may("ui_tree") {
        let channel = pc
            .create_data_channel(
                "beacon-ui-tree-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        Some(crate::ui_tree_transport::start(
            crate::channel::rtc(channel),
            input_authority(false),
            extras.clone(),
        ))
    } else {
        None
    };
    // Pointing and drawing on the shared screen (ADR 0108). It ends with the connection.
    #[cfg(windows)]
    if desktop {
        let channel = pc
            .create_data_channel(
                "beacon-pointer-v1",
                Some(webrtc::data_channel::RTCDataChannelInit {
                    ordered: true,
                    ..Default::default()
                }),
            )
            .await?;
        crate::pointer::start(
            crate::channel::rtc(channel),
            input_authority(false),
            grant.display_id.clone(),
            &grant.controller,
        );
    }
    pc.set_local_description(pc.create_offer(None).await?)
        .await?;
    let description = pc
        .local_description()
        .await
        .ok_or("Missing local description")?;
    let mut offer_nonce = None;
    timeout(
        Duration::from_millis(500),
        socket.send(Message::Text(
            {
                let mut offer =
                    json!({"type":"offer","sdp":description.sdp,"generation":generation});
                // Beside the offer, a public proof of who made it (ADR 0061); the viewer checks it.
                if let Some(proof) = grant.peer_proof(generation, &description.sdp) {
                    offer_nonce = Some(proof.statement.nonce.clone());
                    offer["peer"] = serde_json::to_value(proof)?;
                }
                offer
            }
            .to_string()
            .into(),
        )),
    )
    .await??;
    println!(
        "Media offer ready: generation {generation}, setup {} ms.",
        setup_started.elapsed().as_millis()
    );
    let (packets, mut receiver) = mpsc::channel::<crate::encoder::EncodedFrame>(2);
    // The quality tier the signaling task chooses from receiver reports, and the encoder's measured
    // cost per frame (thousandths of a frame interval) that it reports back.
    let quality = Arc::new(std::sync::atomic::AtomicUsize::new(crate::adapt::START));
    let encode_cost = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let worker_quality = quality.clone();
    let worker_cost = encode_cost.clone();
    // What viewers of one shared picture tell each other (ADR 0116): whether this one takes another's, whether the last change
    // of quality was not about its own line, and whether its line is good enough to follow the other to a better one.
    let taking = Arc::new(AtomicBool::new(false));
    let for_all = Arc::new(AtomicBool::new(false));
    let line_clear = Arc::new(AtomicBool::new(false));
    let (worker_taking, worker_for_all, worker_line_clear) =
        (taking.clone(), for_all.clone(), line_clear.clone());
    let worker_active = active.clone();
    let worker_connected = connected.clone();
    let worker_lease = lease.clone();
    let worker_session_active = session_active.clone();
    let worker_display = grant.display_id.clone();
    let viewer_generation = socket.viewer_generation.clone();
    let worker_viewer_generation = viewer_generation.clone();
    // The frame rate being encoded now (see `adapt::encoded_fps`), for the samples' durations.
    let video_fps = Arc::new(std::sync::atomic::AtomicU32::new(
        crate::adapt::TIERS[crate::adapt::START].fps,
    ));
    let worker_fps = video_fps.clone();
    // A viewer that lost the picture asks for a whole one; without that none is sent but the first.
    let keyframe_wanted = Arc::new(AtomicBool::new(false));
    let worker_keyframe = keyframe_wanted.clone();
    let worker_path = path.clone();
    let requests = track.clone();
    // Ends with this connection.
    let mut keyframe_task = tokio::task::JoinSet::new();
    keyframe_task.spawn(async move {
        while let Some(event) = requests.poll().await {
            if let webrtc::media_stream::track_local::TrackLocalEvent::OnRtcpPacket(packets) = event
            {
                if packets
                    .iter()
                    .any(|packet| is_keyframe_request(packet.as_ref()))
                {
                    keyframe_wanted.store(true, Ordering::Release);
                }
            }
        }
    });
    let runtime = tokio::runtime::Handle::current();
    let worker = tokio::task::spawn_blocking(move || -> Result<(), Error> {
        // A graphics encoder at the doubled rate when the tier allows it, otherwise software at the tier's own rate.
        let open = |tier: crate::adapt::Tier| -> Result<(Encoder, u32), Error> {
            let fast = crate::adapt::encoded_fps(tier, true);
            let encoder = Encoder::on_request(tier.width, tier.height, fast, tier.bitrate)?;
            let fps = crate::adapt::encoded_fps(tier, encoder.is_hardware());
            if fps == fast {
                return Ok((encoder, fps));
            }
            drop(encoder);
            Ok((
                Encoder::software_on_request(tier.width, tier.height, fps, tier.bitrate)?,
                fps,
            ))
        };
        // All displays in one picture get a picture of their own shape. A changed layout ends the connection (below).
        let whole = if worker_display.as_deref() == Some(crate::capture::ALL_DISPLAYS) {
            let desktop = crate::capture::display(worker_display.as_deref())?;
            Some((desktop.width, desktop.height))
        } else {
            None
        };
        // What others must want to take the same picture. Unknown: not shared.
        let shared_display =
            crate::capture::display(worker_display.as_deref())
                .ok()
                .map(|display| match whole {
                    Some(_) => crate::capture::ALL_DISPLAYS.to_owned(),
                    None => display.id,
                });
        let wanted_tier = || {
            let tier = crate::adapt::TIERS[worker_quality.load(Ordering::Acquire)];
            whole.map_or(tier, |desktop| {
                crate::adapt::for_all_displays(tier, desktop)
            })
        };
        let mut tier = wanted_tier();
        let (mut encoder, mut fps) = open(tier)?;
        worker_fps.store(fps, Ordering::Release);
        println!(
            "Video encoder: {}, {}x{} at {fps} fps.",
            if encoder.is_hardware() {
                "graphics card"
            } else {
                "software"
            },
            tier.width,
            tier.height
        );
        let mut nv12 = vec![128; (tier.width * tier.height * 3 / 2) as usize];
        let mut index = 0;
        let mut busy = 0.0_f64;
        let mut capture = None::<crate::capture::Screens>;
        // Since when the network sender has had no room for another frame (None while it keeps up).
        let mut backed_up = None::<Instant>;
        // Where the host's share of the delay goes, summarised every 10 seconds (counts and milliseconds only).
        let mut timing = crate::adapt::FrameTiming::default();
        let mut rest = crate::adapt::Rest::new(Instant::now());
        let mut keyframe_sent = None::<Instant>;
        // Another viewer's process may encode this very picture already, or want ours (ADR 0116).
        let mut shared = Joined::Alone;
        let mut join_at = Instant::now() + FREE_LINE;
        let mut followed = false;
        let mut held_up = None::<Instant>;
        while worker_active.load(Ordering::Acquire)
            && worker_session_active.load(Ordering::Acquire)
            && deadline.is_none_or(|end| Instant::now() < end)
        {
            let last = worker_lease.load(Ordering::Acquire);
            let elapsed = epoch.elapsed().as_millis() as u64;
            if last != 0 && remaining(last, elapsed).is_none() {
                println!("Media stopped: authorization renewal expired.");
                break;
            }
            if !worker_connected.load(Ordering::Acquire)
                || last == 0
                || crate::pause::is_paused()
                || worker_viewer_generation.load(Ordering::Acquire) != generation
            {
                // Drop the capture source, including cached pixels, while the
                // viewer is absent. Its lifetime is independent of local Stop.
                capture.take();
                if matches!(shared, Joined::Taken(_)) {
                    encoder.force_keyframe();
                }
                shared = Joined::Alone;
                join_at = Instant::now() + FREE_LINE;
                held_up = None;
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let wanted = wanted_tier();
            let wanted_index = worker_quality.load(Ordering::Acquire);
            if wanted != tier {
                let with_others = followed || worker_for_all.load(Ordering::Acquire);
                followed = false;
                match std::mem::replace(&mut shared, Joined::Alone) {
                    Joined::Offered(offer) if with_others => {
                        offer.move_to(wanted_index);
                        join_at = Instant::now();
                    }
                    // Whoever followed joins at once already; whoever was alone still waits for its line.
                    _ if with_others => {}
                    _ => join_at = Instant::now() + ALONE,
                }
                // A new encoder starts with a keyframe, so the viewer recovers at once.
                tier = wanted;
                (encoder, fps) = open(tier)?;
                worker_fps.store(fps, Ordering::Release);
                nv12 = vec![128; (tier.width * tier.height * 3 / 2) as usize];
                index = 0;
                // What the other quality cost says nothing about this one.
                busy = 0.0;
                worker_cost.store(0, Ordering::Release);
            }
            let interval = Duration::from_micros(1_000_000 / u64::from(fps));
            // A line that is full must not hold the others up, nor fall behind them: that viewer goes alone for a while.
            if packets.capacity() == 0 || worker_path.is_behind(Instant::now()) {
                let since = *held_up.get_or_insert_with(Instant::now);
                let with_others = match &shared {
                    Joined::Taken(_) => true,
                    Joined::Offered(offer) => offer.is_taken(),
                    Joined::Alone => false,
                };
                if with_others && since.elapsed() >= SHARED_WAIT {
                    println!("Video: alone for a while, this line is full.");
                    if matches!(shared, Joined::Taken(_)) {
                        encoder.force_keyframe();
                        worker_fps.store(fps, Ordering::Release);
                    }
                    shared = Joined::Alone;
                    join_at = Instant::now() + ALONE;
                }
                join_at = join_at.max(Instant::now() + FREE_LINE);
            } else {
                held_up = None;
            }
            if desktop && matches!(shared, Joined::Alone) && Instant::now() >= join_at {
                shared = match &shared_display {
                    Some(id) => crate::share::join(&runtime, &crate::share::name(id, tier), fps),
                    None => Joined::Alone,
                };
                join_at = Instant::now() + ALONE;
                if let Joined::Taken(taken) = &shared {
                    println!("Video: the picture another viewer already gets.");
                    capture.take();
                    worker_fps.store(taken.fps, Ordering::Release);
                }
            }
            // The network sender still has the last frames queued: skip this one rather than encode a frame that
            // cannot be sent (dropping an encoded frame would break the picture until the next keyframe). A slow
            // moment lowers the frame rate instead of ending the session; only a sender stuck for seconds ends it.
            if packets.capacity() == 0 {
                let since = *backed_up.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_secs(5) {
                    worker_active.store(false, Ordering::Release);
                    return Err("Media consumer stalled".into());
                }
                std::thread::sleep(interval);
                continue;
            }
            backed_up = None;
            // The line is full: what is on its way arrives sooner if nothing more follows.
            if worker_path.is_behind(Instant::now()) {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            let takes = matches!(shared, Joined::Taken(_));
            if worker_taking.swap(takes, Ordering::AcqRel) && !takes {
                busy = 0.0;
                worker_cost.store(0, Ordering::Release);
            }
            if let Joined::Taken(taken) = &shared {
                if worker_keyframe.load(Ordering::Acquire)
                    && keyframe_sent.is_none_or(|at| at.elapsed() >= KEYFRAME_GAP)
                {
                    worker_keyframe.store(false, Ordering::Release);
                    if keyframe_sent.is_none_or(|at| worker_path.is_through(at, Instant::now())) {
                        keyframe_sent = Some(Instant::now());
                        taken.ask_for_whole();
                    }
                }
                let picture = taken.next(Duration::from_millis(20));
                // This process captures nothing now, so it asks itself what its own capture would have: is this still
                // the person's own desktop, and may this viewer still see it?
                if !crate::capture::desktop_receives_input() {
                    encoder.force_keyframe();
                    shared = Joined::Alone;
                    if crate::pause::settling() {
                        continue;
                    }
                    return Err("Desktop capture ended".into());
                }
                if crate::pause::is_paused()
                    || !worker_session_active.load(Ordering::Acquire)
                    || worker_viewer_generation.load(Ordering::Acquire) != generation
                {
                    continue;
                }
                match picture {
                    Ok(None) => {}
                    Ok(Some((frame, cost))) => {
                        worker_cost.store(cost, Ordering::Release);
                        // There was room above, and only this thread fills it.
                        if packets.try_send(frame).is_err() {
                            worker_active.store(false, Ordering::Release);
                            return Err("Media sender had already ended".into());
                        }
                    }
                    // The other viewer left, or changed its quality: at once with somebody else, or by itself.
                    Err(crate::share::Gone(moved)) => {
                        println!("Video: the shared picture ended.");
                        if let Some(next) = moved {
                            // Less because this computer cannot do more: all of them. More: who has the line for it.
                            if next > worker_quality.load(Ordering::Acquire)
                                || worker_line_clear.load(Ordering::Acquire)
                            {
                                worker_quality.store(next, Ordering::Release);
                                followed = next != wanted_index;
                            }
                        }
                        encoder.force_keyframe();
                        worker_fps.store(fps, Ordering::Release);
                        shared = Joined::Alone;
                        join_at = Instant::now();
                    }
                }
                continue;
            }
            let others_ask = matches!(&shared, Joined::Offered(offer) if offer.wants_whole());
            if let Some(screens) = &capture {
                let asked = others_ask || worker_keyframe.load(Ordering::Acquire);
                if !rest.send(screens.version(), asked, Instant::now()) {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
            }
            let started = Instant::now();
            if desktop {
                let drawn = match capture.as_mut() {
                    Some(screens) => screens.draw(&mut nv12, (tier.width, tier.height)),
                    None => crate::capture::Screens::start(
                        &worker_session_active,
                        worker_display.as_deref(),
                    )
                    .map(|screens| {
                        capture = Some(screens);
                        false
                    }),
                };
                match drawn {
                    Ok(true) => {}
                    Ok(false) => {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    // A prompt came up just now, or closed since this picture failed: start over, without ending.
                    Err(_) if crate::pause::settling() => {
                        capture.take();
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            } else {
                let row = tier.width as usize;
                for (offset, pixel) in nv12[..row * tier.height as usize].iter_mut().enumerate() {
                    *pixel = 16 + ((offset / row + index as usize * 4) % 220) as u8;
                }
            }
            if !worker_active.load(Ordering::Acquire)
                || !worker_session_active.load(Ordering::Acquire)
            {
                break;
            }
            if (others_ask || worker_keyframe.load(Ordering::Acquire))
                && keyframe_sent.is_none_or(|at| at.elapsed() >= KEYFRAME_GAP)
            {
                worker_keyframe.store(false, Ordering::Release);
                if let Joined::Offered(offer) = &shared {
                    offer.whole_given();
                }
                // Asked while the last one is still on its way: the viewer asks again if that does not help.
                if others_ask
                    || keyframe_sent.is_none_or(|at| worker_path.is_through(at, Instant::now()))
                {
                    keyframe_sent = Some(Instant::now());
                    encoder.force_keyframe();
                }
            }
            let encode_started = Instant::now();
            let encoded = match encoder.encode(&nv12, index) {
                Ok(frames) => frames,
                Err(error) if encoder.is_hardware() => {
                    // A graphics driver that misbehaves mid-session must not end the session.
                    println!("Hardware encoder failed ({error}); switching to software.");
                    fps = crate::adapt::encoded_fps(tier, false);
                    encoder =
                        Encoder::software_on_request(tier.width, tier.height, fps, tier.bitrate)?;
                    worker_fps.store(fps, Ordering::Release);
                    index = 0;
                    // Those who take it were told another rate.
                    shared = Joined::Alone;
                    join_at = Instant::now();
                    continue;
                }
                Err(error) => return Err(error),
            };
            let encode_time = encode_started.elapsed();
            if let Some(summary) = timing.record(
                encode_started.duration_since(started),
                encode_time,
                fps,
                Instant::now(),
            ) {
                println!("{summary}");
            }
            let mut dropped = false;
            for packet in encoded {
                if let Joined::Offered(offer) = &shared {
                    offer.give(&packet, worker_cost.load(Ordering::Acquire));
                }
                match packets.try_send(packet) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        // The sending task already ended; its own reason is the one that matters.
                        worker_active.store(false, Ordering::Release);
                        return Err("Media sender had already ended".into());
                    }
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        dropped = true;
                        break;
                    }
                }
            }
            if dropped {
                // Part of a frame could not be queued. A fresh encoder starts with a keyframe, so the picture
                // recovers on the next frame instead of staying broken.
                (encoder, fps) = open(tier)?;
                worker_fps.store(fps, Ordering::Release);
                index = 0;
                continue;
            }
            index += 1;
            // Waiting for a graphics encoder is not computer load; only converting and a software encode are.
            let load = if encoder.is_hardware() {
                started.elapsed().saturating_sub(encode_time)
            } else {
                started.elapsed()
            };
            busy = busy * 0.9 + (load.as_secs_f64() / interval.as_secs_f64()).min(2.0) * 0.1;
            worker_cost.store((busy * 1000.0) as u32, Ordering::Release);
            if let Some(delay) = interval.checked_sub(started.elapsed()) {
                std::thread::sleep(delay);
            }
        }
        worker_active.store(false, Ordering::Release);
        Ok(())
    });
    // Sound: captured and encoded only while the viewer is connected, the session is active and sharing is not
    // paused, and stopped the moment any of that stops. It shares the video's authority checks.
    let (audio_packets, mut audio_receiver) = mpsc::channel::<Vec<u8>>(8);
    let audio_worker = audio_track.is_some().then(|| {
        let (active, connected, session_active, lease) = (
            active.clone(),
            connected.clone(),
            session_active.clone(),
            lease.clone(),
        );
        let viewer_generation = viewer_generation.clone();
        tokio::task::spawn_blocking(move || {
            let live = || {
                active.load(Ordering::Acquire)
                    && session_active.load(Ordering::Acquire)
                    && deadline.is_none_or(|end| Instant::now() < end)
            };
            let flowing = || {
                let last = lease.load(Ordering::Acquire);
                crate::audio::may_send(
                    connected.load(Ordering::Acquire),
                    last != 0 && remaining(last, epoch.elapsed().as_millis() as u64).is_some(),
                    crate::pause::is_paused(),
                    crate::audio::muted(),
                    viewer_generation.load(Ordering::Acquire) == generation,
                )
            };
            // Rests while the viewer is away or sharing pauses; starts again when it returns.
            crate::audio::keep_running(live, flowing, &audio_packets);
        })
    });
    let mut audio_on = audio_track.is_some();
    let mut detached = false;
    let mut permission_prompt: Option<PermissionPrompt> = None;
    let live_state = |input_busy: bool,
                      files_channel: bool,
                      drive_channel: bool,
                      print_channel: bool| LiveState {
        tools,
        desktop,
        paused: crate::pause::is_paused(),
        live: permission_version.load(Ordering::Acquire) && input_authority(false).live(),
        input_busy,
        files_channel,
        drive_channel,
        print_channel,
        clipboard_channel: clipboard_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished()),
        clipboard_mode: crate::clipboard::mode(),
        ui_tree_channel: ui_tree_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished()),
        extras: extras.load(Ordering::Acquire),
    };
    // A monitor plugged in, moved or rescaled changes what the viewer sees. The check is every two seconds; a change
    // ends this connection so the viewer reconnects and receives the new layout, rather than mapping input wrongly.
    let layout_at_start = crate::capture::layout_snapshot();
    let mut layout_ticks: u32 = 0;
    let mut result:Result<(),Error> = async {
        let mut tick=tokio::time::interval(Duration::from_millis(100));
        let mut quality_tick=tokio::time::interval(Duration::from_millis(500));
        let mut quality_reports=0u32;
        let mut controller=crate::adapt::Controller::new(Instant::now());
        let mut answered=false;
        let mut reported_first_packet=false;
        let mut requested_retry=false;
        let mut remote_candidates=Vec::<RTCIceCandidateInit>::new();
        let (names,mut found_names)=mpsc::channel::<RTCIceCandidateInit>(MAX_LOOKUPS);
        let mut lookups=0;
        let mut control_advertised: Vec<&'static str> = Vec::new();
        let mut upgraded_control = false;

        let mut disconnected_at=None::<Instant>;
        let mut last_sample=None::<Instant>;
        loop {
            if grant.by_policy() &&
                epoch.elapsed().as_millis().saturating_sub(u128::from(authorization.last_activity.load(Ordering::Acquire))) >= 30*60*1000 {
                println!("Unattended session ended after 30 minutes without input or file activity.");
                break;
            }
            let last=lease.load(Ordering::Acquire);
            if last!=0 && remaining(last,epoch.elapsed().as_millis() as u64).is_none() {
                println!("Signaling stopped: authorization renewal expired.");
                break;
            }
            tokio::select! {
                candidate=candidate_receiver.recv()=>{
                    let Some(candidate)=candidate else {break;};
                    timeout(Duration::from_millis(500),socket.send(Message::Text(json!({"type":"candidate","candidate":candidate.candidate,"sdpMid":candidate.sdp_mid,"sdpMLineIndex":candidate.sdp_mline_index,"generation":generation}).to_string().into()))).await??;
                }
                _=quality_tick.tick()=>{
                    if !answered || !connected.load(Ordering::Acquire) {continue;}
                    let now=Instant::now();
                    let busy=f64::from(encode_cost.load(Ordering::Acquire))/1000.0;
                    let taken=taking.load(Ordering::Acquire);
                    let before=quality.load(Ordering::Acquire);
                    controller.follow(before,now);
                    line_clear.store(controller.is_clear(now),Ordering::Release);
                    let mut for_line=true;
                    let mut next=path.take_carried().and_then(|carried| controller.observe_full(carried,now));
                    // Who encodes the shared picture judges for all what this computer can do.
                    if next.is_none() && !taken {
                        next=controller.observe_cost(busy,now);
                        for_line=next.is_none();
                    }
                    quality_reports+=1;
                    // The library's own numbers change every few seconds only.
                    if next.is_none() && quality_reports.is_multiple_of(4) {
                        if let Ok(Ok(report))=timeout(Duration::from_millis(500),sender.get_stats(now)).await {
                            let reported=report.iter().find_map(|entry| match entry {
                                webrtc::peer_connection::RTCStatsReportEntry::RemoteInboundRtp(stats)=>Some(crate::adapt::Sample{loss:stats.fraction_lost,rtt:stats.round_trip_time}),
                                _=>None,
                            });
                            if let Some(sample)=reported {
                                let up=if taken {controller.may_leave_for_better(busy,now)} else {controller.may_upgrade_for_cost(busy)};
                                next=controller.observe(sample,now,up);
                            }
                        }
                    }
                    if let Some(tier)=next {
                        let index=crate::adapt::TIERS.iter().position(|candidate| *candidate==tier).unwrap_or(crate::adapt::START);
                        for_all.store(!for_line || index<before,Ordering::Release);
                        quality.store(index,Ordering::Release);
                        println!("Video quality: {}x{} at {} fps, {} kbit/s.",tier.width,tier.height,tier.fps,tier.bitrate/1000);
                    }
                }
                _=tick.tick()=>{
                    indicator_connected.store(connected.load(Ordering::Acquire), Ordering::Release);
                    if !active.load(Ordering::Acquire) || !session_active.load(Ordering::Acquire) || deadline.is_some_and(|end| Instant::now() >= end) {
                        println!("Signaling stopped: sharing is no longer active (local stop, desktop change or time limit).");
                        break;
                    }
                    layout_ticks = layout_ticks.wrapping_add(1);
                    if layout_ticks.is_multiple_of(20) {
                        if let (Some(before), Some(now)) = (&layout_at_start, crate::capture::layout_snapshot()) {
                            if !beacon_remote_session::display_layout::diff(before, &now).is_empty() {
                                println!("Display layout changed; ending this connection so the viewer reconnects with the new layout.");
                                viewer_lost.store(true, Ordering::Release);
                                break;
                            }
                        }
                    }
                    if upgraded_control && input_worker.as_ref().is_some_and(|worker| worker.is_finished()) {
                        input_worker = None;
                        upgraded_control = false;
                        indicator_control.store(false, Ordering::Release);
                    }
                    let files_channel = files_worker.as_ref().is_some_and(|worker| !worker.is_finished());
                    let drive_channel = drive_worker.as_ref().is_some_and(|worker| !worker.is_finished());
                    let print_channel = print_worker.as_ref().is_some_and(|worker| !worker.is_finished());
                    let state = live_state(input_worker.is_some(), files_channel, drive_channel, print_channel);
                    let offered: Vec<&'static str> = [LiveScope::Control, LiveScope::Files, LiveScope::Recording, LiveScope::Drive, LiveScope::Print, LiveScope::Clipboard, LiveScope::UiTree]
                        .into_iter()
                        .filter(|scope| state.allows(*scope))
                        .map(LiveScope::wire)
                        .collect();
                    if offered != control_advertised && permission_version.load(Ordering::Acquire) {
                        timeout(Duration::from_millis(500), socket.send(Message::Text(
                            json!({"type":"permission-options","generation":generation,"scopes":offered}).to_string().into(),
                        ))).await??;
                        control_advertised = offered;
                    }
                    if permission_prompt.as_ref().is_some_and(|prompt| !state.allows(prompt.scope) || Instant::now() >= prompt.deadline) {
                        if let Some(prompt) = permission_prompt.take() {
                            let id = prompt.id;
                            drop(prompt);
                            send_control_decision(socket, generation, id, false).await?;
                        }
                    }
                    if let Some(prompt) = permission_prompt.as_mut() {
                        if prompt.dialog.as_ref().is_some_and(|dialog| dialog.is_finished()) {
                            let approved = matches!(prompt.dialog.take().expect("completed prompt").await, Ok(Ok(true)))
                                && state.allows(prompt.scope) && Instant::now() < prompt.deadline;
                            prompt.locally_approved = approved;
                            send_control_decision(socket, generation, prompt.id, approved).await?;
                            if !approved { permission_prompt = None; }
                        }
                    }
                    if failed.load(Ordering::Acquire) && !requested_retry {
                        timeout(Duration::from_millis(500),socket.send(Message::Text(json!({"type":"retry","generation":generation}).to_string().into()))).await??;
                        requested_retry=true;
                    }
                    if disconnected.load(Ordering::Acquire) {
                        let lost = disconnected_at.get_or_insert_with(Instant::now);
                        if lost.elapsed() >= Duration::from_secs(3) {
                            viewer_lost.store(true, Ordering::Release);
                            break;
                        }
                    } else {
                        disconnected_at = None;
                    }

                }
                packet=audio_receiver.recv(), if audio_on =>{
                    let Some(packet)=packet else {audio_on=false; continue;};
                    if !active.load(Ordering::Acquire) || !session_active.load(Ordering::Acquire) || deadline.is_some_and(|end| Instant::now() >= end) {break;}
                    if !connected.load(Ordering::Acquire) || viewer_generation.load(Ordering::Acquire) != generation || !answered || crate::pause::is_paused() {continue;}
                    let Some(lease_remaining)=remaining(lease.load(Ordering::Acquire),epoch.elapsed().as_millis() as u64) else {break;};
                    if let Some((audio,audio_sender))=&audio_track {
                        let parameters=timeout(Duration::from_millis(500),audio_sender.get_parameters()).await??;
                        let payload=parameters.rtp_parameters.codecs.first().ok_or("No negotiated audio codec")?.payload_type;
                        timeout(lease_remaining.min(Duration::from_millis(500)),audio.sample_writer(7_230_002,payload).write_sample(&Sample{data:bytes::Bytes::from(packet),duration:Duration::from_millis(20),..Sample::new(Instant::now())})).await??;
                    }
                }
                packet=receiver.recv()=>{
                    let Some(packet)=packet else {break;};
                    if !active.load(Ordering::Acquire) || !session_active.load(Ordering::Acquire) || deadline.is_some_and(|end| Instant::now() >= end) {break;}
                    if !connected.load(Ordering::Acquire) || viewer_generation.load(Ordering::Acquire) != generation {continue;}
                    if !answered {return Err("Media arrived before answer".into());}
                    let parameters=timeout(Duration::from_millis(500),sender.get_parameters()).await??;
                    let payload=parameters.rtp_parameters.codecs.first().ok_or("No negotiated codec")?.payload_type;
                    // Queued packets must not outlive renewal or the absolute grant deadline.
                    let Some(lease_remaining)=remaining(lease.load(Ordering::Acquire),epoch.elapsed().as_millis() as u64) else {break;};
                    if !active.load(Ordering::Acquire) || !session_active.load(Ordering::Acquire) {break;}
                    if !connected.load(Ordering::Acquire) || viewer_generation.load(Ordering::Acquire) != generation {continue;}
                    let budget=lease_remaining.min(deadline.map_or(lease_remaining, |end| end.saturating_duration_since(Instant::now()))).min(Duration::from_millis(500));
                    if budget.is_zero() {break;}
                    // The real time since the last one, so the picture's clock keeps up with a screen that rests.
                    let now=Instant::now();
                    let duration=last_sample.replace(now).map_or_else(||Duration::from_micros(1_000_000/u64::from(video_fps.load(Ordering::Acquire).max(1))),|last|now.duration_since(last)).min(Duration::from_secs(1));
                    timeout(budget,track.sample_writer(7_230_001,payload).write_sample(&Sample{data:bytes::Bytes::from(packet.bytes),duration,..Sample::new(Instant::now())})).await??;
                    if !reported_first_packet {println!("First video packet sent: generation {generation}, {} ms.",setup_started.elapsed().as_millis()); reported_first_packet=true;}
                }
                Some(candidate)=found_names.recv()=>{
                    if home_only && !home::allows(&candidate.candidate) {continue;}
                    if answered {timeout(Duration::from_millis(500),pc.add_ice_candidate(by_road(&roads,candidate))).await??;}
                    else if remote_candidates.len()<road::MAX_WAITING {remote_candidates.push(candidate);}
                }
                message=socket.next()=>{
                    let text=match message {Some(Ok(Message::Text(text)))=>text,Some(Ok(Message::Ping(_) | Message::Pong(_)))=>continue,other=>{println!("Signaling stopped: the server closed the connection ({}).",match other {None=>"stream ended".to_owned(),Some(Ok(message))=>format!("{message:?}").chars().take(60).collect(),Some(Err(error))=>error.to_string()});break}};
                    if text.len()>65536 {return Err("Oversized signaling".into());}
                    let body:Value=serde_json::from_str(&text)?;
                    match body["type"].as_str() {
                        Some("answer")=>{
                            if body["generation"].as_u64().unwrap_or(0) != generation {continue;}
                            if answered{return Err("Repeated answer".into());}
                            let sdp=body["sdp"].as_str().filter(|s|s.len()<=32768).ok_or("Invalid answer")?;
                            let proven=grant.viewer_proven(generation,offer_nonce.as_deref(),sdp,&body["peer"]);
                            if grant.by_policy() && !proven {return Err("The browser did not prove that it is one allowed on this computer".into());}
                            if proven && grant.local_remember && !grant.by_policy() {crate::ui_bridge::report_known(control_allowed);}
                            let sdp=if home_only {home::answer(sdp)} else {sdp.into()};
                            timeout(Duration::from_secs(2),pc.set_remote_description(RTCSessionDescription::answer(sdp)?)).await??;
                            answered=true;
                            for candidate in remote_candidates.drain(..) {timeout(Duration::from_millis(500),pc.add_ice_candidate(by_road(&roads,candidate))).await??;}
                        }
                        Some("candidate")=>{
                            if body["generation"].as_u64().unwrap_or(0) != generation {continue;}
                            let candidate=body["candidate"].as_str().filter(|s|s.len()<=2048).ok_or("Invalid candidate")?;
                            if !candidate.is_empty(){
                                let candidate=RTCIceCandidateInit{candidate:candidate.into(),sdp_mid:body["sdpMid"].as_str().map(String::from),sdp_mline_index:body["sdpMLineIndex"].as_u64().map(|v|v as u16),..Default::default()};
                                let hidden=hidden_name(&candidate.candidate).is_some();
                                if hidden || (roads.waits(&candidate.candidate) && lookups<MAX_LOOKUPS) {
                                    if lookups<MAX_LOOKUPS {
                                        lookups+=1;
                                        let (names,roads)=(names.clone(),roads.clone());
                                        tokio::spawn(async move {
                                            let found=if hidden {look_up(&candidate.candidate).await} else {Some(candidate.candidate.clone())};
                                            if let Some(found)=found {
                                                if roads.waits(&found) {roads.turn().await;}
                                                let _=names.send(RTCIceCandidateInit{candidate:found,..candidate}).await;
                                            }
                                        });
                                    }
                                }
                                else if home_only && !home::allows(&candidate.candidate) {}
                                else if answered {timeout(Duration::from_millis(500),pc.add_ice_candidate(by_road(&roads,candidate))).await??;}
                                else {if remote_candidates.len()>=road::MAX_WAITING {return Err("Too many early candidates".into());} remote_candidates.push(candidate);}
                            }
                        }
                        Some("permission-prompt" | "permission-commit" | "permission-dismiss") => {
                            if !permission_version.load(Ordering::Acquire) || body["generation"].as_u64() != Some(generation) {continue;}
                            let Some(id) = body["id"].as_str().and_then(|id| uuid::Uuid::parse_str(id).ok()) else {continue;};
                            match body["type"].as_str() {
                                Some("permission-prompt") => {
                                    let Some(scope) = LiveScope::parse(&body["scope"]) else {continue;};
                                    let Some(timeout_ms) = body["timeoutMs"].as_u64().filter(|ms| (1..=60_000).contains(ms)) else {continue;};
                                    let now_state = live_state(input_worker.is_some(), files_worker.as_ref().is_some_and(|worker| !worker.is_finished()), drive_worker.as_ref().is_some_and(|worker| !worker.is_finished()), print_worker.as_ref().is_some_and(|worker| !worker.is_finished()));
                                    if permission_prompt.is_some() || !now_state.allows(scope) {
                                        send_control_decision(socket, generation, id, false).await?;
                                        continue;
                                    }
                                    let expires = Instant::now() + Duration::from_millis(timeout_ms);
                                    let open = Arc::new(AtomicBool::new(true));
                                    let dialog_open = open.clone();
                                    let controller = grant.controller.clone();
                                    let display = crate::capture::display_label(grant.display_id.as_deref());
                                    let session = format!("S-{}", grant.id.chars().take(4).collect::<String>().to_uppercase());
                                    let dialog = tokio::task::spawn_blocking(move ||
                                        crate::ui_bridge::request_live_permission(&controller, dialog_open, expires, &display, &session, scope.consent())
                                    );
                                    permission_prompt = Some(PermissionPrompt { id, scope, deadline: expires, open, dialog: Some(dialog), locally_approved: false });
                                }
                                Some("permission-dismiss") if permission_prompt.as_ref().is_some_and(|prompt| prompt.id == id) => {
                                    permission_prompt = None;
                                }
                                Some("permission-commit") if permission_prompt.as_ref().is_some_and(|prompt|
                                    prompt.accepts_commit(id, Instant::now())
                                    && live_state(input_worker.is_some(), files_worker.as_ref().is_some_and(|worker| !worker.is_finished()), drive_worker.as_ref().is_some_and(|worker| !worker.is_finished()), print_worker.as_ref().is_some_and(|worker| !worker.is_finished())).allows(prompt.scope)
                                ) => {
                                    let Some(prompt) = permission_prompt.take() else {continue;};
                                    let expires = prompt.deadline;
                                    let scope = prompt.scope;
                                    drop(prompt);
                                    match scope {
                                        LiveScope::Control => {
                                            let label = format!("beacon-approved-input-v1:{id}");
                                            let created = timeout(Duration::from_millis(500), pc.create_data_channel(&label, Some(webrtc::data_channel::RTCDataChannelInit {
                                                ordered: true, ..Default::default()
                                            }))).await;
                                            let Ok(Ok(channel)) = created else {continue;};
                                            let still_allowed = live_state(input_worker.is_some(), files_worker.as_ref().is_some_and(|worker| !worker.is_finished()), drive_worker.as_ref().is_some_and(|worker| !worker.is_finished()), print_worker.as_ref().is_some_and(|worker| !worker.is_finished())).allows(LiveScope::Control);
                                            if Instant::now() >= expires || !still_allowed {
                                                let _ = timeout(Duration::from_millis(500), channel.close()).await;
                                                continue;
                                            }
                                            indicator_control.store(true, Ordering::Release);
                                            input_worker = Some(crate::input_transport::start(crate::channel::rtc(channel), input_authority(false)));
                                            upgraded_control = true;
                                        }
                                        other => {
                                            if Instant::now() < expires {
                                                apply_approved(other, &extras, &drive_slot, &print_slot);
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        Some("ended")=>break,
                        Some("viewer-detached")=>{ println!("Signaling stopped: the viewer left."); detached = true; break; },
                        Some("joined")=>{},
                        _=>return Err("Unexpected signaling".into())
                    }
                }
            }
        } Ok(())
    }.await;
    // Whichever part noticed first, a connection that ended only for want of its viewer leaves the session waiting.
    // So does one that ended because this computer lost its own line, whatever failed first for want of a network.
    let word = lease.load(Ordering::Acquire);
    let line_lost = socket.returns
        && (socket.viewer_generation.load(Ordering::Acquire) == u64::MAX
            || (word != 0 && remaining(word, epoch.elapsed().as_millis() as u64).is_none()));
    if !detached
        && session_active.load(Ordering::Acquire)
        && (line_lost || (result.is_ok() && viewer_lost.load(Ordering::Acquire)))
    {
        lose_viewer(socket, generation).await?;
        detached = true;
    }
    if detached && line_lost {
        result = Ok(());
    }
    drop(permission_prompt);
    indicator_control.store(false, Ordering::Release);
    active.store(false, Ordering::Release);
    if let Some(input_worker) = input_worker {
        let _ = timeout(Duration::from_secs(1), input_worker).await;
    }
    if let Some(files_worker) = files_worker {
        let _ = timeout(Duration::from_secs(1), files_worker).await;
    }
    // The session itself is over (not just this viewer's connection): nothing kept for resuming outlives it.
    if !session_active.load(Ordering::Acquire) {
        crate::files::discard_parked();
    }
    // Sound capture ends with the session; wait for the speakers' capture to be released.
    if let Some(audio_worker) = audio_worker {
        let _ = timeout(Duration::from_secs(2), audio_worker).await;
    }
    indicator_connected.store(false, Ordering::Release);
    let cleanup_started = Instant::now();
    let (_, worker) = tokio::join!(
        timeout(Duration::from_secs(2), pc.close()),
        timeout(Duration::from_secs(3), worker)
    );
    worker???;
    println!(
        "Media cleanup: generation {generation}, {} ms, viewer detached {detached}.",
        cleanup_started.elapsed().as_millis()
    );
    println!(
        "{}",
        if desktop {
            "Desktop sharing stopped. Nothing recorded."
        } else {
            "Synthetic video stopped. Nothing recorded or captured."
        }
    );
    result?;
    Ok(detached
        && session_active.load(Ordering::Acquire)
        && deadline.is_none_or(|end| Instant::now() < end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant_with(peer: serde_json::Value) -> Grant {
        let mut value = serde_json::json!({
            "id": "0f8fad5b-d9cb-469f-a165-70867728950e",
            "token": "t",
            "server": "http://127.0.0.1:3010",
            "source": "desktop",
            "controller": "someone@example.test",
            "expiresAtMillis": 0,
            "iceServers": [],
            "iceTransportPolicy": "all"
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(peer.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn only_the_browser_named_for_the_session_can_answer_without_a_prompt() {
        use beacon_remote_core::peer_identity as peer;
        let sdp = |byte: &str| {
            format!(
                "v=0\r\na=fingerprint:sha-256 {}\r\n",
                vec![byte; 32].join(":")
            )
        };
        let browser = ed25519_dalek::SigningKey::from_bytes(&[3u8; 32]);
        let other = ed25519_dalek::SigningKey::from_bytes(&[4u8; 32]);
        let grant = grant_with(serde_json::json!({
            "approval": "policy", "localTrusted": true, "viewerKey": peer::public_key_text(&browser)
        }));
        assert!(grant.by_policy());
        let nonce = "AAAAAAAAAAAAAAAAAAAAAA";
        let end = now_millis().unwrap() + 30_000;
        let answer = |key: &ed25519_dalek::SigningKey, named: &ed25519_dalek::SigningKey| {
            let signature = peer::sign(
                key,
                &peer::Statement {
                    session_id: grant.id.clone(),
                    generation: 2,
                    role: peer::Role::Viewer,
                    fingerprint: peer::sdp_fingerprint(&sdp("AB")).unwrap(),
                    nonce: nonce.into(),
                    expires_at_ms: end,
                },
            )
            .unwrap();
            serde_json::json!({"key": peer::public_key_text(named), "expiresAtMs": end, "signature": signature})
        };
        let good = answer(&browser, &browser);
        assert!(grant.viewer_proven(2, Some(nonce), &sdp("AB"), &good));
        // Someone else's answer in its place, another offer, another round, no proof at all.
        assert!(!grant.viewer_proven(2, Some(nonce), &sdp("CD"), &good));
        assert!(!grant.viewer_proven(2, Some("BBBBBBBBBBBBBBBBBBBBBB"), &sdp("AB"), &good));
        assert!(!grant.viewer_proven(2, None, &sdp("AB"), &good));
        assert!(!grant.viewer_proven(3, Some(nonce), &sdp("AB"), &good));
        assert!(!grant.viewer_proven(2, Some(nonce), &sdp("AB"), &Value::Null));
        // A browser this session was not given to, honest about itself or not.
        assert!(!grant.viewer_proven(2, Some(nonce), &sdp("AB"), &answer(&other, &other)));
        assert!(!grant.viewer_proven(2, Some(nonce), &sdp("AB"), &answer(&other, &browser)));
        assert!(!grant_with(serde_json::json!({})).viewer_proven(
            2,
            Some(nonce),
            &sdp("AB"),
            &good
        ));
    }

    #[test]
    fn an_offer_is_signed_when_the_agent_gave_a_session_key_and_not_otherwise() {
        use beacon_remote_core::peer_identity as peer;
        let sdp = format!(
            "v=0
a=fingerprint:sha-256 {}
",
            vec!["AB"; 32].join(":")
        );
        // An older agent sends no key: the offer goes out unsigned, as before.
        assert!(grant_with(serde_json::json!({}))
            .peer_proof(1, &sdp)
            .is_none());
        let machine = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let session = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let end = now_millis().unwrap() + 3_600_000;
        let (_, signature) = peer::delegate(&machine, &session, id, end).unwrap();
        let grant = grant_with(serde_json::json!({
            "peerSessionKey": peer::secret_text(&session),
            "peerDelegationSignature": signature,
            "peerDelegationExpiresAtMillis": end
        }));
        let proof = grant.peer_proof(1, &sdp).unwrap();
        let now = now_millis().unwrap();
        let delegation = peer::Delegation {
            session_id: id.into(),
            session_key: proof.delegation.session_key.clone(),
            expires_at_ms: proof.delegation.expires_at_ms,
        };
        assert_eq!(
            peer::verify_delegation(
                &machine.verifying_key().to_bytes(),
                &delegation,
                &proof.delegation.signature,
                now
            ),
            Ok(())
        );
        let statement = peer::Statement {
            session_id: id.into(),
            generation: 1,
            role: peer::Role::Host,
            fingerprint: peer::sdp_fingerprint(&sdp).unwrap(),
            nonce: proof.statement.nonce.clone(),
            expires_at_ms: proof.statement.expires_at_ms,
        };
        assert_eq!(
            peer::verify(
                &session.verifying_key().to_bytes(),
                &statement,
                &proof.statement.signature,
                now
            ),
            Ok(())
        );
        // An SDP with no fingerprint cannot be vouched for, and a damaged key gives no proof rather than a bad one.
        assert!(grant
            .peer_proof(
                1, "v=0
"
            )
            .is_none());
        let bad = grant_with(serde_json::json!({
            "peerSessionKey": "short",
            "peerDelegationSignature": "x",
            "peerDelegationExpiresAtMillis": end
        }));
        assert!(bad.peer_proof(1, &sdp).is_none());
    }

    #[test]
    fn what_the_owner_withholds_from_a_person_cannot_be_asked_for_or_allowed() {
        let everything = [
            LiveScope::Files,
            LiveScope::Recording,
            LiveScope::Drive,
            LiveScope::Print,
            LiveScope::Clipboard,
            LiveScope::UiTree,
        ];
        // No limit in the grant: whatever the person at the computer allows, as before.
        let none = grant_with(json!({})).tools();
        for name in everything.iter().map(|scope| scope.wire()).chain(["audio"]) {
            // On Linux only what is built there, whoever asks.
            let there = cfg!(windows) || ["files", "recording", "drive"].contains(&name);
            assert_eq!(none.may(name), there, "{name}");
        }
        // A limit keeps what it names. A name this version does not know allows nothing.
        let some = grant_with(json!({"tools": ["print", "something-new"]})).tools();
        for scope in everything {
            assert_eq!(
                some.may(scope.wire()),
                cfg!(windows) && scope == LiveScope::Print
            );
        }
        assert!(!some.may("audio") && !some.may("something-new"));
        // Screen only: nothing at all, and control stays with the role.
        let screen = grant_with(json!({"tools": []})).tools();
        let state = LiveState {
            tools: screen,
            desktop: true,
            paused: false,
            live: true,
            input_busy: false,
            files_channel: true,
            drive_channel: true,
            print_channel: true,
            clipboard_channel: true,
            clipboard_mode: crate::clipboard::Mode::Button,
            ui_tree_channel: true,
            extras: 0,
        };
        assert!(everything.iter().all(|scope| !state.allows(*scope)));
        assert!(state.allows(LiveScope::Control));
    }

    #[test]
    fn live_scopes_are_granted_independently_and_never_while_paused_or_detached() {
        use crate::files_transport::{FILES_BIT, RECORDING_BIT};
        let open = LiveState {
            tools: Tools::ALL,
            desktop: true,
            paused: false,
            live: true,
            input_busy: false,
            files_channel: true,
            drive_channel: true,
            print_channel: true,
            clipboard_channel: true,
            clipboard_mode: crate::clipboard::Mode::Button,
            ui_tree_channel: true,
            extras: 0,
        };
        assert!(open.allows(LiveScope::Control));
        assert!(open.allows(LiveScope::Files));
        assert!(open.allows(LiveScope::Recording));
        assert!(open.allows(LiveScope::Drive));
        // A drive grant is its own bit: file and recording permissions do not grant it.
        let files_only = LiveState {
            extras: FILES_BIT | RECORDING_BIT,
            ..open
        };
        assert!(files_only.allows(LiveScope::Drive));
        let drive_granted = LiveState {
            extras: crate::files_transport::DRIVE_BIT,
            ..open
        };
        assert!(!drive_granted.allows(LiveScope::Drive));
        assert!(drive_granted.allows(LiveScope::Files));
        let no_print = LiveState {
            print_channel: false,
            ..open
        };
        assert!(!no_print.allows(LiveScope::Print));
        let no_drive = LiveState {
            drive_channel: false,
            ..open
        };
        assert!(!no_drive.allows(LiveScope::Drive));

        // Clipboard writing (ADR 0060) is asked for only in Button mode, once, with its channel open and control
        // already in use: it is for a controller.
        let controlled = LiveState {
            input_busy: true,
            ..open
        };
        assert!(controlled.allows(LiveScope::Clipboard));
        let view_only = LiveState {
            input_busy: false,
            ..controlled
        };
        assert!(!view_only.allows(LiveScope::Clipboard));
        let granted = LiveState {
            extras: crate::files_transport::CLIPBOARD_BIT,
            ..controlled
        };
        assert!(!granted.allows(LiveScope::Clipboard));
        assert!(granted.allows(LiveScope::Files));
        for mode in [crate::clipboard::Mode::Off, crate::clipboard::Mode::Auto] {
            let other = LiveState {
                clipboard_mode: mode,
                ..controlled
            };
            assert!(!other.allows(LiveScope::Clipboard), "{mode:?}");
        }
        let no_clipboard = LiveState {
            clipboard_channel: false,
            ..controlled
        };
        assert!(!no_clipboard.allows(LiveScope::Clipboard));
        // Reading the screen's structure (ADR 0064) is its own approval: it needs its channel, is asked for once, never
        // while paused or detached, and no other approval stands in for it.
        assert!(open.allows(LiveScope::UiTree));
        assert!(!LiveState {
            ui_tree_channel: false,
            ..open
        }
        .allows(LiveScope::UiTree));
        assert!(!LiveState {
            extras: crate::files_transport::UI_TREE_BIT,
            ..open
        }
        .allows(LiveScope::UiTree));
        assert!(LiveState {
            extras: !crate::files_transport::UI_TREE_BIT,
            ..open
        }
        .allows(LiveScope::UiTree));
        assert!(!LiveState {
            paused: true,
            ..open
        }
        .allows(LiveScope::UiTree));
        assert!(!LiveState {
            live: false,
            ..open
        }
        .allows(LiveScope::UiTree));
        assert_eq!(
            LiveScope::parse(&serde_json::json!("ui_tree")),
            Some(LiveScope::UiTree)
        );
        assert_eq!(LiveScope::UiTree.wire(), "ui_tree");
        assert_eq!(
            LiveScope::parse(&serde_json::json!("clipboard")),
            Some(LiveScope::Clipboard)
        );
        assert_eq!(LiveScope::Clipboard.wire(), "clipboard");

        // Control already in use does not block files, and a granted file permission does not add recording.
        let busy = LiveState {
            input_busy: true,
            extras: FILES_BIT,
            ..open
        };
        assert!(!busy.allows(LiveScope::Control));
        assert!(!busy.allows(LiveScope::Files));
        assert!(busy.allows(LiveScope::Recording));

        let recording_only = LiveState {
            extras: RECORDING_BIT,
            ..open
        };
        assert!(recording_only.allows(LiveScope::Files));
        assert!(!recording_only.allows(LiveScope::Recording));

        // No file channel means nothing that depends on it can be offered.
        let no_channel = LiveState {
            files_channel: false,
            ..open
        };
        assert!(!no_channel.allows(LiveScope::Files));
        assert!(!no_channel.allows(LiveScope::Recording));
        assert!(no_channel.allows(LiveScope::Control));

        for blocked in [
            LiveState {
                paused: true,
                ..open
            },
            LiveState {
                live: false,
                ..open
            },
            LiveState {
                desktop: false,
                ..open
            },
        ] {
            for scope in [
                LiveScope::Control,
                LiveScope::Files,
                LiveScope::Recording,
                LiveScope::Drive,
            ] {
                assert!(!blocked.allows(scope), "{scope:?} must wait");
            }
        }
    }

    #[test]
    fn live_scope_names_match_the_wire_protocol() {
        assert_eq!(
            LiveScope::parse(&json!("control")),
            Some(LiveScope::Control)
        );
        assert_eq!(LiveScope::parse(&json!("files")), Some(LiveScope::Files));
        assert_eq!(LiveScope::parse(&json!("drive")), Some(LiveScope::Drive));
        assert_eq!(
            LiveScope::parse(&json!("recording")),
            Some(LiveScope::Recording)
        );
        // Audio is never requested live; it is only granted in the initial consent.
        assert_eq!(LiveScope::parse(&json!("audio")), None);
        assert_eq!(LiveScope::parse(&json!(null)), None);
    }

    #[test]
    fn control_commit_requires_matching_live_local_approval_and_drop_cancels_the_prompt() {
        let id = uuid::Uuid::new_v4();
        let open = Arc::new(AtomicBool::new(true));
        let now = Instant::now();
        let deadline = now + Duration::from_secs(30);
        let mut prompt = PermissionPrompt {
            id,
            scope: LiveScope::Control,
            deadline,
            open: open.clone(),
            dialog: None,
            locally_approved: false,
        };
        assert!(!prompt.accepts_commit(id, now));
        prompt.locally_approved = true;
        assert!(!prompt.accepts_commit(uuid::Uuid::new_v4(), now));
        assert!(prompt.accepts_commit(id, now));
        assert!(!prompt.accepts_commit(id, deadline));
        drop(prompt);
        assert!(!open.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn renewal_continues_while_media_consumer_is_busy_then_stop_closes_signaling() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (connection, _) = listener.accept().await.unwrap();
            let mut peer = tokio_tungstenite::accept_async(connection).await.unwrap();
            let mut challenges = 0;
            while let Some(Ok(Message::Text(text))) = peer.next().await {
                let body: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(body["type"], "renew");
                challenges += 1;
                peer.send(Message::Text(json!({"type":"lease","nonce":body["nonce"],"maxAgeMs":MAX_AGE_MS,"expiresAtMillis":120999}).to_string().into())).await.unwrap();
            }
            challenges
        });
        let (raw, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
            .await
            .unwrap();
        let active = Arc::new(AtomicBool::new(true));
        let lease = Arc::new(AtomicU64::new(0));
        let epoch = Instant::now();
        let (_socket, pump) = SignalSocket::start(
            raw,
            120999,
            Some(Instant::now() + Duration::from_secs(20)),
            active.clone(),
            (epoch, lease.clone()),
            (
                grant().id,
                grant().ice_transport_policy,
                Arc::new(std::sync::Mutex::new(grant().ice_servers)),
            ),
            None,
        );
        // Reproduce a rebuild/cleanup that lasts longer than one lease. No
        // media consumer reads signaling, and no desktop or consent is opened.
        tokio::time::sleep(Duration::from_millis(MAX_AGE_MS + 300)).await;
        assert!(active.load(Ordering::Acquire));
        assert!(lease.load(Ordering::Acquire) > 2000);
        assert!(remaining(
            lease.load(Ordering::Acquire),
            epoch.elapsed().as_millis() as u64
        )
        .is_some());
        active.store(false, Ordering::Release);
        timeout(Duration::from_secs(1), pump)
            .await
            .unwrap()
            .unwrap();
        assert!(
            timeout(Duration::from_secs(1), server)
                .await
                .unwrap()
                .unwrap()
                >= 3
        );
    }

    /// One line of a stand-in server: answers renewals, sends `first`, and hands back what else the computer said.
    async fn serve(
        listener: &tokio::net::TcpListener,
        first: Vec<Value>,
        hang_up_after: Option<u32>,
    ) -> Vec<String> {
        let (connection, _) = listener.accept().await.unwrap();
        let mut peer = tokio_tungstenite::accept_async(connection).await.unwrap();
        for body in first {
            peer.send(Message::Text(body.to_string().into()))
                .await
                .unwrap();
        }
        let (mut said, mut renewed) = (Vec::new(), 0);
        while let Some(Ok(message)) = peer.next().await {
            let Message::Text(text) = message else { break };
            let body: Value = serde_json::from_str(&text).unwrap();
            if body["type"] != "renew" {
                said.push(body["type"].as_str().unwrap().to_owned());
                continue;
            }
            peer.send(Message::Text(json!({"type":"lease","nonce":body["nonce"],"maxAgeMs":MAX_AGE_MS,"expiresAtMillis":120999}).to_string().into())).await.unwrap();
            renewed += 1;
            if hang_up_after == Some(renewed) {
                break;
            }
        }
        said
    }
    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..400 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{what} did not happen within 8 seconds");
    }

    #[tokio::test]
    async fn a_computer_that_lost_its_line_returns_to_the_same_session() {
        // Real signaling sockets only: no consent dialog, capture or media.
        for mode in ["returns", "refused", "stopped-while-away", "dropped"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let release = Arc::new(tokio::sync::Notify::new());
            let released = release.clone();
            let server = tokio::spawn(async move {
                assert!(serve(&listener, vec![], Some(1)).await.is_empty());
                if mode == "refused" {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let (mut connection, _) = listener.accept().await.unwrap();
                    let _ = connection.read(&mut [0; 4096]).await;
                    let _ = connection
                        .write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n")
                        .await;
                    let _ = connection.shutdown().await;
                    return vec![];
                }
                released.notified().await;
                if mode == "dropped" {
                    // Takes the line and hangs up, again and again.
                    let mut taken = Vec::new();
                    while let Ok(Ok((connection, _))) =
                        timeout(Duration::from_secs(6), listener.accept()).await
                    {
                        drop(tokio_tungstenite::accept_async(connection).await);
                        taken.push("taken".to_owned());
                    }
                    return taken;
                }
                serve(
                    &listener,
                    vec![
                        json!({"type":"viewer-detached"}),
                        json!({"type":"joined","role":"machine","generation":1}),
                        json!({"type":"viewer-resumed","generation":2}),
                    ],
                    None,
                )
                .await
            });
            let dial = Dial {
                url: format!("ws://{address}"),
                token: "a".repeat(43),
                window: Duration::from_secs(if mode == "dropped" { 5 } else { 10 }),
            };
            let raw = dial.open().await.unwrap();
            let active = Arc::new(AtomicBool::new(true));
            let mut authorization = MediaAuthorization {
                downloads: Arc::default(),
                last_activity: Arc::new(AtomicU64::new(0)),
                control_allowed: false,
                indicator_control: Arc::new(AtomicBool::new(false)),
                files_allowed: false,
                recording_allowed: false,
                audio_allowed: false,
                extras: Arc::default(),
                tools: false,
                own: false,
                epoch: Instant::now(),
                lease: Arc::new(AtomicU64::new(0)),
                ice: Arc::new(std::sync::Mutex::new(grant().ice_servers)),
            };
            let (mut socket, pump) = SignalSocket::start(
                raw,
                grant().expires_at_millis,
                None,
                active.clone(),
                (authorization.epoch, authorization.lease.clone()),
                (
                    grant().id,
                    grant().ice_transport_policy,
                    authorization.ice.clone(),
                ),
                Some(dial),
            );
            let away = socket.away.clone();
            until("the loss", || away.load(Ordering::Acquire)).await;
            // The old viewer connection serves nothing any more.
            assert_eq!(socket.viewer_generation.load(Ordering::Acquire), u64::MAX);
            if mode == "stopped-while-away" {
                active.store(false, Ordering::Release);
            }
            release.notify_one();
            let resumed = timeout(
                Duration::from_secs(8),
                wait_for_viewer(
                    &mut socket,
                    &grant(),
                    None,
                    active.clone(),
                    &mut authorization,
                    0,
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(resumed, (mode == "returns").then_some(2), "{mode}");
            assert_eq!(active.load(Ordering::Acquire), mode == "returns", "{mode}");
            if mode == "returns" {
                let lease = authorization.lease.clone();
                until("a fresh word from the server", || {
                    lease.load(Ordering::Acquire) != 0
                })
                .await;
                active.store(false, Ordering::Release);
            }
            timeout(Duration::from_secs(8), pump)
                .await
                .unwrap()
                .unwrap();
            if mode == "dropped" {
                let taken = server.await.unwrap().len();
                assert!((2..=4).contains(&taken), "asked {taken} times in 5 seconds");
                continue;
            }
            // However it ended here, a server that would wait is told.
            let said = timeout(Duration::from_secs(2), server)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                said.last().map(String::as_str),
                (mode != "refused").then_some("stop"),
                "{mode}"
            );
        }
    }

    #[tokio::test]
    async fn a_reconnected_peer_clears_the_old_disconnect_latch() {
        let (candidates, _) = mpsc::channel(1);
        let handler = Handler {
            candidates,
            roads: Roads::here(),
            connected: Arc::new(AtomicBool::new(false)),
            active: Arc::new(AtomicBool::new(true)),
            disconnected: Arc::new(AtomicBool::new(false)),
            failed: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
            generation: 0,
        };
        handler
            .on_connection_state_change(RTCPeerConnectionState::Disconnected)
            .await;
        assert!(handler.disconnected.load(Ordering::Acquire));
        assert!(!handler.failed.load(Ordering::Acquire));
        assert!(!handler.connected.load(Ordering::Acquire));
        handler
            .on_connection_state_change(RTCPeerConnectionState::Connected)
            .await;
        assert!(!handler.disconnected.load(Ordering::Acquire));
        assert!(handler.connected.load(Ordering::Acquire));
        handler
            .on_connection_state_change(RTCPeerConnectionState::Failed)
            .await;
        assert!(handler.failed.load(Ordering::Acquire));
        assert!(!handler.connected.load(Ordering::Acquire));
        assert!(handler.disconnected.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn signaling_authorization_cannot_survive_missing_lease_or_invalid_deadline() {
        for (invalid_deadline, unlimited) in [(false, false), (true, false), (false, true)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (connection, _) = listener.accept().await.unwrap();
                let mut peer = tokio_tungstenite::accept_async(connection).await.unwrap();
                while let Some(Ok(Message::Text(text))) = peer.next().await {
                    if invalid_deadline {
                        let body: Value = serde_json::from_str(&text).unwrap();
                        let _ = peer.send(Message::Text(json!({"type":"lease","nonce":body["nonce"],"maxAgeMs":MAX_AGE_MS,"expiresAtMillis":121000}).to_string().into())).await;
                    }
                }
            });
            let (raw, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
                .await
                .unwrap();
            let active = Arc::new(AtomicBool::new(true));
            let lease = Arc::new(AtomicU64::new(0));
            let (_socket, pump) = SignalSocket::start(
                raw,
                120999,
                (!unlimited).then_some(Instant::now() + Duration::from_secs(20)),
                active.clone(),
                (Instant::now(), lease.clone()),
                (
                    grant().id,
                    grant().ice_transport_policy,
                    Arc::new(std::sync::Mutex::new(grant().ice_servers)),
                ),
                None,
            );
            timeout(Duration::from_secs(4), pump)
                .await
                .unwrap()
                .unwrap();
            assert!(!active.load(Ordering::Acquire));
            assert_eq!(lease.load(Ordering::Acquire), 0);
            timeout(Duration::from_secs(1), server)
                .await
                .unwrap()
                .unwrap();
        }
    }

    #[tokio::test]
    async fn pending_consent_observes_real_signaling_cancel_and_close() {
        // A real loopback WebSocket, with no dialog, capture, credentials or RTC.
        for remote_end in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (connection, _) = listener.accept().await.unwrap();
                let mut peer = tokio_tungstenite::accept_async(connection).await.unwrap();
                peer.send(Message::Text(
                    json!({"type":"joined","role":"machine","source":"desktop"})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
                if remote_end {
                    peer.send(Message::Text(json!({"type":"ended"}).to_string().into()))
                        .await
                        .unwrap();
                } else {
                    peer.close(None).await.unwrap();
                }
            });
            let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
                .await
                .unwrap();
            let accepted = timeout(
                Duration::from_secs(2),
                consent_while_signaling(
                    &mut socket,
                    std::future::pending::<Result<bool, Error>>(),
                    Instant::now() + Duration::from_secs(10),
                    false,
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert!(
                !accepted,
                "remote cancellation must end an unanswered prompt"
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn pending_consent_expires_and_rejects_invalid_or_late_approval() {
        let mut silent = futures_util::stream::pending::<Result<Message, io::Error>>();
        assert!(!timeout(
            Duration::from_secs(1),
            consent_while_signaling(
                &mut silent,
                std::future::pending::<Result<bool, Error>>(),
                Instant::now() + Duration::from_millis(20),
                false,
            )
        )
        .await
        .unwrap()
        .unwrap());

        let joined = || {
            Message::Text(
                json!({"type":"joined","role":"machine","source":"desktop"})
                    .to_string()
                    .into(),
            )
        };
        let mut ended = futures_util::stream::iter([
            Ok::<_, io::Error>(joined()),
            Ok(Message::Text(json!({"type":"ended"}).to_string().into())),
        ]);
        // This is a late-result fixture, not a real native approval. Observable
        // cancellation wins even when the dialog result is already available.
        assert!(!consent_while_signaling(
            &mut ended,
            async { Ok(true) },
            Instant::now() + Duration::from_secs(1),
            false,
        )
        .await
        .unwrap());
        let mut wrong_role = futures_util::stream::iter([Ok::<_, io::Error>(Message::Text(
            json!({"type":"joined","role":"viewer","source":"desktop"})
                .to_string()
                .into(),
        ))]);
        assert!(consent_while_signaling(
            &mut wrong_role,
            async { Ok(true) },
            Instant::now() + Duration::from_secs(1),
            false,
        )
        .await
        .is_err());
    }

    fn grant() -> Grant {
        serde_json::from_value(json!({
            "id": "12345678-1234-1234-1234-123456789abc",
            "token": "a".repeat(43),
            "server": "https://remote.example.test",
            "source": "synthetic",
            "controller": "fixture@example.test",
            "expiresAtMillis": 120999,
            "iceTransportPolicy": "relay",
            "iceServers": [{
                "urls": ["turn:relay.example.test:3478?transport=udp"],
                "username": format!("{}:beacon-remote:12345678-1234-1234-1234-123456789abc", now_millis().unwrap() / 1000 + 600),
                "credential": "a".repeat(27) + "="
            }]
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_view_scope_handshake_cannot_authorize_control() {
        // No native dialog or OS input; checks the authenticated server join.
        let mut socket = futures_util::stream::iter([Ok::<_, io::Error>(Message::Text(
            json!({"type":"joined", "role":"machine", "source":"desktop", "capability":"desktop:view"}).to_string().into(),
        ))]);
        assert!(consent_while_signaling(
            &mut socket,
            async { Ok(true) },
            Instant::now() + Duration::from_secs(1),
            true
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn browser_recovery_obeys_original_lease_stop_deadline_and_generation() {
        // Real signaling sockets only: no consent dialog, capture or media.
        for mode in [
            "resume",
            "wrong-generation",
            "stop",
            "deadline",
            "lease",
            "ended",
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (connection, _) = listener.accept().await.unwrap();
                let mut peer = tokio_tungstenite::accept_async(connection).await.unwrap();
                let body = if mode == "ended" {
                    json!({"type":"ended"})
                } else {
                    json!({"type":"viewer-resumed", "generation":if mode == "wrong-generation" { 0 } else { 1 }})
                };
                let _ = peer.send(Message::Text(body.to_string().into())).await;
                while let Some(Ok(message)) = peer.next().await {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                }
            });
            let (raw, _) = tokio_tungstenite::connect_async(format!("ws://{address}"))
                .await
                .unwrap();
            let active = Arc::new(AtomicBool::new(mode != "stop"));
            let mut authorization = MediaAuthorization {
                downloads: Arc::default(),
                last_activity: Arc::new(AtomicU64::new(0)),
                control_allowed: false,
                indicator_control: Arc::new(AtomicBool::new(false)),
                files_allowed: false,
                recording_allowed: false,
                audio_allowed: false,
                extras: Arc::default(),
                tools: false,
                own: false,
                epoch: Instant::now()
                    - Duration::from_millis(if mode == "lease" { MAX_AGE_MS + 1 } else { 10 }),
                lease: Arc::new(AtomicU64::new(1)),
                ice: Arc::new(std::sync::Mutex::new(grant().ice_servers)),
            };
            let deadline = if mode == "deadline" {
                Instant::now()
            } else {
                Instant::now() + Duration::from_secs(20)
            };
            let (mut socket, pump) = SignalSocket::start(
                raw,
                grant().expires_at_millis,
                Some(deadline),
                active.clone(),
                (authorization.epoch, authorization.lease.clone()),
                (
                    grant().id,
                    grant().ice_transport_policy,
                    authorization.ice.clone(),
                ),
                None,
            );
            let resumed = timeout(
                Duration::from_secs(1),
                wait_for_viewer(
                    &mut socket,
                    &grant(),
                    Some(deadline),
                    active,
                    &mut authorization,
                    0,
                ),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(resumed, (mode == "resume").then_some(1), "{mode}");
            let _ = socket.close(None).await;
            let _ = timeout(Duration::from_secs(1), pump).await.unwrap();
            timeout(Duration::from_secs(1), server)
                .await
                .unwrap()
                .unwrap();
        }
    }

    #[test]
    fn relay_grants_bind_credentials_to_session_and_reject_missing_or_mixed_fields() {
        let mut valid = grant();
        assert!(validate_ice(&valid).is_ok());
        for url in [
            "turn:relay.example.test:3478?transport=tcp",
            "turns:relay.example.test:5349?transport=tcp",
        ] {
            valid = grant();
            valid.ice_servers[0].urls[0] = url.into();
            assert!(validate_ice(&valid).is_err());
        }
        valid = grant();
        valid.ice_servers[0].username = Some(format!(
            "{}:beacon-remote:another-session",
            now_millis().unwrap() / 1000 + 600
        ));
        assert!(validate_ice(&valid).is_err());
        valid = grant();
        valid.ice_servers[0].credential = None;
        assert!(validate_ice(&valid).is_err());
        valid = grant();
        valid.ice_servers[0]
            .urls
            .push("stun:relay.example.test:3478".into());
        assert!(validate_ice(&valid).is_err());
        valid = grant();
        valid.ice_servers[0].urls[0] = "https://relay.example.test".into();
        assert!(validate_ice(&valid).is_err());
        valid = grant();
        valid.ice_transport_policy = "unrecognized".into();
        assert!(validate_ice(&valid).is_err());
    }

    #[test]
    fn direct_grants_accept_stun_but_relay_requires_authenticated_turn() {
        let mut valid = grant();
        valid.ice_servers = vec![IceServer {
            urls: vec!["stun:relay.example.test:3478".into()],
            username: None,
            credential: None,
        }];
        assert!(validate_ice(&valid).is_err());
        valid.ice_transport_policy = "all".into();
        assert!(validate_ice(&valid).is_ok());
        valid.ice_servers[0].credential = Some("unexpected".into());
        assert!(validate_ice(&valid).is_err());
        // A server without a relay names none: then only direct connections work.
        valid.ice_servers.clear();
        assert!(validate_ice(&valid).is_ok());
        valid.ice_transport_policy = "relay".into();
        assert!(validate_ice(&valid).is_err());
    }
}
