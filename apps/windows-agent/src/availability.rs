//! Boot presence only. This service has no capture, input, session or process-launch authority.
use crate::{client, credentials, load_identity, validate_server, HostError};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_service::{
    define_windows_service,
    service::{
        PowerEventParam, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl,
        ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceFailureActions,
        ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus,
        ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE},
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
                ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            GetFileSecurityW, GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY,
            TOKEN_USER,
        },
        Storage::FileSystem::CreateDirectoryW,
        System::{
            Com::CoTaskMemFree,
            RemoteDesktop::*,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
        UI::Shell::SHGetKnownFolderPath,
    },
};
use zeroize::Zeroize;

pub(crate) const PRIVATE_ACL: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
// Explicit file read/execute bits: Windows maps generic GR/GX at creation, which
// would make an otherwise exact descriptor comparison reject its own directory.
pub(crate) const PUBLIC_ACL: &str =
    "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
const MAX_BINARY: usize = 256 * 1024 * 1024;
const SECURITY: u32 = 1 | 2 | 4; // owner, group, DACL
static MACHINE: OnceLock<String> = OnceLock::new();
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn name(machine: &str) -> String {
    format!("BeaconRemoteAvailability-{machine}")
}
fn valid_machine(machine: &str) -> Result<(), HostError> {
    uuid::Uuid::parse_str(machine)?;
    Ok(())
}

/// The Windows result of the last failed known-folder lookup (0 when none failed).
pub(crate) static LAST_FOLDER_RESULT: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

/// Asks Windows for a known folder with the given flags and returns the Windows result and the text.
fn ask_known_folder(id: &GUID, flags: u32) -> (i32, Option<PathBuf>) {
    let mut raw = null_mut();
    let result = unsafe { SHGetKnownFolderPath(id, flags as _, null_mut(), &mut raw) };
    if result < 0 || raw.is_null() {
        return (result, None);
    }
    let path = unsafe {
        let mut len = 0;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
        CoTaskMemFree(raw.cast());
        PathBuf::from(text)
    };
    (result, Some(path))
}

pub(crate) fn known_folder(id: &GUID) -> Result<PathBuf, HostError> {
    // The sign-in worker is a restricted SYSTEM token running in a user session, where per-user folder
    // resolution can fail. Program Files and ProgramData are never redirected per user.
    const KF_FLAG_DEFAULT_PATH: u32 = 0x0000_0400;
    const KF_FLAG_DONT_VERIFY: u32 = 0x0000_4000;
    let (result, path) = ask_known_folder(id, 0);
    if let Some(path) = path {
        return Ok(path);
    }
    // Keep the Windows result: a failing worker reports it in its exit status.
    LAST_FOLDER_RESULT.store(result as u32, std::sync::atomic::Ordering::Relaxed);
    // The sign-in supervisor resolves these two folders itself and hands them to its worker in the
    // environment. Callers still verify the folder's owner, permissions and the binary hash.
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles};
    let same = |a: &GUID, b: &GUID| {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    };
    let name = if same(id, &FOLDERID_ProgramFiles) {
        Some("ProgramFiles")
    } else if same(id, &FOLDERID_ProgramData) {
        Some("ProgramData")
    } else {
        None
    };
    if let Some(value) = name.and_then(std::env::var_os) {
        let path = PathBuf::from(value);
        if path.is_absolute() && !path.to_string_lossy().contains('%') {
            // Recovered: a later, unrelated failure must not be reported as this lookup.
            LAST_FOLDER_RESULT.store(0, std::sync::atomic::Ordering::Relaxed);
            return Ok(path);
        }
    }
    // Last resort: the default location, without creating or verifying anything. Windows can return it with an
    // unexpanded variable such as %SystemDrive%, which is never a usable path.
    if let (_, Some(path)) = ask_known_folder(id, KF_FLAG_DEFAULT_PATH | KF_FLAG_DONT_VERIFY) {
        if path.is_absolute() && !path.to_string_lossy().contains('%') {
            return Ok(path);
        }
    }
    Err(format!("Windows folder unavailable ({result:#010x})").into())
}
fn roots() -> Result<(PathBuf, PathBuf), HostError> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles};
    Ok((
        known_folder(&FOLDERID_ProgramFiles)?.join("Beacon Remote Availability"),
        known_folder(&FOLDERID_ProgramData)?.join("BeaconRemoteAvailability"),
    ))
}
pub(crate) fn reject_reparse(path: &Path) -> Result<(), HostError> {
    use std::os::windows::fs::MetadataExt;
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_attributes() & 0x400 != 0 => {
                return Err("Availability paths must not contain reparse points".into())
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
pub(crate) unsafe fn descriptor_string(sd: *mut std::ffi::c_void) -> Result<String, HostError> {
    let mut output = null_mut();
    if ConvertSecurityDescriptorToStringSecurityDescriptorW(
        sd,
        1,
        SECURITY,
        &mut output,
        null_mut(),
    ) == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut len = 0;
    while *output.add(len) != 0 {
        len += 1;
    }
    let value = String::from_utf16_lossy(std::slice::from_raw_parts(output, len));
    LocalFree(output.cast());
    Ok(value)
}
// Atomic creation with an exact protected ACL; reject pre-created or modified directories.
pub(crate) fn secure_directory(path: &Path, acl: &str) -> Result<(), HostError> {
    reject_reparse(path)?;
    unsafe {
        let mut sd = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(acl).as_ptr(),
            1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = (|| -> Result<(), HostError> {
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let path_wide = wide(&path.to_string_lossy());
            if CreateDirectoryW(path_wide.as_ptr(), &attributes) == 0
                && GetLastError() != ERROR_ALREADY_EXISTS
            {
                return Err(std::io::Error::last_os_error().into());
            }
            reject_reparse(path)?;
            let mut needed = 0;
            GetFileSecurityW(path_wide.as_ptr(), SECURITY, null_mut(), 0, &mut needed);
            let mut current = vec![0u8; needed as usize];
            if GetFileSecurityW(
                path_wide.as_ptr(),
                SECURITY,
                current.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            // Windows may add the auto-inheritance bookkeeping flag to a protected ACL at creation.
            // Compare the complete owner/group/ACE list; only that non-authorizing flag is ignored.
            if descriptor_string(current.as_mut_ptr().cast())?.replace("D:PAI", "D:P")
                != descriptor_string(sd)?.replace("D:PAI", "D:P")
            {
                return Err(
                    "Availability directory permissions changed; refusing to use it".into(),
                );
            }
            Ok(())
        })();
        LocalFree(sd);
        result
    }
}

#[derive(Serialize, Deserialize)]
struct BootIdentity {
    machine: String,
    server: String,
    owner_sid: String,
    secret: [u8; 32],
}
impl Drop for BootIdentity {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}
#[derive(Serialize, Deserialize)]
struct PublicBinding {
    machine: String,
    server: String,
    public_key: String,
    owner_sid: String,
}

pub(crate) unsafe fn sid_of_token(token: HANDLE) -> Result<String, HostError> {
    let mut len = 0;
    GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
    let mut buffer = vec![0u8; len as usize];
    if GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), len, &mut len) == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
    let mut sid = null_mut();
    if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut len = 0;
    while *sid.add(len) != 0 {
        len += 1;
    }
    let value = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
    LocalFree(sid.cast());
    Ok(value)
}
pub(crate) fn current_sid() -> Result<String, HostError> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = sid_of_token(token);
        CloseHandle(token);
        result
    }
}

/// Installation is the only elevated operation. All arguments are public, never machine secrets.
pub fn elevate(action: &str, machine: &str, server: &str, owner: &str) -> Result<(), HostError> {
    valid_machine(machine)?;
    if !matches!(action, "boot-install" | "boot-uninstall") {
        return Err("Unknown availability action".into());
    }
    let server = validate_server(server)?.to_string();
    if !owner.starts_with("S-1-")
        || !owner
            .bytes()
            .all(|c| c.is_ascii_digit() || c == b'S' || c == b'-')
    {
        return Err("Invalid Windows owner".into());
    }
    match crate::elevation::installed_agent()?
        .run_as_administrator(&format!("{action} {machine} \"{server}\" {owner}"))
    {
        Some(true) => Ok(()),
        Some(false) => {
            Err("Boot availability setup failed; unattended desktop access was not enabled".into())
        }
        None => Err("Windows administrator approval was cancelled or unavailable".into()),
    }
}

fn bind(public_key: Option<&str>) -> Result<(), HostError> {
    let identity = load_identity()?;
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!(
        "beacon-remote:boot-binding:v1\n{}\n{}\n{}\n{}",
        identity.machine_id,
        timestamp,
        nonce,
        public_key.unwrap_or("off")
    );
    let key = SigningKey::from_bytes(&identity.secret_key);
    let response=client()?.post(validate_server(&identity.server)?.join("/api/agent/boot-binding")?).json(&serde_json::json!({"version":1,"machineId":identity.machine_id,"timestamp":timestamp,"nonce":nonce,"publicKey":public_key,"signature":STANDARD.encode(key.sign(message.as_bytes()).to_bytes())})).send()?;
    if !response.status().is_success() {
        return Err("The server did not accept boot availability".into());
    }
    Ok(())
}
pub fn setup() -> Result<(), HostError> {
    let identity = load_identity()?;
    elevate(
        "boot-install",
        &identity.machine_id,
        &identity.server,
        &current_sid()?,
    )?;
    finish_setup()
}

/// After an elevated install (alone or with sign-in access): check the public binding it wrote and tell the server.
pub(crate) fn finish_setup() -> Result<(), HostError> {
    let identity = load_identity()?;
    let (programs, _) = roots()?;
    let path = programs.join(&identity.machine_id).join("public.json");
    reject_reparse(&path)?;
    let binding: PublicBinding = serde_json::from_slice(&fs::read(path)?)?;
    if binding.machine != identity.machine_id
        || binding.server != validate_server(&identity.server)?.to_string()
    {
        return Err("Availability binding did not match this computer".into());
    }
    bind(Some(&binding.public_key))
}

/// Read the actual SCM startup configuration; a manifest alone is not proof that
/// Windows will start the service. This never installs, starts or elevates anything.
pub fn starts_at_boot() -> Result<bool, HostError> {
    if !crate::is_paired() {
        return Ok(false);
    }
    let identity = load_identity()?;
    let (programs, _) = roots()?;
    let manifest = programs.join(&identity.machine_id).join("public.json");
    reject_reparse(&manifest)?;
    if !manifest.exists() {
        return Ok(false);
    }
    let binding: PublicBinding = serde_json::from_slice(&fs::read(manifest)?)?;
    if binding.machine != identity.machine_id
        || binding.server != validate_server(&identity.server)?.to_string()
        || binding.owner_sid != current_sid()?
    {
        return Err("Boot availability belongs to a different pairing".into());
    }
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(name(&identity.machine_id), ServiceAccess::QUERY_CONFIG) {
        Ok(service) => Ok(service.query_config()?.start_type == ServiceStartType::AutoStart),
        Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060) => {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

pub fn remove() -> Result<(), HostError> {
    let identity = load_identity()?;
    let (programs, _) = roots()?;
    let installed = programs.join(&identity.machine_id).join("public.json");
    reject_reparse(&installed)?;
    if !installed.exists() {
        let _ = bind(None);
        return Ok(());
    }
    elevate(
        "boot-uninstall",
        &identity.machine_id,
        &identity.server,
        &current_sid()?,
    )?;
    // Local removal works offline; a leftover public binding has no key that can report presence.
    let _ = bind(None);
    Ok(())
}

/// Boot service files that belong to nothing any more; no Windows user's installation. Returns what could not be removed.
pub(crate) fn remove_abandoned() -> Vec<String> {
    let mut problems = Vec::new();
    let Ok((programs, data)) = roots() else {
        return problems;
    };
    // Files whose installation is gone, from a removal that was interrupted or done by a version before ADR 0081. The
    // key goes first in every removal, so where it still is, something is installed or being installed.
    for root in [&programs, &data] {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let Ok(machine) = entry.file_name().into_string() else {
                continue;
            };
            if valid_machine(&machine).is_ok()
                && !installed(&machine)
                && !data.join(&machine).join("identity.dpapi").exists()
                && !service_exists(&name(&machine))
            {
                if let Err(error) = remove_files(&programs, &data, &machine) {
                    problems.push(format!("boot {machine}: {error}"));
                }
            }
        }
    }
    problems
}

/// The uninstaller calls this before deleting the user's identity or installed binaries.
/// Public manifests are administrator-controlled, so cleanup also works after local unpairing.
/// Elevated part of one-step cleanup: removes every boot availability install that belongs to `owner` (old pairings
/// included). Returns what could not be removed; other owners' installs are left alone.
pub(crate) fn uninstall_owned(owner: &str) -> Vec<String> {
    let mut problems = remove_abandoned();
    let Ok((programs, _)) = roots() else {
        return problems;
    };
    let Ok(entries) = fs::read_dir(&programs) else {
        return problems;
    };
    // Every entry: a limit here would leave a person's own install behind on a computer many people share.
    for entry in entries.flatten() {
        let machine = entry.file_name().to_string_lossy().into_owned();
        if valid_machine(&machine).is_err() {
            continue;
        }
        let binding = fs::read(entry.path().join("public.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<PublicBinding>(&bytes).ok());
        // A folder without a readable binding is left for an interactive check rather than guessed at.
        if binding
            .as_ref()
            .is_some_and(|binding| binding.owner_sid == owner)
        {
            if let Err(error) = uninstall(&machine) {
                problems.push(format!("boot {machine}: {error}"));
            }
        }
    }
    problems
}

fn remove_for_user(interactive: bool) -> Result<(), HostError> {
    let (programs, _) = roots()?;
    if !programs.exists() {
        return Ok(());
    }
    reject_reparse(&programs)?;
    let owner = current_sid()?;
    for directory in fs::read_dir(programs)? {
        let path = directory?.path().join("public.json");
        if !path.exists() {
            continue;
        }
        reject_reparse(&path)?;
        let binding: PublicBinding = serde_json::from_slice(&fs::read(&path)?)?;
        if binding.owner_sid != owner {
            continue;
        }
        if !interactive {
            return Err("Unattended boot availability needs an interactive uninstall with Windows administrator approval".into());
        }
        elevate("boot-uninstall", &binding.machine, &binding.server, &owner)?;
    }
    if crate::is_paired() {
        let _ = bind(None);
    }
    Ok(())
}

pub fn command(arguments: &[String]) -> Option<Result<(), HostError>> {
    match arguments.get(1).map(String::as_str) {
        Some("boot-status") if arguments.len() == 2 => Some((|| {
            println!(
                "{}",
                if starts_at_boot()? {
                    "enabled"
                } else {
                    "disabled"
                }
            );
            Ok(())
        })()),
        Some("boot-remove-local") => Some((|| {
            let interactive = !arguments.iter().any(|arg| arg == "--silent");
            // The legacy uninstaller entry point must also remove a separately
            // installed sign-in endpoint before the user's identity disappears.
            crate::signin_endpoint::remove_for_user(interactive)?;
            remove_for_user(interactive)
        })()),
        Some("boot-install") if arguments.len() == 5 => {
            crate::elevation::only_system_libraries();
            Some(install(&arguments[2], &arguments[3], &arguments[4]))
        }
        Some("boot-uninstall") if arguments.len() >= 3 => {
            crate::elevation::only_system_libraries();
            Some(uninstall(&arguments[2]))
        }
        Some("boot-service") if arguments.len() == 3 => Some((|| {
            valid_machine(&arguments[2])?;
            let _ = MACHINE.set(arguments[2].clone());
            service_dispatcher::start(name(&arguments[2]), ffi_main)?;
            Ok(())
        })()),
        _ => None,
    }
}

/// The elevated half of one-step unattended setup (`unattended-install`), run beside the sign-in service install.
pub(crate) fn install_elevated(machine: &str, server: &str, owner: &str) -> Result<(), HostError> {
    install(machine, server, owner)
}

/// Windows starts the service again after a crash, the last wait over and over: without it a computer that nobody signed
/// in to looks switched off until it restarts.
fn recovery_policy() -> ServiceFailureActions {
    let restart = |seconds| ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(seconds),
    };
    ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart(5), restart(60), restart(300)]),
    }
}
fn install(machine: &str, server: &str, owner: &str) -> Result<(), HostError> {
    valid_machine(machine)?;
    let server = validate_server(server)?.to_string();
    // Only a syntactically valid SID can enter service state, even through a direct elevated invocation.
    if !owner.starts_with("S-1-")
        || !owner
            .bytes()
            .all(|c| c.is_ascii_digit() || c == b'S' || c == b'-')
    {
        return Err("Invalid owner SID".into());
    }
    let (programs, data) = roots()?;
    secure_directory(&programs, PUBLIC_ACL)?;
    secure_directory(&data, PRIVATE_ACL)?;
    let programs = programs.join(machine);
    let data = data.join(machine);
    secure_directory(&programs, PUBLIC_ACL)?;
    secure_directory(&data, PRIVATE_ACL)?;
    let state = data.join("identity.dpapi");
    let identity = if state.exists() {
        reject_reparse(&state)?;
        let mut bytes = credentials::unprotect(&fs::read(&state)?)?;
        let parsed = serde_json::from_slice::<BootIdentity>(&bytes);
        bytes.zeroize();
        let identity = parsed?;
        if identity.machine != machine || identity.server != server || identity.owner_sid != owner {
            return Err("Availability is already bound to another owner or server".into());
        }
        identity
    } else {
        let identity = BootIdentity {
            machine: machine.into(),
            server: server.clone(),
            owner_sid: owner.into(),
            secret: SigningKey::generate(&mut rand::rng()).to_bytes(),
        };
        let mut bytes = serde_json::to_vec(&identity)?;
        let encrypted = credentials::protect_machine(&bytes);
        bytes.zeroize();
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&state)?
            .write_all(&encrypted?)?;
        identity
    };
    let public = PublicBinding {
        machine: machine.into(),
        server,
        owner_sid: owner.into(),
        public_key: STANDARD.encode(
            SigningKey::from_bytes(&identity.secret)
                .verifying_key()
                .as_bytes(),
        ),
    };
    fs::write(programs.join("public.json"), serde_json::to_vec(&public)?)?;
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let service_name = name(machine);
    if let Ok(existing) = manager.open_service(
        &service_name,
        ServiceAccess::QUERY_STATUS | ServiceAccess::STOP,
    ) {
        if existing.query_status()?.current_state != ServiceState::Stopped {
            let _ = existing.stop();
            for _ in 0..100 {
                if existing.query_status()?.current_state == ServiceState::Stopped {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if existing.query_status()?.current_state != ServiceState::Stopped {
            return Err("Availability service did not stop".into());
        }
    }
    let executable = programs.join("beacon-remote-agent.exe");
    reject_reparse(&executable)?;
    // The program that was approved, checked again here: it ran from a folder its Windows user can write to.
    let mut source = crate::elevation::Program::open(&std::env::current_exe()?)?;
    fs::write(&executable, source.bytes(MAX_BINARY)?)?;
    let info = ServiceInfo {
        name: service_name.clone().into(),
        display_name: format!("Beacon Remote boot availability ({})", &machine[..8]).into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: executable,
        launch_arguments: vec!["boot-service".into(), machine.into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
    let service = match manager.open_service(&service_name, access) {
        Ok(s) => {
            s.change_config(&info)?;
            s
        }
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1060) => {
            manager.create_service(&info, access)?
        }
        Err(e) => return Err(e.into()),
    };
    service.update_failure_actions(recovery_policy())?;
    // It ends with an error only when it could not read its own files; a stop or a removal ends without one.
    service.set_failure_actions_on_non_crash_failures(true)?;
    service.start::<&str>(&[])?;
    Ok(())
}
/// Elevated or SYSTEM. Can be repeated: `public.json` goes last, so whatever an interrupted removal left is found again.
pub(crate) fn uninstall(machine: &str) -> Result<(), HostError> {
    valid_machine(machine)?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(
        name(machine),
        ServiceAccess::STOP | ServiceAccess::QUERY_STATUS | ServiceAccess::DELETE,
    ) {
        Ok(service) => {
            if service.query_status()?.current_state != ServiceState::Stopped {
                let _ = service.stop();
            }
            for _ in 0..100 {
                if service.query_status()?.current_state == ServiceState::Stopped {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if service.query_status()?.current_state != ServiceState::Stopped {
                return Err("Availability service did not stop".into());
            }
            match service.delete() {
                // Already going, because it is removing itself.
                Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1072) => (),
                deleted => deleted?,
            }
        }
        // Not installed, or marked for deletion and only waiting for its process to end.
        Err(windows_service::Error::Winapi(e)) if matches!(e.raw_os_error(), Some(1060 | 1072)) => {
        }
        Err(e) => return Err(e.into()),
    }
    let (programs, data) = roots()?;
    remove_files(&programs, &data, machine)
}

/// Only the files setup made; anything else stays, with its folder.
fn remove_files(programs: &Path, data: &Path, machine: &str) -> Result<(), HostError> {
    use crate::self_removal::{delete, delete_if_empty, step_aside, ORDERED};
    delete(&data.join(machine).join("identity.dpapi"))?;
    step_aside(&programs.join(machine))?;
    delete(&programs.join(machine).join("beacon-remote-agent.exe"))?;
    delete(&data.join(machine).join(crate::removal::SERVER_KEY))?;
    delete(&data.join(machine).join(ORDERED))?;
    delete_if_empty(&data.join(machine))?;
    delete(&programs.join(machine).join("public.json"))?;
    delete_if_empty(&programs.join(machine))?;
    // The shared folders, with the last installation.
    delete_if_empty(data)?;
    delete_if_empty(programs)
}

/// Whether Windows has a service of this name. If that cannot be found out, it counts as one.
pub(crate) fn service_exists(name: &str) -> bool {
    let exists = || -> windows_service::Result<()> {
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?
            .open_service(name, ServiceAccess::QUERY_STATUS)
            .map(|_| ())
    };
    !matches!(exists(), Err(windows_service::Error::Winapi(error)) if error.raw_os_error() == Some(1060))
}

pub(crate) fn removal_complete(machine: &str) -> Result<bool, HostError> {
    use windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles;
    let (programs, data) = roots()?;
    let cleanup = known_folder(&FOLDERID_ProgramFiles)?.join("Beacon Remote Cleanup");
    if cleanup.try_exists()? && fs::read_dir(cleanup)?.next().is_some() {
        return Ok(false);
    }
    Ok(!service_exists(&name(machine))
        && !programs.join(machine).try_exists()?
        && !data.join(machine).try_exists()?)
}

/// Whether anything of this computer's boot service is still installed.
pub(crate) fn installed(machine: &str) -> bool {
    roots().is_ok_and(|(programs, _)| programs.join(machine).join("public.json").exists())
}

/// This service, after a removal order was checked: the sign-in service of the same installation too when it is not
/// running to do that itself, then this one.
fn remove_self(machine: &str) -> Result<(), HostError> {
    let (programs, data) = roots()?;
    crate::signin_endpoint::remove_if_stopped(machine)?;
    delete_own_files_first(&data, machine)?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    match manager.open_service(name(machine), ServiceAccess::DELETE) {
        Ok(service) => match service.delete() {
            Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1072) => (),
            deleted => deleted?,
        },
        Err(windows_service::Error::Winapi(e)) if matches!(e.raw_os_error(), Some(1060 | 1072)) => {
        }
        Err(e) => return Err(e.into()),
    }
    remove_files(&programs, &data, machine)
}
/// The key goes while the service still exists: whatever happens after this, nothing here can act for the computer.
fn delete_own_files_first(data: &Path, machine: &str) -> Result<(), HostError> {
    crate::self_removal::delete(&data.join(machine).join("identity.dpapi"))
}

/// Modern standby (ADR 0124): the screen is off and Windows has stopped the programs of the signed-in person. Beacon's own
/// app always does a little, so one that did nothing since the last look has been stopped. While something keeps the
/// computer working with its screen off, the app goes on and this is not sleep.
struct Standby {
    possible: bool,
    /// The app and the processor time it had used at the last look with the screen off.
    before: Option<Vec<(u32, u64)>>,
    /// How many more looks may find the app busy before this is not sleep any more; 0 while awake.
    stirs: u32,
}
/// Windows lets the programs run for some seconds now and then while the computer sleeps on.
const STIRS: u32 = 2;
/// Told by Windows, at once when asked for and at every change.
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
impl Standby {
    fn watch() -> Self {
        Self {
            possible: crate::power::sleeps_connected() && watch_screen(),
            before: None,
            stirs: 0,
        }
    }
    fn asleep(&mut self) -> bool {
        let off = self.possible && SCREEN_OFF.load(Ordering::Acquire);
        self.look(off.then(app_cycles))
    }
    /// `now`: the app's processor time, or None while the screen is on.
    fn look(&mut self, now: Option<Vec<(u32, u64)>>) -> bool {
        // Without the app nothing can be told.
        let still = now.as_ref().is_some_and(|app| !app.is_empty()) && now == self.before;
        let asleep = now.is_some() && (still || self.stirs > 0);
        self.stirs = match (asleep, still) {
            (false, _) => 0,
            (true, true) => STIRS,
            (true, false) => self.stirs - 1,
        };
        self.before = now;
        asleep
    }
}
fn watch_screen() -> bool {
    use windows_sys::Win32::{
        System::{
            Power::{
                PowerSettingRegisterNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
                POWERBROADCAST_SETTING,
            },
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
        },
        UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK,
    };
    unsafe extern "system" fn told(
        _: *const core::ffi::c_void,
        _: u32,
        setting: *const core::ffi::c_void,
    ) -> u32 {
        // SAFETY: for this setting Windows hands over one number: 0 off, 1 on, 2 dimmed.
        if let Some(setting) = unsafe { setting.cast::<POWERBROADCAST_SETTING>().as_ref() } {
            SCREEN_OFF.store(setting.Data[0] == 0, Ordering::Release);
        }
        0
    }
    let mut wanted = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(told),
        Context: null_mut(),
    };
    let mut handle = null_mut();
    // SAFETY: Windows copies `wanted`; the registration lasts until this service ends.
    unsafe {
        PowerSettingRegisterNotification(
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_CALLBACK,
            (&raw mut wanted).cast(),
            &mut handle,
        ) == 0
    }
}
/// Beacon's app in the session at the screen, and the processor time it has used.
fn app_cycles() -> Vec<(u32, u64)> {
    use windows_sys::Win32::System::{
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        WindowsProgramming::QueryProcessCycleTime,
    };
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    crate::signin_prompt::processes(session, "beacon-remote-host.exe", |_| true)
        .into_iter()
        .map(|id| {
            let mut cycles = 0;
            // SAFETY: a handle Windows gave is closed once; `cycles` outlives the call.
            unsafe {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
                if !process.is_null() {
                    QueryProcessCycleTime(process, &mut cycles);
                    CloseHandle(process);
                }
            }
            (id, cycles)
        })
        .collect()
}

fn desktop_state(owner: &str) -> &'static str {
    unsafe {
        let mut sessions = null_mut();
        let mut count = 0;
        if WTSEnumerateSessionsW(null_mut(), 0, 1, &mut sessions, &mut count) == 0 {
            return "starting";
        }
        let mut state = "signed-out";
        for entry in std::slice::from_raw_parts(sessions, count as usize) {
            let mut token = null_mut();
            if WTSQueryUserToken(entry.SessionId, &mut token) == 0 {
                continue;
            }
            let matches = sid_of_token(token).is_ok_and(|sid| sid == owner);
            CloseHandle(token);
            if !matches {
                continue;
            }
            state = "locked";
            let mut buffer = null_mut();
            let mut bytes = 0;
            if WTSQuerySessionInformationW(
                null_mut(),
                entry.SessionId,
                WTSSessionInfoEx,
                &mut buffer,
                &mut bytes,
            ) != 0
            {
                if bytes as usize >= std::mem::size_of::<WTSINFOEXW>() {
                    let info = &*buffer.cast::<WTSINFOEXW>();
                    if info.Level == 1
                        && info.Data.WTSInfoExLevel1.SessionFlags == 1
                        && entry.State == WTSActive
                    {
                        state = "starting";
                    }
                }
                WTSFreeMemory(buffer.cast());
            }
            if state == "starting" {
                break;
            }
        }
        WTSFreeMemory(sessions.cast());
        state
    }
}
define_windows_service!(ffi_main, service_main);
fn service_main(_: Vec<OsString>) {
    let _ = run_service();
}
/// Signs one report of this service.
fn heartbeat(
    machine: &str,
    key: &SigningKey,
    state: &str,
) -> Result<(String, serde_json::Value), HostError> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message =
        format!("beacon-remote:boot-heartbeat:v1\n{machine}\n{timestamp}\n{nonce}\n{state}");
    let signature = STANDARD.encode(key.sign(message.as_bytes()).to_bytes());
    let body = serde_json::json!({"version":1,"machineId":machine,"timestamp":timestamp,"nonce":nonce,"state":state,"signature":signature});
    Ok((nonce, body))
}
/// What Windows allows a service before it sleeps is about two seconds; it waits for the handler that long.
const LAST_WORD: Duration = Duration::from_millis(1500);
/// After "asleep" the ordinary reports wait this long, or until Windows says that it is back.
const LEAVING: Duration = Duration::from_secs(20);
type LastWord = Box<dyn Fn(&str) + Send>;

fn run_service() -> Result<(), HostError> {
    let machine = MACHINE.get().ok_or("Missing service identity")?;
    let cancel = Arc::new(AtomicBool::new(false));
    let stopping = cancel.clone();
    // Set once the identity is known.
    let last_word: Arc<Mutex<Option<LastWord>>> = Arc::default();
    let leaving: Arc<Mutex<Option<Instant>>> = Arc::default();
    let left = leaving.clone();
    let say = last_word.clone();
    let leave = move |state: &str| {
        if let Ok(mut left) = left.lock() {
            *left = Some(Instant::now());
        }
        if let Ok(say) = say.lock() {
            if let Some(say) = say.as_ref() {
                say(state);
            }
        }
    };
    let back = leaving.clone();
    let handle = service_control_handler::register(name(machine), move |event| match event {
        ServiceControl::Stop => {
            stopping.store(true, Ordering::Release);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Preshutdown => {
            // Said first: the process ends once the service has stopped.
            leave("off");
            stopping.store(true, Ordering::Release);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::PowerEvent(PowerEventParam::Suspend) => {
            leave("asleep");
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::PowerEvent(
            PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend,
        ) => {
            if let Ok(mut left) = back.lock() {
                *left = None;
            }
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::PowerEvent(_) => ServiceControlHandlerResult::NoError,
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let status = |state, code| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP
                // Before the other services stop, so there is still a network.
                | ServiceControlAccept::PRESHUTDOWN
                | ServiceControlAccept::POWER_EVENT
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
        let (programs, data) = roots()?;
        secure_directory(&programs, PUBLIC_ACL)?;
        secure_directory(&data, PRIVATE_ACL)?;
        secure_directory(&data.join(machine), PRIVATE_ACL)?;
        let ordered = data.join(machine).join(crate::self_removal::ORDERED);
        let remove = || {
            // Until it is done: the next start carries on from the marker.
            while !cancel.load(Ordering::Acquire) && remove_self(machine).is_err() {
                crate::pause(&cancel, Duration::from_secs(60));
            }
        };
        if ordered.exists() {
            remove();
            return Ok(());
        }
        let path = data.join(machine).join("identity.dpapi");
        reject_reparse(&path)?;
        let mut bytes = credentials::unprotect(&fs::read(path)?)?;
        let parsed = serde_json::from_slice::<BootIdentity>(&bytes);
        bytes.zeroize();
        let identity = parsed?;
        if identity.machine != *machine {
            return Err("Service identity mismatch".into());
        }
        let server = validate_server(&identity.server)?;
        let http = client()?;
        let key = SigningKey::from_bytes(&identity.secret);
        let server_key_file = data.join(machine).join(crate::removal::SERVER_KEY);
        let mut server_key = crate::removal::ServerKey::kept(
            crate::signin_files::read(&server_key_file, crate::signin_files::PRIVATE_FILE, 32).ok(),
        );
        let to = server.join("/api/boot/heartbeat")?;
        if let Ok(mut say) = last_word.lock() {
            let (http, key, to) = (http.clone(), key.clone(), to.clone());
            let owner = identity.owner_sid.clone();
            *say = Some(Box::new(move |state| {
                // Windows' fast startup shuts down by signing everybody out and hibernating.
                let state = if desktop_state(&owner) == "signed-out" {
                    "off"
                } else {
                    state
                };
                if let Ok((_, body)) = heartbeat(machine, &key, state) {
                    let _ = http.post(to.clone()).timeout(LAST_WORD).json(&body).send();
                }
            }));
        }
        let mut standby = Standby::watch();
        while !cancel.load(Ordering::Acquire) {
            // "Asleep" stays the last word until the computer has slept, or did not after all.
            if leaving
                .lock()
                .is_ok_and(|at| at.is_some_and(|at| at.elapsed() < LEAVING))
            {
                crate::pause(&cancel, Duration::from_millis(500));
                continue;
            }
            let asleep = standby.asleep();
            let state = if asleep {
                "asleep"
            } else if crate::offline::chosen_by(&identity.owner_sid) {
                // Windows is there and the app is not: the site then says to choose Go online, locked or not.
                "starting"
            } else {
                desktop_state(&identity.owner_sid)
            };
            let (nonce, body) = heartbeat(machine, &key, state)?;
            // A rejected binding may be waiting for first setup to finish. No commands are processed.
            let response = http.post(to.clone()).json(&body).send();
            // Only the server's signed order removes this service, whatever the status says (ADR 0081).
            let asked = crate::removal::Asked {
                server: &server,
                component: crate::removal::Component::Boot,
                machine,
                key: &key.verifying_key(),
                nonce: &nonce,
                server_key: server_key.get(),
            };
            let accepted = response
                .as_ref()
                .is_ok_and(|reply| reply.status().is_success());
            if response
                .ok()
                .and_then(crate::removal::read_answer)
                .is_some_and(|answer| asked.ordered(&answer))
            {
                crate::signin_files::create(&ordered, &[], crate::signin_files::PRIVATE_FILE)?;
                remove();
                break;
            }
            if accepted {
                server_key.learn(&http, &server, |key| {
                    crate::signin_files::create(
                        &server_key_file,
                        key,
                        crate::signin_files::PRIVATE_FILE,
                    )
                    .is_ok()
                });
            }
            // Back again is said at once.
            let next = Instant::now() + Duration::from_secs(15);
            while Instant::now() < next
                && !cancel.load(Ordering::Acquire)
                && (!asleep || SCREEN_OFF.load(Ordering::Acquire))
            {
                crate::pause(&cancel, Duration::from_secs(1));
            }
        }
        Ok(())
    })();
    handle.set_service_status(status(
        ServiceState::Stopped,
        if result.is_ok() { 0 } else { 1 },
    ))?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asleep_is_only_said_when_the_app_stood_still_with_the_screen_off() {
        let mut standby = Standby {
            possible: true,
            before: None,
            stirs: 0,
        };
        assert!(!standby.look(None));
        // The screen just went off, and a copy still runs.
        assert!(!standby.look(Some(vec![(7, 100)])));
        assert!(!standby.look(Some(vec![(7, 130)])));
        assert!(standby.look(Some(vec![(7, 130)])));
        assert!(standby.look(Some(vec![(7, 130)])));
        // It stirs for some seconds and sleeps on.
        assert!(standby.look(Some(vec![(7, 140)])));
        assert!(standby.look(Some(vec![(7, 150)])));
        assert!(standby.look(Some(vec![(7, 150)])));
        // It works on with its screen off.
        assert!(standby.look(Some(vec![(7, 160)])));
        assert!(standby.look(Some(vec![(7, 170)])));
        assert!(!standby.look(Some(vec![(7, 180)])));
        assert!(!standby.look(Some(vec![(7, 190)])));
        assert!(standby.look(Some(vec![(7, 190)])));
        assert!(!standby.look(None));
        // The app is not running.
        assert!(!standby.look(Some(Vec::new())));
        assert!(!standby.look(Some(Vec::new())));
        assert!(!standby.look(Some(vec![(7, 130)])));
        assert!(standby.look(Some(vec![(7, 130)])));
        // The screen is on: not asleep at once, nor by what was seen before.
        assert!(!standby.look(None));
        assert!(!standby.look(Some(vec![(7, 130)])));
    }
    #[test]
    fn windows_tells_the_state_of_the_screen() {
        assert!(watch_screen());
    }
    #[test]
    fn protected_directories_are_reusable_but_different_permissions_are_rejected() {
        // Real NTFS security boundary, under a disposable user-owned directory; no SCM or elevation.
        let root =
            std::env::temp_dir().join(format!("beacon-availability-acl-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let sid = current_sid().unwrap();
        let acl = format!("O:{sid}G:{sid}D:P(A;OICI;FA;;;{sid})");
        let folder = root.join("protected");
        let public = root.join("public");
        let result = (|| -> Result<(), HostError> {
            secure_directory(&folder, &acl)?;
            secure_directory(&folder, &acl)?;
            let different = format!("O:{sid}G:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;GR;;;BU)");
            assert!(secure_directory(&folder, &different).is_err());
            let readable = format!("O:{sid}G:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;0x1200a9;;;BU)");
            secure_directory(&public, &readable)?;
            secure_directory(&public, &readable)?;
            Ok(())
        })();
        fs::remove_dir(&folder).unwrap();
        if public.exists() {
            fs::remove_dir(&public).unwrap();
        }
        fs::remove_dir(&root).unwrap();
        result.unwrap();
    }
}
