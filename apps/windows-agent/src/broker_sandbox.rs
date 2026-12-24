//! ADR 0069 stage 4b, slice 1: start the network broker with the least the network needs, and the one private pipe
//! to it. Only builds with the `network-broker` feature start it; others keep the in-process network path.
//!
//! The broker runs:
//! - in an AppContainer (`BeaconRemote.NetworkBroker`) whose only capability is the client network
//!   (`internetClient`), with every privilege removed;
//! - in a job that kills it when the worker closes the job, lets it start no process of its own, and refuses USER
//!   handles from outside the job, the clipboard, system settings, desktop switches and exiting Windows;
//! - on a desktop of a window station made for it. Windows grants every AppContainer the interactive `Default`
//!   desktop of `WinSta0` (Store apps run there), so a private desktop on `WinSta0` would still leave the console's
//!   desktop open to the broker (the probe test measured every right but switching). From its own window station it
//!   cannot open `WinSta0` (refused by name), so neither of the console's desktops.
//!
//! The pipe is created by the worker, first instance only, one instance, local clients only, its DACL granting SYSTEM,
//! the launching account and the AppContainer (an AppContainer needs both its own grant and its account's), labelled
//! low integrity so the AppContainer may write to it. The connection counts only if the client's process is the
//! broker: anything else ends it (fail closed). A broker that does not connect in time is refused the same way.
//!
//! Open for review (stage 4c): the broker is derived from the worker's own token (SYSTEM in the service) inside the
//! AppContainer; deriving it from a low-privilege service identity instead (ADR 0069 rule 3) needs the lab. Windows
//! makes a desktop only in the calling process's window station, so the launcher switches its own station for the
//! moment it takes (under a lock, as Chromium's sandbox does); a worker thread opening the input desktop in that
//! moment would fail. Start the broker before the worker's desktop threads, or review that window.
use crate::HostError;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    path::Path,
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        DuplicateHandle, GetLastError, LocalFree, DUPLICATE_SAME_ACCESS, ERROR_IO_PENDING,
        ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            ConvertStringSidToSidW, SDDL_REVISION_1,
        },
        Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
        FreeSid, GetTokenInformation,
        Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName},
        TokenUser, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
        TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
            JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
            JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
            JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
            JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        },
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        },
        StationsAndDesktops::{
            CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW,
            GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation, HDESK,
            HWINSTA, UOI_NAME,
        },
        Threading::{
            CreateEventW, CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess,
            GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcessToken, ResumeThread,
            UpdateProcThreadAttribute, WaitForMultipleObjects, WaitForSingleObject,
            CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS,
            EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTUPINFOEXW,
        },
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

/// The AppContainer the broker runs in.
pub const CONTAINER: &str = "BeaconRemote.NetworkBroker";
/// The well-known `internetClient` capability: outbound connections only, no listening on public networks.
const INTERNET_CLIENT: &str = "S-1-15-3-1";
/// The well-known `privateNetworkClientServer` capability: a viewer on the same network, when Windows calls that network
/// private. With `internetClient` alone nothing on it can be reached (lab, December 24). For the 4c review.
const PRIVATE_NETWORK: &str = "S-1-15-3-3";
/// The refusal when anything but the broker opened its pipe.
pub const REFUSED: &str = "The network broker's pipe was not opened by the broker";
/// How long the broker has to connect to its pipe.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// `SE_GROUP_ENABLED`: a capability is granted only when enabled.
const ENABLED: u32 = 4;
/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`: the broker may not start processes.
const NO_CHILD_PROCESS: u32 = 1;
/// `WINSTA_READATTRIBUTES | WINSTA_ACCESSGLOBALATOMS | READ_CONTROL`: what a process needs from the window station it
/// runs in. Without the last one Windows ends it while loading (0xC0000142) when a service starts it.
const STATION_RUN: u32 = 0x0002 | 0x0020 | 0x0002_0000;
/// `WINSTA_ALL_ACCESS` for the launcher, which makes the station and its desktop.
const STATION_ALL: u32 = 0x037F;
/// `DESKTOP_READOBJECTS | DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_WRITEOBJECTS`: what a process needs to
/// run on a desktop, nothing to switch or enumerate it.
const DESKTOP_RUN: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0080;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn last_error() -> HostError {
    std::io::Error::last_os_error().into()
}

/// The last Windows error, naming the step that failed.
fn failed(step: &str) -> HostError {
    format!(
        "Network broker: {step} failed: {}",
        std::io::Error::last_os_error()
    )
    .into()
}

fn owned(handle: HANDLE) -> Result<OwnedHandle, HostError> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// A SID allocated by Windows, freed with the function that matches its allocation.
struct Sid {
    sid: PSID,
    local: bool,
}
impl Sid {
    fn parse(text: &str) -> Result<Self, HostError> {
        let text = wide(text);
        let mut sid = null_mut();
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } == 0 {
            return Err(last_error());
        }
        Ok(Self { sid, local: true })
    }
    fn container() -> Result<Self, HostError> {
        let name = wide(CONTAINER);
        let mut sid = null_mut();
        // The profile gives the container its named-object directory; it already exists after the first start.
        let created = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        if created >= 0 {
            return Ok(Self { sid, local: false });
        }
        if unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) } < 0 {
            return Err(
                format!("Cannot prepare the network broker's container ({created:#x})").into(),
            );
        }
        Ok(Self { sid, local: false })
    }
    fn text(&self) -> Result<String, HostError> {
        let mut text = null_mut();
        if unsafe { ConvertSidToStringSidW(self.sid, &mut text) } == 0 {
            return Err(last_error());
        }
        let length = (0..).take_while(|&i| unsafe { *text.add(i) } != 0).count();
        let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
        unsafe { LocalFree(text.cast()) };
        Ok(value)
    }
}
impl Drop for Sid {
    fn drop(&mut self) {
        unsafe {
            if self.local {
                LocalFree(self.sid);
            } else {
                FreeSid(self.sid);
            }
        }
    }
}

/// The account this process runs as (SYSTEM in the service), as a SID string.
fn own_account() -> Result<String, HostError> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(last_error());
    }
    let token = owned(token)?;
    let mut buffer = vec![0usize; 64];
    let mut needed = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * std::mem::size_of::<usize>()) as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(last_error());
    }
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let sid = Sid {
        sid: user.User.Sid,
        local: true,
    };
    let text = sid.text();
    std::mem::forget(sid); // Part of `buffer`, not separately allocated.
    text
}

/// A security descriptor from SDDL, freed on drop.
struct Descriptor(*mut core::ffi::c_void);
impl Descriptor {
    fn new(sddl: &str) -> Result<Self, HostError> {
        let sddl = wide(sddl);
        let mut descriptor = null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(Self(descriptor))
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}
impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

/// The pipe's DACL: SYSTEM, the launching account and the container may read and write; low integrity may write.
pub fn pipe_sddl(account: &str, container: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{account})(A;;GRGW;;;{container})S:(ML;;NW;;;LW)")
}

/// The broker's desktop's DACL: SYSTEM and the launching account fully, the container only what running on it needs.
pub fn desktop_sddl(account: &str, container: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GA;;;{account})(A;;{DESKTOP_RUN:#x};;;{container})")
}

/// The broker's window station's DACL: SYSTEM and the launching account fully, the container what running in it needs.
pub fn station_sddl(account: &str, container: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GA;;;{account})(A;;{STATION_RUN:#x};;;{container})")
}

/// A window station made for the broker alone, closed when it is dropped.
struct Station(HWINSTA);
// Window station and desktop handles belong to the process, not to the thread that made them.
unsafe impl Send for Station {}
unsafe impl Send for Desktop {}
impl Drop for Station {
    fn drop(&mut self) {
        unsafe { CloseWindowStation(self.0) };
    }
}

/// The name Windows gave a window station.
fn object_name(handle: HWINSTA) -> Option<String> {
    let mut name = [0u16; 256];
    let mut needed = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            std::mem::size_of_val(&name) as u32,
            &mut needed,
        )
    } != 0;
    let length = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf16_lossy(&name[..length]);
    (ok && !name.is_empty() && !name.contains('\\')).then_some(name)
}

/// Serializes the launcher's brief switch of its own window station.
static STATION_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A random name nobody can guess before the worker creates it (it is created first-instance only anyway).
fn random_hex(bytes: usize) -> Result<String, HostError> {
    let mut buffer = vec![0u8; bytes];
    if unsafe {
        BCryptGenRandom(
            null_mut(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } != 0
    {
        return Err("No randomness for the network broker".into());
    }
    Ok(buffer.iter().map(|b| format!("{b:02x}")).collect())
}

/// A desktop made for the broker alone, closed when it is dropped.
struct Desktop(HDESK);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe { CloseDesktop(self.0) };
    }
}

fn job() -> Result<OwnedHandle, HostError> {
    let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
        || unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicUIRestrictions,
                std::ptr::from_ref(&ui).cast(),
                std::mem::size_of_val(&ui) as u32,
            )
        } == 0
    {
        return Err(last_error());
    }
    Ok(job)
}

/// The process attributes: the container and its two network capabilities, the job, no child processes.
struct Attributes {
    list: Vec<usize>,
    capabilities: Box<SECURITY_CAPABILITIES>,
    _granted: Box<[SID_AND_ATTRIBUTES; 2]>,
    jobs: Box<[HANDLE; 1]>,
    policy: Box<u32>,
}
impl Attributes {
    fn new(container: &Sid, networks: [&Sid; 2], job: &OwnedHandle) -> Result<Self, HostError> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut bytes) };
        if bytes == 0 || bytes > 65536 {
            return Err("Invalid network broker attributes".into());
        }
        let mut list = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
        if unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 3, 0, &mut bytes) }
            == 0
        {
            return Err(last_error());
        }
        let mut granted = Box::new(networks.map(|network| SID_AND_ATTRIBUTES {
            Sid: network.sid,
            Attributes: ENABLED,
        }));
        let capabilities = Box::new(SECURITY_CAPABILITIES {
            AppContainerSid: container.sid,
            Capabilities: granted.as_mut_ptr(),
            CapabilityCount: 2,
            Reserved: 0,
        });
        let mut attributes = Self {
            list,
            capabilities,
            _granted: granted,
            jobs: Box::new([job.as_raw_handle()]),
            policy: Box::new(NO_CHILD_PROCESS),
        };
        let ptr = attributes.ptr();
        let set = |kind: u32, value: *const core::ffi::c_void, size: usize| unsafe {
            UpdateProcThreadAttribute(ptr, 0, kind as usize, value, size, null_mut(), null())
        } != 0;
        if !set(
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            std::ptr::from_ref(attributes.capabilities.as_ref()).cast(),
            std::mem::size_of::<SECURITY_CAPABILITIES>(),
        ) || !set(
            PROC_THREAD_ATTRIBUTE_JOB_LIST,
            attributes.jobs.as_ptr().cast(),
            std::mem::size_of::<HANDLE>(),
        ) || !set(
            PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
            std::ptr::from_ref(attributes.policy.as_ref()).cast(),
            std::mem::size_of::<u32>(),
        ) {
            return Err(last_error());
        }
        Ok(attributes)
    }
    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.list.as_mut_ptr().cast()
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.ptr()) };
    }
}

/// A running broker and its pipe. Dropping it closes the pipe and the job, which ends the broker.
///
/// The service starts it and gives the pipe to the sign-in worker (`hand_to`), which may start no process itself; the
/// service keeps the job, so the broker ends with the worker it was started for.
pub struct Broker {
    pipe: Option<OwnedHandle>,
    pub pid: u32,
    process: OwnedHandle,
    _job: Option<OwnedHandle>,
    // Dropped after the job (which ends the broker): its desktop, then its window station.
    _desktop: Option<Desktop>,
    _station: Option<Station>,
}

/// What the worker received: handles that are already its own, named by their values in that process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handed {
    pub pipe: u64,
    pub process: u64,
    pub pid: u32,
}

impl Broker {
    /// Moves the pipe into `worker` (this process keeps no end of it) and lets it see when the broker exits.
    pub fn hand_to(&mut self, worker: &OwnedHandle) -> Result<Handed, HostError> {
        let pipe = self
            .pipe
            .take()
            .ok_or("The broker's pipe is already in use")?;
        let copy = |source: &OwnedHandle, access: u32, options: u32| {
            let mut target = null_mut();
            if unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    source.as_raw_handle(),
                    worker.as_raw_handle(),
                    &mut target,
                    access,
                    0,
                    options,
                )
            } == 0
            {
                return Err(failed("handing it to the worker"));
            }
            Ok(target as u64)
        };
        // `pipe` closes here once the worker has its copy.
        Ok(Handed {
            pipe: copy(&pipe, 0, DUPLICATE_SAME_ACCESS)?,
            process: copy(
                &self.process,
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
            )?,
            pid: self.pid,
        })
    }
    /// The worker's side of `hand_to`.
    ///
    /// # Safety
    /// The values must come from `hand_to` for this process, and be used once.
    pub unsafe fn received(handed: Handed) -> Result<Self, HostError> {
        Ok(Self {
            pipe: Some(owned(handed.pipe as HANDLE)?),
            pid: handed.pid,
            process: owned(handed.process as HANDLE)?,
            _job: None,
            _desktop: None,
            _station: None,
        })
    }
    /// The worker's end of the pipe, once (inside a Tokio runtime).
    pub fn take_pipe(
        &mut self,
    ) -> Result<tokio::net::windows::named_pipe::NamedPipeServer, HostError> {
        let pipe = self
            .pipe
            .take()
            .ok_or("The broker's pipe is already in use")?;
        Ok(unsafe {
            tokio::net::windows::named_pipe::NamedPipeServer::from_raw_handle(
                pipe.into_raw_handle(),
            )
        }?)
    }
    /// Whether the broker process has exited.
    pub fn exited(&self) -> bool {
        (unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) }) != WAIT_TIMEOUT
    }
}

/// The broker's whole environment: Windows' own folder, the profile folders, its pipe's name and anything named in
/// `extra`; nothing else of the worker's environment.
fn environment(pipe: &str, extra: &[(&str, &str)]) -> Vec<u16> {
    let kept = kept_environment(|name| std::env::var(name).ok());
    let mut block: Vec<u16> = Vec::new();
    for (name, value) in kept
        .iter()
        .map(|(n, v)| (*n, v.as_str()))
        .chain(std::iter::once(("BEACON_BROKER_PIPE", pipe)))
        .chain(extra.iter().copied())
    {
        block.extend(format!("{name}={value}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

/// The variables passed on, from what this process has (`read`).
fn kept_environment(read: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    // Windows' folder, and the profile folders: creating an AppContainer process rewrites these to the container's
    // own folders and fails ("environment option not found") without them. Paths only, no secret.
    const KEPT: [&str; 7] = [
        "SystemRoot",
        "windir",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "TEMP",
        "TMP",
    ];
    // The sign-in worker itself is started with Windows' folders only, so the profile folders are filled in with
    // SYSTEM's. The broker cannot open those, and Windows replaces the ones it uses with the container's own.
    let windows = read("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let profile = format!(r"{windows}\System32\config\systemprofile");
    KEPT.iter()
        .map(|&name| {
            let value = read(name).unwrap_or_else(|| match name {
                "SystemRoot" | "windir" => windows.clone(),
                "USERPROFILE" => profile.clone(),
                "APPDATA" => format!(r"{profile}\AppData\Roaming"),
                "LOCALAPPDATA" => format!(r"{profile}\AppData\Local"),
                _ => format!(r"{profile}\AppData\Local\Temp"),
            });
            (name, value)
        })
        .collect()
}

/// Waits for the broker to open `pipe`: false if it exited or did not within `CONNECT_WAIT`.
fn opened(pipe: &OwnedHandle, process: &OwnedHandle) -> Result<bool, HostError> {
    let event = owned(unsafe { CreateEventW(null(), 1, 0, null()) })?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..Default::default()
    };
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), &mut overlapped) } != 0 {
        return Ok(true);
    }
    match unsafe { GetLastError() } {
        ERROR_PIPE_CONNECTED => return Ok(true),
        ERROR_IO_PENDING => {}
        _ => return Err(failed("waiting for its pipe")),
    }
    let handles = [event.as_raw_handle(), process.as_raw_handle()];
    unsafe {
        WaitForMultipleObjects(2, handles.as_ptr(), 0, CONNECT_WAIT.as_millis() as u32);
        // Whatever ended the wait, `overlapped` must not be in use any more when this returns.
        let mut transferred = 0;
        if GetOverlappedResult(pipe.as_raw_handle(), &overlapped, &mut transferred, 0) != 0 {
            return Ok(true);
        }
        CancelIoEx(pipe.as_raw_handle(), &overlapped);
        Ok(GetOverlappedResult(pipe.as_raw_handle(), &overlapped, &mut transferred, 1) != 0)
    }
}

/// Starts `program` with `arguments` as the sandboxed network broker. Its pipe's name is in the environment variable
/// `BEACON_BROKER_PIPE` of an environment made for it (see `environment`); `extra` adds variables (tests only).
pub fn launch(
    program: &Path,
    arguments: &[&str],
    extra: &[(&str, &str)],
) -> Result<Broker, HostError> {
    let container = Sid::container()?;
    let internet = Sid::parse(INTERNET_CLIENT)?;
    let private = Sid::parse(PRIVATE_NETWORK)?;
    let account = own_account()?;
    let suffix = random_hex(16)?;

    let container_text = container.text()?;
    let descriptor = Descriptor::new(&pipe_sddl(&account, &container_text))?;
    let attributes_sa = descriptor.attributes();
    let pipe_name = format!(r"\\.\pipe\beacon-broker-{suffix}");
    let pipe_wide = wide(&pipe_name);
    let pipe = owned(unsafe {
        CreateNamedPipeW(
            pipe_wide.as_ptr(),
            // Overlapped: on a synchronous pipe a waiting read would hold up every write.
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            // Room for a usual encoded frame in one write.
            256 * 1024,
            256 * 1024,
            0,
            &attributes_sa,
        )
    })
    .map_err(|_| failed("creating the pipe"))?;

    let station_descriptor = Descriptor::new(&station_sddl(&account, &container_text))?;
    let station_sa = station_descriptor.attributes();
    // Without a name Windows uses the logon session's, which for SYSTEM is the station every SYSTEM service shares:
    // the service names its own. An ordinary account (the tests) may not name one, and gets a fresh one without.
    let station_wide = wide(&format!("BeaconBroker-{suffix}"));
    let station = unsafe {
        CreateWindowStationW(
            if account == "S-1-5-18" {
                station_wide.as_ptr()
            } else {
                null()
            },
            0,
            STATION_ALL,
            &station_sa,
        )
    };
    if station.is_null() {
        return Err(failed("creating its window station"));
    }
    let station = Station(station);
    let station_name = object_name(station.0).ok_or_else(|| failed("naming its window station"))?;
    let desktop_name = "broker";
    let desktop_wide = wide(desktop_name);
    let desktop_descriptor = Descriptor::new(&desktop_sddl(&account, &container_text))?;
    let desktop_sa = desktop_descriptor.attributes();
    let desktop = {
        let _switch = STATION_SWITCH
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = unsafe { GetProcessWindowStation() };
        if previous.is_null() || unsafe { SetProcessWindowStation(station.0) } == 0 {
            return Err(failed("entering its window station"));
        }
        let desktop = unsafe {
            CreateDesktopW(
                desktop_wide.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_RUN,
                &desktop_sa,
            )
        };
        let created = std::io::Error::last_os_error();
        if unsafe { SetProcessWindowStation(previous) } == 0 {
            // Cannot happen with a valid previous station; never leave the worker in the broker's station.
            std::process::abort();
        }
        if desktop.is_null() {
            return Err(format!("Network broker: creating its desktop failed: {created}").into());
        }
        Desktop(desktop)
    };
    let mut station_desktop = wide(&format!(r"{station_name}\{desktop_name}"));

    let job = job().map_err(|_| failed("making its job"))?;
    let mut attributes = Attributes::new(&container, [&internet, &private], &job)
        .map_err(|_| failed("setting its attributes"))?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.lpDesktop = station_desktop.as_mut_ptr();
    startup.lpAttributeList = attributes.ptr();

    let quoted = |text: &str| format!("\"{}\"", text.replace('"', ""));
    let mut command = std::iter::once(quoted(&program.to_string_lossy()))
        .chain(arguments.iter().map(|a| quoted(a)))
        .collect::<Vec<_>>()
        .join(" ");
    command.push('\0');
    let mut command: Vec<u16> = command.encode_utf16().collect();
    let program_wide = wide(&program.to_string_lossy());
    let block = environment(&pipe_name, extra);
    let mut info = PROCESS_INFORMATION::default();
    // Started suspended, so it is inside the job (also named in its attributes) before it runs a single instruction.
    let created = unsafe {
        CreateProcessW(
            program_wide.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            // Detached, not CREATE_NO_WINDOW: a hidden console is a process of its own, which the broker may not start
            // (Windows then ends it while loading, 0xC0000142).
            EXTENDED_STARTUPINFO_PRESENT
                | DETACHED_PROCESS
                | CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            null(),
            &startup.StartupInfo,
            &mut info,
        )
    };
    if created == 0 {
        return Err(failed("starting it"));
    }
    let process = owned(info.hProcess)?;
    let thread = owned(info.hThread)?;
    let pid = info.dwProcessId;
    // The job list attribute already placed it; assigning again is a no-op that fails only if it is not in our job.
    unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) };
    if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        return Err(failed("resuming it"));
    }
    drop(thread);

    // Wait until the broker opens its pipe, it exits, or its time is up.
    let ok = opened(&pipe, &process)?;
    let mut client = 0;
    let identified =
        ok && unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut client) } != 0;
    if !identified || client != pid {
        let mut code = 0u32;
        let exited = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } != WAIT_TIMEOUT
            && unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } != 0;
        return Err(if exited {
            format!("{REFUSED} (it exited with code {code:#x})").into()
        } else {
            REFUSED.into()
        });
    }
    Ok(Broker {
        pipe: Some(pipe),
        pid,
        process,
        _job: Some(job),
        _desktop: Some(desktop),
        _station: Some(station),
    })
}

/// The broker's side: the pipe the worker named in `BEACON_BROKER_PIPE`.
pub fn pipe_from_environment() -> Result<String, HostError> {
    let name = std::env::var("BEACON_BROKER_PIPE").map_err(|_| "No broker pipe was named")?;
    if !name.starts_with(r"\\.\pipe\beacon-broker-") {
        return Err("Not a broker pipe".into());
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_with_only_windows_folders_still_names_the_profile_folders() {
        // The sign-in worker's environment; without these Windows refuses to start a container (error 203).
        let kept = kept_environment(|name| {
            ["SystemRoot", "windir"]
                .contains(&name)
                .then(|| r"D:\Windows".into())
        });
        let value = |name| kept.iter().find(|(n, _)| *n == name).unwrap().1.as_str();
        assert_eq!(
            value("LOCALAPPDATA"),
            r"D:\Windows\System32\config\systemprofile\AppData\Local"
        );
        for name in ["USERPROFILE", "APPDATA", "TEMP", "TMP"] {
            assert!(value(name).starts_with(r"D:\Windows\System32\config\systemprofile"));
        }
    }
    use std::io::Write;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GENERIC_READ},
        Storage::FileSystem::{CreateFileW, OPEN_EXISTING},
        System::Threading::{OpenProcess, PROCESS_DUP_HANDLE},
    };

    /// A test folder removed even when the test fails; retried for up to 10 s while the exiting broker (or a virus
    /// scan of its freshly copied program) still holds it.
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new(kind: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("beacon-broker-{kind}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            for _ in 0..100 {
                if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    #[test]
    fn the_pipe_grants_only_system_the_account_and_the_container() {
        let sddl = pipe_sddl("S-1-5-18", "S-1-15-2-1-2-3");
        assert!(sddl.starts_with("D:P"), "protected: no inherited grants");
        assert_eq!(sddl.matches("(A;").count(), 3);
        assert!(sddl.contains("(A;;GRGW;;;S-1-15-2-1-2-3)"));
        assert!(sddl.ends_with("S:(ML;;NW;;;LW)"));
        assert!(Descriptor::new(&sddl).is_ok(), "Windows accepts it");
        let desktop = desktop_sddl("S-1-5-18", "S-1-15-2-1-2-3");
        assert!(desktop.contains("(A;;0x87;;;S-1-15-2-1-2-3)"), "{desktop}");
        assert!(Descriptor::new(&desktop).is_ok());
        let station = station_sddl("S-1-5-18", "S-1-15-2-1-2-3");
        assert!(
            station.contains("(A;;0x20022;;;S-1-15-2-1-2-3)"),
            "{station}"
        );
        assert!(Descriptor::new(&station).is_ok());
    }

    /// What the sandboxed broker could reach, reported back over its pipe. Runs only inside the sandbox
    /// (`BEACON_BROKER_PROBE` set by the test below).
    #[test]
    #[ignore]
    fn sandbox_probe() {
        let Ok(secret) = std::env::var("BEACON_BROKER_PROBE") else {
            return;
        };
        let Ok(mut pipe) = pipe_from_environment().and_then(|name| {
            Ok(std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)?)
        }) else {
            std::process::exit(3);
        };
        let other_pipe = std::env::var("BEACON_BROKER_OTHER_PIPE").unwrap();
        let open = |path: &str| {
            let path = wide(path);
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ,
                    0,
                    null(),
                    OPEN_EXISTING,
                    0,
                    null_mut(),
                )
            };
            let opened = !handle.is_null() && handle != INVALID_HANDLE_VALUE;
            if opened {
                unsafe { CloseHandle(handle) };
            }
            opened
        };
        use windows_sys::Win32::System::StationsAndDesktops::{
            CloseWindowStation, OpenDesktopW, OpenWindowStationW, SetThreadDesktop,
        };
        // Each desktop right on the console's Default desktop, one at a time: which can the broker obtain?
        let default_name = wide("Default");
        let rights: Vec<String> = [
            (0x0001, "read"),
            (0x0002, "createWindow"),
            (0x0008, "hook"),
            (0x0010, "journalRecord"),
            (0x0020, "journalPlayback"),
            (0x0040, "enumerate"),
            (0x0080, "write"),
            (0x0100, "switch"),
        ]
        .iter()
        .filter(|(right, _)| {
            let desktop = unsafe { OpenDesktopW(default_name.as_ptr(), 0, 0, *right) };
            let ok = !desktop.is_null();
            if ok {
                unsafe { CloseDesktop(desktop) };
            }
            ok
        })
        .map(|(_, name)| (*name).to_owned())
        .collect();
        let default_desktop = !rights.is_empty();
        // Attaching a thread to Default (what capturing it or sending it input would start with).
        let attach = {
            let desktop =
                unsafe { OpenDesktopW(default_name.as_ptr(), 0, 0, 0x0001 | 0x0002 | 0x0080) };
            let ok = !desktop.is_null() && unsafe { SetThreadDesktop(desktop) } != 0;
            if !desktop.is_null() {
                unsafe { CloseDesktop(desktop) };
            }
            ok
        };
        let station_name = wide("WinSta0");
        let station = unsafe { OpenWindowStationW(station_name.as_ptr(), 0, 0x0001 | 0x0002) };
        let winsta0 = !station.is_null();
        if winsta0 {
            unsafe { CloseWindowStation(station) };
        }
        let child = std::process::Command::new("cmd.exe")
            .args(["/c", "exit"])
            .status()
            .is_ok();
        // Set by hand to see which networks the capabilities open: "name=address:port,...".
        let networks: std::collections::BTreeMap<String, String> =
            std::env::var("BEACON_BROKER_NETWORKS")
                .unwrap_or_default()
                .split(',')
                .filter_map(|entry| entry.split_once('='))
                .map(|(name, address)| {
                    let reached = std::net::TcpStream::connect_timeout(
                        &address.parse().unwrap(),
                        Duration::from_secs(3),
                    );
                    (
                        name.to_owned(),
                        reached.map_or_else(|e| e.kind().to_string(), |_| "reached".into()),
                    )
                })
                .collect();
        let report = serde_json::json!({
            "networks": networks,
            "defaultDesktop": default_desktop,
            "defaultRights": rights,
            "attachToDefault": attach,
            "winsta0": winsta0,
            "userFile": open(&secret),
            "otherPipe": open(&other_pipe),
            "childProcess": child,
        });
        writeln!(pipe, "{report}").unwrap();
    }

    /// Starts this test program as the broker and checks what it can reach: its own pipe only. Ignored by default (it
    /// creates an AppContainer profile, copies the test program to the temporary folder and grants app containers
    /// read access to that copy); run with `cargo test -p beacon-remote-agent broker_sandbox -- --ignored`.
    #[test]
    #[ignore]
    fn a_sandboxed_broker_reaches_its_pipe_and_nothing_else() {
        if std::env::var("BEACON_BROKER_PROBE").is_ok() {
            return; // Inside the sandbox: only the probe runs.
        }
        let scratch = Scratch::new("test");
        let folder = &scratch.0;
        let program = folder.join("probe.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        // Program Files grants app containers this by default; a copy in the temporary folder needs it given.
        let granted = std::process::Command::new("icacls")
            .arg(&program)
            .args(["/grant", "*S-1-15-2-1:(RX)"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        let secret = folder.join("secret.txt");
        std::fs::write(&secret, "not for the broker").unwrap();
        // A pipe with default security, like the one to the owner's session program.
        let other_name = format!(r"\\.\pipe\beacon-broker-test-other-{}", std::process::id());
        let other_wide = wide(&other_name);
        let other = owned(unsafe {
            CreateNamedPipeW(
                other_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                null(),
            )
        })
        .unwrap();
        let secret_text = secret.to_string_lossy().into_owned();
        let broker = launch(
            &program,
            &[
                "--exact",
                "broker_sandbox::tests::sandbox_probe",
                "--ignored",
                "--test-threads=1",
            ],
            &[
                ("BEACON_BROKER_PROBE", &secret_text),
                ("BEACON_BROKER_OTHER_PIPE", &other_name),
                (
                    "BEACON_BROKER_NETWORKS",
                    &std::env::var("BEACON_BROKER_NETWORKS").unwrap_or_default(),
                ),
            ],
        );
        let mut broker = broker.expect("broker started and connected");
        // Handed over as the service does it, here to this same process.
        let this =
            owned(unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, std::process::id()) }).unwrap();
        let handed = broker.hand_to(&this).unwrap();
        assert!(
            broker.take_pipe().is_err(),
            "the service keeps no end of it"
        );
        let mut received = unsafe { Broker::received(handed) }.unwrap();
        let mut line = String::new();
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            use tokio::io::{AsyncBufReadExt, BufReader};
            BufReader::new(received.take_pipe().unwrap())
                .read_line(&mut line)
                .await
                .unwrap()
        });
        let report: serde_json::Value = serde_json::from_str(&line).expect("a report");
        eprintln!("broker reach: {report}");
        drop(other);
        // The service's job ends the broker, and the worker's side sees it.
        drop(broker);
        assert_eq!(
            unsafe { WaitForSingleObject(received.process.as_raw_handle(), 5000) },
            0
        );
        assert!(received.exited());
        assert_eq!(
            report["defaultDesktop"], false,
            "the console's desktop: {report}"
        );
        assert_eq!(
            report["attachToDefault"], false,
            "attaching to the console's desktop"
        );
        assert_eq!(report["winsta0"], false, "the console's window station");
        assert_eq!(report["userFile"], false, "the account's own files");
        assert_eq!(report["otherPipe"], false, "a pipe not granted to it");
        assert_eq!(report["childProcess"], false, "starting a process");
    }

    /// The built agent itself: a console program, unlike this one. `BEACON_BROKER_PROGRAM` names it.
    #[test]
    #[ignore]
    fn the_agent_starts_in_the_sandbox() {
        let Ok(built) = std::env::var("BEACON_BROKER_PROGRAM") else {
            return;
        };
        let scratch = Scratch::new("agent");
        let program = scratch.0.join("beacon-remote-agent.exe");
        std::fs::copy(built, &program).unwrap();
        let granted = std::process::Command::new("icacls")
            .arg(&program)
            .args(["/grant", "*S-1-15-2-1:(RX)"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        let broker = launch(&program, &["network-broker"], &[]).expect("started and connected");
        assert!(!broker.exited(), "it waits for its first message");
    }

    /// Only the broker opening its pipe counts: here it exits without connecting, which ends the wait at once.
    #[test]
    #[ignore]
    fn a_broker_that_never_connects_is_refused() {
        if std::env::var("BEACON_BROKER_PROBE").is_ok() {
            return;
        }
        let scratch = Scratch::new("quiet");
        let folder = &scratch.0;
        let program = folder.join("quiet.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let _ = std::process::Command::new("icacls")
            .arg(&program)
            .args(["/grant", "*S-1-15-2-1:(RX)"])
            .output();
        // Runs no test at all, so it exits at once without opening the pipe.
        let result = launch(&program, &["--exact", "no_such_test"], &[]);
        match result {
            Err(error) => assert!(
                error.to_string().starts_with(REFUSED),
                "refused by the identity check, not earlier: {error}"
            ),
            Ok(_) => panic!("a broker that never connected was accepted"),
        }
    }
}
