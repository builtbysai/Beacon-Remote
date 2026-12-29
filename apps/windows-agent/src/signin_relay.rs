//! ADR 0068 stage 2, the worker's side of the feature relay: once the one console connection is on the owner's
//! desktop, it opens the feature data channels (files, drive, print, clipboard, UI tree) on that connection and copies
//! their messages to and from the owner's own session process (`beacon-remote-session feature-relay`) over a local
//! pipe, without reading them. The features run there, as the owner, with the desktop session's permission rules.
//!
//! The pipe's server must be the owner's installed session program running as the owner; the worker refuses anything
//! else before sending a byte. Lane 0 carries `start` (session and controller, for approval dialogs) and an `alive`
//! every second while this worker's authority holds; without `alive` the features stop on their own.
use crate::signin_lane::Lane;
use crate::{
    signin_scope::SignInScope,
    signin_signaling::{Command, RELAY_SCOPES},
    HostError,
};
use beacon_remote_session::relay_wire::{read_frame, write_frame, Kind};
use bytes::BytesMut;
use std::{sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use webrtc::data_channel::{DataChannelEvent, RTCDataChannelInit};

/// Feature channels in lane order (lane = index + 1; lane 0 is control).
pub(crate) const FEATURE_LABELS: [&str; 5] = [
    "beacon-files-v1",
    "beacon-drive-v1",
    "beacon-print-v1",
    "beacon-clipboard-v1",
    "beacon-ui-tree-v1",
];

/// Lanes opened only when the viewer asks, after the feature lanes: the computer's sound (roadmap M5), the viewer's
/// folder as a drive (roadmap M4, ADR 0072), the viewer's camera (roadmap M6, ADR 0073), a terminal (ADR 0080), tunnels to ports
/// (ADR 0082) and a check for what is wrong (ADR 0118).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LateLane {
    Sound,
    Folder,
    Camera,
    Terminal,
    Ports,
    Check,
}
impl LateLane {
    pub(crate) fn label(self) -> &'static str {
        match self {
            LateLane::Sound => "beacon-sound-v1",
            LateLane::Folder => "beacon-folder-v1",
            LateLane::Camera => "beacon-camera-v1",
            LateLane::Terminal => "beacon-terminal-v1",
            LateLane::Ports => "beacon-ports-v1",
            LateLane::Check => "beacon-check-v1",
        }
    }
    pub(crate) fn number(self) -> u8 {
        FEATURE_LABELS.len() as u8
            + match self {
                LateLane::Sound => 1,
                LateLane::Folder => 2,
                LateLane::Camera => 3,
                LateLane::Terminal => 4,
                LateLane::Ports => 5,
                LateLane::Check => 6,
            }
    }
}

/// Copies of small frames, sent by the worker itself (`signin_fast`), only when the viewer asks.
pub(crate) const FAST_LANE: u8 = FEATURE_LABELS.len() as u8 + 7;

/// Every data channel this connection may carry, by lane: its name and how it is delivered. The network broker opens
/// only these, whatever the worker or a compromised broker says.
pub(crate) fn lane_channel(lane: u8) -> Option<(&'static str, RTCDataChannelInit)> {
    let ordered = RTCDataChannelInit {
        ordered: true,
        ..Default::default()
    };
    if lane == 0 {
        return Some((crate::signin_media::INPUT_CHANNEL, ordered));
    }
    if let Some(label) = FEATURE_LABELS.get(lane as usize - 1) {
        return Some((label, ordered));
    }
    // Unordered and without retransmits: a lost packet never holds up the next ones.
    let lossy = RTCDataChannelInit {
        ordered: false,
        max_retransmits: Some(0),
        ..Default::default()
    };
    if lane == FAST_LANE {
        return Some(("beacon-frames-v1", lossy));
    }
    let late = [
        LateLane::Sound,
        LateLane::Folder,
        LateLane::Camera,
        LateLane::Terminal,
        LateLane::Ports,
        LateLane::Check,
    ]
    .into_iter()
    .find(|late| late.number() == lane)?;
    Some((
        late.label(),
        match late {
            LateLane::Sound | LateLane::Camera => lossy,
            // Requests and answers must all arrive, in order.
            LateLane::Folder | LateLane::Terminal | LateLane::Ports | LateLane::Check => ordered,
        },
    ))
}
/// Whether `label` is one of this connection's own channels.
pub(crate) fn own_channel(label: &str) -> bool {
    (0..crate::broker_wire::MAX_LANES)
        .filter_map(lane_channel)
        .any(|(own, _)| own == label)
}

/// A request to the running relay: attach the viewer's channel for a late lane (Some) or close it (None).
type LateRequest = (LateLane, Option<Arc<dyn Lane>>);
/// The running relay's late-lane requests, while a relay runs.
static LATE: std::sync::Mutex<Option<mpsc::Sender<LateRequest>>> = std::sync::Mutex::new(None);

/// Whether a relay is running to carry a late lane.
pub(crate) fn late_available() -> bool {
    LATE.lock().is_ok_and(|late| late.is_some())
}

/// Hands the viewer's channel for a late lane to the running relay (false if none is running).
pub(crate) fn attach_late(lane: LateLane, channel: Arc<dyn Lane>) -> bool {
    LATE.lock()
        .ok()
        .and_then(|late| {
            late.as_ref()
                .map(|sender| sender.try_send((lane, Some(channel))).is_ok())
        })
        .unwrap_or(false)
}

/// Asks the running relay to close a late lane (the owner's side stops what it was doing for it).
pub(crate) fn detach_late(lane: LateLane) {
    if let Ok(late) = LATE.lock() {
        if let Some(sender) = late.as_ref() {
            let _ = sender.try_send((lane, None));
        }
    }
}

/// The running relay's control lane, for messages the worker itself sends the owner's side (privacy mode's input
/// block). None while there is no relay.
static CONTROL: std::sync::Mutex<Option<mpsc::Sender<serde_json::Value>>> =
    std::sync::Mutex::new(None);

pub(crate) fn set_control(sender: Option<mpsc::Sender<serde_json::Value>>) {
    if let Ok(mut control) = CONTROL.lock() {
        *control = sender;
    }
}

/// Sends one control message to the owner's relay, if one is running (never waits).
pub(crate) fn control(message: serde_json::Value) {
    if let Ok(control) = CONTROL.lock() {
        if let Some(sender) = control.as_ref() {
            let _ = sender.try_send(message);
        }
    }
}

/// The owner's lane-0 message as the server's permission arbiter takes it: its offered scopes or a decision on a
/// prompt. Anything else (or anything malformed) is not forwarded.
pub(crate) fn owner_permission(payload: &[u8]) -> Option<Command> {
    if payload.len() > 4096 {
        return None;
    }
    let body: serde_json::Value = serde_json::from_slice(payload).ok()?;
    match body["type"].as_str()? {
        "permission-options" => {
            let scopes = body["scopes"].as_array()?;
            if scopes.len() > RELAY_SCOPES.len() {
                return None;
            }
            let scopes = scopes
                .iter()
                .map(|scope| {
                    scope
                        .as_str()
                        .filter(|scope| RELAY_SCOPES.contains(scope))
                        .map(str::to_owned)
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Command::permission_options(scopes))
        }
        "permission-decision" => {
            let id = body["id"].as_str()?;
            let parsed = uuid::Uuid::parse_str(id).ok()?;
            if parsed.is_nil() || parsed.to_string() != id {
                return None;
            }
            Some(Command::permission_decision(
                id.to_owned(),
                body["approved"].as_bool()?,
            ))
        }
        _ => None,
    }
}

/// The owner's lane-0 message that says whether this computer can show the viewer's camera now.
fn camera_offer(payload: &[u8]) -> Option<bool> {
    if payload.len() > 4096 {
        return None;
    }
    let body: serde_json::Value = serde_json::from_slice(payload).ok()?;
    (body["type"] == "camera")
        .then(|| body["available"].as_bool())
        .flatten()
}

/// The owner's session program, installed per user: `…\AppData\Local\Programs\Beacon Remote\beacon-remote-session.exe`.
pub(crate) fn is_owner_session_program(image: &std::path::Path) -> bool {
    let text = image.to_string_lossy().to_ascii_lowercase();
    text.ends_with(r"\appdata\local\programs\beacon remote\beacon-remote-session.exe")
        && !image.components().any(|part| part.as_os_str() == "..")
}

/// Connects to the owner's relay for `console` and checks who serves it.
async fn connect(
    console: u32,
    owner: &str,
) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, HostError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            Pipes::GetNamedPipeServerProcessId,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    let name = format!(r"\\.\pipe\beacon-remote-relay-{console}");
    let mut last = String::new();
    for _ in 0..20 {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(&name) {
            Ok(client) => {
                let handle = client.as_raw_handle();
                let mut server = 0u32;
                if unsafe { GetNamedPipeServerProcessId(handle as _, &mut server) } == 0 {
                    return Err("Relay server unknown".into());
                }
                let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server) };
                if process.is_null() {
                    return Err("Relay server could not be checked".into());
                }
                let mut path = vec![0u16; 1024];
                let mut length = path.len() as u32;
                let read = unsafe {
                    QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length)
                };
                let user = crate::signin_worker::process_user(process);
                unsafe { CloseHandle(process) };
                let image =
                    std::path::PathBuf::from(String::from_utf16_lossy(&path[..length as usize]));
                if read == 0
                    || !is_owner_session_program(&image)
                    || !user.is_some_and(|user| user.eq_ignore_ascii_case(owner))
                {
                    return Err("Relay server is not the owner's session program".into());
                }
                return Ok(client);
            }
            Err(error) => last = error.to_string(),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!("No feature relay for this console: {last}").into())
}

/// The pipe to the owner's relay, checked, and the owner's name, ready for [`run`]. Started in the background by the
/// worker's peer loop once it is continuing on the owner's desktop.
pub(crate) async fn prepare(
    console: u32,
) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, HostError> {
    let owner = crate::signin_worker::continued_owner().ok_or("Not continuing")?;
    connect(console, &owner).await
}

/// Copies the feature channels (already opened on the console connection, in [`FEATURE_LABELS`] order) to and from
/// the owner's relay until this worker's authority ends. Errors end only the relay, never the picture and input.
pub(crate) async fn run(
    pipe: tokio::net::windows::named_pipe::NamedPipeClient,
    channels: Vec<Arc<dyn Lane>>,
    scope: Arc<SignInScope>,
    // Permission steps from the viewer's signaling, already checked, in the relay's control format.
    mut to_owner: mpsc::Receiver<serde_json::Value>,
    // The owner's permission options and decisions, for the viewer's signaling.
    from_owner: mpsc::Sender<Command>,
) -> Result<(), HostError> {
    let controller =
        crate::signin_worker::continued_controller().unwrap_or_else(|| "Beacon Remote".into());
    let (lease, _, _) = scope.signaling_binding()?;
    crate::signin_worker::trace("relay: connected to the owner's session program");
    let (mut input, output) = tokio::io::split(pipe);
    let writer = Arc::new(tokio::sync::Mutex::new(output));
    let control = |message: serde_json::Value| {
        let writer = writer.clone();
        async move {
            let mut out = writer.lock().await;
            write_frame(&mut *out, 0, Kind::Text, message.to_string().as_bytes()).await
        }
    };
    control(serde_json::json!({"type":"start","session":lease,"controller":controller})).await?;
    // Alive before any lane opens: the owner's transports end if a lane opens without a live lease.
    control(serde_json::json!({"type":"alive"})).await?;
    // Viewer to owner: one copy task per feature channel.
    for (index, channel) in channels.iter().enumerate() {
        let lane = (index + 1) as u8;
        let channel = channel.clone();
        let writer = writer.clone();
        let scope = scope.clone();
        // Files, the shared folder, printing and picking things on screen are use; the clipboard may follow by itself.
        let counts = FEATURE_LABELS[index] != "beacon-clipboard-v1";
        tokio::spawn(async move {
            while let Some(event) = channel.poll().await {
                if counts && matches!(event, DataChannelEvent::OnMessage(_)) {
                    scope.used();
                }
                let (kind, payload) = match event {
                    DataChannelEvent::OnOpen => (Kind::Open, Vec::new()),
                    DataChannelEvent::OnMessage(message) => (
                        if message.is_string {
                            Kind::Text
                        } else {
                            Kind::Binary
                        },
                        message.data.to_vec(),
                    ),
                    DataChannelEvent::OnClose | DataChannelEvent::OnError => {
                        (Kind::Close, Vec::new())
                    }
                    _ => continue,
                };
                let closing = kind == Kind::Close;
                let mut out = writer.lock().await;
                if write_frame(&mut *out, lane, kind, &payload).await.is_err() || closing {
                    break;
                }
            }
        });
    }
    // The late lanes the viewer asked for: their channels, for the owner's messages to go out on.
    let late_slots: Arc<std::sync::Mutex<std::collections::HashMap<u8, Arc<dyn Lane>>>> =
        Arc::default();
    let (late_requests, mut late_wanted) = mpsc::channel::<LateRequest>(4);
    if let Ok(mut late) = LATE.lock() {
        *late = Some(late_requests);
    }
    // Owner to viewer.
    let reader_late = late_slots.clone();
    let reader_channels = channels.clone();
    let reader_from_owner = from_owner.clone();
    let reader_scope = scope.clone();
    let reader = tokio::spawn(async move {
        while let Ok(Some(frame)) = read_frame(&mut input).await {
            // A file on its way to the viewer (lane 1).
            if frame.channel == 1 && frame.kind == Kind::Binary {
                reader_scope.used();
            }
            let late = reader_late
                .lock()
                .ok()
                .and_then(|slots| slots.get(&frame.channel).cloned());
            let Some(channel) = (frame.channel as usize)
                .checked_sub(1)
                .and_then(|index| reader_channels.get(index))
                .or(late.as_ref())
            else {
                // Lane 0 from the owner's side: permission options and decisions, for the viewer's signaling.
                if frame.channel == 0 && frame.kind == Kind::Text {
                    if let Some(available) = camera_offer(&frame.payload) {
                        crate::signin_media::offer_camera(available);
                    } else if let Some(command) = owner_permission(&frame.payload) {
                        if reader_from_owner.send(command).await.is_err() {
                            break;
                        }
                    }
                }
                continue;
            };
            let sent = match frame.kind {
                Kind::Text => channel
                    .send_text(&String::from_utf8_lossy(&frame.payload))
                    .await
                    .is_ok(),
                Kind::Binary => channel
                    .send(BytesMut::from(&frame.payload[..]))
                    .await
                    .is_ok(),
                Kind::Close => {
                    let _ = channel.close().await;
                    true
                }
                Kind::Open => true,
            };
            // The viewer may close sound or its folder while a message is on its way; the other tools go on.
            if !sent && late.is_none() {
                break;
            }
        }
    });
    // Keep the owner's side alive only while this worker's authority holds.
    let mut alive = tokio::time::interval(Duration::from_secs(1));
    alive.tick().await;
    // Why the relay ended, for the diagnostic log (no content).
    let mut late_requests_open = true;
    let reason = loop {
        if let Err(error) = scope.authorize() {
            break format!("authority: {error}");
        }
        if reader.is_finished() {
            break "the owner's side closed the pipe".to_owned();
        }
        tokio::select! {
            _ = alive.tick() => {
                if control(serde_json::json!({"type":"alive"})).await.is_err() {
                    break "could not write to the owner's side".to_owned();
                }
            }
            wanted = late_wanted.recv(), if late_requests_open => {
                // No sender any more (another relay took over): stop listening rather than wake on every turn.
                late_requests_open = wanted.is_some();
                let Some((lane, channel)) = wanted else { continue };
                let number = lane.number();
                let current = late_slots.lock().ok().and_then(|mut slots| slots.remove(&number));
                match lane {
                    LateLane::Camera => crate::signin_media::camera_on(channel.is_some()),
                    LateLane::Terminal => crate::signin_media::terminal_on(channel.is_some()),
                    LateLane::Ports => crate::signin_media::ports_on(channel.is_some()),
                    _ => {}
                }
                if let Some(old) = current {
                    let _ = old.close().await;
                    // Said here, in order: the old channel's own close event may come after the next one opens.
                    let mut out = writer.lock().await;
                    if write_frame(&mut *out, number, Kind::Close, &[]).await.is_err() {
                        break "could not write to the owner's side".to_owned();
                    }
                }
                if let Some(channel) = channel {
                    if let Ok(mut slots) = late_slots.lock() {
                        slots.insert(number, channel.clone());
                    }
                    // Viewer to owner, as for the feature lanes: opening, messages and closing.
                    let writer = writer.clone();
                    let slots = late_slots.clone();
                    let scope = scope.clone();
                    tokio::spawn(async move {
                        while let Some(event) = channel.poll().await {
                            // File contents from the viewer's shared folder. Looking through it is not use: Windows
                            // does that by itself. In a terminal, what was typed.
                            if matches!(lane, LateLane::Folder | LateLane::Terminal)
                                && matches!(&event, DataChannelEvent::OnMessage(message) if !message.is_string)
                            {
                                scope.used();
                            }
                            let (kind, payload) = match event {
                                DataChannelEvent::OnOpen => (Kind::Open, Vec::new()),
                                DataChannelEvent::OnMessage(message) => (
                                    if message.is_string { Kind::Text } else { Kind::Binary },
                                    message.data.to_vec(),
                                ),
                                DataChannelEvent::OnClose | DataChannelEvent::OnError => (Kind::Close, Vec::new()),
                                _ => continue,
                            };
                            let closing = kind == Kind::Close;
                            let mut out = writer.lock().await;
                            // Replaced or turned off: this lane belongs to another channel, or to none.
                            let current = slots.lock().is_ok_and(|slots| {
                                slots.get(&number).is_some_and(|now| Arc::ptr_eq(now, &channel))
                            });
                            if !current {
                                break;
                            }
                            if write_frame(&mut *out, number, kind, &payload).await.is_err() || closing {
                                match lane {
                                    LateLane::Camera => crate::signin_media::camera_on(false),
                                    LateLane::Terminal => crate::signin_media::terminal_on(false),
                                    LateLane::Ports => crate::signin_media::ports_on(false),
                                    _ => {}
                                }
                                break;
                            }
                        }
                    });
                }
            }
            step = to_owner.recv() => {
                let Some(step) = step else { break "no permission steps any more".to_owned() };
                if control(step).await.is_err() {
                    break "could not write to the owner's side".to_owned();
                }
            }
        }
    };
    let _ = control(serde_json::json!({"type":"stop"})).await;
    // The tools are gone with the relay: the viewer stops offering them.
    let _ = from_owner.try_send(Command::permission_options(Vec::new()));
    let _ = writer.lock().await.shutdown().await;
    for channel in channels {
        let _ = channel.close().await;
    }
    if let Ok(mut late) = LATE.lock() {
        *late = None;
    }
    let current: Vec<_> = late_slots
        .lock()
        .map(|mut slots| slots.drain().map(|(_, c)| c).collect())
        .unwrap_or_default();
    for channel in current {
        let _ = channel.close().await;
    }
    reader.abort();
    set_control(None);
    crate::signin_media::offer_camera(false);
    crate::signin_media::camera_on(false);
    crate::signin_media::terminal_on(false);
    crate::signin_media::ports_on(false);
    crate::signin_worker::trace(&format!("relay: ended ({reason})"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_owner_session_program;
    use std::path::Path;

    #[test]
    fn only_the_owners_installed_session_program_may_serve_the_relay() {
        assert!(is_owner_session_program(Path::new(
            r"C:\Users\BeaconTest\AppData\Local\Programs\Beacon Remote\beacon-remote-session.exe"
        )));
        for refused in [
            r"C:\Users\BeaconTest\Downloads\beacon-remote-session.exe",
            r"C:\Users\BeaconTest\AppData\Local\Programs\Beacon Remote\other.exe",
            r"C:\Users\BeaconTest\AppData\Local\Programs\Beacon Remote\..\x\beacon-remote-session.exe",
        ] {
            assert!(!is_owner_session_program(Path::new(refused)), "{refused}");
        }
    }

    #[test]
    fn every_lane_has_one_channel_and_the_owners_side_knows_it_by_the_same_number() {
        use super::{lane_channel, LateLane, FAST_LANE};
        let labels: Vec<_> = (0..crate::broker_wire::MAX_LANES)
            .map(|lane| lane_channel(lane).expect("a channel for every lane").0)
            .collect();
        let distinct: std::collections::HashSet<_> = labels.iter().collect();
        assert_eq!(distinct.len(), labels.len());
        assert!(lane_channel(crate::broker_wire::MAX_LANES).is_none());
        // `relay_host.rs` in the session program: LANE_SOUND to LANE_CHECK. Small frames never go there.
        assert_eq!(
            [
                LateLane::Sound,
                LateLane::Folder,
                LateLane::Camera,
                LateLane::Terminal,
                LateLane::Ports,
                LateLane::Check
            ]
            .map(LateLane::number),
            [6, 7, 8, 9, 10, 11]
        );
        assert_eq!(FAST_LANE, 12);
        // What is typed and shown must arrive whole and in order.
        let (label, how) = lane_channel(9).unwrap();
        assert_eq!(
            (label, how.ordered, how.max_retransmits),
            ("beacon-terminal-v1", true, None)
        );
    }

    #[test]
    fn only_a_plain_answer_offers_the_camera() {
        use super::{camera_offer, owner_permission};
        let offer = br#"{"type":"camera","available":true}"#;
        assert_eq!(camera_offer(offer), Some(true));
        assert!(owner_permission(offer).is_none());
        for refused in [
            &br#"{"type":"camera","available":"yes"}"#[..],
            br#"{"type":"permission-options","available":true}"#,
            b"camera",
        ] {
            assert_eq!(camera_offer(refused), None);
        }
    }

    #[test]
    fn only_the_owners_options_and_decisions_reach_signaling() {
        use super::{owner_permission, Command};
        let id = uuid::Uuid::new_v4().to_string();
        assert!(matches!(
            owner_permission(br#"{"type":"permission-options","scopes":["files","clipboard"]}"#),
            Some(Command::PermissionOptions { scopes, .. }) if scopes == ["files", "clipboard"]
        ));
        assert!(matches!(
            owner_permission(
                format!(r#"{{"type":"permission-decision","id":"{id}","approved":true}}"#)
                    .as_bytes()
            ),
            Some(Command::PermissionDecision { approved: true, .. })
        ));
        for refused in [
            r#"{"type":"permission-options","scopes":["control"]}"#.to_owned(),
            r#"{"type":"permission-options","scopes":"files"}"#.to_owned(),
            r#"{"type":"permission-options","scopes":["files","files","files","files","files","files"]}"#.to_owned(),
            r#"{"type":"permission-decision","id":"x","approved":true}"#.to_owned(),
            format!(r#"{{"type":"permission-decision","id":"{id}","approved":"yes"}}"#),
            r#"{"type":"offer","sdp":"x"}"#.to_owned(),
            "not json".to_owned(),
        ] {
            assert!(owner_permission(refused.as_bytes()).is_none(), "{refused}");
        }
    }
}
