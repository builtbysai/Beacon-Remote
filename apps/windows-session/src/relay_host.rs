//! ADR 0068 stage 2: the user's side of the one console connection's feature relay.
//!
//! The sign-in worker (SYSTEM) owns the connection; files, shared folders, printing, clipboard and the screen's
//! structure must run as the signed-in user. This serves those features over one local stream from the worker, using
//! the same transports, permission checks, local approval dialog and grant step as an ordinary desktop session.
//!
//! Lanes: 0 control (JSON), 1 files, 2 drive, 3 print, 4 clipboard, 5 UI tree.
//! Worker to user, on lane 0: `alive` (the worker's lease was just renewed; nothing works without it),
//! `permission-prompt` / `permission-commit` / `permission-dismiss` (from the backend's arbiter, unchanged), `stop`.
//! User to worker, on lane 0: `permission-options` (what may be asked for now) and `permission-decision`.
//! The relay grants nothing by itself: every feature still needs its scope, and the user's desktop must be unlocked.
//! While it is locked the features serve nothing and wait: the same connection carries on once the user is back.
use crate::{
    channel::{relayed, Channel},
    media::{apply_approved, LiveScope},
};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use webrtc::data_channel::DataChannelEvent;

type Error = Box<dyn std::error::Error + Send + Sync>;

pub const LANE_CONTROL: usize = 0;
pub const LANE_FILES: usize = 1;
pub const LANE_DRIVE: usize = 2;
pub const LANE_PRINT: usize = 3;
pub const LANE_CLIPBOARD: usize = 4;
pub const LANE_UI_TREE: usize = 5;
/// The computer's sound (roadmap M5): opened by the worker only when the viewer asks for it.
pub const LANE_SOUND: usize = 6;
/// The viewer's folder as a drive (roadmap M4, ADR 0072): opened by the worker only when the viewer shares one.
pub const LANE_FOLDER: usize = 7;
/// The viewer's camera (roadmap M6, ADR 0073): opened by the worker only when the viewer turns it on, and only where
/// this side said it can show one.
pub const LANE_CAMERA: usize = 8;
/// A terminal (ADR 0080): opened by the worker only when the viewer asks.
pub const LANE_TERMINAL: usize = 9;
/// Tunnels to ports (ADR 0082): opened by the worker only when the viewer asks.
pub const LANE_PORTS: usize = 10;
/// A check for what is wrong (ADR 0118): opened by the worker only when the viewer asks.
pub const LANE_CHECK: usize = 11;
pub const LANES: u8 = 12;

/// The owner's standing local choices for files and recording, as a trusted desktop session starts with. Who is
/// connected and the session id arrive in the worker's first control message (`start`).
pub struct Settings {
    pub local_files: bool,
    pub local_recording: bool,
}

/// The worker's `start` message: the session it serves and who is connected (shown in approval dialogs).
async fn start_message(control: &Arc<dyn Channel>) -> Result<(String, String), Error> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline.into(), control.poll()).await {
        if let DataChannelEvent::OnMessage(message) = event {
            let body: Value = serde_json::from_slice(&message.data)?;
            let text = |key: &str| {
                body[key]
                    .as_str()
                    .filter(|value| {
                        !value.is_empty()
                            && value.len() <= 254
                            && !value.chars().any(char::is_control)
                    })
                    .map(str::to_owned)
            };
            if body["type"] == "start" {
                if let (Some(session), Some(controller)) = (text("session"), text("controller")) {
                    return Ok((session, controller));
                }
            }
            return Err("The relay did not start with its session".into());
        }
    }
    Err("The relay did not start in time".into())
}

/// Feature scopes this relay serves (control and recording stay with the worker's own connection).
const SCOPES: [LiveScope; 5] = [
    LiveScope::Files,
    LiveScope::Drive,
    LiveScope::Print,
    LiveScope::Clipboard,
    LiveScope::UiTree,
];

struct Prompt {
    id: uuid::Uuid,
    scope: LiveScope,
    deadline: Instant,
    open: Arc<AtomicBool>,
    dialog: Option<tokio::task::JoinHandle<Result<bool, Error>>>,
    approved: bool,
}
impl Drop for Prompt {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}

async fn tell(control: &Arc<dyn Channel>, message: Value) -> Result<(), Error> {
    tokio::time::timeout(
        Duration::from_millis(500),
        control.send_text(&message.to_string()),
    )
    .await??;
    Ok(())
}

pub async fn serve<S>(stream: S, settings: Settings) -> Result<(), Error>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
{
    let lanes: Vec<Arc<dyn Channel>> = relayed(stream, LANES)
        .into_iter()
        .map(|lane| lane as Arc<dyn Channel>)
        .collect();
    let control = lanes[LANE_CONTROL].clone();
    let (session, controller) = start_message(&control).await?;
    // A millisecond in the past, so the lease issued at start (below) is already a moment old and so counts as live.
    let epoch = Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap_or_else(Instant::now);
    // The start message is the worker's first sign of life: the lanes may open before its first "alive" arrives, and
    // a transport that opens without a live lease ends at once.
    let lease = Arc::new(AtomicU64::new(epoch.elapsed().as_millis().max(1) as u64));
    let session_active = Arc::new(AtomicBool::new(true));
    let peer_active = Arc::new(AtomicBool::new(true));
    let connected = Arc::new(AtomicBool::new(true));
    let generation = Arc::new(AtomicU64::new(1));
    let extras = Arc::new(AtomicU8::new(
        crate::files_transport::Permissions {
            files: settings.local_files,
            recording: settings.local_recording,
        }
        .bits(),
    ));
    let authority = || crate::input_transport::Authority {
        last_activity: Arc::new(AtomicU64::new(0)),
        session: session.clone(),
        display_id: None,
        deadline: None,
        epoch,
        lease: lease.clone(),
        session_active: session_active.clone(),
        peer_active: peer_active.clone(),
        connected: connected.clone(),
        viewer_generation: generation.clone(),
        generation: 1,
        end_session_on_input_loss: false,
        viewer_lost: Arc::default(),
        returns: false,
        waits_for_unlock: true,
    };
    let drive_slot: crate::drive_transport::GrantSlot = Arc::new(std::sync::Mutex::new(
        crate::drive_transport::configured_grant(Instant::now()),
    ));
    let print_slot: crate::print_transport::PrinterSlot = Arc::new(std::sync::Mutex::new(
        crate::print_transport::selected_printers(),
    ));
    // The owner's one-time setup covers every tool on the one connection too: no prompt per connection.
    if settings.local_files {
        crate::media::preset_tools(&extras, &drive_slot, &print_slot);
        // ...and copying moves on its own, as in RDP: unless the owner chose Off, Button counts as Automatic here.
        #[cfg(windows)]
        crate::clipboard::OWNER_AUTOMATIC.store(true, Ordering::Release);
    }
    crate::driver::assume();
    let indicator_control = Arc::new(AtomicBool::new(true));
    let workers = [
        crate::files_transport::start(
            lanes[LANE_FILES].clone(),
            authority(),
            extras.clone(),
            true,
            Arc::default(),
        ),
        crate::drive_transport::start(
            lanes[LANE_DRIVE].clone(),
            authority(),
            extras.clone(),
            drive_slot.clone(),
            true, // The owner's own connection.
        ),
        crate::print_transport::start(
            lanes[LANE_PRINT].clone(),
            authority(),
            extras.clone(),
            print_slot.clone(),
        ),
        crate::clipboard_transport::start(
            lanes[LANE_CLIPBOARD].clone(),
            authority(),
            extras.clone(),
            indicator_control.clone(),
        ),
        crate::ui_tree_transport::start(lanes[LANE_UI_TREE].clone(), authority(), extras.clone()),
    ];
    // Sound is not one of the permission-gated tools: it is the owner's own connection and starts only on request.
    let sound = crate::sound_transport::start(lanes[LANE_SOUND].clone(), authority());
    let folder = crate::folder_transport::start(lanes[LANE_FOLDER].clone(), authority());
    let terminal = crate::terminal_transport::start(lanes[LANE_TERMINAL].clone(), authority());
    let check = crate::check_transport::start(lanes[LANE_CHECK].clone(), authority());
    let ports = crate::port_transport::start(lanes[LANE_PORTS].clone(), authority());
    let screen = crate::camera_transport::screen();
    let camera = screen.clone().map(|screen| {
        crate::camera_transport::start(lanes[LANE_CAMERA].clone(), authority(), screen)
    });
    let allows = |scope: LiveScope, extras: u8| {
        let lane = match scope {
            LiveScope::Files => LANE_FILES,
            LiveScope::Drive => LANE_DRIVE,
            LiveScope::Print => LANE_PRINT,
            LiveScope::Clipboard => LANE_CLIPBOARD,
            LiveScope::UiTree => LANE_UI_TREE,
            LiveScope::Control | LiveScope::Recording => return false,
        };
        let open = !workers[lane - 1].is_finished();
        crate::media::scope_allowed(
            scope,
            authority().live() && !crate::pause::is_paused(),
            open,
            crate::clipboard::mode(),
            extras,
        )
    };
    let mut prompt: Option<Prompt> = None;
    let mut advertised: Option<Vec<&'static str>> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let result: Result<(), Error> = async {
        tell(&control, json!({"type":"camera","available":screen.is_some()})).await?;
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    let now_extras = extras.load(Ordering::Acquire);
                    let offered: Vec<&'static str> = SCOPES
                        .into_iter()
                        .filter(|scope| allows(*scope, now_extras))
                        .map(LiveScope::wire)
                        .collect();
                    if advertised.as_ref() != Some(&offered) {
                        tell(&control, json!({"type":"permission-options","scopes":offered})).await?;
                        advertised = Some(offered);
                    }
                    if prompt.as_ref().is_some_and(|p| Instant::now() >= p.deadline || !allows(p.scope, now_extras)) {
                        if let Some(p) = prompt.take() {
                            tell(&control, json!({"type":"permission-decision","id":p.id.to_string(),"approved":false})).await?;
                        }
                    }
                    if let Some(p) = prompt.as_mut() {
                        if p.dialog.as_ref().is_some_and(|dialog| dialog.is_finished()) {
                            let approved = matches!(p.dialog.take().expect("finished dialog").await, Ok(Ok(true)))
                                && allows(p.scope, extras.load(Ordering::Acquire))
                                && Instant::now() < p.deadline;
                            p.approved = approved;
                            tell(&control, json!({"type":"permission-decision","id":p.id.to_string(),"approved":approved})).await?;
                            if !approved {
                                prompt = None;
                            }
                        }
                    }
                }
                event = control.poll() => {
                    let Some(event) = event else { break };
                    let DataChannelEvent::OnMessage(message) = event else {
                        if matches!(event, DataChannelEvent::OnClose | DataChannelEvent::OnError) { break }
                        continue;
                    };
                    if !message.is_string || message.data.len() > 4096 { break }
                    let Ok(body) = serde_json::from_slice::<Value>(&message.data) else { break };
                    let id = body["id"].as_str().and_then(|id| uuid::Uuid::parse_str(id).ok());
                    match body["type"].as_str() {
                        Some("alive") => lease.store(epoch.elapsed().as_millis().max(1) as u64, Ordering::Release),
                        Some("stop") => break,
                        // Privacy mode (ADR 0068): the worker draws the dark panel; the local keyboard and mouse are
                        // blocked here, as the owner, where Windows allows it.
                        Some("block-input") => {
                            let on = body["on"].as_bool() == Some(true);
                            let done = crate::local_block::set(on);
                            note(&format!("local input {} ({})", if on { "blocked" } else { "released" }, if done { "ok" } else { "refused" }));
                        }
                        Some("permission-prompt") => {
                            let (Some(id), Some(scope)) = (id, LiveScope::parse(&body["scope"])) else { continue };
                            let Some(timeout_ms) = body["timeoutMs"].as_u64().filter(|ms| (1..=60_000).contains(ms)) else { continue };
                            if prompt.is_some() || !allows(scope, extras.load(Ordering::Acquire)) {
                                tell(&control, json!({"type":"permission-decision","id":id.to_string(),"approved":false})).await?;
                                continue;
                            }
                            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                            let open = Arc::new(AtomicBool::new(true));
                            let dialog_open = open.clone();
                            let controller = controller.clone();
                            let session = format!("S-{}", session.chars().take(4).collect::<String>().to_uppercase());
                            let dialog = tokio::task::spawn_blocking(move || {
                                crate::ui_bridge::request_live_permission(&controller, dialog_open, deadline, "", &session, scope.consent())
                            });
                            prompt = Some(Prompt { id, scope, deadline, open, dialog: Some(dialog), approved: false });
                        }
                        Some("permission-dismiss") if prompt.as_ref().is_some_and(|p| Some(p.id) == id) => prompt = None,
                        Some("permission-commit") if prompt.as_ref().is_some_and(|p| Some(p.id) == id && p.approved && Instant::now() < p.deadline) => {
                            if let Some(p) = prompt.take() {
                                if allows(p.scope, extras.load(Ordering::Acquire)) {
                                    apply_approved(p.scope, &extras, &drive_slot, &print_slot);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    drop(prompt);
    // Never leave the local keyboard and mouse blocked past this connection.
    crate::local_block::set(false);
    session_active.store(false, Ordering::Release);
    for worker in workers {
        let _ = tokio::time::timeout(Duration::from_secs(2), worker).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), sound).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), folder).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), terminal).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), ports).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), check).await;
    if let Some(camera) = camera {
        let _ = tokio::time::timeout(Duration::from_secs(3), camera).await;
    }
    result
}

/// One line in `%LOCALAPPDATA%\Beacon Remote\feature-relay.log` (decisions and errors only, never content); the file
/// is started afresh once it passes 64 KiB.
pub(crate) fn note(text: &str) {
    use std::io::Write;
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let folder = std::path::Path::new(&base).join("Beacon Remote");
    let _ = std::fs::create_dir_all(&folder);
    let path = folder.join("feature-relay.log");
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 64 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{seconds} {text}");
    }
}

/// The relay pipe for one console session: `\\.\pipe\beacon-remote-relay-<session>`.
pub fn pipe_name(session: u32) -> String {
    format!(r"\\.\pipe\beacon-remote-relay-{session}")
}

/// Whether a connecting process is the installed sign-in agent (under Program Files\Beacon Remote Sign-in).
pub fn is_signin_agent(image: &std::path::Path, program_files: &std::path::Path) -> bool {
    let root = program_files.join("Beacon Remote Sign-in");
    image.starts_with(&root)
        && image
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("beacon-remote-agent.exe"))
        && !image.components().any(|part| part.as_os_str() == "..")
}

/// Whether the client connected to `pipe` runs as LocalSystem. Impersonates it on this thread only long enough to read
/// its token's user, and always reverts.
#[cfg(windows)]
fn client_is_local_system(pipe: windows_sys::Win32::Foundation::HANDLE) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{
            GetTokenInformation, IsWellKnownSid, RevertToSelf, TokenUser, WinLocalSystemSid,
            TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            Pipes::ImpersonateNamedPipeClient,
            Threading::{GetCurrentThread, OpenThreadToken},
        },
    };
    if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
        return false;
    }
    let mut token = std::ptr::null_mut();
    let opened = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
    let reverted = unsafe { RevertToSelf() } != 0;
    if !reverted {
        // Never continue impersonating someone else.
        std::process::abort();
    }
    if opened == 0 {
        return false;
    }
    // TOKEN_USER plus its SID; u64 storage keeps it aligned.
    let mut buffer = [0u64; 16];
    let mut needed = 0u32;
    let read = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut needed,
        )
    };
    unsafe { CloseHandle(token) };
    if read == 0 {
        return false;
    }
    let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
    unsafe { IsWellKnownSid(user.User.Sid, WinLocalSystemSid) != 0 }
}

/// `beacon-remote-session feature-relay [--local-files] [--local-recording]`, started by the desktop host for the
/// console session: serves the one connection's features, one worker connection at a time. The pipe admits only
/// SYSTEM (its DACL), and the connecting process must be the installed sign-in agent.
#[cfg(windows)]
pub fn run() -> Result<(), Error> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
        },
        System::{
            Pipes::{
                CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
                PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let settings = || Settings {
        local_files: std::env::args().any(|arg| arg == "--local-files"),
        local_recording: std::env::args().any(|arg| arg == "--local-recording"),
    };
    let mut session = 0u32;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let program_files = std::path::PathBuf::from(
        std::env::var_os("ProgramW6432")
            .or_else(|| std::env::var_os("ProgramFiles"))
            .ok_or("Program Files unknown")?,
    );
    // Live permission questions go to the owner's host window on stdin/stdout, as a desktop session's do (ADR 0059);
    // started any other way, every question is declined.
    let link = Arc::new(AtomicBool::new(true));
    if crate::ui_bridge::connect_host(std::io::BufReader::new(std::io::stdin()), link.clone())
        .is_err()
    {
        crate::ui_bridge::connect_none(link);
        note("no host window: live permission requests will be declined");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let name = wide(&pipe_name(session));
    // Only SYSTEM may open it; protected from inherited entries.
    let sddl = wide("D:P(A;;GA;;;SY)");
    loop {
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // One instance at a time, created first by this process: nobody else can serve this name meanwhile.
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                &attributes,
            )
        };
        unsafe { LocalFree(descriptor) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = runtime.block_on(async {
            let pipe = unsafe {
                tokio::net::windows::named_pipe::NamedPipeServer::from_raw_handle(handle as _)
            }?;
            pipe.connect().await?;
            let mut client = 0u32;
            if unsafe { GetNamedPipeClientProcessId(handle, &mut client) } == 0 {
                return Err::<(), Error>("Relay client unknown".into());
            }
            // The client must be LocalSystem (checked on its own token at identification level, which needs no
            // privilege). The sign-in worker's process is hardened against this user, so its image path can only be
            // checked when it is readable; when it is, it must be the installed sign-in agent.
            if !client_is_local_system(handle) {
                note("refused a client that is not LocalSystem");
                return Err("Relay client is not the sign-in agent".into());
            }
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, client) };
            if !process.is_null() {
                let mut path = vec![0u16; 1024];
                let mut length = path.len() as u32;
                let read = unsafe {
                    QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length)
                };
                unsafe { CloseHandle(process) };
                let image =
                    std::path::PathBuf::from(String::from_utf16_lossy(&path[..length as usize]));
                if read != 0 && !is_signin_agent(&image, &program_files) {
                    note("refused a LocalSystem client that is not the sign-in agent");
                    return Err("Relay client is not the sign-in agent".into());
                }
            }
            note("serving the sign-in agent");
            serve(pipe, settings()).await
        });
        if let Err(error) = result {
            note(&format!("feature relay ended: {error}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_the_installed_signin_agent_may_connect() {
        let files = Path::new(r"C:\Program Files");
        assert!(is_signin_agent(
            Path::new(r"C:\Program Files\Beacon Remote Sign-in\76d6\abc\beacon-remote-agent.exe"),
            files
        ));
        for refused in [
            r"C:\Users\Ann\beacon-remote-agent.exe",
            r"C:\Program Files\Beacon Remote Sign-in\x\other.exe",
            r"C:\Program Files\Beacon Remote Sign-in\..\Evil\beacon-remote-agent.exe",
            r"C:\Program Files\Beacon Remote\beacon-remote-agent.exe",
        ] {
            assert!(!is_signin_agent(Path::new(refused), files), "{refused}");
        }
        assert_eq!(pipe_name(2), r"\\.\pipe\beacon-remote-relay-2");
    }

    /// Sound off and on, or another folder after the first: the viewer closes the lane and opens it again on the same
    /// connection, so its transport must outlive a close and end only with the relay.
    #[tokio::test]
    async fn sound_and_folder_lanes_can_open_again() {
        use beacon_remote_session::relay_wire::{write_frame, Kind};
        let (mut worker, owner) = tokio::io::duplex(1024);
        let mut lanes = relayed(owner, 2)
            .into_iter()
            .map(|lane| lane as Arc<dyn Channel>);
        // Without authority nothing is captured or mounted; only the lanes' own life is tested here.
        let authority = || crate::input_transport::Authority {
            last_activity: Arc::default(),
            session: "test".into(),
            display_id: None,
            deadline: None,
            epoch: Instant::now(),
            lease: Arc::default(),
            session_active: Arc::default(),
            peer_active: Arc::default(),
            connected: Arc::default(),
            viewer_generation: Arc::default(),
            generation: 1,
            end_session_on_input_loss: false,
            viewer_lost: Arc::default(),
            returns: false,
            waits_for_unlock: true,
        };
        let served = [
            crate::sound_transport::start(lanes.next().unwrap(), authority()),
            crate::folder_transport::start(lanes.next().unwrap(), authority()),
        ];
        for lane in 0..2 {
            for kind in [Kind::Open, Kind::Close] {
                write_frame(&mut worker, lane, kind, &[]).await.unwrap();
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(served.iter().all(|task| !task.is_finished()));
        drop(worker);
        for task in served {
            tokio::time::timeout(Duration::from_secs(3), task)
                .await
                .expect("the lane outlived the relay")
                .unwrap();
        }
    }

    /// The worker opens the files lane right after its start message, before any "alive": the files transport must
    /// still come up and say it is ready.
    #[tokio::test]
    async fn a_lane_opened_straight_after_start_comes_up() {
        use beacon_remote_session::relay_wire::{read_frame, write_frame, Kind};
        // The relay serves only in an unlocked session (not a service's).
        if !crate::capture::session_unlocked() {
            eprintln!("skipped: this session is not an unlocked one");
            return;
        }
        let (mut worker, owner) = tokio::io::duplex(64 * 1024);
        let served = tokio::spawn(serve(
            owner,
            Settings {
                local_files: true,
                local_recording: false,
            },
        ));
        let start = json!({"type":"start","session":"0f0e0d0c-0b0a-4908-8706-050403020100","controller":"Test"});
        write_frame(&mut worker, 0, Kind::Text, start.to_string().as_bytes())
            .await
            .unwrap();
        write_frame(&mut worker, 1, Kind::Open, &[]).await.unwrap();
        let ready = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let frame = read_frame(&mut worker).await.unwrap().expect("relay ended");
                if frame.channel == 1 && frame.kind == Kind::Text {
                    let body: Value = serde_json::from_slice(&frame.payload).unwrap();
                    if body["t"] == "ready" {
                        return body;
                    }
                }
            }
        })
        .await
        .expect("the files lane never said it was ready");
        assert_eq!(ready["files"], true);
        write_frame(&mut worker, 0, Kind::Text, br#"{"type":"stop"}"#)
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(3), served).await;
    }
}
