//! Separate administrator-installed Windows sign-in endpoint (ADR 0048).
//! Its scoped worker probes the active sign-in desktop. Media readiness stays
//! false until remaining integration and SYSTEM/device acceptance are complete.
use crate::self_removal::{delete, delete_if_empty, step_aside, ORDERED};
use crate::{
    availability::{self, known_folder, reject_reparse, secure_directory},
    credentials, load_identity, signin_files, signin_revoke, validate_server, HostError,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_service::{
    define_windows_service,
    service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType, UserEventCode,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::ConvertStringSidToSidW, GetTokenInformation, TokenElevation,
        TOKEN_ELEVATION, TOKEN_QUERY,
    },
    System::{
        RemoteDesktop::*,
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, WaitForSingleObject,
            PROCESS_SYNCHRONIZE,
        },
    },
    UI::Shell::{CommandLineToArgvW, FOLDERID_ProgramData, FOLDERID_ProgramFiles},
};
use zeroize::{Zeroize, Zeroizing};

const MAX_BINARY: usize = 256 * 1024 * 1024;
static MACHINE: OnceLock<String> = OnceLock::new();
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn name(machine: &str) -> String {
    format!("BeaconRemoteSignIn-{machine}")
}
fn valid_machine(machine: &str) -> Result<(), HostError> {
    let id = uuid::Uuid::parse_str(machine)?;
    if id.is_nil() || id.to_string() != machine {
        return Err("A canonical machine UUID is required".into());
    }
    Ok(())
}
fn valid_owner(owner: &str) -> Result<(), HostError> {
    if owner.len() > 184
        || !owner.starts_with("S-1-")
        || !owner
            .bytes()
            .all(|c| c == b'S' || c == b'-' || c.is_ascii_digit())
    {
        return Err("Invalid Windows owner SID".into());
    }
    let mut sid = null_mut();
    let value = wide(owner);
    if unsafe { ConvertStringSidToSidW(value.as_ptr(), &mut sid) } == 0 {
        return Err("Invalid Windows owner SID".into());
    }
    unsafe {
        LocalFree(sid);
    }
    Ok(())
}
fn elevated() -> Result<bool, HostError> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut needed = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            std::ptr::from_mut(&mut elevation).cast(),
            std::mem::size_of_val(&elevation) as u32,
            &mut needed,
        )
    };
    unsafe {
        CloseHandle(token);
    }
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(elevation.TokenIsElevated != 0)
}
fn require_admin() -> Result<(), HostError> {
    if !elevated()? {
        return Err(
            "Windows administrator setup is required for the separate sign-in endpoint".into(),
        );
    }
    Ok(())
}
fn roots() -> Result<(PathBuf, PathBuf), HostError> {
    Ok((
        known_folder(&FOLDERID_ProgramFiles)?.join("Beacon Remote Sign-in"),
        known_folder(&FOLDERID_ProgramData)?.join("BeaconRemoteSignIn"),
    ))
}
fn paths(machine: &str) -> Result<(PathBuf, PathBuf), HostError> {
    valid_machine(machine)?;
    let (programs, data) = roots()?;
    Ok((programs.join(machine), data.join(machine)))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MachineIdentity {
    version: u8,
    machine: String,
    server: String,
    owner_sid: String,
    secret: [u8; 32],
}
impl Drop for MachineIdentity {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicBinding {
    version: u8,
    machine: String,
    server: String,
    owner_sid: String,
    public_key: String,
}
fn read_binding(machine: &str) -> Result<PublicBinding, HostError> {
    let (root, _) = roots()?;
    signin_files::verify_directory(&root, availability::PUBLIC_ACL)?;
    let (programs, _) = paths(machine)?;
    signin_files::verify_directory(&programs, availability::PUBLIC_ACL)?;
    let binding: PublicBinding = serde_json::from_slice(&signin_files::read(
        &programs.join("public.json"),
        signin_files::PUBLIC_FILE,
        4096,
    )?)
    .map_err(|_| "Cannot read the sign-in public binding")?;
    if binding.version != 1
        || binding.machine != machine
        || validate_server(&binding.server)?.to_string() != binding.server
        || STANDARD.decode(&binding.public_key)?.len() != 32
    {
        return Err("Invalid sign-in public binding".into());
    }
    valid_owner(&binding.owner_sid)?;
    Ok(binding)
}
pub(crate) fn owner_of(machine: &str) -> Result<String, HostError> {
    Ok(read_binding(machine)?.owner_sid.clone())
}
pub(crate) fn worker_server(machine: &str) -> Result<reqwest::Url, HostError> {
    validate_server(&read_binding(machine)?.server)
}
fn private_identity(machine: &str) -> Result<MachineIdentity, HostError> {
    let (_, root) = roots()?;
    signin_files::verify_directory(&root, availability::PRIVATE_ACL)?;
    let (_, data) = paths(machine)?;
    signin_files::verify_directory(&data, availability::PRIVATE_ACL)?;
    let encrypted = signin_files::read(
        &data.join("identity.dpapi"),
        signin_files::PRIVATE_FILE,
        8192,
    )?;
    let bytes = Zeroizing::new(credentials::unprotect(&encrypted)?);
    let identity: MachineIdentity =
        serde_json::from_slice(&bytes).map_err(|_| "Cannot read the protected sign-in identity")?;
    if identity.version != 1
        || identity.machine != machine
        || validate_server(&identity.server)?.to_string() != identity.server
    {
        return Err("Invalid protected sign-in identity".into());
    }
    valid_owner(&identity.owner_sid)?;
    Ok(identity)
}
fn identity(machine: &str) -> Result<MachineIdentity, HostError> {
    let identity = private_identity(machine)?;
    let binding = read_binding(machine)?;
    if identity.version != 1
        || identity.machine != machine
        || identity.server != binding.server
        || identity.owner_sid != binding.owner_sid
        || STANDARD.encode(
            SigningKey::from_bytes(&identity.secret)
                .verifying_key()
                .as_bytes(),
        ) != binding.public_key
    {
        return Err("The protected sign-in identity does not match its public binding".into());
    }
    Ok(identity)
}
fn binary_hash(path: &Path) -> Result<String, HostError> {
    let bytes = signin_files::read(path, signin_files::PUBLIC_FILE, MAX_BINARY)?;
    Ok(hex_lower(&Sha256::digest(&bytes)))
}
/// Lower-case hex of a digest (the digest type no longer implements `LowerHex`).
fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}
fn version_name(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
/// Which check inside `validate_binary` ran last; a failing worker reports it in its exit status.
pub(crate) static VALIDATE_STEP: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);
fn validated(step: u32) {
    VALIDATE_STEP.store(step, Ordering::Relaxed);
}

pub(crate) fn validate_binary(machine: &str, executable: &Path) -> Result<(), HostError> {
    validated(1);
    let (root, _) = roots()?;
    validated(2);
    signin_files::verify_directory(&root, availability::PUBLIC_ACL)?;
    validated(3);
    let (programs, _) = paths(machine)?;
    validated(4);
    signin_files::verify_directory(&programs, availability::PUBLIC_ACL)?;
    validated(5);
    reject_reparse(executable)?;
    validated(6);
    let version = executable
        .parent()
        .ok_or("Missing sign-in binary version")?;
    let hash = version
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Invalid sign-in binary version")?;
    if executable.file_name().and_then(|name| name.to_str()) != Some("beacon-remote-agent.exe")
        || version.parent() != Some(programs.as_path())
        || !version_name(hash)
    {
        return Err("Service executable is outside the protected sign-in installation".into());
    }
    validated(7);
    signin_files::verify_directory(version, availability::PUBLIC_ACL)?;
    validated(8);
    if binary_hash(executable)? != hash {
        return Err("Sign-in service binary integrity check failed".into());
    }
    validated(9);
    Ok(())
}
fn command_parts(command: &Path) -> Result<Vec<String>, HostError> {
    let value = wide(&command.to_string_lossy());
    let mut count = 0;
    let args = unsafe { CommandLineToArgvW(value.as_ptr(), &mut count) };
    if args.is_null() {
        return Err("Cannot parse sign-in service configuration".into());
    }
    let result = (|| -> Result<Vec<String>, HostError> {
        if count != 3 {
            return Err("Unexpected sign-in service command".into());
        }
        let mut out = Vec::new();
        for arg in unsafe { std::slice::from_raw_parts(args, count as usize) } {
            let mut len = 0;
            unsafe {
                while *arg.add(len) != 0 {
                    len += 1;
                }
            }
            out.push(unsafe { String::from_utf16(std::slice::from_raw_parts(*arg, len))? });
        }
        Ok(out)
    })();
    unsafe {
        LocalFree(args.cast());
    }
    result
}
fn validate_service(service: &Service, machine: &str) -> Result<PathBuf, HostError> {
    signin_files::verify_service(service)?;
    let config = service.query_config()?;
    let system = config.account_name.as_deref().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.eq_ignore_ascii_case("LocalSystem")
            || name.eq_ignore_ascii_case("NT AUTHORITY\\SYSTEM")
    });
    if config.service_type != ServiceType::OWN_PROCESS || !system {
        return Err("Unexpected sign-in service identity/type; refusing to modify it".into());
    }
    let parts = command_parts(&config.executable_path)?;
    if parts[1] != "signin-service" || parts[2] != machine {
        return Err("Unexpected sign-in service command; refusing to modify it".into());
    }
    let binary = PathBuf::from(&parts[0]);
    validate_binary(machine, &binary)?;
    Ok(binary)
}

fn recovery_policy() -> ServiceFailureActions {
    let mut actions: Vec<_> = [5, 20, 60]
        .into_iter()
        .map(|seconds| ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(seconds),
        })
        .collect();
    // SCM repeats its final action. An explicit None prevents a restart loop.
    actions.push(ServiceAction {
        action_type: ServiceActionType::None,
        delay: Duration::ZERO,
    });
    ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: Some(OsString::new()),
        command: Some(OsString::new()),
        actions: Some(actions),
    }
}
fn recovery_matches(actual: &ServiceFailureActions, non_crash: bool) -> bool {
    let expected = recovery_policy();
    !non_crash
        && actual.reset_period == expected.reset_period
        && actual.actions == expected.actions
        && actual.command.as_ref().is_none_or(|value| value.is_empty())
        && actual
            .reboot_msg
            .as_ref()
            .is_none_or(|value| value.is_empty())
}
fn stopped_code(failed: bool, intentional: bool) -> u32 {
    // Stop/Disable must not trigger recovery even if an older SCM flag setting
    // remains effective until reboot or durable Disable persistence failed.
    u32::from(failed && !intentional)
}
fn matches_bundle(installed: &Path, bundle: &Path) -> Result<bool, HostError> {
    let version = installed
        .parent()
        .and_then(|path| path.file_name())
        .and_then(|value| value.to_str())
        .filter(|value| version_name(value))
        .ok_or("Invalid installed sign-in version")?;
    reject_reparse(bundle)?;
    let metadata = fs::metadata(bundle)?;
    if !metadata.is_file() || metadata.len() > MAX_BINARY as u64 {
        return Err("Invalid bundled sign-in binary".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(bundle)?
        .take(MAX_BINARY as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BINARY {
        return Err("Bundled sign-in binary exceeded its limit".into());
    }
    Ok(version == hex_lower(&Sha256::digest(bytes)))
}
fn stop(service: &Service) -> Result<(), HostError> {
    let initial = service.query_status()?;
    // Hold a process handle before asking SCM to stop it: SCM can report
    // Stopped while the process is still unwinding and mapping its executable.
    // This handle is wait-only; never terminate a PID obtained from SCM.
    let process = if initial.current_state != ServiceState::Stopped {
        match initial.process_id.filter(|pid| *pid != 0) {
            Some(pid) => {
                let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
                if handle.is_null() {
                    if service.query_status()?.current_state != ServiceState::Stopped {
                        return Err(
                            "Cannot observe sign-in service exit; installed files were preserved"
                                .into(),
                        );
                    }
                    None
                } else {
                    Some(unsafe { OwnedHandle::from_raw_handle(handle) })
                }
            }
            None => None,
        }
    } else {
        None
    };
    let current = service.query_status()?.current_state;
    if current != ServiceState::Stopped && current != ServiceState::StopPending {
        service.stop()?;
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    for _ in 0..150 {
        if service.query_status()?.current_state == ServiceState::Stopped {
            if let Some(process) = process {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if unsafe {
                    WaitForSingleObject(process.as_raw_handle(), remaining.as_millis() as u32)
                } != 0
                {
                    return Err("The sign-in service process has not exited; installed files were preserved".into());
                }
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("The sign-in service has not stopped; installed files were preserved".into())
}

fn install(machine: &str, server: &str, owner: &str, enable: bool) -> Result<(), HostError> {
    require_admin()?;
    valid_machine(machine)?;
    valid_owner(owner)?;
    let server = validate_server(server)?.to_string();
    let (program_root, data_root) = roots()?;
    secure_directory(&program_root, availability::PUBLIC_ACL)?;
    secure_directory(&data_root, availability::PRIVATE_ACL)?;
    let (programs, data) = paths(machine)?;
    secure_directory(&programs, availability::PUBLIC_ACL)?;
    secure_directory(&data, availability::PRIVATE_ACL)?;
    let _maintenance = signin_files::maintenance_lock(&data.join("maintenance.lock"))?;
    let state = data.join("identity.dpapi");
    let key = if state.exists() {
        // Repair may recreate a missing public manifest, but never replaces the
        // machine key or requires the paired user's DPAPI identity in the service.
        let identity = private_identity(machine)?;
        if identity.server != server || identity.owner_sid != owner {
            return Err("Sign-in endpoint belongs to a different server/owner".into());
        }
        identity
    } else {
        if programs.join("public.json").exists() {
            return Err("The sign-in private identity is missing; restore or explicitly re-enroll instead of replacing it".into());
        }
        let value = MachineIdentity {
            version: 1,
            machine: machine.into(),
            server: server.clone(),
            owner_sid: owner.into(),
            secret: SigningKey::generate(&mut rand::rng()).to_bytes(),
        };
        let serialized = Zeroizing::new(serde_json::to_vec(&value)?);
        signin_files::create(
            &state,
            &credentials::protect_machine(&serialized)?,
            signin_files::PRIVATE_FILE,
        )?;
        value
    };
    let binding = PublicBinding {
        version: 1,
        machine: machine.into(),
        server,
        owner_sid: owner.into(),
        public_key: STANDARD.encode(
            SigningKey::from_bytes(&key.secret)
                .verifying_key()
                .as_bytes(),
        ),
    };
    signin_files::create(
        &programs.join("public.json"),
        &serde_json::to_vec(&binding)?,
        signin_files::PUBLIC_FILE,
    )?;
    // The program that was approved, checked again here: it ran from a folder its Windows user can write to.
    let bytes = crate::elevation::Program::open(&std::env::current_exe()?)?.bytes(MAX_BINARY)?;
    let version = programs.join(hex_lower(&Sha256::digest(&bytes)));
    secure_directory(&version, availability::PUBLIC_ACL)?;
    let executable = version.join("beacon-remote-agent.exe");
    signin_files::create(&executable, &bytes, signin_files::PUBLIC_FILE)?;
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let info = ServiceInfo {
        name: name(machine).into(),
        display_name: format!("Beacon Remote sign-in endpoint ({})", &machine[..8]).into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: executable,
        launch_arguments: vec!["signin-service".into(), machine.into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let service = match manager.open_service(
        name(machine),
        ServiceAccess::QUERY_CONFIG
            | ServiceAccess::QUERY_STATUS
            | ServiceAccess::STOP
            | ServiceAccess::CHANGE_CONFIG
            | ServiceAccess::START
            | ServiceAccess::READ_CONTROL,
    ) {
        Ok(service) => {
            validate_service(&service, machine)?;
            // Keep queued SCM recovery from racing maintenance. A partial
            // repair remains disabled until its protected configuration is ready.
            let mut maintenance = info.clone();
            maintenance.start_type = ServiceStartType::Disabled;
            service.change_config(&maintenance)?;
            stop(&service)?;
            service
        }
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            let mut initial = info.clone();
            initial.start_type = ServiceStartType::OnDemand;
            let service = signin_files::with_administrator_owner(|| {
                Ok(manager.create_service(
                    &initial,
                    ServiceAccess::START
                        | ServiceAccess::QUERY_CONFIG
                        | ServiceAccess::CHANGE_CONFIG
                        | ServiceAccess::READ_CONTROL
                        | ServiceAccess::WRITE_DAC
                        | ServiceAccess::WRITE_OWNER,
                )?)
            })?;
            signin_files::protect_new_service(&service)?;
            validate_service(&service, machine)?;
            service
        }
        Err(error) => return Err(error.into()),
    };
    service.update_failure_actions(recovery_policy())?;
    service.set_failure_actions_on_non_crash_failures(false)?;
    if enable {
        // This elevated, explicit enable is separate from ordinary repair.
        // Existing service/process has stopped before clearing its latch.
        signin_revoke::reset(&programs.join("disabled.latch"))?;
        signin_revoke::enable(&programs.join("disabled.latch"))?;
    }
    service.change_config(&info)?;
    // The one setting outside Beacon's own folders: services may send Ctrl+Alt+Del, so the service can bring the
    // password prompt up from the lock-screen picture. Put back when the last installation goes.
    crate::sas_policy::allow_services(&data_root)?;
    // Wake & connect: the network cards may wake this computer on a magic packet (best effort, never fails setup).
    let _ = crate::network::enable_wake_on_magic_packet();
    // The viewer's camera, for Windows' camera service. Without it everything else still works, so it never fails setup.
    if let Err(error) = crate::camera_setup::install() {
        diag(machine, &format!("could not register the camera: {error}"));
    }
    service.start::<&str>(&[])?;
    // Nothing runs the earlier versions any more. One that is still held goes with the next update.
    let _ = remove_versions(&programs, Some(&version));
    Ok(())
}

/// Elevated or SYSTEM. Can be repeated: `public.json` goes last, so whatever an interrupted removal left is found again.
fn uninstall(machine: &str, owner: &str) -> Result<(), HostError> {
    require_admin()?;
    valid_machine(machine)?;
    valid_owner(owner)?;
    if read_binding(machine)?.owner_sid != owner {
        return Err("Sign-in installation belongs to a different Windows owner".into());
    }
    let (_, data) = paths(machine)?;
    secure_directory(&data, availability::PRIVATE_ACL)?;
    let maintenance = signin_files::maintenance_lock(&data.join("maintenance.lock"))?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(
        name(machine),
        ServiceAccess::QUERY_CONFIG
            | ServiceAccess::QUERY_STATUS
            | ServiceAccess::STOP
            | ServiceAccess::DELETE
            | ServiceAccess::READ_CONTROL,
    ) {
        Ok(service) => {
            validate_service(&service, machine)?;
            stop(&service)?;
            match service.delete() {
                // Already going, because it is removing itself or an earlier try got this far.
                Err(windows_service::Error::Winapi(error))
                    if error.raw_os_error() == Some(1072) => {}
                deleted => deleted?,
            }
        }
        // Not installed, or marked for deletion and only waiting for its process to end.
        Err(windows_service::Error::Winapi(error))
            if matches!(error.raw_os_error(), Some(1060 | 1072)) => {}
        Err(error) => return Err(error.into()),
    }
    let (programs, data) = roots()?;
    remove_files(&programs, &data, machine, Some(maintenance))?;
    restore_shared(false)
}

pub(crate) fn removal_complete(machine: &str) -> Result<bool, HostError> {
    let (programs, data) = paths(machine)?;
    if availability::service_exists(&name(machine))
        || programs.try_exists()?
        || data.try_exists()?
    {
        return Ok(false);
    }
    let (root, private) = roots()?;
    if others_installed(&root)? {
        return Ok(true);
    }
    Ok(!private.join(crate::sas_policy::RECORD).try_exists()?
        && crate::camera_setup::removed()?
        && beacon_remote_trust::withdrawal_complete().map_err(|e| e.to_string())?)
}

/// Whether anything of this computer's sign-in service is still installed.
pub(crate) fn installed(machine: &str) -> bool {
    paths(machine).is_ok_and(|(programs, _)| programs.join("public.json").exists())
}

/// Only the files setup and the service made, by name; anything else stays, with its folder. The private key first, the
/// public binding last.
fn remove_files(
    programs: &Path,
    data: &Path,
    machine: &str,
    maintenance: Option<OwnedHandle>,
) -> Result<(), HostError> {
    remove_private_files(&data.join(machine))?;
    remove_programs(&programs.join(machine), true)?;
    let private = data.join(machine);
    delete(&private.join(ORDERED))?;
    drop(maintenance);
    delete(&private.join("maintenance.lock"))?;
    delete_if_empty(&private)?;
    delete(&programs.join(machine).join("public.json"))?;
    delete_if_empty(&programs.join(machine))?;
    delete_if_empty(programs)
}
fn remove_private_files(private: &Path) -> Result<(), HostError> {
    delete(&private.join("identity.dpapi"))?;
    if !private.exists() {
        return Ok(());
    }
    reject_reparse(private)?;
    for entry in fs::read_dir(private)? {
        let entry = entry?;
        // The approved browsers go with the service whose key their approvals name (ADR 0078).
        if entry.file_name().to_str().is_some_and(|name| {
            matches!(
                private_state_name(name),
                PrivateState::Log | PrivateState::Viewer
            )
        }) {
            delete(&entry.path())?;
        }
    }
    Ok(())
}
/// Every version of the program, and the local switch. `running`: this one too.
fn remove_programs(programs: &Path, running: bool) -> Result<(), HostError> {
    if !programs.exists() {
        return Ok(());
    }
    reject_reparse(programs)?;
    let current = std::env::current_exe()?;
    if running {
        step_aside(programs)?;
    }
    remove_versions(programs, current.parent().filter(|_| !running))?;
    if running {
        for marker in ["enabled.marker", "disabled.latch", HOME_MARKER] {
            delete(&programs.join(marker))?;
        }
    }
    Ok(())
}

/// The service program's versions, each in a folder named after its content, except `keep`.
fn remove_versions(programs: &Path, keep: Option<&Path>) -> Result<(), HostError> {
    for entry in fs::read_dir(programs)? {
        let entry = entry?;
        let version = entry.path();
        if !entry.file_name().to_str().is_some_and(version_name) || keep == Some(&version) {
            continue;
        }
        delete(&version.join("beacon-remote-agent.exe"))?;
        delete_if_empty(&version)?;
    }
    Ok(())
}

/// When no sign-in installation of any Windows user is left on this computer: the Ctrl+Alt+Del policy as it was before
/// Beacon, no camera and, with `trust`, no trusted certificate. Tried again by a repeated removal.
fn restore_shared(trust: bool) -> Result<(), HostError> {
    let (program_root, data_root) = roots()?;
    if others_installed(&program_root)? {
        return Ok(());
    }
    crate::sas_policy::restore(&data_root)?;
    crate::camera_setup::remove()?;
    if trust && beacon_remote_trust::trusted() {
        beacon_remote_trust::withdraw_now().map_err(|error| error.to_string())?;
    }
    delete_if_empty(&data_root)
}
fn others_installed(program_root: &Path) -> Result<bool, HostError> {
    match fs::read_dir(program_root) {
        // One that cannot be read counts: it is not ours to undo for.
        Ok(entries) => {
            for entry in entries {
                // The binding goes last of all, so without it there are only leftovers.
                if entry?.path().join("public.json").try_exists()? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// This service, after a removal order was checked (ADR 0081). The rest of the installation first, and this service last,
/// so that until the end a restart finds the marker and carries on.
fn remove_self(machine: &str) -> Result<(), HostError> {
    let (programs, data) = roots()?;
    let private = data.join(machine);
    let maintenance = signin_files::maintenance_lock(&private.join("maintenance.lock"))?;
    availability::uninstall(machine)?;
    remove_private_files(&private)?;
    remove_programs(&programs.join(machine), false)?;
    if only_installation(&programs, machine)? {
        crate::sas_policy::restore(&data)?;
        crate::camera_setup::remove()?;
        // An owner order covers only this pairing. Leave older installations to local maintenance.
        if beacon_remote_trust::trusted() {
            beacon_remote_trust::withdraw_now().map_err(|error| error.to_string())?;
        }
    }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(name(machine), ServiceAccess::DELETE) {
        Ok(service) => match service.delete() {
            // Marked already, by an earlier try.
            Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1072) => (),
            deleted => deleted?,
        },
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => (),
        Err(error) => return Err(error.into()),
    }
    remove_files(&programs, &data, machine, Some(maintenance))?;
    delete_if_empty(&data)
}
fn only_installation(program_root: &Path, machine: &str) -> Result<bool, HostError> {
    for entry in fs::read_dir(program_root)? {
        let entry = entry?;
        if entry.file_name() != machine && entry.path().join("public.json").try_exists()? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// For the boot service, which got the removal order: this computer's sign-in service, if it is installed but not running
/// to get the order itself.
pub(crate) fn remove_if_stopped(machine: &str) -> Result<(), HostError> {
    if !installed(machine) {
        return Ok(());
    }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(name(machine), ServiceAccess::QUERY_STATUS) {
        // Switched off here, it runs but no longer speaks for the computer.
        Ok(service)
            if service.query_status()?.current_state != ServiceState::Stopped
                && !signin_revoke::blocked(&paths(machine)?.0.join("disabled.latch"))? =>
        {
            return Ok(())
        }
        Ok(_) => {}
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {}
        Err(error) => return Err(error.into()),
    }
    let owner = read_binding(machine)?.owner_sid;
    uninstall(machine, &owner)?;
    restore_shared(true)
}

#[derive(Debug, PartialEq, Eq)]
enum PrivateState {
    Secret,
    Log,
    Viewer,
    Unknown,
}
/// The empty file an administrator creates in the private folder to keep the picture on the graphics card (ADR 0071: a
/// step becomes the default only once it is measured on real computers).
pub(crate) const ON_CARD_SWITCH: &str = "picture-on-card";
/// What uninstall may find in a sign-in endpoint's private ProgramData folder.
fn private_state_name(name: &str) -> PrivateState {
    match name {
        "identity.dpapi" | "maintenance.lock" | ORDERED => PrivateState::Secret,
        "supervisor.log" | "supervisor.old.log" | ON_CARD_SWITCH | crate::removal::SERVER_KEY => {
            PrivateState::Log
        }
        name if beacon_remote_core::failures::FILES.contains(&name) => PrivateState::Log,
        name if crate::signin_viewers::is_state_name(name) => PrivateState::Viewer,
        _ => PrivateState::Unknown,
    }
}

fn elevate(
    action: &str,
    machine: &str,
    server: &str,
    owner: &str,
    viewer: Option<&str>,
) -> Result<(), HostError> {
    if !matches!(
        action,
        "signin-install"
            | "signin-install-enable"
            | "signin-uninstall"
            | "unattended-install"
            | "unattended-install-home"
            | "unattended-repair"
            | "viewer-approve"
            | "viewer-approve-person"
            | "home-only-on"
            | "home-only-off"
    ) {
        return Err("Unsupported sign-in setup action".into());
    }
    valid_machine(machine)?;
    valid_owner(owner)?;
    let server = validate_server(server)?.to_string();
    let mut line = format!("{action} {machine} \"{server}\" {owner}");
    if let Some(viewer) = viewer {
        crate::signin_viewers::key(viewer).ok_or("Invalid browser key")?;
        line.push(' ');
        line.push_str(viewer);
    }
    match crate::elevation::installed_agent()?.run_as_administrator(&line) {
        Some(true) => Ok(()),
        Some(false) => Err(
            "Sign-in endpoint setup did not complete; existing identities were preserved".into(),
        ),
        None => Err("Windows administrator setup was cancelled or unavailable".into()),
    }
}
/// Beside the service's program: connections only from this computer's own network (ADR 0109). Everybody may read it, and
/// only an administrator may set or clear it.
const HOME_MARKER: &str = "home.marker";
const HOME_ONLY: &[u8] = b"beacon-remote:own-network-only:v1\n";

/// Whether the installed service keeps to its own network. Anything but a clear "no" is a yes.
pub(crate) fn home_only_of(machine: &str) -> bool {
    paths(machine).map_or(true, |(programs, _)| {
        signin_revoke::present(&programs.join(HOME_MARKER)).unwrap_or(true)
    })
}
/// The same for the running service's own computer: its program lies in `<machine>\<version>`.
pub(crate) fn home_only() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.parent()?.join(HOME_MARKER)))
        .is_none_or(|marker| signin_revoke::present(&marker).unwrap_or(true))
}
/// Elevated.
fn write_home_only(machine: &str, owner: &str, on: bool) -> Result<(), HostError> {
    require_admin()?;
    valid_owner(owner)?;
    if read_binding(machine)?.owner_sid != owner {
        return Err("The sign-in service belongs to another Windows account".into());
    }
    let marker = paths(machine)?.0.join(HOME_MARKER);
    match (on, signin_revoke::present(&marker)?) {
        (true, false) => signin_files::create(&marker, HOME_ONLY, signin_files::PUBLIC_FILE),
        (false, true) => Ok(fs::remove_file(&marker)?),
        _ => Ok(()),
    }
}
/// Asks for the one administrator approval where the service is installed. False: it is not, and nothing was asked.
pub fn set_home_only(on: bool) -> Result<bool, HostError> {
    let user = load_identity()?;
    if !status()?.installed {
        return Ok(false);
    }
    elevate(
        if on { "home-only-on" } else { "home-only-off" },
        &user.machine_id,
        &user.server,
        &availability::current_sid()?,
        None,
    )?;
    Ok(true)
}

fn bind(public: Option<&str>) -> Result<(), HostError> {
    let user = load_identity()?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!(
        "beacon-remote:signin-binding:v1\n{}\n{timestamp}\n{nonce}\n{}",
        user.machine_id,
        public.unwrap_or("off")
    );
    let signature = STANDARD.encode(
        SigningKey::from_bytes(&user.secret_key)
            .sign(message.as_bytes())
            .to_bytes(),
    );
    let response = crate::client()?.post(validate_server(&user.server)?.join("/api/agent/signin-binding")?).json(&serde_json::json!({
        "version":1,"machineId":user.machine_id,"timestamp":timestamp,"nonce":nonce,"publicKey":public,"signature":signature })).send()?;
    if !response.status().is_success() {
        return Err(
            "The backend did not accept sign-in authority; no sign-in media is available".into(),
        );
    }
    Ok(())
}
/// A browser signed in to this computer's account, as the server lists it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountBrowser {
    viewer_key: String,
    label: String,
    /// What this computer last told the server; only decides what to ask about.
    approved: bool,
}
/// The owner's browsers, and those of people the owner allows administrator prompts (ADR 0097).
#[derive(Deserialize)]
struct AccountBrowsers {
    browsers: Vec<AccountBrowser>,
    #[serde(default)]
    people: Vec<AccountBrowser>,
}
fn account_browsers(user: &crate::Identity) -> Result<AccountBrowsers, HostError> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!(
        "beacon-remote:host-viewers:v1\n{}\n{timestamp}\n{nonce}",
        user.machine_id
    );
    let signature = STANDARD.encode(
        SigningKey::from_bytes(&user.secret_key)
            .sign(message.as_bytes())
            .to_bytes(),
    );
    let response = crate::client()?
        .post(validate_server(&user.server)?.join("/api/agent/browsers")?)
        .json(
            &serde_json::json!({"version":1,"machineId":user.machine_id,"timestamp":timestamp,
            "nonce":nonce,"signature":signature}),
        )
        .send()?;
    if !response.status().is_success() {
        return Err("Your browsers could not be listed. Try again".into());
    }
    let mut body = Vec::new();
    response.take(32_769).read_to_end(&mut body)?;
    if body.len() > 32_768 {
        return Err("Your browsers could not be listed. Try again".into());
    }
    Ok(serde_json::from_slice(&body)?)
}
/// Asks the person about each browser not approved here yet, newest first, until they pick one.
fn choose_browser(browsers: &[AccountBrowser], ask: impl Fn(&str, &str) -> bool) -> Option<String> {
    browsers
        .iter()
        .filter(|browser| !browser.approved)
        .filter_map(|browser| Some((browser, crate::signin_viewers::key(&browser.viewer_key)?)))
        .take(5)
        .find(|(browser, key)| {
            // The name is only what that browser called itself; the code is what counts.
            let label: String = browser
                .label
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            ask(
                &label,
                &beacon_remote_core::peer_identity::key_fingerprint(key),
            )
        })
        .map(|(browser, _)| browser.viewer_key.clone())
}
fn ask_about_browser(window: isize) -> impl Fn(&str, &str) -> bool {
    move |label, code| {
        crate::question::ask_from(
            window,
            "Is this your browser?",
            &format!("{label}\n\n{code}\n\nApprove it only if that browser shows the same code. It can then connect without asking.\n\nWindows asks for administrator approval next."),
            "Approve",
            "Not this one",
        )
    }
}
fn ask_about_person(window: isize) -> impl Fn(&str, &str) -> bool {
    move |label, code| {
        crate::question::ask_from(
            window,
            "Let this person in as an administrator?",
            &format!("{label}\n\n{code}\n\nApprove it only if they read you the same code. They can then do everything you can on this computer.\n\nWindows asks for administrator approval next."),
            "Approve",
            "Not this one",
        )
    }
}
/// Approves one more browser at this computer (ADR 0078). `window` is where the question appears.
pub fn approve_browser(window: isize) -> Result<(), HostError> {
    let user = load_identity()?;
    let owner = availability::current_sid()?;
    let AccountBrowsers { browsers, people } = account_browsers(&user)?;
    if browsers
        .iter()
        .chain(&people)
        .all(|browser| browser.approved)
    {
        return Err("No new browser is waiting. Sign in to Beacon Remote in the new browser and choose this computer first".into());
    }
    let (action, viewer) = choose_browser(&browsers, ask_about_browser(window))
        .map(|viewer| ("viewer-approve", viewer))
        .or_else(|| {
            choose_browser(&people, ask_about_person(window))
                .map(|viewer| ("viewer-approve-person", viewer))
        })
        .ok_or("No browser was approved")?;
    elevate(
        action,
        &user.machine_id,
        &user.server,
        &owner,
        Some(&viewer),
    )
}
/// Elevated: puts one browser on this computer's list. The service reads the list again before it is next used.
fn approve_elevated(
    machine: &str,
    server: &str,
    owner: &str,
    viewer: &str,
    person: bool,
) -> Result<(), HostError> {
    require_admin()?;
    valid_machine(machine)?;
    valid_owner(owner)?;
    let viewer = crate::signin_viewers::key(viewer).ok_or("Invalid browser key")?;
    let binding = read_binding(machine)?;
    if binding.owner_sid != owner || binding.server != validate_server(server)?.to_string() {
        return Err("Sign-in endpoint belongs to a different server/owner".into());
    }
    let identity = private_identity(machine)?;
    let data = paths(machine)?.1;
    let _maintenance = signin_files::maintenance_lock(&data.join("maintenance.lock"))?;
    let mut viewers = crate::signin_viewers::Viewers::open(
        &data,
        &beacon_remote_core::peer_identity::public_key_text(&SigningKey::from_bytes(
            &identity.secret,
        )),
    )?;
    if person {
        viewers.add_person(viewer)
    } else {
        viewers.add_local(viewer)
    }
}
/// `window` is where the person is asked which browser to approve first; without one, none is.
pub fn setup(window: Option<isize>) -> Result<(), HostError> {
    let user = load_identity()?;
    let policy = crate::local_access();
    if !policy.trusted || !policy.allow_control {
        return Err(
            "Enable unattended owner control locally before setting up sign-in access".into(),
        );
    }
    let owner = availability::current_sid()?;
    // One administrator approval sets up both services unattended access needs: boot status before sign-in, and
    // sign-in access itself.
    // The same approval lets in the browser the person is using (ADR 0078). Without one, setup still completes and the
    // browser asks for its approval when it first connects.
    let viewer = window.and_then(|window| {
        choose_browser(
            &account_browsers(&user)
                .map(|listed| listed.browsers)
                .unwrap_or_default(),
            ask_about_browser(window),
        )
    });
    elevate(
        if policy.home_only {
            "unattended-install-home"
        } else {
            "unattended-install"
        },
        &user.machine_id,
        &user.server,
        &owner,
        viewer.as_deref(),
    )?;
    finish_unattended()
}

/// The signed-in user's half of unattended setup, after the elevated half installed both services for this pairing
/// and this Windows user: tells the server the sign-in endpoint's key and finishes boot status. Also run on its own
/// (`unattended-finish`) when an administrator installed the services separately, for example by a deployment tool
/// for a standard account that cannot approve the administrator prompt itself. Grants nothing new: it only binds
/// services that already belong to this user and pairing.
pub fn finish_unattended() -> Result<(), HostError> {
    let user = load_identity()?;
    let owner = availability::current_sid()?;
    let binding = read_binding(&user.machine_id)?;
    if binding.owner_sid != owner || binding.server != validate_server(&user.server)?.to_string() {
        return Err("The new sign-in binding does not match this pairing".into());
    }
    if crate::local_access().home_only && !home_only_of(&user.machine_id) {
        return Err(
            "This computer is set to its own network only. Set up sign-in access in Beacon Remote."
                .into(),
        );
    }
    // Turned off at this computer: it would refuse everybody, whatever the website says.
    if signin_revoke::blocked(&paths(&user.machine_id)?.0.join("disabled.latch"))? {
        return Err("Sign-in access is turned off here. Turn it on in Beacon Remote.".into());
    }
    bind(Some(&binding.public_key))?;
    availability::finish_setup()
}

/// Not elevated: asks Windows once for administrator approval and runs `cleanup-all` for this Windows user.
pub fn cleanup_local() -> Result<(), HostError> {
    let owner = availability::current_sid()?;
    valid_owner(&owner)?;
    let installed = crate::elevation::installed_agent()?;
    // The copy only administrators can change, when it is this same version; otherwise the installed one, held
    // unchangeable and checked. Neither ever starts another program from a folder the user can write to.
    let program = match protected_agent(&owner, installed) {
        Ok(program) | Err(program) => program,
    };
    match program.run_as_administrator(&format!("cleanup-all {owner}")) {
        Some(true) => Ok(()),
        Some(false) => {
            Err("Some Beacon Remote services could not be removed; run uninstall again".into())
        }
        // The uninstaller tells "nothing happened" from "it did not finish" by this code.
        None => std::process::exit(NOT_APPROVED),
    }
}
/// Windows' own code for "the operation was cancelled by the user".
const NOT_APPROVED: i32 = 1223;

/// This user's protected copy of the installed agent, if there is one of exactly the same version.
fn protected_agent(
    owner: &str,
    mut installed: crate::elevation::Program,
) -> Result<crate::elevation::Program, crate::elevation::Program> {
    let find = |installed: &mut crate::elevation::Program| -> Option<crate::elevation::Program> {
        let version = hex_lower(&Sha256::digest(installed.bytes(MAX_BINARY).ok()?));
        fs::read_dir(roots().ok()?.0)
            .ok()?
            .flatten()
            .find_map(|entry| {
                let machine = entry.file_name().to_str()?.to_owned();
                let binding = read_binding(&machine).ok()?;
                let path = entry.path().join(&version).join(crate::elevation::AGENT);
                (binding.owner_sid == owner && path.is_file()).then_some(())?;
                validate_binary(&machine, &path).ok()?;
                crate::elevation::Program::open_protected(&path).ok()
            })
    };
    find(&mut installed).ok_or(installed)
}

/// Elevated: lets Windows trust Beacon Remote's own certificate, in the same administrator approval as the services
/// (ADR 0035). This program carries the certificate and checks its fingerprint. Access works without it, so a failure, or
/// a build without a certificate, stops nothing.
fn trust_certificate() {
    if require_admin().is_ok() {
        let _ = beacon_remote_trust::trust_now();
    }
}

fn machines(root: &Path) -> Vec<String> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|machine| valid_machine(machine).is_ok())
        .collect()
}

/// Files with no installation, service or private identity belong to nothing any more: an interrupted removal left them,
/// or one by a version before ADR 0081. The identity is the first thing setup writes, so none is of a setup under way.
fn remove_abandoned(programs: &Path, data: &Path) -> Vec<String> {
    let mut found = machines(programs);
    found.extend(machines(data));
    found.sort();
    found.dedup();
    let mut problems = Vec::new();
    for machine in found {
        if !installed(&machine)
            && !data.join(&machine).join("identity.dpapi").exists()
            && !availability::service_exists(&name(&machine))
        {
            if let Err(error) = remove_files(programs, data, &machine, None) {
                problems.push(format!("sign-in {machine}: {error}"));
            }
        }
    }
    problems
}

/// Elevated: removes every sign-in and boot install that belongs to `owner`, old pairings and what an interrupted removal
/// left included. Other Windows users' installs are never touched, and neither is what they share (the certificate, the
/// camera, the Ctrl+Alt+Del policy) while they have one.
fn cleanup_all(owner: &str) -> Result<(), HostError> {
    require_admin()?;
    valid_owner(owner)?;
    let mut problems = Vec::new();
    let (programs, data) = roots()?;
    for machine in machines(&programs) {
        if !installed(&machine) {
            continue;
        }
        match read_binding(&machine) {
            Ok(binding) if binding.owner_sid == owner => {
                if let Err(error) = uninstall(&machine, owner) {
                    problems.push(format!("sign-in {machine}: {error}"));
                }
            }
            Ok(_) => {}
            Err(error) => problems.push(format!("sign-in {machine}: {error}")),
        }
    }
    // Files without their installation, from a removal that was interrupted. The private identity says whose they were.
    for machine in machines(&data) {
        if !installed(&machine)
            && !availability::service_exists(&name(&machine))
            && private_identity(&machine).is_ok_and(|identity| identity.owner_sid == owner)
        {
            if let Err(error) = remove_files(&programs, &data, &machine, None) {
                problems.push(format!("sign-in {machine}: {error}"));
            }
        }
    }
    problems.extend(remove_abandoned(&programs, &data));
    problems.extend(availability::uninstall_owned(owner));
    if let Err(error) = restore_shared(true) {
        problems.push(error.to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; ").into())
    }
}

/// Repair preserves the durable Disable marker and existing backend binding.
/// It never re-enables access; that requires the separate explicit setup action.
pub fn repair() -> Result<(), HostError> {
    if !status()?.installed {
        return Err("Set up sign-in access before repairing its service".into());
    }
    let user = load_identity()?;
    let owner = availability::current_sid()?;
    let binding = read_binding(&user.machine_id)?;
    if binding.owner_sid != owner || binding.server != validate_server(&user.server)?.to_string() {
        return Err("The sign-in binding does not match this pairing".into());
    }
    // The same single approval also brings the boot status service up to this build (or installs it if missing).
    elevate(
        "unattended-repair",
        &user.machine_id,
        &user.server,
        &owner,
        None,
    )?;
    availability::finish_setup()
}

/// One-way local disable, independent of backend reachability and UAC. SCM
/// validates the caller's INTERACTIVE/SYSTEM rights; this never raises access.
pub fn disable() -> Result<(), HostError> {
    if !crate::is_paired() {
        return Ok(());
    }
    let local = disable_machine(&load_identity()?.machine_id);
    // The service may already be stopped. Its owning user can also lower the
    // backend binding, after local teardown, without waiting to confirm locally.
    // Network failure never changes the local outcome or re-enables anything.
    let _ = bind(None);
    local
}
fn disable_machine(machine: &str) -> Result<(), HostError> {
    let (programs, _) = paths(machine)?;
    reject_reparse(&programs)?;
    if !programs.exists() {
        return Ok(());
    }
    read_binding(machine)?;
    let removed = request_disable(machine);
    // Removing this fixed non-secret marker is one-way under the protected
    // directory ACL and works even while SCM/the supervisor is stopped.
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = match manager.open_service(
        name(machine),
        ServiceAccess::QUERY_CONFIG
            | ServiceAccess::QUERY_STATUS
            | ServiceAccess::READ_CONTROL
            | ServiceAccess::USER_DEFINED_CONTROL,
    ) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            return removed
        }
        Err(error) => return Err(error.into()),
    };
    validate_service(&service, machine)?;
    if service.query_status()?.current_state != ServiceState::Running {
        return removed;
    }
    service.notify(UserEventCode::from_raw(signin_revoke::REQUEST)?)?;
    // REQUEST merely queues work. CONFIRM succeeds only after worker teardown
    // and a successful durable flush, not after seeing a partially written file.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match service.notify(UserEventCode::from_raw(signin_revoke::CONFIRM)?) {
            Ok(_) => return Ok(()),
            Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(997) => (),
            Err(error) => return Err(error.into()),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Persistent sign-in disable could not be confirmed; administrator removal is needed".into())
}
pub(crate) fn request_disable(machine: &str) -> Result<(), HostError> {
    valid_machine(machine)?;
    read_binding(machine)?;
    signin_revoke::remove_enable(&paths(machine)?.0.join("disabled.latch"))
}
pub fn remove() -> Result<(), HostError> {
    if !crate::is_paired() {
        return Ok(());
    }
    let user = load_identity()?;
    let (programs, _) = paths(&user.machine_id)?;
    reject_reparse(&programs)?;
    if !programs.exists() {
        return Ok(());
    }
    // Stop locally before any network wait or administrator prompt. Even if
    // durable disable cannot be confirmed, still allow administrator cleanup.
    let _ = disable_machine(&user.machine_id);
    let _ = bind(None);
    elevate(
        "signin-uninstall",
        &user.machine_id,
        &user.server,
        &availability::current_sid()?,
        None,
    )
}
pub fn remove_for_user(interactive: bool) -> Result<(), HostError> {
    let (root, _) = roots()?;
    reject_reparse(&root)?;
    if !root.exists() {
        return Ok(());
    }
    let owner = availability::current_sid()?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        reject_reparse(&entry.path())?;
        let machine = entry.file_name().to_string_lossy().into_owned();
        if valid_machine(&machine).is_err() {
            return Err(
                "Unexpected sign-in installation directory; cleanup was not attempted".into(),
            );
        }
        let binding = read_binding(&machine)?;
        if binding.owner_sid != owner {
            continue;
        }
        let _ = disable_machine(&machine);
        if !interactive {
            return Err("Installed sign-in access needs an interactive uninstall with Windows administrator approval".into());
        }
        elevate("signin-uninstall", &machine, &binding.server, &owner, None)?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub installed: bool,
    pub automatic: bool,
    pub running: bool,
    pub locally_disabled: bool,
    pub media_ready: bool,
    pub media_supported: bool,
    pub service_matches_build: Option<bool>,
    pub recovery_configured: bool,
}
impl Status {
    /// None means comparison is unavailable, never a healthy version claim.
    pub fn needs_repair(&self) -> Option<bool> {
        if !self.installed {
            Some(false)
        } else if self.service_matches_build == Some(false) || !self.recovery_configured {
            Some(true)
        } else {
            self.service_matches_build.map(|_| false)
        }
    }
}
pub fn status() -> Result<Status, HostError> {
    let absent = || Status {
        installed: false,
        automatic: false,
        running: false,
        locally_disabled: false,
        media_ready: false,
        media_supported: cfg!(feature = "signin-media"),
        service_matches_build: None,
        recovery_configured: false,
    };
    if !crate::is_paired() {
        return Ok(absent());
    }
    let user = load_identity()?;
    let (programs, _) = paths(&user.machine_id)?;
    reject_reparse(&programs)?;
    if !programs.exists() {
        return Ok(absent());
    }
    let binding = read_binding(&user.machine_id)?;
    if binding.owner_sid != availability::current_sid()?
        || binding.server != validate_server(&user.server)?.to_string()
    {
        return Err("Sign-in endpoint belongs to a different pairing".into());
    }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(
        name(&user.machine_id),
        ServiceAccess::QUERY_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::READ_CONTROL,
    ) {
        Ok(service) => {
            let installed = validate_service(&service, &user.machine_id)?;
            let bundle = std::env::current_exe()?.with_file_name("beacon-remote-agent.exe");
            let service_matches_build = matches_bundle(&installed, &bundle).ok();
            let recovery_configured = service
                .get_failure_actions()
                .ok()
                .zip(service.get_failure_actions_on_non_crash_failures().ok())
                .is_some_and(|(policy, non_crash)| recovery_matches(&policy, non_crash));
            Ok(Status {
                installed: true,
                automatic: service.query_config()?.start_type == ServiceStartType::AutoStart,
                running: service.query_status()?.current_state == ServiceState::Running,
                locally_disabled: signin_revoke::blocked(&programs.join("disabled.latch"))?,
                media_ready: false,
                media_supported: cfg!(feature = "signin-media"),
                service_matches_build,
                recovery_configured,
            })
        }
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            Ok(absent())
        }
        Err(error) => Err(error.into()),
    }
}

/// What the server said about a viewer waiting for the password prompt on this locked console.
#[derive(Debug, PartialEq, Eq)]
enum Wake {
    Requested,
    No,
    /// The server could not be reached (restarting, network blip): ask again soon.
    Unreachable,
    /// An older server without the route: ask again much later.
    NoRoute,
}
/// The console the wake listener should ask about (0: none), set by the service loop on every pass.
static WAKE_LISTEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The console a viewer's wake request was heard for (0: none), taken by the service loop.
static WAKE_HEARD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// How long the server may hold one wake poll (a long poll): a viewer's Connect reaches this computer at once, with
/// one request every few seconds instead of one or two a second.
const WAKE_HOLD_MS: u64 = 15_000;

/// Listens for viewers' wake requests on its own thread, so the service loop never waits on the network for them.
/// Detached: a held poll must not delay the service stopping (the process ends with it).
fn start_wake_listener(
    server: reqwest::Url,
    machine: String,
    key: SigningKey,
    stop: Arc<AtomicBool>,
) -> Result<(), HostError> {
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(WAKE_HOLD_MS + 5000))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    std::thread::Builder::new()
        .name("wake-listener".into())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                let console = WAKE_LISTEN.load(Ordering::Acquire);
                if console == 0 {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let asked = Instant::now();
                match wake_requested(&http, &server, &machine, &key, console, WAKE_HOLD_MS) {
                    Wake::Requested => WAKE_HEARD.store(console, Ordering::Release),
                    Wake::NoRoute => std::thread::sleep(Duration::from_secs(60)),
                    // A restarting server or a network blip must not hold a viewer's Connect for long.
                    Wake::Unreachable => std::thread::sleep(Duration::from_secs(2)),
                    // An answer that came at once (a server without long polls, or a request for another console):
                    // pace the next ask as the old once-a-second poll did.
                    Wake::No => {
                        if let Some(rest) = Duration::from_millis(500).checked_sub(asked.elapsed())
                        {
                            std::thread::sleep(rest);
                        }
                    }
                }
            }
        })?;
    Ok(())
}

fn wake_requested(
    http: &reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
    console: u32,
    wait_millis: u64,
) -> Wake {
    let Ok(timestamp) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return Wake::No;
    };
    let timestamp = timestamp.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = wake_message(machine, timestamp, &nonce, console);
    let Ok(url) = server.join("/api/signin/wake") else {
        return Wake::NoRoute;
    };
    let Ok(response) = http
        .post(url)
        .json(&serde_json::json!({
            "version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,"consoleSessionId":console,
            "waitMillis":wait_millis,
            "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes())
        }))
        .send()
    else {
        return Wake::Unreachable;
    };
    if response.status().as_u16() == 404 {
        return Wake::NoRoute;
    }
    if !response.status().is_success() {
        return Wake::No;
    }
    let mut bytes = Vec::new();
    if response.take(4097).read_to_end(&mut bytes).is_err() {
        return Wake::Unreachable;
    }
    if wake_answer(&bytes) {
        Wake::Requested
    } else {
        Wake::No
    }
}
fn wake_message(machine: &str, timestamp: u64, nonce: &str, console: u32) -> String {
    format!("beacon-remote:signin-wake:v1\n{machine}\n{timestamp}\n{nonce}\n{console}")
}
fn wake_answer(bytes: &[u8]) -> bool {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Answer {
        wake: bool,
    }
    bytes.len() <= 4096 && serde_json::from_slice::<Answer>(bytes).is_ok_and(|answer| answer.wake)
}
/// Asks only whether this computer is to be removed: reports no worker and no console state, and takes nothing else from
/// the answer.
fn removal_ordered(
    http: &reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
    instance: &str,
    server_key: Option<&[u8; 32]>,
) -> bool {
    let console = console().map_or(1, |(console, _)| console);
    let Ok(timestamp) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return false;
    };
    let timestamp = timestamp.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!("beacon-remote:signin-heartbeat:v2\n{machine}\n{timestamp}\n{nonce}\n{instance}\n{console}\nunavailable\nunavailable\noff");
    let Ok(url) = server.join("/api/signin/heartbeat") else {
        return false;
    };
    let response = http.post(url).json(&serde_json::json!({"version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,
        "instanceId":instance,"consoleSessionId":console,"state":"unavailable","workerReady":false,"workerPublicKey":null,
        "signature":STANDARD.encode(key.sign(message.as_bytes()).to_bytes())})).send();
    let asked = crate::removal::Asked {
        server,
        component: crate::removal::Component::Signin,
        machine,
        key: &key.verifying_key(),
        nonce: &nonce,
        server_key,
    };
    response
        .ok()
        .and_then(crate::removal::read_answer)
        .is_some_and(|answer| asked.ordered(&answer))
}

fn send_local_disable(
    http: &reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
) -> Result<(), HostError> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!("beacon-remote:signin-disable:v1\n{machine}\n{timestamp}\n{nonce}");
    let response = http
        .post(server.join("/api/signin/disable")?)
        .json(&serde_json::json!({
            "version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,
            "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes())
        }))
        .send()?;
    if !response.status().is_success() {
        return Err("Backend Disable was not acknowledged".into());
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Ack {
        ok: bool,
    }
    let mut bytes = Vec::new();
    response.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 || !serde_json::from_slice::<Ack>(&bytes).is_ok_and(|ack| ack.ok) {
        return Err("Backend Disable acknowledgement was invalid".into());
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HeartbeatAck {
    ok: bool,
    /// Absent when the reply says nothing about media (no ready worker): the last known answer stands.
    #[serde(default)]
    media_enabled: Option<bool>,
    /// ADR 0068: the backend lets a worker continue onto the owner's desktop.
    #[serde(default)]
    console_continuity: bool,
}
#[cfg(test)]
fn heartbeat_ack(bytes: &[u8]) -> Option<bool> {
    heartbeat_reply(bytes).map(|(media, _)| media.unwrap_or(false))
}
/// The acknowledged reply: (media allowed, console continuity allowed).
fn heartbeat_reply(bytes: &[u8]) -> Option<(Option<bool>, Option<bool>)> {
    if bytes.len() > 4096 {
        return None;
    }
    serde_json::from_slice::<HeartbeatAck>(bytes)
        .ok()
        .filter(|ack| ack.ok)
        .map(|ack| {
            (
                ack.media_enabled,
                // Said only with media (or, from a continuity backend, always): otherwise unknown.
                ack.media_enabled
                    .map(|media| media && ack.console_continuity)
                    .or(ack.console_continuity.then_some(true)),
            )
        })
}
fn signed_in_console(info: &WTSINFOEXW, session: u32) -> bool {
    info.Level == 1
        && unsafe {
            let state = &info.Data.WTSInfoExLevel1;
            state.SessionId == session
                && state.SessionFlags == 1
                && state.SessionState == windows_sys::Win32::System::RemoteDesktop::WTSActive
                && state.UserName[0] != 0
        }
}
fn console() -> Option<(u32, &'static str)> {
    let session =
        unsafe { windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId() };
    if session == 0 || session == u32::MAX {
        return None;
    }
    let mut buffer = null_mut();
    let mut length = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            null_mut(),
            session,
            WTSSessionInfoEx,
            &mut buffer,
            &mut length,
        )
    } == 0
    {
        return Some((session, "unavailable"));
    }
    let state = if length as usize >= std::mem::size_of::<WTSINFOEXW>() {
        let info = unsafe { &*buffer.cast::<WTSINFOEXW>() };
        if signed_in_console(info, session) {
            "signed-in"
        } else {
            "unavailable"
        }
    } else {
        "unavailable"
    };
    unsafe {
        WTSFreeMemory(buffer.cast());
    }
    Some((session, state))
}
/// Retires the worker's lease for a desktop handoff and keeps it in `pending`; [`offer_handoff`] offers it on this and
/// every later supervisor pass once the same console is signed in. Signing in takes longer than a moment (the welcome
/// screen, a profile load), and a handoff that gave up early left the viewer with an ended sign-in view although the
/// person was signed in.
fn attempt_handoff(
    active: &mut crate::signin_worker::Worker,
    pending: &mut Option<(crate::signin_worker::RetiredLease, Instant)>,
    machine: &str,
    continuity: bool,
) {
    // One connection (ADR 0068): nothing is handed to a second connection; the worker is only retired cleanly, and
    // the viewer reconnects the same way (wake or attach).
    if continuity {
        if !active.retire() {
            diag(
                machine,
                &format!("worker retired: {}", active.retire_detail),
            );
        }
        return;
    }
    match active.retire_for_handoff() {
        Some(retired) => *pending = Some((retired, Instant::now())),
        None => diag(
            machine,
            &format!("no desktop handoff: {}", active.retire_detail),
        ),
    }
}

/// What a pending handoff does on this pass.
#[derive(Debug, PartialEq, Eq)]
enum HandoffStep {
    /// The same console is signed in: offer the desktop now.
    Offer,
    /// Still signing in: look again on the next pass.
    Wait,
    /// Another session took the console, or the lease ran out: drop it.
    Abandon,
}
fn handoff_step(
    console_now: Option<(u32, &str)>,
    retired_console: u32,
    expired: bool,
) -> HandoffStep {
    if expired {
        return HandoffStep::Abandon;
    }
    match console_now {
        Some((session, "signed-in")) if session == retired_console => HandoffStep::Offer,
        Some((session, _)) if session != retired_console => HandoffStep::Abandon,
        _ => HandoffStep::Wait,
    }
}

/// Offers a pending handoff once its console is signed in, keeps it while signing in is still under way, and drops
/// it if the console changed hands, the lease ran out, or Disable/revoke is pending. Never waits.
fn offer_handoff(
    pending: &mut Option<(crate::signin_worker::RetiredLease, Instant)>,
    http: &reqwest::blocking::Client,
    server: &reqwest::Url,
    machine: &str,
    key: &SigningKey,
    cancel: &AtomicBool,
    revoke: &signin_revoke::LocalRevoke,
) -> Result<(), HostError> {
    let Some((retired, since)) = pending.as_ref() else {
        return Ok(());
    };
    if cancel.load(Ordering::Acquire) || revoke.pending()? {
        *pending = None;
        return Ok(());
    }
    // Signing in normally finishes in a few seconds; a wrong password leaves the console locked. Heartbeats wait
    // while a handoff is pending (they would report the console as signed in before the offer and the server would
    // refuse it), so a handoff that is not ready within 10 seconds is dropped.
    let expired = crate::signin_scope::tick() >= retired.deadline
        // Inside the server's 15-second freshness window for the endpoint (heartbeats wait while this is pending).
        || since.elapsed() >= Duration::from_secs(10);
    match handoff_step(console(), retired.console, expired) {
        HandoffStep::Wait => {
            std::thread::sleep(Duration::from_millis(50));
            Ok(())
        }
        HandoffStep::Abandon => {
            diag(
                machine,
                "desktop handoff dropped: the lease ended or another session took the console",
            );
            *pending = None;
            Ok(())
        }
        HandoffStep::Offer => {
            let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
            let nonce = uuid::Uuid::new_v4().to_string();
            let message = format!(
                "beacon-remote:signin-handoff:v1
{machine}
{timestamp}
{nonce}
{}
{}
{}",
                retired.lease, retired.instance, retired.console
            );
            let sent = http
                .post(server.join("/api/signin/handoff")?)
                .json(&serde_json::json!({
                    "version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,
                    "leaseId":retired.lease,"instanceId":retired.instance,"consoleSessionId":retired.console,
                    "signature":STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
                }))
                .send();
            match sent {
                Ok(response) => diag(
                    machine,
                    &format!(
                        "offered the desktop handoff ({})",
                        response.status().as_u16()
                    ),
                ),
                Err(_) => diag(machine, "could not offer the desktop handoff (network)"),
            }
            *pending = None;
            Ok(())
        }
    }
}
define_windows_service!(ffi_signin, service_main);
fn service_main(_: Vec<OsString>) {
    if let Err(error) = run_service() {
        if let Some(machine) = MACHINE.get() {
            diag(machine, &format!("supervisor stopped: {error}"));
        }
    }
}

/// The worker's crashes go to the service's own protected folder.
pub(crate) fn watch_failures(machine: &str) {
    if let Ok((_, data)) = paths(machine) {
        crate::failures::watch_in(data);
    }
}
/// Appends one line to the supervisor's protected log (SYSTEM and Administrators only, capped at 32 KiB).
/// Errors and states only: never grants, keys, pixels, input or credentials.
pub(crate) fn diag(machine: &str, line: &str) {
    // A repeating condition is recorded once, not every retry.
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    if let Ok(mut last) = LAST.lock() {
        if *last == line {
            return;
        }
        last.clear();
        last.push_str(line);
    }
    let Ok((_, data)) = paths(machine) else {
        return;
    };
    let path = data.join("supervisor.log");
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= 32 * 1024) {
        // Keep the newest 32 KiB window: move the full log aside (replacing the previous one) and start again.
        let _ = fs::rename(&path, data.join("supervisor.old.log"));
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let _ = writeln!(file, "{seconds} {line}");
    }
}
/// A switch: a file of this name in the same protected folder (only SYSTEM and Administrators can write there).
pub(crate) fn switched_on(machine: &str, name: &str) -> bool {
    paths(machine).is_ok_and(|(_, data)| data.join(name).is_file())
}
fn run_service() -> Result<(), HostError> {
    if availability::current_sid()? != "S-1-5-18" {
        return Err("The sign-in endpoint requires its installed SYSTEM service identity".into());
    }
    let mut session = u32::MAX;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 || session != 0 {
        return Err("The sign-in supervisor must run in Session 0".into());
    }
    let machine = MACHINE.get().ok_or("Missing sign-in service machine")?;
    crate::failures::watch_in(paths(machine)?.1);
    let revoke = Arc::new(signin_revoke::LocalRevoke::new(
        paths(machine)?.0.join("disabled.latch"),
    ));
    let local_revoke = revoke.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let stopping = cancel.clone();
    let session_epoch = Arc::new(AtomicU64::new(0));
    let changed_session = session_epoch.clone();
    let handle = service_control_handler::register(name(machine), move |event| match event {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stopping.store(true, Ordering::Release);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::SessionChange(_) => {
            changed_session.fetch_add(1, Ordering::AcqRel);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::UserEvent(code) => match local_revoke.control(code.to_raw()) {
            Some(0) => ServiceControlHandlerResult::NoError,
            Some(code) => ServiceControlHandlerResult::Other(code),
            None => ServiceControlHandlerResult::NotImplemented,
        },
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let status = |state, code| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP
                | ServiceControlAccept::SHUTDOWN
                | ServiceControlAccept::SESSION_CHANGE
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    };
    handle.set_service_status(status(ServiceState::Running, 0))?;
    let result = (|| -> Result<(), HostError> {
        let ordered = paths(machine)?.1.join(ORDERED);
        let remove = || {
            // Until it is done: the next start carries on from the marker.
            while !cancel.load(Ordering::Acquire) {
                match remove_self(machine) {
                    Ok(()) => break,
                    Err(error) => {
                        diag(machine, &format!("removal will be tried again: {error}"));
                        crate::pause(&cancel, Duration::from_secs(60));
                    }
                }
            }
        };
        if ordered.exists() {
            remove();
            return Ok(());
        }
        let identity = identity(machine)?;
        validate_binary(machine, &std::env::current_exe()?)?;
        let server = validate_server(&identity.server)?;
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let key = SigningKey::from_bytes(&identity.secret);
        // ADR 0078: who may connect unattended is decided by this list, not by the server.
        let mut viewers = crate::signin_viewers::Viewers::open(
            &paths(machine)?.1,
            &beacon_remote_core::peer_identity::public_key_text(&key),
        )?;
        let mut next_viewers = Instant::now();
        // Stops the wake listener when this loop ends (it also ends with the process).
        let listener_stop = Arc::new(AtomicBool::new(false));
        struct StopListener(Arc<AtomicBool>);
        impl Drop for StopListener {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
                WAKE_LISTEN.store(0, Ordering::Release);
            }
        }
        let _stop_listener = StopListener(listener_stop.clone());
        crate::failures::keep_sending(server.clone(), paths(machine)?.1, listener_stop.clone());
        crate::signin_prompt::watch(
            server.clone(),
            machine.to_owned(),
            key.clone(),
            identity.owner_sid.clone(),
            listener_stop.clone(),
        )?;
        start_wake_listener(
            server.clone(),
            machine.to_owned(),
            key.clone(),
            listener_stop,
        )?;
        let instance = uuid::Uuid::new_v4().to_string();
        let mut acknowledged = false;
        // The server does not know this service, or no longer.
        let mut refused = false;
        let mut next_removal = Instant::now();
        let server_key_file = paths(machine)?.1.join(crate::removal::SERVER_KEY);
        let mut server_key = crate::removal::ServerKey::kept(
            signin_files::read(&server_key_file, signin_files::PRIVATE_FILE, 32).ok(),
        );
        let mut worker: Option<crate::signin_worker::Worker> = None;
        let mut observed_epoch = session_epoch.load(Ordering::Acquire);
        // Since when a continuing worker's console has been mid-sign-in (see `console_settling`).
        let mut settling_since: Option<Instant> = None;
        // The last (continuity, owner on the console, acknowledged) seen for attaching, for the diagnostic log.
        let mut attach_seen: Option<(bool, bool, bool)> = None;
        let mut next_launch = Instant::now();
        let mut last_launch_error = String::new();
        let mut pending_handoff: Option<(crate::signin_worker::RetiredLease, Instant)> = None;
        let mut last_ack_note = String::new();
        let mut next_heartbeat = Instant::now();
        let mut disable_acknowledged = false;
        let mut next_disable = Instant::now();
        // The console session the owner's desktop host was started for (or given up on), and attempts so far.
        let mut host_start: Option<(u32, u8, bool)> = None;
        let mut host_watch = crate::host_start::Watch::default();
        // ADR 0068: the backend lets a worker follow its console onto the owner's desktop.
        let mut continuity = false;
        // Since when the owner has chosen "Go offline" (ADR 0126).
        let mut offline_since: Option<Instant> = None;
        while !cancel.load(Ordering::Acquire) {
            if revoke.pending()? {
                // A locally disabled worker may keep its Retry window while
                // its bounded media teardown completes. It cannot accept any
                // new authorization. Unconfirmed/stalled cleanup is terminated.
                let retain = worker.as_mut().is_some_and(|active| {
                    active.disable_requested()
                        && active.retain_disabled_ui()
                        && active.probe().is_ok()
                });
                if !retain {
                    worker.take();
                }
                if worker
                    .as_ref()
                    .is_none_or(|active| active.cleanup_confirmed())
                    && revoke.persist().is_ok()
                {
                    worker.take();
                }
                // Failed persistence never resumes a worker or confirms saved
                // disable. The request is latched independently of marker I/O.
                // Lower remote reservations/transitions independently of disk
                // persistence. This purpose cannot enable access, and retries
                // do not require a live worker or the ordinary user's secret.
                if !disable_acknowledged && Instant::now() >= next_disable {
                    disable_acknowledged =
                        send_local_disable(&http, &server, machine, &key).is_ok();
                    next_disable = Instant::now() + Duration::from_secs(5);
                }
                // Switched off here, but still installed: the owner can still remove it.
                if disable_acknowledged && Instant::now() >= next_removal {
                    next_removal = Instant::now() + Duration::from_secs(60);
                    if removal_ordered(&http, &server, machine, &key, &instance, server_key.get()) {
                        worker.take();
                        signin_files::create(&ordered, &[], signin_files::PRIVATE_FILE)?;
                        remove();
                        return Ok(());
                    }
                }
                crate::pause(&cancel, Duration::from_millis(500));
                continue;
            }
            let offline = crate::offline::chosen_by(&identity.owner_sid);
            if offline {
                pending_handoff = None;
            }
            // A desktop handoff waiting for signing in to finish.
            offer_handoff(
                &mut pending_handoff,
                &http,
                &server,
                machine,
                &key,
                &cancel,
                &revoke,
            )?;
            // Start the owner's desktop host the moment the console is signed in, instead of waiting for Windows'
            // delayed startup list (see host_start). Once per console session, so an unlock does not restart a host
            // the owner chose to close; a few tries while the profile finishes loading.
            if let Some((session, "signed-in")) = console() {
                let entry = match host_start {
                    Some(entry) if entry.0 == session => entry,
                    _ => (session, 0, false),
                };
                let (_, mut attempts, mut done) = entry;
                if host_watch.due(session, &identity.owner_sid) {
                    diag(machine, "the desktop host crashed; starting it again");
                    (attempts, done) = (0, false);
                }
                host_start = Some(if done || attempts >= 10 {
                    (session, attempts, done)
                } else {
                    match crate::host_start::start(session, &identity.owner_sid) {
                        Ok(true) => {
                            diag(machine, "started the desktop host for the signed-in owner");
                            (session, attempts + 1, true)
                        }
                        Ok(false) => (session, attempts + 1, false),
                        Err(error) => {
                            if attempts == 0 {
                                diag(machine, &format!("desktop host early start: {error}"));
                            }
                            (session, attempts + 1, false)
                        }
                    }
                });
            }
            // "Go offline" in the owner's app: the worker ends as with Stop, and nothing here answers the server until
            // "Go online" or until the owner signs out. Only a removal is still asked for, as when switched off.
            if offline {
                let since = *offline_since.get_or_insert_with(|| {
                    diag(machine, "the owner went offline");
                    Instant::now()
                });
                WAKE_LISTEN.store(0, Ordering::Release);
                WAKE_HEARD.store(0, Ordering::Release);
                acknowledged = false;
                if let Some(active) = worker.as_mut() {
                    // Its last seconds: the viewer is told why it ends.
                    let ended = active.probe().is_err();
                    if active.disable_requested() {
                        revoke.request();
                        continue;
                    }
                    if ended || since.elapsed() >= Duration::from_secs(2) {
                        worker.take();
                    }
                }
                if worker.is_none() && Instant::now() >= next_removal {
                    next_removal = Instant::now() + Duration::from_secs(60);
                    if removal_ordered(&http, &server, machine, &key, &instance, server_key.get()) {
                        signin_files::create(&ordered, &[], signin_files::PRIVATE_FILE)?;
                        remove();
                        return Ok(());
                    }
                }
                crate::pause(&cancel, Duration::from_millis(250));
                continue;
            }
            if offline_since.take().is_some() {
                diag(machine, "the owner went online again");
                worker.take();
                next_heartbeat = Instant::now();
                next_launch = Instant::now();
            }
            let epoch = session_epoch.load(Ordering::Acquire);
            // ADR 0068: the owner signed in on this worker's console. With continuity on, the same connection follows
            // onto their desktop instead of handing over; Windows' session events for that console (unlock, lock)
            // are then expected and do not retire it. A different user, or another console, still ends it below.
            if continuity {
                if let Some(active) = worker.as_mut() {
                    // As soon as the lease exists, so the worker knows before Windows unlocks.
                    if active.has_lease() && !active.continue_sent() {
                        match active.continue_onto(&identity.owner_sid) {
                            Ok(()) => diag(machine, "continuing onto the owner's desktop"),
                            Err(error) => diag(machine, &format!("not continuing: {error}")),
                        }
                    }
                    if active.continuing() && active.console_ok() {
                        observed_epoch = epoch;
                        settling_since = None;
                    } else if active.continuing()
                        && active.console_settling()
                        && settling_since.get_or_insert_with(Instant::now).elapsed()
                            < Duration::from_secs(5)
                    {
                        // A fresh sign-in (after a restart) takes Windows a few seconds; keep the same connection
                        // while the console is still becoming the owner's, never while someone else is on it.
                        observed_epoch = epoch;
                    }
                }
            }
            if worker.as_ref().is_some_and(|active| {
                epoch != observed_epoch
                    || (console() == Some((active.console, "signed-in")) && !active.continuing())
            }) {
                if let Some(active) = worker.as_mut() {
                    attempt_handoff(active, &mut pending_handoff, machine, continuity);
                }
                worker.take();
                next_heartbeat = Instant::now();
            }
            if worker
                .as_ref()
                .is_some_and(crate::signin_worker::Worker::attached_unused)
            {
                diag(machine, "attached worker unused for a minute; stopped");
                worker.take();
                next_heartbeat = Instant::now();
            }
            if epoch != observed_epoch {
                worker.take();
                observed_epoch = epoch;
                next_heartbeat = Instant::now();
                // A console change (sign-out, a prompt someone raised at the keyboard) may allow a worker now.
                next_launch = Instant::now();
            }
            let probe_error = worker.as_mut().and_then(|active| active.probe().err());
            let failed = probe_error.is_some();
            if worker
                .as_ref()
                .is_some_and(|active| active.disable_requested())
            {
                revoke.request();
                continue;
            }
            if failed {
                if let Some(active) = worker.as_ref() {
                    diag(
                        machine,
                        &format!(
                            "worker ended: {} (probe: {})",
                            active.exit_status().map_or_else(
                                || "still running but not answering".to_owned(),
                                |code| format!("exit status {code:#010x}")
                            ),
                            probe_error
                                .as_ref()
                                .map_or_else(|| "none".to_owned(), ToString::to_string)
                        ),
                    );
                }
                if let Some(active) = worker.as_mut() {
                    attempt_handoff(active, &mut pending_handoff, machine, continuity);
                }
                worker.take();
                next_launch = Instant::now() + Duration::from_secs(5);
                next_heartbeat = Instant::now();
            }
            if worker
                .as_ref()
                .is_some_and(|active| active.attention_pending())
            {
                next_heartbeat = Instant::now();
            }
            // Retirement can forward a final Disable after the last ordinary
            // probe. Observe it before any launch or new heartbeat.
            if revoke.pending()? {
                continue;
            }
            // While the lock-screen picture hides the password prompt no worker can start; ask whether a viewer is
            // waiting, and if so raise the prompt so the next launch finds it.
            // Whether a viewer could attach to the owner's desktop now (stage 3), logged when it changes.
            if worker.is_none() && console().is_some_and(|(_, state)| state == "signed-in") {
                let now_attachable = (
                    continuity,
                    crate::signin_worker::owner_console(&identity.owner_sid).is_some(),
                    acknowledged,
                );
                if attach_seen != Some(now_attachable) {
                    attach_seen = Some(now_attachable);
                    diag(
                        machine,
                        &format!(
                            "owner's desktop: continuity {}, owner on the console {}, acknowledged {}",
                            now_attachable.0, now_attachable.1, now_attachable.2
                        ),
                    );
                }
            }
            // What a viewer's Connect can wake here now: the locked console's password prompt, or (ADR 0068 stage 3,
            // one path) a worker on the owner's own unlocked desktop. The wake listener asks the server about it.
            let mut owner_attach = false;
            let listen = if acknowledged && worker.is_none() {
                if let Some(console) = crate::signin_worker::locked_console() {
                    Some(console)
                } else if let Some(console) = continuity
                    .then(|| crate::signin_worker::owner_console(&identity.owner_sid))
                    .flatten()
                {
                    owner_attach = true;
                    Some(console)
                } else {
                    None
                }
            } else {
                None
            };
            WAKE_LISTEN.store(listen.unwrap_or(0), Ordering::Release);
            let heard = WAKE_HEARD.swap(0, Ordering::AcqRel);
            if let Some(console) = listen.filter(|&console| heard == console) {
                if !owner_attach {
                    match crate::signin_worker::wake_prompt(machine, console) {
                        Ok(()) => diag(machine, "raised the password prompt for a viewer"),
                        Err(error) => diag(
                            machine,
                            &format!("could not raise the password prompt: {error}"),
                        ),
                    }
                    // The helper returns once the prompt is up, so the worker can start almost at once.
                    next_launch = Instant::now() + Duration::from_millis(200);
                } else {
                    // The owner is signed in and nothing is running: start a worker on their own desktop, so every
                    // trusted connection is the same one.
                    match crate::signin_worker::Worker::start_attached(
                        machine,
                        revoke.clone(),
                        &identity.owner_sid,
                    ) {
                        Ok(active) if !cancel.load(Ordering::Acquire) => {
                            diag(machine, "attached to the owner's desktop for a viewer");
                            worker = Some(active);
                            next_heartbeat = Instant::now();
                        }
                        Ok(_) => break,
                        Err(error) => diag(
                            machine,
                            &format!("could not attach to the owner's desktop: {error}"),
                        ),
                    }
                }
            }
            if acknowledged
                && worker.is_none()
                && Instant::now() >= next_launch
                && crate::signin_worker::locked_console().is_some()
            {
                match crate::signin_worker::Worker::start(machine, revoke.clone()) {
                    Ok(active) if !cancel.load(Ordering::Acquire) => {
                        worker = Some(active);
                        next_heartbeat = Instant::now();
                    }
                    Ok(_) => break,
                    Err(error) => {
                        let text = error.to_string();
                        if text != last_launch_error {
                            diag(machine, &format!("worker launch failed: {text}"));
                            last_launch_error = text;
                        }
                        // Usually the lock picture is up, where no worker can run. Each attempt holds this loop for
                        // about two seconds, which delayed a viewer's wake request by as much; so wait until a viewer
                        // asks (that brings the next launch to 0.8 s) or the console changes, with a slow retry.
                        next_launch = Instant::now() + Duration::from_secs(30);
                    }
                }
            }
            // A pending desktop handoff goes to the server first; a heartbeat now would report the console as
            // signed in and the server would refuse the handoff.
            if Instant::now() >= next_heartbeat && pending_handoff.is_none() {
                if let Some((console, mut state)) = console() {
                    // A console switch/unlock can happen during the previous
                    // probe. Never publish that worker under another console.
                    let settling = |active: &crate::signin_worker::Worker| {
                        active.console_settling()
                            && settling_since
                                .is_some_and(|since| since.elapsed() < Duration::from_secs(5))
                    };
                    if worker.as_ref().is_some_and(|active| {
                        active.console != console
                            || !(active.console_ok() || settling(active))
                            || session_epoch.load(Ordering::Acquire) != observed_epoch
                    }) {
                        // Signing in unlocks the console between probes: hand the viewer over to the desktop here
                        // too, or it is left with an ended sign-in view (only a signed-in, same console qualifies).
                        if let Some(active) = worker.as_mut() {
                            attempt_handoff(active, &mut pending_handoff, machine, continuity);
                        }
                        worker.take();
                        if pending_handoff.is_some() {
                            // Offer it (on the next pass, at the top) before telling the server anything else.
                            continue;
                        }
                    }
                    if revoke.pending()? {
                        continue;
                    }
                    let active_instance = worker
                        .as_ref()
                        .map_or(instance.as_str(), |active| active.instance.as_str())
                        .to_owned();
                    if let Some(active) = worker.as_ref() {
                        // A continuing worker on its owner's unlocked desktop (ADR 0068); otherwise the sign-in screen.
                        state = if active.continuing()
                            && crate::signin_worker::locked_console() != Some(console)
                        {
                            "owner-desktop"
                        } else {
                            "sign-in"
                        };
                    } else if state == "signed-in"
                        && continuity
                        && crate::signin_worker::someone_else_on_console(
                            console,
                            &identity.owner_sid,
                        )
                    {
                        // Another account signed in here: the viewer says so instead of waiting for a desktop.
                        state = "other-user";
                    }
                    let timestamp =
                        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
                    let nonce = uuid::Uuid::new_v4().to_string();
                    let worker_public_key =
                        worker.as_ref().map(|active| active.public_key().to_owned());
                    // A fresh private probe is connection readiness, not physical
                    // capture/input acceptance. Default builds cannot report it.
                    let worker_ready = worker
                        .as_mut()
                        .is_some_and(|active| active.media_ready_now());
                    let readiness = if worker_ready { "ready" } else { "unavailable" };
                    let message = format!("beacon-remote:signin-heartbeat:v2\n{machine}\n{timestamp}\n{nonce}\n{active_instance}\n{console}\n{state}\n{readiness}\n{}",worker_public_key.as_deref().unwrap_or("off"));
                    let response = http.post(server.join("/api/signin/heartbeat")?).json(&serde_json::json!({"version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,
                    "instanceId":active_instance,"consoleSessionId":console,"state":state,"workerReady":worker_ready,"workerPublicKey":worker_public_key,"signature":STANDARD.encode(key.sign(message.as_bytes()).to_bytes())})).send();
                    acknowledged = false;
                    let mut media_allowed = false;
                    if let Ok(response) = response {
                        let status = response.status();
                        let answer = crate::removal::read_answer(response);
                        // Only the server's signed order removes this computer, whatever the status says (ADR 0081).
                        let asked = crate::removal::Asked {
                            server: &server,
                            component: crate::removal::Component::Signin,
                            machine,
                            key: &key.verifying_key(),
                            nonce: &nonce,
                            server_key: server_key.get(),
                        };
                        if answer
                            .as_deref()
                            .is_some_and(|answer| asked.ordered(answer))
                        {
                            worker.take();
                            diag(machine, "the owner removed this computer; uninstalling");
                            signin_files::create(&ordered, &[], signin_files::PRIVATE_FILE)?;
                            remove();
                            break;
                        }
                        if status.is_success() {
                            if let Some((allowed, continues)) =
                                answer.as_deref().and_then(heartbeat_reply)
                            {
                                acknowledged = true;
                                media_allowed = allowed.unwrap_or(false);
                                // A reply without a worker says nothing about continuity: keep what we knew.
                                if let Some(continues) = continues {
                                    continuity = continues;
                                }
                            }
                        }
                        // Access was revoked: the worker ends just below. Keep asking, seldom, so that a removal asked
                        // for later still arrives.
                        refused = matches!(status.as_u16(), 401 | 403);
                    }
                    let note = format!(
                        "heartbeat console {console} state {state} acknowledged {acknowledged} worker {} ready {worker_ready} | {}",
                        worker.is_some(),
                        crate::signin_worker::console_probe()
                    );
                    if note != last_ack_note {
                        diag(machine, &note);
                        last_ack_note = note;
                    }
                    if acknowledged {
                        server_key.learn(&http, &server, |key| {
                            signin_files::create(&server_key_file, key, signin_files::PRIVATE_FILE)
                                .is_ok()
                        });
                    }
                    // Now and then without a connection too, so the website shows what this computer really allows.
                    if acknowledged && Instant::now() >= next_viewers {
                        next_viewers = Instant::now() + Duration::from_secs(10);
                        let _ = crate::signin_lease::sync_viewers(
                            &http,
                            &server,
                            &key,
                            machine,
                            &mut viewers,
                        );
                    }
                    if !acknowledged {
                        worker.take();
                    } else if let Some(active) = worker.as_mut().filter(|_| media_allowed) {
                        let failed = active
                            .refresh_lease(&http, &server, &key, machine, &mut viewers, || {
                                !cancel.load(Ordering::Acquire)
                                    && session_epoch.load(Ordering::Acquire) == observed_epoch
                                    && revoke.pending().is_ok_and(|pending| !pending)
                            })
                            .is_err();
                        if active.disable_requested() {
                            revoke.request();
                        } else if failed {
                            worker.take();
                            next_launch = Instant::now() + Duration::from_secs(5);
                        }
                    }
                } else {
                    worker.take();
                    acknowledged = false;
                }
                // A ready worker waiting for its viewer's lease looks twice a second, so the picture starts promptly.
                next_heartbeat = Instant::now()
                    + if worker.as_ref().is_some_and(|active| !active.has_lease()) {
                        Duration::from_millis(500)
                    } else if refused {
                        Duration::from_secs(15)
                    } else {
                        Duration::from_secs(5)
                    };
            }
            // Quicker passes only while a viewer may be waiting for the first picture: a worker without its lease
            // yet, or a locked console with no worker (a wake request may arrive).
            let waiting =
                worker.as_ref().is_some_and(|active| !active.has_lease()) || listen.is_some();
            crate::pause(
                &cancel,
                Duration::from_millis(if waiting { 250 } else { 500 }),
            );
        }
        drop(worker);
        if revoke.pending()? {
            let persisted = revoke.persist();
            // Retirement can forward a final Disable during service shutdown.
            // Try remote invalidation even when disk persistence has failed.
            if !disable_acknowledged {
                let _ = send_local_disable(&http, &server, machine, &key);
            }
            persisted?;
        }
        Ok(())
    })();
    handle.set_service_status(status(
        ServiceState::Stopped,
        stopped_code(
            result.is_err(),
            cancel.load(Ordering::Acquire) || revoke.requested(),
        ),
    ))?;
    result
}

pub fn command(arguments: &[String]) -> Option<Result<(), HostError>> {
    if matches!(
        arguments.get(1).map(String::as_str),
        Some(
            "signin-install"
                | "signin-install-enable"
                | "signin-uninstall"
                | "unattended-install"
                | "unattended-install-home"
                | "unattended-repair"
                | "viewer-approve"
                | "viewer-approve-person"
                | "home-only-on"
                | "home-only-off"
                | "cleanup-all"
        )
    ) {
        crate::elevation::only_system_libraries();
    }
    match arguments.get(1).map(String::as_str) {
        Some("signin-setup") if arguments.len() == 2 => Some((|| {
            setup(None)?;
            println!(
                "{}",
                if cfg!(feature = "signin-media") {
                    "Separate sign-in service prepared. Check your workspace for current connection availability."
                } else {
                    "Separate sign-in service prepared. Sign-in media is not enabled in this build."
                }
            );
            Ok(())
        })()),
        Some("signin-remove") if arguments.len() == 2 => Some(remove()),
        Some("signin-repair") if arguments.len() == 2 => Some(repair()),
        Some("signin-disable") if arguments.len() == 2 => Some(disable()),
        Some("signin-status") if arguments.len() == 2 => Some((|| {
            println!("{}", serde_json::to_string(&status()?)?);
            Ok(())
        })()),
        Some("signin-remove-local")
            if arguments.len() == 2 || (arguments.len() == 3 && arguments[2] == "--silent") =>
        {
            Some(remove_for_user(
                !arguments.iter().any(|arg| arg == "--silent"),
            ))
        }
        Some("signin-install") if arguments.len() == 5 => {
            Some(install(&arguments[2], &arguments[3], &arguments[4], false))
        }
        Some("signin-install-enable") if arguments.len() == 5 => {
            Some(install(&arguments[2], &arguments[3], &arguments[4], true))
        }
        Some(action @ ("unattended-install" | "unattended-install-home"))
            if (5..=6).contains(&arguments.len()) =>
        {
            Some((|| {
                trust_certificate();
                availability::install_elevated(&arguments[2], &arguments[3], &arguments[4])?;
                install(&arguments[2], &arguments[3], &arguments[4], true)?;
                // The server does not know the new service yet, so nobody can connect before this.
                if action == "unattended-install-home" {
                    write_home_only(&arguments[2], &arguments[4], true)?;
                }
                match arguments.get(5) {
                    Some(viewer) => {
                        approve_elevated(&arguments[2], &arguments[3], &arguments[4], viewer, false)
                    }
                    None => Ok(()),
                }
            })())
        }
        Some(action @ ("viewer-approve" | "viewer-approve-person")) if arguments.len() == 6 => {
            Some(approve_elevated(
                &arguments[2],
                &arguments[3],
                &arguments[4],
                &arguments[5],
                action == "viewer-approve-person",
            ))
        }
        Some("unattended-repair") if arguments.len() == 5 => Some((|| {
            trust_certificate();
            availability::install_elevated(&arguments[2], &arguments[3], &arguments[4])?;
            install(&arguments[2], &arguments[3], &arguments[4], false)
        })()),
        Some(action @ ("home-only-on" | "home-only-off")) if arguments.len() == 5 => Some(
            write_home_only(&arguments[2], &arguments[4], action == "home-only-on"),
        ),
        Some("signin-uninstall") if arguments.len() == 5 => {
            Some(uninstall(&arguments[2], &arguments[4]))
        }
        Some("signin-service") if arguments.len() == 3 => Some((|| {
            valid_machine(&arguments[2])?;
            MACHINE
                .set(arguments[2].clone())
                .map_err(|_| "Sign-in service already initialized")?;
            service_dispatcher::start(name(&arguments[2]), ffi_signin)?;
            Ok(())
        })()),
        Some("signin-worker") => Some(crate::signin_worker::run_as_process(arguments)),
        // Started only by the worker, sandboxed (ADR 0069); without the worker's pipe it does nothing.
        Some("network-broker") if arguments.len() == 2 => Some(crate::broker::run()),
        // One-step cleanup: the uninstaller asks for one administrator approval and everything goes.
        // An uninstaller from before ADR 0081 also names itself here, to be run as administrator. It is not.
        Some("cleanup-local") if arguments.len() <= 3 => Some(cleanup_local()),
        Some("cleanup-all") if arguments.len() == 3 => Some(cleanup_all(&arguments[2])),
        Some("signin-wake") => Some(crate::signin_worker::run_wake(arguments)),
        Some("signin-prompt") => Some(crate::signin_prompt::run(arguments)),
        Some("unattended-finish") if arguments.len() == 2 => Some(finish_unattended()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_person_is_asked_only_about_new_browsers_and_by_their_code() {
        let browser = |seed: u8, label: &str, approved| AccountBrowser {
            viewer_key: beacon_remote_core::peer_identity::public_key_text(
                &SigningKey::from_bytes(&[seed; 32]),
            ),
            label: label.into(),
            approved,
        };
        let mut broken = browser(4, "Broken", false);
        broken.viewer_key.push('"');
        let list = [
            browser(1, "Known", true),
            broken,
            browser(2, "Edge\non Windows", false),
            browser(3, "Phone", false),
        ];
        let asked = std::cell::RefCell::new(Vec::new());
        let ask = |accept: &'static str| {
            let asked = &asked;
            move |label: &str, code: &str| {
                asked.borrow_mut().push((label.to_owned(), code.to_owned()));
                label == accept
            }
        };
        assert_eq!(
            choose_browser(&list, ask("Phone")),
            Some(list[3].viewer_key.clone())
        );
        assert_eq!(choose_browser(&list, ask("Known")), None);
        let seen = asked.into_inner();
        assert_eq!(
            seen.iter()
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["Edgeon Windows", "Phone", "Edgeon Windows", "Phone"]
        );
        assert_eq!(
            seen[1].1,
            beacon_remote_core::peer_identity::key_fingerprint(
                &crate::signin_viewers::key(&list[3].viewer_key).unwrap()
            )
        );
    }
    #[test]
    fn a_handoff_waits_for_signing_in_and_only_for_its_own_console() {
        // Still on the lock or sign-in screen, or between states: keep waiting.
        assert_eq!(
            handoff_step(Some((2, "locked")), 2, false),
            HandoffStep::Wait
        );
        assert_eq!(handoff_step(None, 2, false), HandoffStep::Wait);
        // Signed in on the same console: offer the desktop.
        assert_eq!(
            handoff_step(Some((2, "signed-in")), 2, false),
            HandoffStep::Offer
        );
        // Someone else's session took the console, or the lease ran out: never offer.
        assert_eq!(
            handoff_step(Some((3, "signed-in")), 2, false),
            HandoffStep::Abandon
        );
        assert_eq!(
            handoff_step(Some((2, "signed-in")), 2, true),
            HandoffStep::Abandon
        );
    }

    #[test]
    fn uninstall_deletes_its_own_diagnostic_logs_and_still_refuses_anything_else() {
        use super::{private_state_name, PrivateState};
        assert_eq!(private_state_name("identity.dpapi"), PrivateState::Secret);
        assert_eq!(private_state_name("maintenance.lock"), PrivateState::Secret);
        assert_eq!(private_state_name("supervisor.log"), PrivateState::Log);
        assert_eq!(private_state_name("supervisor.old.log"), PrivateState::Log);
        assert_eq!(private_state_name("picture-on-card"), PrivateState::Log);
        let viewer = format!("viewer-{}.approved", "0a".repeat(32));
        assert_eq!(private_state_name(&viewer), PrivateState::Viewer);
        for other in [
            "notes.txt",
            "viewer-0a.approved",
            "supervisor.log.bak",
            "Identity.dpapi",
            "",
        ] {
            assert_eq!(private_state_name(other), PrivateState::Unknown, "{other}");
        }
    }

    #[test]
    fn the_wake_question_is_signed_in_its_own_domain_and_the_answer_is_strict() {
        assert_eq!(
            super::wake_message("m", 5, "n", 12),
            "beacon-remote:signin-wake:v1\nm\n5\nn\n12"
        );
        assert!(super::wake_answer(br#"{"wake":true}"#));
        assert!(!super::wake_answer(br#"{"wake":false}"#));
        assert!(!super::wake_answer(br#"{"wake":true,"lease":"x"}"#));
        assert!(!super::wake_answer(b"not json"));
    }

    /// A server that cannot be reached is asked again soon; only a server without the route is left for a minute.
    #[test]
    fn an_unreachable_server_is_not_mistaken_for_one_without_wake() {
        use std::io::{Read, Write};
        let http = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let url = reqwest::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(
            super::wake_requested(&http, &url, "m", &key, 1, 0),
            super::Wake::Unreachable
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url =
            reqwest::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            // Read until the JSON body has arrived (headers and body may come in separate reads).
            while !request.ends_with(b"}") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            );
            String::from_utf8_lossy(&request).into_owned()
        });
        assert_eq!(
            super::wake_requested(&http, &url, "m", &key, 1, super::WAKE_HOLD_MS),
            super::Wake::NoRoute
        );
        // The long poll asks the server to hold the answer.
        assert!(server
            .join()
            .unwrap()
            .contains(&format!("\"waitMillis\":{}", super::WAKE_HOLD_MS)));
    }

    #[test]
    fn recovery_is_bounded_crash_only_and_cannot_run_commands_or_reboot() {
        let mut policy = super::recovery_policy();
        let actions = policy.actions.as_ref().unwrap();
        assert!(actions.len() <= 4);
        assert!(actions.iter().all(|action| matches!(
            action.action_type,
            super::ServiceActionType::None | super::ServiceActionType::Restart
        )));
        assert!(actions
            .iter()
            .filter(|action| action.action_type == super::ServiceActionType::Restart)
            .all(
                |action| (Duration::from_secs(5)..=Duration::from_secs(60)).contains(&action.delay)
            ));
        assert!(super::recovery_matches(&policy, false));
        assert!(!super::recovery_matches(&policy, true));
        assert_eq!(
            policy.actions.as_ref().unwrap().last().unwrap().action_type,
            super::ServiceActionType::None
        );
        policy.actions.as_mut().unwrap().pop();
        assert!(
            !super::recovery_matches(&policy, false),
            "a repeating final Restart is not our bounded policy"
        );
        let mut policy = super::recovery_policy();
        policy.command = Some("unexpected command".into());
        assert!(!super::recovery_matches(&policy, false));
        assert_eq!(
            super::stopped_code(true, true),
            0,
            "failed persistence during explicit Stop/Disable must stay stopped"
        );
        assert_eq!(super::stopped_code(false, false), 0);
        assert_eq!(
            super::stopped_code(true, false),
            1,
            "unhandled intent still retains its handled-error diagnostic"
        );
    }
    #[test]
    fn bundle_comparison_detects_upgrade_and_rollback_without_touching_service() {
        use sha2::{Digest, Sha256};
        let folder =
            std::env::temp_dir().join(format!("beacon-signin-version-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let bundle = folder.join("beacon-remote-agent.exe");
        let original = b"owned fixture version one";
        std::fs::write(&bundle, original).unwrap();
        let installed = folder
            .join(hex_lower(&Sha256::digest(original)))
            .join("beacon-remote-agent.exe");
        assert!(super::matches_bundle(&installed, &bundle).unwrap());
        std::fs::write(&bundle, b"owned fixture version two").unwrap();
        assert!(!super::matches_bundle(&installed, &bundle).unwrap());
        std::fs::write(&bundle, original).unwrap();
        assert!(super::matches_bundle(&installed, &bundle).unwrap());
        std::fs::remove_file(&bundle).unwrap();
        assert!(
            super::matches_bundle(&installed, &bundle).is_err(),
            "missing package is unknown, not matching"
        );
        std::fs::remove_dir(folder).unwrap();
    }
    #[test]
    fn presence_acknowledgement_does_not_implicitly_enable_media() {
        assert_eq!(super::heartbeat_ack(br#"{"ok":true}"#), Some(false));
        assert_eq!(
            super::heartbeat_ack(br#"{"ok":true,"mediaEnabled":false}"#),
            Some(false)
        );
        assert_eq!(
            super::heartbeat_ack(br#"{"ok":true,"mediaEnabled":true}"#),
            Some(true)
        );
        for bytes in [
            br#"{"ok":false,"mediaEnabled":true}"#.as_slice(),
            br#"{"ok":true,"mediaEnabled":"true"}"#,
            br#"{"ok":true,"mediaEnabled":true,"launch":true}"#,
            br#"{"mediaEnabled":true}"#,
        ] {
            assert_eq!(super::heartbeat_ack(bytes), None);
        }
        assert_eq!(super::heartbeat_ack(&[b' '; 4097]), None);
        // ADR 0068: continuity only with media, and only when the backend says so.
        assert_eq!(
            super::heartbeat_reply(br#"{"ok":true,"mediaEnabled":true,"consoleContinuity":true}"#),
            Some((Some(true), Some(true)))
        );
        assert_eq!(
            super::heartbeat_reply(br#"{"ok":true,"mediaEnabled":false,"consoleContinuity":true}"#),
            Some((Some(false), Some(false)))
        );
        assert_eq!(
            super::heartbeat_reply(br#"{"ok":true,"mediaEnabled":true}"#),
            Some((Some(true), Some(false)))
        );
        // Without a worker (stage 3): a continuity backend still says so; a bare reply leaves it unknown.
        assert_eq!(
            super::heartbeat_reply(br#"{"ok":true,"consoleContinuity":true}"#),
            Some((None, Some(true)))
        );
        assert_eq!(
            super::heartbeat_reply(br#"{"ok":true}"#),
            Some((None, None))
        );
    }
    #[test]
    fn local_disable_uses_only_separate_signed_purpose_and_strict_bounded_ack() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let machine = uuid::Uuid::new_v4().to_string();
        let key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let mut nonces = std::collections::HashSet::new();
        for (status, body, accepted) in [
            (200, "{\"ok\":true}".to_string(), true),
            (200, "{\"ok\":false}".to_string(), false),
            (200, "{\"ok\":true,\"ready\":true}".to_string(), false),
            (200, " ".repeat(4097), false),
            (503, "{\"ok\":true}".to_string(), false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let server =
                reqwest::Url::parse(&format!("http://{}/", listener.local_addr().unwrap()))
                    .unwrap();
            let receiver = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut byte = [0u8; 1];
                    stream.read_exact(&mut byte).unwrap();
                    bytes.push(byte[0]);
                    assert!(bytes.len() < 4096);
                    if bytes.ends_with(b"\r\n\r\n") {
                        break bytes.len();
                    }
                };
                let headers = String::from_utf8(bytes.clone()).unwrap();
                assert!(headers.starts_with("POST /api/signin/disable HTTP/1.1\r\n"));
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|length| length.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                assert!(length < 4096);
                bytes.resize(header_end + length, 0);
                stream.read_exact(&mut bytes[header_end..]).unwrap();
                write!(stream,"HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                serde_json::from_slice::<serde_json::Value>(&bytes[header_end..]).unwrap()
            });
            let http = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap();
            assert_eq!(
                super::send_local_disable(&http, &server, &machine, &key).is_ok(),
                accepted
            );
            let value = receiver.join().unwrap();
            assert_eq!(value.as_object().unwrap().len(), 5);
            assert_eq!(value["machineId"], machine);
            assert_eq!(value["version"], 1);
            let nonce = value["nonce"].as_str().unwrap();
            assert!(nonces.insert(nonce.to_string()));
            let timestamp = value["timestamp"].as_u64().unwrap();
            let message =
                format!("beacon-remote:signin-disable:v1\n{machine}\n{timestamp}\n{nonce}");
            use base64::Engine;
            let signature = base64::engine::general_purpose::STANDARD
                .decode(value["signature"].as_str().unwrap())
                .unwrap();
            key.verifying_key()
                .verify_strict(
                    message.as_bytes(),
                    &ed25519_dalek::Signature::from_slice(&signature).unwrap(),
                )
                .unwrap();
        }
    }
    #[test]
    fn unlock_observation_requires_exact_active_session_and_a_logged_on_user() {
        let mut info = super::WTSINFOEXW {
            Level: 1,
            ..Default::default()
        };
        unsafe {
            let state = &mut info.Data.WTSInfoExLevel1;
            state.SessionId = 7;
            state.SessionState = windows_sys::Win32::System::RemoteDesktop::WTSActive;
            state.SessionFlags = 1;
            state.UserName[0] = b'x' as u16;
        }
        assert!(super::signed_in_console(&info, 7));
        assert!(!super::signed_in_console(&info, 8));
        unsafe {
            info.Data.WTSInfoExLevel1.UserName[0] = 0;
        }
        assert!(!super::signed_in_console(&info, 7));
        unsafe {
            info.Data.WTSInfoExLevel1.UserName[0] = b'x' as u16;
            info.Data.WTSInfoExLevel1.SessionFlags = 0;
        }
        assert!(!super::signed_in_console(&info, 7));
        info.Data.WTSInfoExLevel1.SessionFlags = 1;
        info.Data.WTSInfoExLevel1.SessionState =
            windows_sys::Win32::System::RemoteDesktop::WTSDisconnected;
        assert!(!super::signed_in_console(&info, 7));
        info.Level = 0;
        assert!(!super::signed_in_console(&info, 7));
    }
    use super::*;
    #[test]
    fn installer_scope_rejects_paths_commands_and_invalid_owners_without_machine_actions() {
        assert!(valid_machine("../other").is_err());
        assert!(valid_machine("00000000-0000-0000-0000-000000000000").is_err());
        assert!(valid_machine(&uuid::Uuid::new_v4().to_string()).is_ok());
        assert!(valid_owner("S-1-5-18 --anything").is_err());
        assert!(valid_owner("S-1--123").is_err());
        assert!(valid_owner("S-1-5-18").is_ok());
        assert!(!version_name("../anything"));
        assert!(version_name(&"a".repeat(64)));
        let command = PathBuf::from(
            r#""C:\Program Files\Beacon Remote Sign-in\test\beacon-remote-agent.exe" signin-service machine"#,
        );
        assert_eq!(command_parts(&command).unwrap()[1], "signin-service");
        assert!(command_parts(Path::new(r#""C:\safe.exe" signin-service machine extra"#)).is_err());
    }
}
