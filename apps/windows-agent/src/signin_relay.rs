//! ADR 0068 stage 2, the worker's side of the feature relay: once the one console connection is on the owner's
//! desktop, it opens the feature data channels (files, drive, print, clipboard, UI tree) on that connection and copies
//! their messages to and from the owner's own session process (`beacon-remote-session feature-relay`) over a local
//! pipe, without reading them. The features run there, as the owner, with the desktop session's permission rules.
//!
//! The pipe's server must be the owner's installed session program running as the owner; the worker refuses anything
//! else before sending a byte. Lane 0 carries `start` (session and controller, for approval dialogs) and an `alive`
//! every second while this worker's authority holds; without `alive` the features stop on their own.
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
use webrtc::data_channel::{DataChannel, DataChannelEvent};

/// Feature channels in lane order (lane = index + 1; lane 0 is control).
pub(crate) const FEATURE_LABELS: [&str; 5] = [
    "beacon-files-v1",
    "beacon-drive-v1",
    "beacon-print-v1",
    "beacon-clipboard-v1",
    "beacon-ui-tree-v1",
];

/// The computer's sound (roadmap M5): its own lane after the feature lanes, opened only when the viewer asks.
pub(crate) const SOUND_LABEL: &str = "beacon-sound-v1";
const SOUND_LANE: u8 = FEATURE_LABELS.len() as u8 + 1;

/// A request to the running relay's sound lane: a viewer channel to attach (Some) or close it (None).
type SoundRequest = Option<Arc<dyn DataChannel>>;
/// The running relay's sound requests, while a relay runs.
static SOUND: std::sync::Mutex<Option<mpsc::Sender<SoundRequest>>> = std::sync::Mutex::new(None);

/// Whether a relay is running to carry sound.
pub(crate) fn sound_available() -> bool {
    SOUND.lock().is_ok_and(|sound| sound.is_some())
}

/// Hands the viewer's sound channel to the running relay (false if none is running).
pub(crate) fn attach_sound(channel: Arc<dyn DataChannel>) -> bool {
    SOUND
        .lock()
        .ok()
        .and_then(|sound| {
            sound
                .as_ref()
                .map(|sender| sender.try_send(Some(channel)).is_ok())
        })
        .unwrap_or(false)
}

/// Asks the running relay to close the sound lane (the owner's side stops capturing).
pub(crate) fn detach_sound() {
    if let Ok(sound) = SOUND.lock() {
        if let Some(sender) = sound.as_ref() {
            let _ = sender.try_send(None);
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
    channels: Vec<Arc<dyn DataChannel>>,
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
        tokio::spawn(async move {
            while let Some(event) = channel.poll().await {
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
    // The sound lane, once the viewer asks for it: its channel, for the owner's packets to go out on.
    let sound_slot: Arc<std::sync::Mutex<Option<Arc<dyn DataChannel>>>> = Arc::default();
    let (sound_requests, mut sound_wanted) = mpsc::channel::<SoundRequest>(2);
    if let Ok(mut sound) = SOUND.lock() {
        *sound = Some(sound_requests);
    }
    // Owner to viewer.
    let reader_sound = sound_slot.clone();
    let reader_channels = channels.clone();
    let reader_from_owner = from_owner.clone();
    let reader = tokio::spawn(async move {
        while let Ok(Some(frame)) = read_frame(&mut input).await {
            let sound = (frame.channel == SOUND_LANE)
                .then(|| reader_sound.lock().ok().and_then(|slot| slot.clone()))
                .flatten();
            let Some(channel) = (frame.channel as usize)
                .checked_sub(1)
                .and_then(|index| reader_channels.get(index))
                .or(sound.as_ref())
            else {
                // Lane 0 from the owner's side: permission options and decisions, for the viewer's signaling.
                if frame.channel == 0 && frame.kind == Kind::Text {
                    if let Some(command) = owner_permission(&frame.payload) {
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
            if !sent {
                break;
            }
        }
    });
    // Keep the owner's side alive only while this worker's authority holds.
    let mut alive = tokio::time::interval(Duration::from_secs(1));
    alive.tick().await;
    // Why the relay ended, for the diagnostic log (no content).
    let mut sound_requests_open = true;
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
            wanted = sound_wanted.recv(), if sound_requests_open => {
                // No sender any more (another relay took over): stop listening rather than wake on every turn.
                sound_requests_open = wanted.is_some();
                let current = sound_slot.lock().ok().and_then(|mut slot| slot.take());
                if let Some(old) = current {
                    let _ = old.close().await;
                }
                if let Some(Some(channel)) = wanted {
                    if let Ok(mut slot) = sound_slot.lock() {
                        *slot = Some(channel.clone());
                    }
                    // Viewer to owner: its opening and closing (it sends nothing else).
                    let writer = writer.clone();
                    tokio::spawn(async move {
                        while let Some(event) = channel.poll().await {
                            let kind = match event {
                                DataChannelEvent::OnOpen => Kind::Open,
                                DataChannelEvent::OnClose | DataChannelEvent::OnError => Kind::Close,
                                _ => continue,
                            };
                            let closing = kind == Kind::Close;
                            let mut out = writer.lock().await;
                            if write_frame(&mut *out, SOUND_LANE, kind, &[]).await.is_err() || closing {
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
    if let Ok(mut sound) = SOUND.lock() {
        *sound = None;
    }
    let current = sound_slot.lock().ok().and_then(|mut slot| slot.take());
    if let Some(sound) = current {
        let _ = sound.close().await;
    }
    reader.abort();
    set_control(None);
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
