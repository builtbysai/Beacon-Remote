//! Fixed-purpose sign-in worker and launcher. Media requires its separate scoped
//! authorization and connected peer. The service uses only its own SYSTEM token, never another process's
//! token, and leaves window-station/desktop ACLs and Windows authentication intact.
use crate::{
    availability,
    helper_lifetime::Job,
    signin_endpoint,
    signin_ipc::{SignInChannel, SignInListener, SignInMessage},
    HostError,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::SigningKey;
use std::{
    os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, SetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        AdjustTokenPrivileges, CreateRestrictedToken, DuplicateTokenEx, LookupPrivilegeValueW,
        SecurityImpersonation, SetTokenInformation, TokenPrimary, TokenSessionId,
        DISABLE_MAX_PRIVILEGE, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_DEFAULT,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
        TOKEN_PRIVILEGES, TOKEN_QUERY,
    },
    System::{
        RemoteDesktop::{
            ProcessIdToSessionId, WTSActive, WTSConnected, WTSFreeMemory,
            WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW, WTSSessionInfoEx,
            WTSINFOEXW,
        },
        StationsAndDesktops::{
            GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_IO, UOI_NAME,
        },
        SystemInformation::GetWindowsDirectoryW,
        Threading::{
            CreateProcessAsUserW, DeleteProcThreadAttributeList, GetCurrentProcess,
            GetCurrentThreadId, GetExitCodeProcess, InitializeProcThreadAttributeList, OpenProcess,
            OpenProcessToken, ResumeThread, UpdateProcThreadAttribute, WaitForSingleObject,
            ABOVE_NORMAL_PRIORITY_CLASS, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
            DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_JOB_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};
use zeroize::Zeroizing;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn owned(handle: HANDLE) -> Result<OwnedHandle, HostError> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}
fn session_id() -> Result<u32, HostError> {
    let mut value = u32::MAX;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut value) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(value)
}
pub(crate) fn process_session() -> Result<u32, HostError> {
    session_id()
}
fn system() -> Result<(), HostError> {
    if availability::current_sid()? != "S-1-5-18" {
        return Err("The sign-in worker requires its installed SYSTEM identity".into());
    }
    Ok(())
}
/// Whether a console session is showing Windows' sign-in screen: a user session that is locked, or a console
/// that is connected with nobody signed in (a fresh boot, or after sign-out). An unlocked user session is never
/// eligible, even though UAC then also uses the Winlogon desktop.
fn shows_sign_in(state: i32, flags: i32, has_user: bool) -> bool {
    (state == WTSActive && flags == 0) || (state == WTSConnected && !has_user)
}

/// What Windows reports for the console session, as text for the diagnostic log.
pub(crate) fn console_probe() -> String {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    let mut bytes = null_mut();
    let mut count = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            null_mut(),
            console,
            WTSSessionInfoEx,
            &mut bytes,
            &mut count,
        )
    } == 0
    {
        return format!("console {console} info unavailable");
    }
    let text = if count as usize >= std::mem::size_of::<WTSINFOEXW>() {
        let info = unsafe { &*bytes.cast::<WTSINFOEXW>() };
        if info.Level == 1 {
            let level = unsafe { &info.Data.WTSInfoExLevel1 };
            format!(
                "console {console} state {} flags {} user {} level 1",
                level.SessionState,
                level.SessionFlags,
                level.UserName[0] != 0
            )
        } else {
            format!("console {console} level {}", info.Level)
        }
    } else {
        format!("console {console} short info ({count} bytes)")
    };
    unsafe {
        WTSFreeMemory(bytes.cast());
    }
    text
}

/// The console session while it shows the sign-in screen (see `shows_sign_in`).
pub(crate) fn locked_console() -> Option<u32> {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    if console == 0 || console == u32::MAX {
        return None;
    }
    let mut bytes = null_mut();
    let mut count = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            null_mut(),
            console,
            WTSSessionInfoEx,
            &mut bytes,
            &mut count,
        )
    } == 0
    {
        return None;
    }
    let locked = if count as usize >= std::mem::size_of::<WTSINFOEXW>() {
        let info = unsafe { &*bytes.cast::<WTSINFOEXW>() };
        info.Level == 1
            && unsafe {
                let level = &info.Data.WTSInfoExLevel1;
                shows_sign_in(
                    level.SessionState,
                    level.SessionFlags,
                    level.UserName[0] != 0,
                )
            }
    } else {
        false
    };
    unsafe {
        WTSFreeMemory(bytes.cast());
    }
    locked.then_some(console)
}
fn object_name(handle: HANDLE) -> Option<String> {
    if handle.is_null() {
        return None;
    }
    let mut bytes = [0u16; 128];
    let mut needed = 0;
    if unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            bytes.as_mut_ptr().cast(),
            std::mem::size_of_val(&bytes) as u32,
            &mut needed,
        )
    } == 0
    {
        return None;
    }
    let count = bytes.iter().position(|&c| c == 0)?;
    String::from_utf16(&bytes[..count]).ok()
}
/// A locked console plus this thread's actual input desktop. UAC on an unlocked
/// user session is deliberately ineligible even if its desktop is also Winlogon.
/// Which part of `on_signin_desktop` last said no (0 when it has not): 1 session, 2 locked console,
/// 3 window station, 4 desktop, 5 input; and of `on_console_desktop` (continuing): 6 not the owner's console,
/// 7 window station, 8 no input desktop to move to. A failing worker reports it in its exit status and errors.
pub(crate) static DESKTOP_CHECK: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

pub(crate) fn on_signin_desktop(console: u32) -> bool {
    let refuse = |reason: u32| {
        DESKTOP_CHECK.store(reason, std::sync::atomic::Ordering::Relaxed);
        false
    };
    if session_id().ok() != Some(console) {
        return refuse(1);
    }
    if locked_console() != Some(console) {
        return refuse(2);
    }
    let station = unsafe { GetProcessWindowStation() };
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    if !object_name(station).is_some_and(|name| name.eq_ignore_ascii_case("WinSta0")) {
        return refuse(3);
    }
    if !object_name(desktop).is_some_and(|name| name.eq_ignore_ascii_case("Winlogon")) {
        return refuse(4);
    }
    let mut input = 0i32;
    let read = unsafe {
        GetUserObjectInformationW(
            desktop,
            UOI_IO,
            std::ptr::from_mut(&mut input).cast(),
            std::mem::size_of_val(&input) as u32,
            null_mut(),
        ) != 0
    };
    if read && input != 0 {
        true
    } else {
        refuse(5)
    }
}

// ---- ADR 0068: one connection follows the console onto its owner's desktop. ----
//
// The service verifies the console's user by account id (it holds the privilege to read the user's token) and then
// tells this worker, with `Continue`, the owner's `DOMAIN\name`. The worker has no privileges of its own, so it checks
// the console's user by name on every pass; the service keeps checking by account id. Nothing here applies until the
// service has sent `Continue` for the current lease.

/// The owner's `DOMAIN\name` once the service allowed continuing onto their desktop (this worker process only).
static CONTINUED_USER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn allow_continuing(user: &str, controller: &str) {
    if let Ok(mut slot) = CONTINUED_USER.lock() {
        *slot = Some(user.to_owned());
    }
    if let Ok(mut slot) = CONTINUED_CONTROLLER.lock() {
        *slot = Some(controller.to_owned());
    }
}
/// Who is connected, for the feature relay's approval dialogs (ADR 0068 stage 2).
static CONTINUED_CONTROLLER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub(crate) fn continued_controller() -> Option<String> {
    CONTINUED_CONTROLLER
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
}
/// The owner's `DOMAIN\name` this worker continues for, if any.
pub(crate) fn continued_owner() -> Option<String> {
    continued_user()
}
fn continued_user() -> Option<String> {
    CONTINUED_USER.lock().ok().and_then(|slot| slot.clone())
}
/// `DOMAIN\name` of the user a process runs as (from its token), for checking the feature relay's server.
pub(crate) fn process_user(process: HANDLE) -> Option<String> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = owned(token).ok()?;
    let sid = unsafe { availability::sid_of_token(token.as_raw_handle()) }.ok()?;
    account_name(&sid)
}
/// Whether the service allowed this worker to follow the console onto its owner's desktop.
pub(crate) fn continuing() -> bool {
    continued_user().is_some()
}

/// The active console session's user as `DOMAIN\name`, locked or not. While Windows unlocks it reports the session as
/// locked for a moment after the input desktop has already moved to the user's desktop; a continuing worker must not
/// end there.
fn console_owner_session(console: u32) -> Option<String> {
    let mut bytes = null_mut();
    let mut count = 0;
    if unsafe {
        WTSQuerySessionInformationW(
            null_mut(),
            console,
            WTSSessionInfoEx,
            &mut bytes,
            &mut count,
        )
    } == 0
    {
        return None;
    }
    let user = if count as usize >= std::mem::size_of::<WTSINFOEXW>() {
        let info = unsafe { &*bytes.cast::<WTSINFOEXW>() };
        (info.Level == 1)
            .then_some(unsafe { &info.Data.WTSInfoExLevel1 })
            .filter(|level| {
                level.SessionId == console
                    && level.SessionState == WTSActive
                    && level.UserName[0] != 0
            })
            .map(|level| {
                let text = |units: &[u16]| {
                    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
                    String::from_utf16_lossy(&units[..end])
                };
                format!("{}\\{}", text(&level.DomainName), text(&level.UserName))
            })
    } else {
        None
    };
    unsafe {
        WTSFreeMemory(bytes.cast());
    }
    user
}

/// The active console when the owner (by account id) is signed in there and it is unlocked: where a viewer's
/// request may start an attached worker (ADR 0068 stage 3).
pub(crate) fn owner_console(owner: &str) -> Option<u32> {
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    (console != 0
        && console != u32::MAX
        && locked_console() != Some(console)
        && console_owner_is(console, owner))
    .then_some(console)
}

/// The console shows a named user who is not the owner (another account signed in). False while it is unknown, so the
/// owner's own sign-in, before Windows has the session ready, never reads as someone else.
pub(crate) fn someone_else_on_console(console: u32, owner: &str) -> bool {
    let Some(owner_name) = account_name(owner) else {
        return false;
    };
    console_owner_session(console).is_some_and(|current| !current.eq_ignore_ascii_case(&owner_name))
}

/// The console is signed in, unlocked, by the user the service allowed this worker to continue for.
pub(crate) fn owner_desktop_console(console: u32) -> bool {
    let Some(user) = continued_user() else {
        return false;
    };
    session_id().ok() == Some(console)
        && console_owner_session(console).is_some_and(|current| current.eq_ignore_ascii_case(&user))
}

/// The console still belongs to this worker: showing sign-in, or (continuing) its owner's desktop.
pub(crate) fn console_allowed(console: u32) -> bool {
    locked_console() == Some(console) || owner_desktop_console(console)
}

/// Windows' last "yes" about who is on the console. Asking takes a millisecond or more, and a live connection checks
/// hundreds of times a second: on a four-processor computer that alone kept two of them busy, and every key press and
/// picture waited behind it. Only a "yes" is kept, only for `CONFIRMED_FOR`, and `on_console_desktop` still looks at
/// everything that changes at once when the console locks, unlocks or changes hands, on every call.
#[derive(Clone, PartialEq, Eq)]
struct Confirmed {
    at: std::time::Instant,
    console: u32,
    /// The account allowed to be continued for when this was asked; None on the sign-in desktop before that.
    user: Option<String>,
    /// The sign-in desktop, or (false) its owner's.
    sign_in: bool,
}
const CONFIRMED_FOR: std::time::Duration = std::time::Duration::from_millis(10);
static CONFIRMED: std::sync::Mutex<Option<Confirmed>> = std::sync::Mutex::new(None);

impl Confirmed {
    /// Pure, tested: this answer may stand for a check made at `now` of `console`, active being Windows' console now.
    fn stands(
        &self,
        now: std::time::Instant,
        console: u32,
        active: u32,
        user: Option<&str>,
    ) -> bool {
        self.console == console
            && active == console
            && self.user.as_deref() == user
            && now.saturating_duration_since(self.at) < CONFIRMED_FOR
    }
}

/// This thread's desktop is the one receiving input now. Locking, unlocking and UAC all switch it.
fn on_input_desktop() -> bool {
    let mut input = 0i32;
    unsafe {
        GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()),
            UOI_IO,
            std::ptr::from_mut(&mut input).cast(),
            std::mem::size_of_val(&input) as u32,
            null_mut(),
        ) != 0
            && input != 0
    }
}

fn confirmed_recently(console: u32) -> bool {
    let Some(last) = CONFIRMED.lock().ok().and_then(|last| last.clone()) else {
        return false;
    };
    let active = unsafe { WTSGetActiveConsoleSessionId() };
    if !last.stands(
        std::time::Instant::now(),
        console,
        active,
        continued_user().as_deref(),
    ) || session_id().ok() != Some(console)
        || !on_input_desktop()
    {
        return false;
    }
    let station = unsafe { GetProcessWindowStation() };
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    object_name(station).is_some_and(|name| name.eq_ignore_ascii_case("WinSta0"))
        && (!last.sign_in
            || object_name(desktop).is_some_and(|name| name.eq_ignore_ascii_case("Winlogon")))
}

/// This thread may capture or inject: on the sign-in desktop, or (continuing) on the console's input desktop while
/// the owner is signed in there.
pub(crate) fn on_console_desktop(console: u32) -> bool {
    if confirmed_recently(console) {
        return true;
    }
    // Counted from before Windows is asked, so a slow answer is already old when it arrives.
    let at = std::time::Instant::now();
    let user = continued_user();
    let sign_in = on_signin_desktop(console);
    if sign_in {
        confirm(at, console, user, true);
        return true;
    }
    // The owner's answer is the first thing asked below; a wait there makes this one too old to be used.
    let allowed = on_owner_input_desktop(console);
    if allowed {
        confirm(at, console, user, false);
    }
    allowed
}

fn confirm(at: std::time::Instant, console: u32, user: Option<String>, sign_in: bool) {
    if let Ok(mut last) = CONFIRMED.lock() {
        *last = Some(Confirmed {
            at,
            console,
            user,
            sign_in,
        });
    }
}

/// This thread follows the user's own desktop now, not the sign-in screen or Windows' administrator prompt.
pub(crate) fn on_user_desktop() -> bool {
    follow_input_desktop();
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    object_name(desktop).is_some_and(|name| name.eq_ignore_ascii_case("Default"))
}

fn on_owner_input_desktop(console: u32) -> bool {
    if !owner_desktop_console(console) {
        if !owner_arrives(console) {
            DESKTOP_CHECK.store(6, std::sync::atomic::Ordering::Relaxed);
            return false;
        }
        if on_signin_desktop(console) {
            return true;
        }
    }
    let station = unsafe { GetProcessWindowStation() };
    if !object_name(station).is_some_and(|name| name.eq_ignore_ascii_case("WinSta0")) {
        DESKTOP_CHECK.store(7, std::sync::atomic::Ordering::Relaxed);
        return false;
    }
    // Media runs on pooled threads; whichever one checks moves to the current input desktop first. While Windows
    // switches desktops (an unlock, a UAC prompt) there is a moment with no input desktop to move to; a fresh sign-in
    // (Windows building the user's desktop after a restart) takes longer. The console still belongs to the owner, so
    // keep looking for up to ~3 s rather than end the connection on it.
    for attempt in 0..150 {
        follow_input_desktop();
        if on_input_desktop() {
            return true;
        }
        if attempt == 149 || !owner_desktop_console(console) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    DESKTOP_CHECK.store(8, std::sync::atomic::Ordering::Relaxed);
    false
}

/// Where the sign-in notice (Disable) may be created: the sign-in desktop as ever, or, for a worker attached to the
/// owner's unlocked desktop (stage 3), on the Winlogon desktop of that console, where it waits unseen until the owner
/// locks and is there with Disable at once.
/// An attached worker (stage 3) continuing for the owner, whose console is the owner's unlocked desktop. The notice's
/// own thread then still has to be on the sign-in desktop (`may_show_signin_controls`).
pub(crate) fn attached_to_owner(console: u32) -> bool {
    continued_user().is_some() && owner_desktop_console(console)
}
pub(crate) fn may_show_signin_controls(console: u32) -> bool {
    if on_signin_desktop(console) {
        return true;
    }
    let station = unsafe { GetProcessWindowStation() };
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    continued_user().is_some()
        && owner_desktop_console(console)
        && object_name(station).is_some_and(|name| name.eq_ignore_ascii_case("WinSta0"))
        && object_name(desktop).is_some_and(|name| name.eq_ignore_ascii_case("Winlogon"))
}

/// A fresh sign-in (after a restart or sign-out): for a few seconds Windows reports the console with no user while it
/// prepares the session. A continuing worker waits for it to become the owner's (up to ~5 s) instead of ending.
/// Never waits when someone else is on the console; a real sign-in desktop again is fine too.
/// Another account signed in on the console this worker followed: the viewer is told why the connection ends.
pub(crate) static ANOTHER_USER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
fn owner_arrives(console: u32) -> bool {
    if continued_user().is_none() {
        return false;
    }
    for _ in 0..250 {
        if owner_desktop_console(console) || on_signin_desktop(console) {
            return true;
        }
        // Someone else signed in: end now, and tell the viewer why.
        if let Some(current) = console_owner_session(console) {
            if continued_user().is_some_and(|user| !current.eq_ignore_ascii_case(&user)) {
                ANOTHER_USER.store(true, std::sync::atomic::Ordering::Release);
            }
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Which desktop Windows was last seen showing, and since when: every thread that follows it reports here, the capture
/// on each frame, so a switch is noticed while the person does nothing.
struct Shown {
    name: String,
    since: Option<std::time::Instant>,
}
/// Nobody has seen a new desktop and reacted to it this soon, so a press that arrives by then was meant for the old one.
const REACTION: std::time::Duration = std::time::Duration::from_millis(250);
impl Shown {
    /// `moved`: the thread that looked was still on another desktop, so even a first look is a switch.
    fn see(&mut self, name: &str, moved: bool, now: std::time::Instant) {
        if self.name.eq_ignore_ascii_case(name) {
            return;
        }
        let first = self.name.is_empty();
        name.clone_into(&mut self.name);
        self.since = (moved || !first).then_some(now);
    }
    fn aimed_at(&self, now: std::time::Instant) -> bool {
        self.since
            .is_none_or(|since| now.saturating_duration_since(since) >= REACTION)
    }
}
static SHOWN: std::sync::Mutex<Shown> = std::sync::Mutex::new(Shown {
    name: String::new(),
    since: None,
});
/// Whether what a person does now can be meant for the desktop Windows shows: not right after a switch.
pub(crate) fn aimed_at_shown_desktop() -> bool {
    SHOWN
        .lock()
        .is_ok_and(|shown| shown.aimed_at(std::time::Instant::now()))
}

/// Moves this thread to the console's current input desktop when Windows has switched (sign-in ↔ desktop ↔ UAC).
/// True when it moved: the caller rebuilds what was bound to the old desktop (screen duplication) and drops input
/// that was in flight. Only for a worker allowed to continue, and only for threads that own no windows.
pub(crate) fn follow_input_desktop() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, SetThreadDesktop, DESKTOP_JOURNALPLAYBACK,
        DESKTOP_READOBJECTS, DESKTOP_SWITCHDESKTOP, DESKTOP_WRITEOBJECTS,
    };
    if continued_user().is_none() {
        return false;
    }
    let current = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let input = unsafe {
        OpenInputDesktop(
            0,
            0,
            DESKTOP_READOBJECTS
                | DESKTOP_WRITEOBJECTS
                | DESKTOP_JOURNALPLAYBACK
                | DESKTOP_SWITCHDESKTOP,
        )
    };
    if input.is_null() {
        return false;
    }
    let (current, shown) = (object_name(current), object_name(input));
    let same = current
        .as_ref()
        .zip(shown.as_ref())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    if let (Some(name), Ok(mut seen)) = (&shown, SHOWN.lock()) {
        seen.see(name, !same, std::time::Instant::now());
    }
    if same || unsafe { SetThreadDesktop(input) } == 0 {
        unsafe {
            CloseDesktop(input);
        }
        return false;
    }
    // The thread now uses `input`; the old desktop handle belongs to the process and stays open.
    true
}

struct Privilege {
    token: OwnedHandle,
    previous: TOKEN_PRIVILEGES,
}
impl Privilege {
    fn tcb() -> Result<Self, HostError> {
        let mut token = null_mut();
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES,
                &mut token,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let token = owned(token)?;
        let mut luid = unsafe { std::mem::zeroed() };
        let name = wide("SeTcbPrivilege");
        if unsafe { LookupPrivilegeValueW(null(), name.as_ptr(), &mut luid) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let enable = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let mut previous = TOKEN_PRIVILEGES::default();
        let mut needed = 0;
        unsafe {
            SetLastError(0);
        }
        let ok = unsafe {
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &enable,
                std::mem::size_of_val(&previous) as u32,
                &mut previous,
                &mut needed,
            )
        };
        if ok == 0 || unsafe { GetLastError() } != 0 {
            return Err(
                "The installed service does not have the required Windows session privilege".into(),
            );
        }
        Ok(Self { token, previous })
    }
}
impl Drop for Privilege {
    fn drop(&mut self) {
        unsafe {
            AdjustTokenPrivileges(
                self.token.as_raw_handle(),
                0,
                &self.previous,
                0,
                null_mut(),
                null_mut(),
            );
        }
    }
}
fn worker_token(console: u32) -> Result<OwnedHandle, HostError> {
    system()?;
    let mut current = null_mut();
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut current,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let current = owned(current)?;
    let mut copy = null_mut();
    if unsafe {
        DuplicateTokenEx(
            current.as_raw_handle(),
            TOKEN_ASSIGN_PRIMARY
                | TOKEN_DUPLICATE
                | TOKEN_QUERY
                | TOKEN_ADJUST_SESSIONID
                | TOKEN_ADJUST_DEFAULT,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut copy,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let copy = owned(copy)?;
    let _privilege = Privilege::tcb()?;
    if unsafe {
        SetTokenInformation(
            copy.as_raw_handle(),
            TokenSessionId,
            std::ptr::from_ref(&console).cast(),
            std::mem::size_of_val(&console) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut restricted = null_mut();
    // No SANDBOX_INERT flag, borrowed login token or privilege addition. The
    // worker retains SYSTEM's existing desktop rights with privileges removed.
    if unsafe {
        CreateRestrictedToken(
            copy.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE,
            0,
            null(),
            0,
            null(),
            0,
            null(),
            &mut restricted,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    owned(restricted)
}
struct Attributes {
    list: Vec<usize>,
    jobs: Box<[HANDLE; 1]>,
    policy: Box<u32>,
    inherited: Box<[HANDLE; 1]>,
}
impl Attributes {
    fn new(job: &Job) -> Result<Self, HostError> {
        Self::handing(job, null_mut())
    }
    /// The new process gets this one handle and no other; none when it is null.
    fn handing(job: &Job, inherited: HANDLE) -> Result<Self, HostError> {
        let count = if inherited.is_null() { 2 } else { 3 };
        let mut bytes = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes);
        }
        if bytes == 0 || bytes > 65536 {
            return Err("Invalid worker creation attributes".into());
        }
        let mut list = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
        let ptr = list.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(ptr, count, 0, &mut bytes) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut attributes = Self {
            list,
            jobs: Box::new([job.handle().as_raw_handle()]),
            policy: Box::new(1),
            inherited: Box::new([inherited]),
        };
        let ptr = attributes.ptr();
        if unsafe {
            UpdateProcThreadAttribute(
                ptr,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                attributes.jobs.as_ptr().cast(),
                std::mem::size_of::<HANDLE>(),
                null_mut(),
                null(),
            )
        } == 0
            || unsafe {
                UpdateProcThreadAttribute(
                    ptr,
                    0,
                    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY as usize,
                    std::ptr::from_ref(attributes.policy.as_ref()).cast(),
                    std::mem::size_of::<u32>(),
                    null_mut(),
                    null(),
                )
            } == 0
            || (count == 3
                && unsafe {
                    UpdateProcThreadAttribute(
                        ptr,
                        0,
                        PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                        attributes.inherited.as_ptr().cast(),
                        std::mem::size_of::<HANDLE>(),
                        null_mut(),
                        null(),
                    )
                } == 0)
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(attributes)
    }
    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.list.as_mut_ptr().cast()
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.ptr());
        }
    }
}
fn windows_directory() -> Result<String, HostError> {
    let mut path = [0u16; 512];
    let count = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if count == 0 || count >= path.len() {
        return Err("Cannot determine the Windows directory".into());
    }
    Ok(String::from_utf16(&path[..count])?)
}

#[derive(Default)]
struct LocalDisable {
    since: Option<Instant>,
    clean: bool,
}
impl LocalDisable {
    fn observe(&mut self, clean: bool, now: Instant) -> Result<(), HostError> {
        if self.clean && !clean {
            return Err("Sign-in cleanup confirmation changed".into());
        }
        self.since.get_or_insert(now);
        self.clean = clean;
        Ok(())
    }
    fn requested(&self) -> bool {
        self.since.is_some()
    }
    fn retain_ui(&self, now: Instant) -> bool {
        self.clean
            || self
                .since
                .is_some_and(|since| now.saturating_duration_since(since) < Duration::from_secs(4))
    }
}
/// How long a busy computer may take to answer a probe. One late answer ends the viewer's connection, and half a second
/// was not enough while a build used every processor. The worker allows the service's own silence five seconds, and its
/// lease ends by its own clock, so waiting here grants nothing.
const PROBE_REPLY: Duration = Duration::from_secs(2);
fn fresh_ready(observed: Option<Instant>, now: Instant) -> bool {
    observed
        .and_then(|observed| now.checked_duration_since(observed))
        .is_some_and(|age| age < Duration::from_secs(1))
}
pub(crate) struct Worker {
    process: OwnedHandle,
    job: Option<Job>,
    channel: Option<SignInChannel>,
    pub instance: String,
    pub console: u32,
    public_key: String,
    lease: Option<String>,
    local_disable: LocalDisable,
    attention: Option<(String, u64, u64)>,
    attention_sequence: u64,
    lease_deadline: u64,
    revoke: Arc<crate::signin_revoke::LocalRevoke>,
    retired: bool,
    retirement_confirmed: bool,
    last_ready: Option<Instant>,
    /// Why the last retirement was or was not confirmed, for the supervisor's log (states only).
    pub(crate) retire_detail: String,
    /// ADR 0068: the owner (account id, `DOMAIN\name`) this worker continues for on their desktop.
    continued: Option<(String, String)>,
    /// The Continue message (with the lease and the controller) has gone to the worker.
    continue_sent: bool,
    /// ADR 0069 stage 4b: kept for its job, which ends the broker with this worker.
    broker: Option<crate::broker_sandbox::Broker>,
    /// Started for the owner's unlocked desktop on a viewer's request (stage 3), and when.
    attached_at: Option<Instant>,
}
/// `DOMAIN\name` for an account id (service side), so a worker can be told whom it may continue for before the
/// owner signs in.
pub(crate) fn account_name(sid: &str) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{Authorization::ConvertStringSidToSidW, LookupAccountSidW, SID_NAME_USE},
    };
    let text = wide(sid);
    let mut raw = null_mut();
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut raw) } == 0 {
        return None;
    }
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind: SID_NAME_USE = 0;
    let found = unsafe {
        LookupAccountSidW(
            null(),
            raw,
            name.as_mut_ptr(),
            &mut name_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    } != 0;
    unsafe {
        LocalFree(raw);
    }
    found.then(|| {
        format!(
            "{}\\{}",
            String::from_utf16_lossy(&domain[..domain_len as usize]),
            String::from_utf16_lossy(&name[..name_len as usize])
        )
    })
}
/// ADR 0068, service side: the console's signed-in, unlocked user is `owner` (by account id, from the user's token).
pub(crate) fn console_owner_is(console: u32, owner: &str) -> bool {
    use windows_sys::Win32::System::RemoteDesktop::WTSQueryUserToken;
    if console_owner_session(console).is_none() {
        return false;
    }
    let _tcb = Privilege::tcb();
    let mut raw = null_mut();
    if unsafe { WTSQueryUserToken(console, &mut raw) } == 0 {
        return false;
    }
    let Ok(token) = owned(raw) else {
        return false;
    };
    unsafe { availability::sid_of_token(token.as_raw_handle()) }.is_ok_and(|sid| sid == owner)
}
pub(crate) struct RetiredLease {
    pub lease: String,
    pub instance: String,
    pub console: u32,
    pub deadline: u64,
}
impl Worker {
    /// Fresh private worker/desktop readiness, not positive GPU/input acceptance.
    /// The build gate is separate from local owner opt-in and backend rollout.
    /// How the worker process ended, if it has: its exit status (see `run_as_process`).
    pub(crate) fn exit_status(&self) -> Option<u32> {
        let mut code = 0u32;
        let known = unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } != 0;
        (known && code != 259).then_some(code)
    }
    pub(crate) fn media_ready(&self) -> bool {
        cfg!(feature = "signin-media")
            && fresh_ready(self.last_ready, Instant::now())
            && !self.retired
            && !self.disable_requested()
            && !self.revoke.requested()
            && self.channel.is_some()
            && self.console_ok()
            && unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } == WAIT_TIMEOUT
    }
    /// `media_ready`, asking the worker again when its last answer is too old. On a busy computer a pass of the service
    /// can take longer than an answer counts, and "not ready" ends the viewer's connection.
    pub(crate) fn media_ready_now(&mut self) -> bool {
        if !fresh_ready(self.last_ready, Instant::now()) {
            // A failure leaves it not ready; the service's next pass ends the worker for it.
            let _ = self.probe();
        }
        self.media_ready()
    }
    pub(crate) fn retire_for_handoff(&mut self) -> Option<RetiredLease> {
        if self.retired || self.disable_requested() || self.revoke.requested() {
            self.retire_detail = format!(
                "already retired {}, disable {}, revoke {}",
                self.retired,
                self.disable_requested(),
                self.revoke.requested()
            );
            return None;
        }
        let Some(lease) = self.lease.clone() else {
            self.retire_detail = "no lease".into();
            return None;
        };
        let candidate = RetiredLease {
            lease,
            instance: self.instance.clone(),
            console: self.console,
            deadline: self.lease_deadline,
        };
        if crate::signin_scope::tick() >= candidate.deadline {
            self.retire_detail = "the lease had already ended".into();
            return None;
        }
        if !self.retire()
            || self.disable_requested()
            || self.revoke.requested()
            || crate::signin_scope::tick() >= candidate.deadline
        {
            return None;
        }
        Some(candidate)
    }
    pub(crate) fn has_lease(&self) -> bool {
        self.lease.is_some()
    }
    /// The console still belongs to this worker: locked, or (continuing) signed in by the owner it continues for.
    pub(crate) fn console_ok(&self) -> bool {
        locked_console() == Some(self.console)
            || self.continued.as_ref().is_some_and(|(owner, user)| {
                console_owner_session(self.console)
                    .is_some_and(|current| current.eq_ignore_ascii_case(user))
                    && console_owner_is(self.console, owner)
            })
    }
    pub(crate) fn continuing(&self) -> bool {
        self.continued.is_some()
    }
    /// A continuing worker's console in the middle of signing in: no user yet, or the owner's name while Windows is
    /// still preparing the token. Never true when someone else is on the console.
    pub(crate) fn console_settling(&self) -> bool {
        self.continued.as_ref().is_some_and(|(_, user)| {
            console_owner_session(self.console)
                .is_none_or(|current| current.eq_ignore_ascii_case(user))
        })
    }
    /// ADR 0068: tell the worker, as soon as its lease is authorized, whose desktop it may follow onto: the owner's
    /// (`DOMAIN\name` resolved from the owner's account id). Sending it then, rather than once Windows has unlocked,
    /// means the worker already knows when the unlock happens and does not end its stream in between. Nothing is
    /// allowed by this alone: the worker follows only while the console's user is that name, and the service keeps
    /// checking the console's user by account id (`console_ok`).
    pub(crate) fn continue_onto(&mut self, owner: &str) -> Result<(), HostError> {
        if self.continue_sent {
            return Ok(());
        }
        let lease = self.lease.clone().ok_or("No sign-in lease to continue")?;
        let user = account_name(owner).ok_or("The owner's account name is unavailable")?;
        self.channel
            .as_mut()
            .ok_or("Sign-in worker channel is closed")?
            .send(
                &SignInMessage::Continue {
                    lease_id: lease,
                    console_session_id: self.console,
                    user: user.clone(),
                },
                Duration::from_millis(500),
            )?;
        self.continued = Some((owner.to_owned(), user));
        self.continue_sent = true;
        Ok(())
    }
    /// An attached worker whose viewer never arrived: no lease a minute after it started. The service retires it, so
    /// nothing runs on the owner's desktop without a connection.
    pub(crate) fn attached_unused(&self) -> bool {
        self.lease.is_none()
            && self
                .attached_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(60))
    }
    /// Whether the worker has been told, with its lease, whose desktop it follows (and who is connected).
    pub(crate) fn continue_sent(&self) -> bool {
        self.continue_sent
    }
    pub(crate) fn attention_pending(&self) -> bool {
        self.attention.is_some()
    }
    pub(crate) fn disable_requested(&self) -> bool {
        self.local_disable.requested()
    }
    pub(crate) fn cleanup_confirmed(&self) -> bool {
        self.local_disable.requested() && self.local_disable.clean
    }
    pub(crate) fn retain_disabled_ui(&self) -> bool {
        self.local_disable.retain_ui(Instant::now())
    }
    pub fn public_key(&self) -> &str {
        &self.public_key
    }
    pub fn start(
        machine: &str,
        revoke: Arc<crate::signin_revoke::LocalRevoke>,
    ) -> Result<Self, HostError> {
        let console = locked_console().ok_or("No locked active console is available")?;
        Self::launch(machine, revoke, console, None)
    }
    /// ADR 0068 stage 3 (one path): a worker for the owner's own unlocked desktop, started on a viewer's request.
    /// Only for the console the owner is signed in on, verified by account id here; the worker follows that desktop
    /// from the start and the service keeps checking the console's user (`console_ok`).
    pub fn start_attached(
        machine: &str,
        revoke: Arc<crate::signin_revoke::LocalRevoke>,
        owner: &str,
    ) -> Result<Self, HostError> {
        let console = owner_console(owner).ok_or("The owner is not signed in on the console")?;
        let user = account_name(owner).ok_or("The owner's account name is unavailable")?;
        Self::launch(machine, revoke, console, Some((owner.to_owned(), user)))
    }
    fn launch(
        machine: &str,
        revoke: Arc<crate::signin_revoke::LocalRevoke>,
        console: u32,
        attached: Option<(String, String)>,
    ) -> Result<Self, HostError> {
        system()?;
        if session_id()? != 0 {
            return Err("Only the Session 0 sign-in supervisor may launch this worker".into());
        }
        let executable = std::env::current_exe()?;
        signin_endpoint::validate_binary(machine, &executable)?;
        let listener = SignInListener::create()?;
        let token = worker_token(console)?;
        let job = Job::new()?;
        let mut attributes = Attributes::new(&job)?;
        let instance = uuid::Uuid::new_v4().to_string();
        let executable_wide = wide(&executable.to_string_lossy());
        // Attached: the owner's `DOMAIN\name` as hex (names may contain spaces), so the worker may follow that desktop.
        let attach = attached.as_ref().map_or_else(String::new, |(_, user)| {
            format!(
                " {}",
                user.bytes()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            )
        });
        let mut command = wide(&format!(
            "\"{}\" signin-worker {machine} {console} {} {instance} {}{attach}",
            executable.to_string_lossy(),
            std::process::id(),
            listener.name()
        ));
        let mut desktop = wide("winsta0\\Winlogon");
        let windows = windows_directory()?;
        // The worker's token cannot always resolve these two folders itself; it falls back to what the
        // supervisor resolved (and verifies the folder's permissions and the binary hash regardless).
        let program_files =
            availability::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles)?;
        let program_data =
            availability::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramData)?;
        let environment: Vec<u16> = format!(
            "SystemRoot={windows}\0WINDIR={windows}\0ProgramFiles={}\0ProgramData={}\0\0",
            program_files.display(),
            program_data.display()
        )
        .encode_utf16()
        .collect();
        let directory = wide(
            &executable
                .parent()
                .ok_or("Missing installed worker folder")?
                .to_string_lossy(),
        );
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = std::mem::size_of_val(&startup) as u32;
        startup.StartupInfo.lpDesktop = desktop.as_mut_ptr();
        startup.lpAttributeList = attributes.ptr();
        let mut info = PROCESS_INFORMATION::default();
        // The job is attached by the kernel at creation, before any thread can
        // run. No inherited handles or create/assign orphan window is permitted.
        if unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                executable_wide.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                // Detached: the worker needs no console, and a hidden console host cannot start in a job
                // that forbids child processes (the worker then fails to initialise, status 0xC0000142).
                // Above ordinary programs: input, picture and sound must keep up while something else uses every
                // processor.
                CREATE_SUSPENDED
                    | DETACHED_PROCESS
                    | ABOVE_NORMAL_PRIORITY_CLASS
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                environment.as_ptr().cast(),
                directory.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let process = owned(info.hProcess)?;
        let thread = owned(info.hThread)?;
        // ADR 0069 stage 4b: its network side, started here because the worker may not start processes. The worker is
        // still suspended and in its job, so a failure here ends it before it ran.
        let broker = if cfg!(feature = "network-broker") {
            Some(crate::broker_sandbox::launch(
                &executable,
                &["network-broker"],
                &[],
            )?)
        } else {
            None
        };
        let mut worker = Self {
            process,
            job: Some(job),
            channel: None,
            instance,
            console,
            lease: None,
            public_key: String::new(),
            local_disable: LocalDisable::default(),
            attention: None,
            attention_sequence: 0,
            lease_deadline: 0,
            revoke,
            retired: false,
            retirement_confirmed: false,
            last_ready: None,
            retire_detail: String::new(),
            attached_at: attached.as_ref().map(|_| Instant::now()),
            continued: attached.clone(),
            continue_sent: false,
            broker,
        };
        if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut channel =
            match listener.accept(worker.process.as_handle(), console, Duration::from_secs(2)) {
                Ok(channel) => channel,
                Err(error) => {
                    // A worker that never connects is almost always one that already ended: say how.
                    let mut code = 0u32;
                    let known =
                        unsafe { GetExitCodeProcess(worker.process.as_raw_handle(), &mut code) }
                            != 0;
                    signin_endpoint::diag(
                        machine,
                        &format!(
                            "worker did not connect: {error}; {}",
                            if !known {
                                "exit status unknown".to_owned()
                            } else if code == 259 {
                                "process still running".to_owned()
                            } else {
                                format!("process ended with status {code:#010x}")
                            }
                        ),
                    );
                    return Err(error.into());
                }
            };
        let ready = channel.receive(Duration::from_secs(2))?;
        let SignInMessage::Ready {
            instance_id,
            console_session_id,
            challenge,
            worker_public_key,
        } = ready
        else {
            return Err("Unexpected sign-in worker handshake".into());
        };
        if instance_id != worker.instance
            || console_session_id != console
            || challenge != worker.instance
        {
            return Err("Unexpected sign-in worker handshake".into());
        }
        if let Some(broker) = &mut worker.broker {
            let handed = broker.hand_to(&worker.process)?;
            channel.send(
                &SignInMessage::Broker {
                    pipe: handed.pipe,
                    process: handed.process,
                    pid: handed.pid,
                },
                Duration::from_millis(500),
            )?;
        }
        worker.public_key = worker_public_key;
        worker.channel = Some(channel);
        worker.last_ready = Some(Instant::now());
        Ok(worker)
    }
    pub fn probe(&mut self) -> Result<(), HostError> {
        // A failed/mismatched/timed-out probe can never leave an old Ready live.
        self.last_ready = None;
        if !self.console_ok()
            || unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } != WAIT_TIMEOUT
        {
            return Err("The worker's console or process changed".into());
        }
        let channel = self
            .channel
            .as_mut()
            .ok_or("Sign-in worker channel is closed")?;
        let nonce = uuid::Uuid::new_v4().to_string();
        channel.send(
            &SignInMessage::Probe {
                challenge: nonce.clone(),
            },
            Duration::from_millis(500),
        )?;
        let reply = channel.receive(PROBE_REPLY)?;
        match reply {
            SignInMessage::Draining {
                instance_id,
                console_session_id,
                challenge,
                worker_public_key,
            } if instance_id == self.instance
                && console_session_id == self.console
                && challenge == nonce
                && worker_public_key == self.public_key =>
            {
                return Err("The sign-in worker is draining".into());
            }
            SignInMessage::SecureAttention {
                instance_id,
                console_session_id,
                challenge,
                worker_public_key,
                lease_id,
                sequence,
                expires_at_tick,
            } if !self.disable_requested()
                && instance_id == self.instance
                && console_session_id == self.console
                && challenge == nonce
                && worker_public_key == self.public_key
                && self.lease.as_ref() == Some(&lease_id)
                && sequence > self.attention_sequence
                && self.attention.is_none()
                && expires_at_tick <= self.lease_deadline =>
            {
                self.attention_sequence = sequence;
                self.attention = Some((lease_id, sequence, expires_at_tick));
                self.last_ready = Some(Instant::now());
            }
            SignInMessage::Ready {
                instance_id,
                console_session_id,
                challenge,
                worker_public_key,
            } if !self.disable_requested()
                && instance_id == self.instance
                && console_session_id == self.console
                && challenge == nonce
                && worker_public_key == self.public_key =>
            {
                self.last_ready = Some(Instant::now());
            }
            SignInMessage::LocalDisable {
                instance_id,
                console_session_id,
                challenge,
                worker_public_key,
                cleanup_confirmed,
            } if instance_id == self.instance
                && console_session_id == self.console
                && challenge == nonce
                && worker_public_key == self.public_key =>
            {
                self.local_disable
                    .observe(cleanup_confirmed, Instant::now())?
            }
            _ => return Err("The sign-in desktop is no longer available".into()),
        }
        Ok(())
    }
    pub fn refresh_lease(
        &mut self,
        http: &reqwest::blocking::Client,
        server: &reqwest::Url,
        key: &ed25519_dalek::SigningKey,
        machine: &str,
        viewers: &mut crate::signin_viewers::Viewers,
        allowed: impl Fn() -> bool,
    ) -> Result<(), HostError> {
        if !allowed() {
            return Err("Sign-in authority ended".into());
        }
        // Probe between bounded network requests: neither HTTP nor IPC arrival
        // starts a new lease clock, and an idle worker retains no media grant.
        self.probe()?;
        if self.disable_requested() {
            return Err("Sign-in was locally disabled".into());
        }
        let client = crate::signin_lease::LeaseClient {
            http,
            server,
            key,
            machine,
            instance: &self.instance,
            console: self.console,
            worker_key: &self.public_key,
        };
        let lease = client.discover()?;
        if !allowed() {
            return Err("Sign-in authority ended".into());
        }
        let Some(lease) = lease else {
            return if self.lease.is_none() {
                Ok(())
            } else {
                Err("Sign-in lease ended".into())
            };
        };
        if self.lease.as_ref().is_some_and(|active| active != &lease) {
            return Err("A new sign-in lease requires a fresh worker".into());
        }
        self.probe()?;
        if self.disable_requested() {
            return Err("Sign-in was locally disabled".into());
        }
        // Just before a new connection, so an approval given a moment ago counts. Without an answer the list stays as it
        // is on this computer, which is what decides.
        if self.lease.is_none() {
            if let Err(error) =
                crate::signin_lease::sync_viewers(http, server, key, machine, viewers)
            {
                signin_endpoint::diag(
                    machine,
                    &format!("could not update the approved browsers: {error}"),
                );
            }
        }
        let authorization = crate::signin_lease::LeaseClient {
            http,
            server,
            key,
            machine,
            instance: &self.instance,
            console: self.console,
            worker_key: &self.public_key,
        }
        .authorize(&lease, viewers)?;
        if !allowed() || !self.console_ok() {
            return Err("Sign-in authority ended".into());
        }
        self.channel
            .as_mut()
            .ok_or("Sign-in worker channel is closed")?
            .send(&authorization, Duration::from_millis(500))?;
        let SignInMessage::Authorization {
            expires_at_tick, ..
        } = &authorization
        else {
            return Err("Invalid sign-in authorization".into());
        };
        self.lease_deadline = *expires_at_tick;
        self.lease = Some(lease);
        // Ordered IPC requires the worker to accept authorization before it can
        // answer this new challenge. It does not establish a connected peer.
        self.probe()?;
        if self.disable_requested() {
            return Err("Sign-in was locally disabled".into());
        }
        if let Some((lease, sequence, deadline)) = self.attention.take() {
            // Only after a fresh backend authorization, and check local revoke,
            // console and absolute expiry again immediately before Windows SAS.
            let outcome = crate::signin_attention::request(
                self.console,
                deadline.min(self.lease_deadline),
                || {
                    allowed()
                        // The sign-in screen, or the desktop of the owner this worker continues for.
                        && self.console_ok()
                        && !self.disable_requested()
                        && self.lease.as_ref() == Some(&lease)
                        && unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) }
                            == WAIT_TIMEOUT
                },
            );
            self.channel
                .as_mut()
                .ok_or("Sign-in worker channel is closed")?
                .send(
                    &SignInMessage::AttentionResult {
                        lease_id: lease,
                        sequence,
                        outcome,
                    },
                    Duration::from_millis(500),
                )?;
        }
        Ok(())
    }
}
impl Worker {
    /// Proves retirement only, never Windows unlock or ordinary permission.
    /// Repeated calls cannot turn incomplete cleanup into positive evidence.
    pub(crate) fn retire(&mut self) -> bool {
        if self.retired {
            return self.retirement_confirmed;
        }
        self.retired = true;
        let until = Instant::now() + Duration::from_millis(4250);
        let challenge = uuid::Uuid::new_v4().to_string();
        let mut acknowledged = false;
        let mut answer = "no answer".to_owned();
        if let Some(channel) = &mut self.channel {
            if channel
                .send(
                    &SignInMessage::Retire {
                        challenge: challenge.clone(),
                    },
                    Duration::from_millis(250),
                )
                .is_ok()
            {
                let remaining = until.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    if let Ok(SignInMessage::Retired {
                        instance_id,
                        console_session_id,
                        challenge: echo,
                        worker_public_key,
                        cleanup_confirmed,
                        indicator_closed,
                        locally_disabled,
                    }) = channel.receive(remaining)
                    {
                        if instance_id == self.instance
                            && console_session_id == self.console
                            && echo == challenge
                            && worker_public_key == self.public_key
                        {
                            if locally_disabled {
                                self.revoke.request();
                                let _ = self
                                    .local_disable
                                    .observe(cleanup_confirmed, Instant::now());
                            }
                            acknowledged = cleanup_confirmed && indicator_closed;
                            answer = format!(
                                "input released {cleanup_confirmed}, Disable window closed {indicator_closed}"
                            );
                        }
                    }
                }
            }
        }
        if self.disable_requested() {
            self.revoke.request();
        }
        let remaining = until
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u32::MAX as u128) as u32;
        let natural = unsafe { WaitForSingleObject(self.process.as_raw_handle(), remaining) }
            == WAIT_OBJECT_0;
        // Only our kill job is closed. A forced or late exit is never evidence
        // of successful cleanup even when the process eventually terminates.
        self.job.take();
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), 1000);
        }
        let mut exit = 1;
        let read = unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut exit) } != 0;
        self.retirement_confirmed = acknowledged && natural && read && exit == 0;
        self.retire_detail = format!(
            "acknowledged {acknowledged} ({answer}), exited on its own {natural}, exit status {}",
            if read {
                format!("{exit:#x}")
            } else {
                "unknown".into()
            }
        );
        self.retirement_confirmed
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}

fn observe_disable(
    indicator: &crate::signin_indicator::Indicator,
    scope: &crate::signin_scope::ScopeOwner,
    media: &mut Option<crate::signin_media::SignInMedia>,
    cleanup_confirmed: &mut bool,
) -> bool {
    if !indicator.disable_requested() {
        return false;
    }
    if let Some(scope) = &scope.0 {
        scope.stop();
    }
    if let Some(active) = media {
        *cleanup_confirmed = false;
        if let Some(confirmed) = active.poll_cleanup() {
            *cleanup_confirmed = confirmed;
            media.take();
        }
    }
    true
}
fn begin_draining(
    draining: &mut Option<Instant>,
    scope: &crate::signin_scope::ScopeOwner,
    media: &mut Option<crate::signin_media::SignInMedia>,
    cleanup_confirmed: &mut bool,
) {
    draining.get_or_insert_with(Instant::now);
    if let Some(scope) = &scope.0 {
        scope.stop();
    }
    if let Some(active) = media {
        *cleanup_confirmed = false;
        if let Some(clean) = active.poll_cleanup() {
            *cleanup_confirmed = clean;
            media.take();
        }
    }
}
fn observe_draining(
    draining: &mut Option<Instant>,
    indicator: &crate::signin_indicator::Indicator,
    scope: &crate::signin_scope::ScopeOwner,
    media: &mut Option<crate::signin_media::SignInMedia>,
    cleanup_confirmed: &mut bool,
    console: u32,
    locally_disabled: bool,
) {
    if draining.is_none() {
        // Say which condition ended this, once: a worker that drains with no reason is hard to diagnose.
        let reason = if indicator.closed() {
            Some("the Disable window closed".to_owned())
        } else if !on_signin_desktop(console) && !owner_desktop_console(console) {
            Some(format!(
                "this is no longer the sign-in desktop (check {})",
                DESKTOP_CHECK.load(std::sync::atomic::Ordering::Relaxed)
            ))
        } else if locally_disabled {
            None
        } else if indicator.stop_requested() {
            Some("Stop was requested".to_owned())
        } else if media.as_ref().is_some_and(|media| media.ended()) {
            Some("the media runner ended".to_owned())
        } else if scope.0.as_ref().is_some_and(|scope| scope.expired()) {
            Some("the authorization expired".to_owned())
        } else {
            None
        };
        if let Some(reason) = reason {
            trace(&format!("draining because {reason}"));
            draining.get_or_insert_with(Instant::now);
        }
    }
    if draining.is_some() {
        begin_draining(draining, scope, media, cleanup_confirmed);
    }
}
/// How far the worker got (see `run_as_process`).
static STAGE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn run(arguments: &[String]) -> Result<(), HostError> {
    let result = run_worker(arguments);
    if let (Err(error), Some(machine)) = (&result, arguments.get(2)) {
        beacon_remote_core::failures::failed(&format!("worker stopped: {error}"), "");
        signin_endpoint::diag(machine, &format!("worker stopped: {error}"));
    }
    result
}

/// The worker process's entry point. A failing worker cannot always write the supervisor's log from inside its
/// restricted token, so it also reports how it failed through its exit status for the supervisor to read.
pub(crate) fn run_as_process(arguments: &[String]) -> Result<(), HostError> {
    let result = run(arguments);
    if let Err(error) = &result {
        use std::sync::atomic::Ordering::Relaxed;
        let folder = availability::LAST_FOLDER_RESULT.load(Relaxed);
        if folder != 0 {
            // A failed folder lookup is reported as its own Windows result (high bit set).
            std::process::exit(folder as i32);
        }
        // Windows error number (high 16 bits), the last binary-check step, then the stage reached.
        let desktop = DESKTOP_CHECK.load(Relaxed);
        let os_error = if desktop != 0 {
            // Which part of the sign-in desktop check refused.
            desktop
        } else {
            error
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::raw_os_error)
                .unwrap_or(0) as u32
                & 0xffff
        };
        let check = signin_endpoint::VALIDATE_STEP.load(Relaxed) & 0xff;
        let stage = STAGE.load(Relaxed) & 0xff;
        let status = (os_error << 16) | (check << 8) | stage;
        // 259 (STILL_ACTIVE) would read as a running worker.
        std::process::exit(if status == 259 { 260 } else { status } as i32);
    }
    result
}

/// Counts a silent checkpoint toward the stage reported in the exit status.
fn mark() {
    STAGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

static WORKER_MACHINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// A diagnostic line from anywhere inside the worker process (states and errors only, never content).
pub(crate) fn trace(text: &str) {
    if let Some(machine) = WORKER_MACHINE.get() {
        signin_endpoint::diag(machine, &format!("worker: {text}"));
    }
}

/// Whether an administrator has put a file of this name in the sign-in service's protected folder.
pub(crate) fn switched_on(name: &str) -> bool {
    WORKER_MACHINE
        .get()
        .is_some_and(|machine| signin_endpoint::switched_on(machine, name))
}

/// A diagnostic line that does not count as a stage.
fn note(machine: &str, text: &str) {
    signin_endpoint::diag(machine, &format!("worker: {text}"));
}

/// Records how far the worker got, in the supervisor's protected log. Steps only, never any content.
fn step(machine: &str, name: &str) {
    STAGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    signin_endpoint::diag(machine, &format!("worker step: {name}"));
}

fn run_worker(arguments: &[String]) -> Result<(), HostError> {
    if !matches!(arguments.len(), 7 | 8) {
        return Err("Invalid sign-in worker invocation".into());
    }
    // Attached (ADR 0068 stage 3): started for the owner's unlocked desktop, whose `DOMAIN\name` comes hex-encoded.
    let attached = match arguments.get(7) {
        None => None,
        Some(hex) => {
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|at| {
                    hex.get(at..at + 2)
                        .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                })
                .collect::<Option<Vec<u8>>>()
                .filter(|bytes| !bytes.is_empty() && bytes.len() <= 512)
                .ok_or("Invalid attached owner")?;
            Some(String::from_utf8(bytes).map_err(|_| "Invalid attached owner")?)
        }
    };
    system()?;
    step(&arguments[2], "started as SYSTEM");
    let machine = &arguments[2];
    signin_endpoint::watch_failures(machine);
    let _ = WORKER_MACHINE.set(machine.clone());
    let console = arguments[3].parse::<u32>()?;
    mark();
    let service_id = arguments[4].parse::<u32>()?;
    mark();
    let instance = &arguments[5];
    let nil = uuid::Uuid::parse_str(instance)?.is_nil();
    mark();
    if nil || service_id == 0 || console == 0 || console == u32::MAX {
        return Err("Invalid sign-in worker scope".into());
    }
    mark();
    let executable = std::env::current_exe()?;
    mark();
    signin_endpoint::validate_binary(machine, &executable)?;
    step(machine, "binary validated");
    if let Some(user) = &attached {
        // Who is connected arrives with the lease (Continue); until then only whose desktop it may follow.
        allow_continuing(user, "");
        if !on_console_desktop(console) {
            return Err("The worker is not on the owner's desktop".into());
        }
        step(machine, "on the owner's desktop");
    } else {
        if !on_signin_desktop(console) {
            return Err("The worker is not on the active Windows sign-in desktop".into());
        }
        step(machine, "on the sign-in desktop");
    }
    let service = owned(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            service_id,
        )
    })?;
    // ADR 0069 stage 4b: the service starts it (this process may start none) and hands it over after `Ready`.
    let mut broker: Option<crate::broker_sandbox::Broker> = None;
    let mut broker_received = false;
    let mut channel = SignInChannel::connect(&arguments[6], service.as_handle(), console)?;
    step(machine, "channel connected");
    let mut indicator = crate::signin_indicator::Indicator::show(machine, console)?;
    step(machine, "Disable window shown");
    if cfg!(feature = "signin-media") {
        // Inspect only topology/capability. No duplication, frame acquisition,
        // encoder or input adapter starts before a live authenticated peer.
        crate::signin_capture::preflight(console)?;
        step(machine, "capture preflight passed");
    }
    // Ephemeral private material stays inside this scoped worker until teardown.
    // Only its public key crosses the authenticated private lifecycle channel.
    let worker_key = Zeroizing::new(SigningKey::generate(&mut rand::rng()).to_bytes());
    let public_key = STANDARD.encode(
        SigningKey::from_bytes(&worker_key)
            .verifying_key()
            .as_bytes(),
    );
    let mut worker_key = Some(worker_key);
    let mut scope = crate::signin_scope::ScopeOwner(None);
    let mut media: Option<crate::signin_media::SignInMedia> = None;
    let mut locally_disabled = false;
    let mut cleanup_confirmed = true;
    let mut draining = None;
    let owner = signin_endpoint::owner_of(machine)?;
    // ADR 0068: who is connected (from the last authorization), and the notice on the owner's desktop once continuing.
    let mut controller_name = String::new();
    let mut controller_is_person = false;
    let mut banner: Option<crate::signin_banner::Banner> = None;
    channel.send(
        &SignInMessage::Ready {
            instance_id: instance.clone(),
            console_session_id: console,
            challenge: instance.clone(),
            worker_public_key: public_key.clone(),
        },
        Duration::from_millis(500),
    )?;
    loop {
        locally_disabled |= observe_disable(&indicator, &scope, &mut media, &mut cleanup_confirmed);
        observe_draining(
            &mut draining,
            &indicator,
            &scope,
            &mut media,
            &mut cleanup_confirmed,
            console,
            locally_disabled,
        );
        if draining.is_some_and(|since: Instant| since.elapsed() >= Duration::from_secs(4))
            || unsafe { WaitForSingleObject(service.as_raw_handle(), 0) } != WAIT_TIMEOUT
        {
            return Ok(());
        }
        // The supervisor may be inside its bounded three-second heartbeat.
        // This is only lifecycle liveness, never a media authorization timer.
        let wait = draining.map_or(Duration::from_secs(5), |since| {
            Duration::from_secs(4).saturating_sub(since.elapsed())
        });
        if wait.is_zero() {
            return Ok(());
        }
        let message = channel.receive(wait)?;
        // "Go offline" in the app is Stop here too, so the viewer hears the same (ADR 0126).
        if crate::offline::chosen_by(&owner) {
            indicator
                .stop_signal()
                .store(true, std::sync::atomic::Ordering::Release);
        }
        // Disable can arrive while waiting for a Probe/Authorization or during
        // the UI's controller acknowledgement. It must not look like a crash.
        locally_disabled |= observe_disable(&indicator, &scope, &mut media, &mut cleanup_confirmed);
        observe_draining(
            &mut draining,
            &indicator,
            &scope,
            &mut media,
            &mut cleanup_confirmed,
            console,
            locally_disabled,
        );
        let result = (|| -> Result<bool, HostError> {
            match message {
                SignInMessage::Probe { challenge } => {
                    let reply = if locally_disabled {
                        SignInMessage::LocalDisable {
                            instance_id: instance.clone(),
                            console_session_id: console,
                            challenge,
                            worker_public_key: public_key.clone(),
                            cleanup_confirmed,
                        }
                    } else if draining.is_some() {
                        SignInMessage::Draining {
                            instance_id: instance.clone(),
                            console_session_id: console,
                            challenge,
                            worker_public_key: public_key.clone(),
                        }
                    } else if let Some(active) = &scope.0 {
                        if let Some(request) = active.attention.take(crate::signin_scope::tick()) {
                            active.authorize()?;
                            let (lease, _, _) = active.signaling_binding()?;
                            SignInMessage::SecureAttention {
                                instance_id: instance.clone(),
                                console_session_id: console,
                                challenge,
                                worker_public_key: public_key.clone(),
                                lease_id: lease,
                                sequence: request.sequence,
                                expires_at_tick: request.deadline,
                            }
                        } else {
                            SignInMessage::Ready {
                                instance_id: instance.clone(),
                                console_session_id: console,
                                challenge,
                                worker_public_key: public_key.clone(),
                            }
                        }
                    } else {
                        SignInMessage::Ready {
                            instance_id: instance.clone(),
                            console_session_id: console,
                            challenge,
                            worker_public_key: public_key.clone(),
                        }
                    };
                    channel.send(&reply, Duration::from_millis(500))?;
                }
                SignInMessage::Retire { challenge } => {
                    if let Some(scope) = &scope.0 {
                        scope.stop();
                    }
                    if let Some(active) = media.as_mut() {
                        cleanup_confirmed = active.stop_and_cleanup();
                    }
                    // Freeze and join the UI before sampling its final Disable
                    // bit. An unfinished UI cannot produce positive retirement.
                    let indicator_closed = indicator.finish();
                    locally_disabled |= indicator.disable_requested();
                    channel.send(
                        &SignInMessage::Retired {
                            instance_id: instance.clone(),
                            console_session_id: console,
                            challenge,
                            worker_public_key: public_key.clone(),
                            cleanup_confirmed,
                            indicator_closed,
                            locally_disabled,
                        },
                        Duration::from_millis(250),
                    )?;
                    return Ok(true);
                }
                SignInMessage::Stop {} => {
                    if let Some(scope) = &scope.0 {
                        scope.stop();
                    }
                    if media
                        .as_mut()
                        .map_or(cleanup_confirmed, |media| media.stop_and_cleanup())
                    {
                        let _ =
                            channel.send(&SignInMessage::Stopped {}, Duration::from_millis(250));
                    }
                    return Ok(true);
                }
                SignInMessage::AttentionResult {
                    lease_id,
                    sequence,
                    outcome,
                } => {
                    if locally_disabled || draining.is_some() {
                        return Ok(false);
                    }
                    let active = scope.0.as_ref().ok_or("Missing sign-in attention scope")?;
                    let (lease, _, _) = active.signaling_binding()?;
                    if lease != lease_id {
                        return Err("Sign-in attention scope changed".into());
                    }
                    active.authorize()?;
                    active
                        .attention
                        .finish(sequence, outcome, crate::signin_scope::tick())?;
                }
                SignInMessage::Broker { pipe, process, pid } => {
                    // Once, before any lease, and only in a build that uses it.
                    if !cfg!(feature = "network-broker") || broker_received || scope.0.is_some() {
                        return Err("Unexpected network broker".into());
                    }
                    broker_received = true;
                    // The service on the authenticated channel placed exactly these handles in this process.
                    broker = Some(unsafe {
                        crate::broker_sandbox::Broker::received(crate::broker_sandbox::Handed {
                            pipe,
                            process,
                            pid,
                        })
                    }?);
                    step(machine, "network broker received");
                }
                SignInMessage::Continue {
                    lease_id,
                    console_session_id,
                    user,
                } => {
                    if locally_disabled || draining.is_some() || console_session_id != console {
                        return Ok(false);
                    }
                    let active = scope
                        .0
                        .as_ref()
                        .ok_or("Missing sign-in scope to continue")?;
                    let (lease, _, _) = active.signaling_binding()?;
                    if lease != lease_id {
                        return Err("Sign-in scope changed before continuing".into());
                    }
                    // Sharing stays visible on the owner's desktop before anything is shown or injected there.
                    if banner.is_none() {
                        banner = Some(crate::signin_banner::Banner::show(
                            &controller_name,
                            controller_is_person,
                            indicator.stop_signal(),
                        )?);
                    }
                    allow_continuing(&user, &controller_name);
                    note(machine, "continuing onto the owner's desktop");
                }
                SignInMessage::Authorization {
                    lease_id,
                    instance_id,
                    console_session_id,
                    expires_at_tick,
                    controller,
                    peer,
                    idle_minutes,
                    person,
                } => {
                    if !cfg!(feature = "signin-media") {
                        return Err("Sign-in media is not enabled in this build".into());
                    }
                    if locally_disabled || draining.is_some() {
                        return Ok(false);
                    }
                    if instance_id != *instance
                        || console_session_id != console
                        || indicator.stop_requested()
                    {
                        return Err("Sign-in scope mismatch".into());
                    }
                    // Show the authorized owner before creating or renewing usable
                    // authority. UI failure/timeout permanently latches local Stop.
                    STAGE.store(20, std::sync::atomic::Ordering::Relaxed);
                    note(machine, "authorization received");
                    indicator.authorize(&controller)?;
                    controller_name = controller.clone();
                    controller_is_person = person;
                    note(machine, "owner shown on the Disable window");
                    STAGE.store(21, std::sync::atomic::Ordering::Relaxed);
                    if let Some(active) = &scope.0 {
                        active.renew(&lease_id, instance, console, expires_at_tick)?;
                        active.end_when_idle(idle_minutes);
                    } else {
                        scope.0 = Some(crate::signin_scope::SignInScope::new(
                            lease_id,
                            instance.clone(),
                            console,
                            expires_at_tick,
                            indicator.stop_signal(),
                        )?);
                        note(machine, "scope created");
                        STAGE.store(22, std::sync::atomic::Ordering::Relaxed);
                        let active = scope.0.as_ref().ok_or("Missing sign-in scope")?.clone();
                        active.end_when_idle(idle_minutes);
                        let key = worker_key
                            .take()
                            .ok_or("The worker signer was already consumed")?;
                        media = Some(if let Some(broker) = broker.take() {
                            let start =
                                crate::signin_signaling::broker_start(machine, &active, key)?;
                            crate::signin_media::SignInMedia::start_brokered(broker, start, active)?
                        } else if cfg!(feature = "network-broker") {
                            // Never quietly fall back to networking in this SYSTEM process.
                            return Err("The network broker was not handed over".into());
                        } else {
                            let signaling = crate::signin_signaling::SignInSignaling::start(
                                machine,
                                active.clone(),
                                key,
                                peer,
                            )?;
                            note(machine, "signaling started");
                            STAGE.store(23, std::sync::atomic::Ordering::Relaxed);
                            crate::signin_media::SignInMedia::start(signaling, active)?
                        });
                        note(machine, "media runner started");
                    }
                    // The media runner negotiates here; its capture/input adapters
                    // still require the actual authenticated peer-connected gate.
                }
                _ => {
                    if indicator.stop_requested() {
                        return Ok(true);
                    }
                    return Err("Unexpected sign-in lifecycle message".into());
                }
            }
            Ok(false)
        })();
        match result {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(_) if indicator.disable_requested() && !indicator.closed() => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Right after a lock, Windows shows the lock-screen picture (LockApp) on the session's Default desktop; the
/// password prompt, where the worker runs, appears on the Winlogon desktop only after a key press or click. VNC
/// services and the commercial remote-support tools follow whichever desktop has the input; Beacon keeps the
/// worker on Winlogon only and instead raises the prompt when a viewer asks: one short-lived SYSTEM helper in the
/// console session presses and releases Ctrl on the lock-screen picture. It never types, never touches an
/// unlocked desktop and never runs unless the console is locked and the picture is what has the input.
pub(crate) fn wake_prompt(machine: &str, console: u32) -> Result<(), HostError> {
    system()?;
    if session_id()? != 0 {
        return Err("Only the Session 0 sign-in supervisor may raise the prompt".into());
    }
    if locked_console() != Some(console) {
        return Err("The console is not locked".into());
    }
    let executable = std::env::current_exe()?;
    signin_endpoint::validate_binary(machine, &executable)?;
    // Windows ignores injected key presses on the lock-screen picture; Ctrl+Alt+Del (allowed for services by the
    // owner's setup) is what takes it to the password prompt. Sent only on a locked console, checked just above; the
    // helper below then looks whether the prompt came up and, if it did not, presses as before and says so.
    // The same fixed-purpose path as the viewer's Ctrl+Alt+Del.
    let token = worker_token(console)?;
    let deadline = crate::signin_scope::tick() + 2000 * crate::signin_scope::TICKS_PER_MILLISECOND;
    match crate::signin_attention::request(console, deadline, || locked_console() == Some(console))
    {
        crate::signin_attention::Outcome::Requested => {
            // The helper below looks for the prompt every 100 ms, so only a short head start is needed.
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        crate::signin_attention::Outcome::PolicyUnavailable => signin_endpoint::diag(
            machine,
            "Ctrl+Alt+Del is not allowed for services (run Repair); pressing a key instead",
        ),
        crate::signin_attention::Outcome::Unavailable => signin_endpoint::diag(
            machine,
            "Ctrl+Alt+Del could not be sent; pressing a key instead",
        ),
    }
    match helper(
        &token,
        &format!("signin-wake {machine} {console}"),
        "winsta0\\Default",
        null_mut(),
    )? {
        0 => Ok(()),
        code => Err(format!("The prompt helper ended with status {code:#010x}").into()),
    }
}

/// Runs a short-lived helper on the prompt's own desktop and returns what it said.
pub(crate) fn ask_helper(
    machine: &str,
    console: u32,
    arguments: &str,
) -> Result<Vec<u8>, HostError> {
    use std::io::Read;
    use windows_sys::Win32::{
        Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT},
        System::Pipes::CreatePipe,
    };
    system()?;
    if session_id()? != 0 {
        return Err("Only the Session 0 sign-in supervisor may start this helper".into());
    }
    signin_endpoint::validate_binary(machine, &std::env::current_exe()?)?;
    let token = worker_token(console)?;
    let (mut read, mut write) = (null_mut(), null_mut());
    if unsafe { CreatePipe(&mut read, &mut write, null(), 8192) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let (read, write) = (owned(read)?, owned(write)?);
    if unsafe {
        SetHandleInformation(
            write.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let code = helper(
        &token,
        arguments,
        "winsta0\\Winlogon",
        write.as_raw_handle(),
    )?;
    // It has ended, and with this end closed the reading below ends too.
    drop(write);
    if code != 0 {
        return Err(format!("The helper ended with status {code:#010x}").into());
    }
    let mut said = Vec::new();
    std::fs::File::from(read)
        .take(4096)
        .read_to_end(&mut said)?;
    Ok(said)
}

/// The helper's side of `ask_helper`: this thread on the desktop that has the input, on a console that is in use.
pub(crate) fn enter_prompt_desktop(machine: &str, console: u32) -> Result<(), HostError> {
    system()?;
    signin_endpoint::validate_binary(machine, &std::env::current_exe()?)?;
    if session_id()? != console || locked_console() == Some(console) {
        return Err("The console is not in use".into());
    }
    follow_input_desktop();
    if !on_input_desktop() {
        return Err("The prompt's desktop is not available".into());
    }
    Ok(())
}

/// Starts this program again in the console session, as the system, with `output` as its only inherited handle (none
/// when null), and waits for its exit code. At most five seconds: then it is ended.
fn helper(
    token: &OwnedHandle,
    arguments: &str,
    desktop: &str,
    output: HANDLE,
) -> Result<u32, HostError> {
    let executable = std::env::current_exe()?;
    let job = Job::new()?;
    let mut attributes = Attributes::handing(&job, output)?;
    let executable_wide = wide(&executable.to_string_lossy());
    let mut command = wide(&format!("\"{}\" {arguments}", executable.to_string_lossy()));
    let mut desktop = wide(desktop);
    let windows = windows_directory()?;
    let program_files =
        availability::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles)?;
    let program_data =
        availability::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ProgramData)?;
    let environment: Vec<u16> = format!(
        "SystemRoot={windows}\0WINDIR={windows}\0ProgramFiles={}\0ProgramData={}\0\0",
        program_files.display(),
        program_data.display()
    )
    .encode_utf16()
    .collect();
    let directory = wide(
        &executable
            .parent()
            .ok_or("Missing installed worker folder")?
            .to_string_lossy(),
    );
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = std::mem::size_of_val(&startup) as u32;
    startup.StartupInfo.lpDesktop = desktop.as_mut_ptr();
    startup.lpAttributeList = attributes.ptr();
    if !output.is_null() {
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdOutput = output;
    }
    let mut info = PROCESS_INFORMATION::default();
    if unsafe {
        CreateProcessAsUserW(
            token.as_raw_handle(),
            executable_wide.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            i32::from(!output.is_null()),
            CREATE_SUSPENDED
                | DETACHED_PROCESS
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let process = owned(info.hProcess)?;
    let thread = owned(info.hThread)?;
    if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        return Err(std::io::Error::last_os_error().into());
    }
    // Dropping the job ends the helper if it has not finished in time.
    if unsafe { WaitForSingleObject(process.as_raw_handle(), 5_000) } != WAIT_OBJECT_0 {
        return Err("The prompt helper did not finish".into());
    }
    let mut code = 0u32;
    if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    drop(job);
    Ok(code)
}

/// What the prompt helper does on the desktop that has the input.
#[derive(Debug, PartialEq, Eq)]
enum WakeTarget {
    /// The lock-screen picture: press Ctrl.
    Picture,
    /// The password prompt is already up: nothing to do.
    Prompt,
    /// Anything else (a screen saver, a desktop it cannot name): do nothing and say so.
    Other,
}
fn wake_target(input_desktop: Option<&str>) -> WakeTarget {
    match input_desktop {
        Some(name) if name.eq_ignore_ascii_case("Default") => WakeTarget::Picture,
        Some(name) if name.eq_ignore_ascii_case("Winlogon") => WakeTarget::Prompt,
        _ => WakeTarget::Other,
    }
}

/// `beacon-remote-agent signin-wake <machine> <console>`, started only by `wake_prompt`.
pub(crate) fn run_wake(arguments: &[String]) -> Result<(), HostError> {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, SetThreadDesktop, DESKTOP_JOURNALPLAYBACK,
        DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOUSEEVENTF_MOVE, MOUSEINPUT, VK_CONTROL,
    };
    if arguments.len() != 4 {
        return Err("Invalid prompt helper invocation".into());
    }
    system()?;
    let machine = &arguments[2];
    let console = arguments[3].parse::<u32>()?;
    signin_endpoint::validate_binary(machine, &std::env::current_exe()?)?;
    if session_id()? != console || locked_console() != Some(console) {
        return Err("The console is not locked".into());
    }
    struct Desktop(windows_sys::Win32::System::StationsAndDesktops::HDESK);
    impl Drop for Desktop {
        fn drop(&mut self) {
            unsafe {
                CloseDesktop(self.0);
            }
        }
    }
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_CONTROL,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let nudge = |dx| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy: 0,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    // A one-pixel move there and back (the pointer ends where it was), then Ctrl down and up.
    let keys = [nudge(1), nudge(-1), key(0), key(KEYEVENTF_KEYUP)];
    // About a minute after a lock Windows turns the display off, and injected input alone does not turn it back on,
    // so the first press would be lost. Like other remote-control tools, the helper first tells Windows the display
    // is needed (only for this short-lived thread; it ends with the helper). Then it looks again after each press and
    // presses once more, at most WAKE_PRESSES times, and only while the console is still locked and the picture still
    // has the input.
    unsafe {
        SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
    // Look every 100 ms instead of sleeping the whole settle time: after Ctrl+Alt+Del the prompt is often already up,
    // and every saved moment is a moment sooner the viewer sees the picture.
    let prompt_within = |ms: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        loop {
            let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
            if !input.is_null() {
                let input = Desktop(input);
                if wake_target(object_name(input.0).as_deref()) == WakeTarget::Prompt {
                    return true;
                }
            }
            if std::time::Instant::now() >= end {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    if prompt_within(WAKE_SETTLE_MS) {
        return Ok(());
    }
    // One pass more than presses: the last pass only looks whether the last press brought the prompt up.
    for press in 0..=WAKE_PRESSES {
        let input = unsafe {
            OpenInputDesktop(
                0,
                0,
                DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS | DESKTOP_JOURNALPLAYBACK,
            )
        };
        if input.is_null() {
            wake_exit(WakeStep::OpenInput, last_error());
        }
        let input = Desktop(input);
        match wake_target(object_name(input.0).as_deref()) {
            WakeTarget::Prompt => return Ok(()),
            WakeTarget::Other if press == 0 => wake_exit(WakeStep::NotPicture, 0),
            // Between desktops right after a press: wait and look again.
            WakeTarget::Other => {
                std::thread::sleep(std::time::Duration::from_millis(WAKE_SETTLE_MS));
                continue;
            }
            WakeTarget::Picture if press == WAKE_PRESSES => break,
            WakeTarget::Picture => {}
        }
        if unsafe { SetThreadDesktop(input.0) } == 0 {
            wake_exit(WakeStep::SetDesktop, last_error());
        }
        // The last check before each key: an unlock in between must not send it to someone's desktop.
        if locked_console() != Some(console) {
            wake_exit(WakeStep::Unlocked, 0);
        }
        let sent = unsafe {
            SendInput(
                keys.len() as u32,
                keys.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != keys.len() {
            wake_exit(WakeStep::Send, last_error());
        }
        if prompt_within(WAKE_SETTLE_MS) {
            return Ok(());
        }
    }
    wake_exit(WakeStep::StillPicture, WAKE_PRESSES)
}

/// Where the prompt helper stopped. The helper has no console and no log of its own, so it answers through its exit
/// code, which the supervisor writes to its log: 0x57SSEEEE, S the step and E the Windows error (or a count).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WakeStep {
    OpenInput = 1,
    NotPicture = 2,
    SetDesktop = 3,
    Unlocked = 4,
    Send = 5,
    /// Every press went out and the lock-screen picture still has the input; E is the number of presses.
    StillPicture = 6,
}
fn wake_code(step: WakeStep, detail: u32) -> u32 {
    0x5700_0000 | ((step as u32) << 16) | (detail & 0xffff)
}
fn wake_exit(step: WakeStep, detail: u32) -> ! {
    std::process::exit(wake_code(step, detail) as i32)
}
fn last_error() -> u32 {
    unsafe { GetLastError() }
}

/// Presses the prompt helper may send in one run, and the pause after each; with the first pause, well inside the
/// supervisor's five-second wait for the helper.
const WAKE_PRESSES: u32 = 4;
const WAKE_SETTLE_MS: u64 = 700;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_counts_for_a_new_desktop_only_once_a_person_can_have_seen_it() {
        let start = std::time::Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut shown = Shown {
            name: String::new(),
            since: None,
        };
        // The desktop the worker started on is no switch.
        shown.see("Default", false, at(0));
        assert!(shown.aimed_at(at(0)));
        // A UAC prompt: every press meant for the desktop before it is dropped, not only the first one.
        shown.see("Winlogon", true, at(1000));
        assert!(!shown.aimed_at(at(1000)));
        assert!(!shown.aimed_at(at(1249)));
        // Another thread following later is not another switch; the first key after a while counts.
        shown.see("winlogon", true, at(1200));
        assert!(shown.aimed_at(at(1250)));
        // Back again starts over.
        shown.see("Default", false, at(5000));
        assert!(!shown.aimed_at(at(5100)));
        assert!(shown.aimed_at(at(5250)));
        // A thread still on another desktop at the first look: that is a switch.
        let mut late = Shown {
            name: String::new(),
            since: None,
        };
        late.see("Winlogon", true, at(0));
        assert!(!late.aimed_at(at(10)));
    }

    #[test]
    fn windows_answer_about_the_console_stands_only_briefly_and_only_for_the_same_console_and_owner(
    ) {
        let at = std::time::Instant::now();
        let last = Confirmed {
            at,
            console: 2,
            user: Some("PC\\owner".into()),
            sign_in: false,
        };
        let soon = at + CONFIRMED_FOR / 2;
        let owner = Some("PC\\owner");
        assert!(last.stands(soon, 2, 2, owner));
        assert!(!last.stands(at + CONFIRMED_FOR, 2, 2, owner), "too old");
        assert!(!last.stands(soon, 3, 3, owner), "another console");
        assert!(!last.stands(soon, 2, 3, owner), "the console changed hands");
        assert!(!last.stands(soon, 2, 2, None), "no longer continuing");
        assert!(!last.stands(soon, 2, 2, Some("PC\\other")), "another owner");
    }

    #[test]
    fn the_prompt_helper_presses_a_key_only_on_the_lock_screen_picture() {
        assert_eq!(wake_target(Some("Default")), WakeTarget::Picture);
        assert_eq!(wake_target(Some("default")), WakeTarget::Picture);
        assert_eq!(wake_target(Some("Winlogon")), WakeTarget::Prompt);
        assert_eq!(wake_target(Some("Screen-saver")), WakeTarget::Other);
        assert_eq!(wake_target(None), WakeTarget::Other);
        assert_eq!(wake_code(WakeStep::StillPicture, 4), 0x5706_0004);
        assert_eq!(wake_code(WakeStep::OpenInput, 5), 0x5701_0005);
        // Outside a locked console session the helper refuses before it looks at any desktop.
        assert!(run_wake(&["agent".into(), "signin-wake".into()]).is_err());
    }

    #[test]
    fn only_a_locked_session_or_a_console_with_nobody_signed_in_shows_the_sign_in_screen() {
        // Locked user session: active, lock flag 0.
        assert!(shows_sign_in(WTSActive, 0, true));
        // Fresh boot or after sign-out: connected, no user.
        assert!(shows_sign_in(WTSConnected, 0, false));
        assert!(shows_sign_in(WTSConnected, 1, false));
        // An unlocked user session (flag 1) is never eligible, even though UAC uses the same desktop.
        assert!(!shows_sign_in(WTSActive, 1, true));
        // A connected session that has a user is not the sign-in screen.
        assert!(!shows_sign_in(WTSConnected, 0, true));
        // Disconnected, idle or listening sessions are not a console that can be viewed.
        assert!(!shows_sign_in(
            windows_sys::Win32::System::RemoteDesktop::WTSDisconnected,
            0,
            false
        ));
        assert!(!shows_sign_in(
            windows_sys::Win32::System::RemoteDesktop::WTSIdle,
            0,
            false
        ));
    }
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    #[test]
    fn readiness_needs_a_recent_positive_probe_without_a_future_timestamp() {
        let now = Instant::now();
        assert!(!fresh_ready(None, now));
        assert!(fresh_ready(Some(now), now));
        assert!(fresh_ready(Some(now), now + Duration::from_millis(999)));
        assert!(!fresh_ready(Some(now), now + Duration::from_secs(1)));
        assert!(!fresh_ready(Some(now + Duration::from_millis(1)), now));
    }
    fn fixture_key() -> String {
        STANDARD.encode(SigningKey::from_bytes(&[19; 32]).verifying_key().as_bytes())
    }
    #[test]
    fn retirement_child() {
        let Ok(pipe) = std::env::var("BEACON_RETIRE_FIXTURE") else {
            return;
        };
        let parent = std::env::var("BEACON_RETIRE_PARENT")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let console = std::env::var("BEACON_RETIRE_CONSOLE")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let instance = std::env::var("BEACON_RETIRE_INSTANCE").unwrap();
        let mode = std::env::var("BEACON_RETIRE_MODE").unwrap();
        let process = owned(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                parent,
            )
        })
        .unwrap();
        let mut channel =
            SignInChannel::connect_fixture(&pipe, process.as_handle(), console).unwrap();
        channel
            .send(
                &SignInMessage::Ready {
                    instance_id: instance.clone(),
                    console_session_id: console,
                    challenge: instance.clone(),
                    worker_public_key: fixture_key(),
                },
                Duration::from_secs(2),
            )
            .unwrap();
        let SignInMessage::Retire { challenge } = channel.receive(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected final challenge")
        };
        channel
            .send(
                &SignInMessage::Retired {
                    instance_id: instance,
                    console_session_id: console,
                    challenge: if mode == "wrong-challenge" {
                        uuid::Uuid::new_v4().to_string()
                    } else {
                        challenge
                    },
                    worker_public_key: if mode == "wrong-key" {
                        STANDARD
                            .encode(SigningKey::from_bytes(&[27; 32]).verifying_key().as_bytes())
                    } else {
                        fixture_key()
                    },
                    cleanup_confirmed: !matches!(mode.as_str(), "dirty" | "disabled-dirty"),
                    indicator_closed: mode != "ui-stalled",
                    locally_disabled: matches!(
                        mode.as_str(),
                        "disabled" | "disabled-dirty" | "wrong-key"
                    ),
                },
                Duration::from_secs(2),
            )
            .unwrap();
        if mode == "forced" {
            std::thread::sleep(Duration::from_secs(20));
        }
        if mode == "crash" {
            std::process::exit(7);
        }
    }
    fn retirement_fixture(mode: &str) -> Worker {
        use windows_sys::Win32::System::Threading::CreateProcessW;
        let listener = SignInListener::fixture().unwrap();
        let console = session_id().unwrap();
        let instance = uuid::Uuid::new_v4().to_string();
        let job = Job::new().unwrap();
        let mut attributes = Attributes::new(&job).unwrap();
        let executable = std::env::current_exe().unwrap();
        let mut command = wide(&format!(
            "\"{}\" --exact signin_worker::tests::retirement_child --nocapture --test-threads=1",
            executable.to_string_lossy()
        ));
        let windows = windows_directory().unwrap();
        let environment:Vec<u16>=format!("BEACON_RETIRE_CONSOLE={console}\0BEACON_RETIRE_FIXTURE={}\0BEACON_RETIRE_INSTANCE={instance}\0BEACON_RETIRE_MODE={mode}\0BEACON_RETIRE_PARENT={}\0SystemRoot={windows}\0WINDIR={windows}\0\0",listener.name(),std::process::id()).encode_utf16().collect();
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = std::mem::size_of_val(&startup) as u32;
        startup.lpAttributeList = attributes.ptr();
        // Use only this fixture's already granted station/desktop, never a
        // guessed interactive desktop or any privileged sign-in placement.
        let mut desktop = wide(&format!(
            "{}\\{}",
            object_name(unsafe { GetProcessWindowStation() }).unwrap(),
            object_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) }).unwrap()
        ));
        startup.StartupInfo.lpDesktop = desktop.as_mut_ptr();
        let mut info = PROCESS_INFORMATION::default();
        assert_ne!(
            unsafe {
                CreateProcessW(
                    wide(&executable.to_string_lossy()).as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    CREATE_SUSPENDED
                        | CREATE_NO_WINDOW
                        | CREATE_UNICODE_ENVIRONMENT
                        | EXTENDED_STARTUPINFO_PRESENT,
                    environment.as_ptr().cast(),
                    null(),
                    &startup.StartupInfo,
                    &mut info,
                )
            },
            0
        );
        let process = owned(info.hProcess).unwrap();
        let thread = owned(info.hThread).unwrap();
        assert_ne!(unsafe { ResumeThread(thread.as_raw_handle()) }, u32::MAX);
        let mut channel = listener
            .accept_fixture(process.as_handle(), console)
            .unwrap_or_else(|error| {
                let mut exit = 0;
                unsafe {
                    GetExitCodeProcess(process.as_raw_handle(), &mut exit);
                }
                panic!(
                    "owned retirement fixture failed to connect ({mode}, exit {exit:#x}): {error}"
                );
            });
        assert!(
            matches!(channel.receive(Duration::from_secs(2)).unwrap(),SignInMessage::Ready{instance_id,..} if instance_id==instance)
        );
        Worker {
            process,
            job: Some(job),
            channel: Some(channel),
            instance,
            console,
            public_key: fixture_key(),
            lease: None,
            local_disable: LocalDisable::default(),
            attention: None,
            attention_sequence: 0,
            lease_deadline: 0,
            revoke: Arc::new(crate::signin_revoke::LocalRevoke::new(
                std::env::temp_dir().join(format!("unused-beacon-retire-{}", uuid::Uuid::new_v4())),
            )),
            retired: false,
            retirement_confirmed: false,
            last_ready: None,
            retire_detail: String::new(),
            continued: None,
            continue_sent: false,
            broker: None,
            attached_at: None,
        }
    }
    #[test]
    fn actual_owned_child_retirement_requires_pinned_cleanup_ui_and_normal_exit_and_keeps_final_disable(
    ) {
        for mode in [
            "clean",
            "disabled",
            "disabled-dirty",
            "dirty",
            "ui-stalled",
            "wrong-challenge",
            "wrong-key",
            "crash",
            "forced",
        ] {
            let mut worker = retirement_fixture(mode);
            worker.lease = Some(uuid::Uuid::new_v4().to_string());
            worker.lease_deadline =
                crate::signin_scope::tick() + 10000 * crate::signin_scope::TICKS_PER_MILLISECOND;
            assert!(!worker.revoke.requested());
            let expected = matches!(mode, "clean" | "disabled");
            let candidate = worker.retire_for_handoff();
            assert_eq!(candidate.is_some(), mode == "clean", "{mode}");
            if let Some(candidate) = candidate {
                assert_eq!(Some(candidate.lease), worker.lease);
                assert_eq!(candidate.instance, worker.instance);
                assert_eq!(candidate.console, worker.console);
            }
            assert_eq!(worker.retire(), expected, "{mode}");
            assert_eq!(
                worker.revoke.requested(),
                matches!(mode, "disabled" | "disabled-dirty"),
                "{mode}"
            );
            assert_eq!(
                worker.retire(),
                expected,
                "retirement cannot be retried into success: {mode}"
            );
            // Closing the job ends it, but Windows may take a moment on a busy computer.
            assert_eq!(
                unsafe { WaitForSingleObject(worker.process.as_raw_handle(), 5000) },
                WAIT_OBJECT_0,
                "{mode}"
            );
            assert!(worker.job.is_none());
        }
    }
    #[test]
    fn draining_stops_the_scope_and_cannot_extend_its_grace_or_renew_authority() {
        let lease = uuid::Uuid::new_v4().to_string();
        let instance = uuid::Uuid::new_v4().to_string();
        let scope = crate::signin_scope::SignInScope::new(
            lease.clone(),
            instance.clone(),
            1,
            crate::signin_scope::tick() + 10000 * crate::signin_scope::TICKS_PER_MILLISECOND,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .unwrap();
        let owner = crate::signin_scope::ScopeOwner(Some(scope.clone()));
        let mut draining = None;
        let mut media = None;
        let mut clean = true;
        begin_draining(&mut draining, &owner, &mut media, &mut clean);
        let first = draining.unwrap();
        assert!(scope.expired());
        assert!(clean);
        begin_draining(&mut draining, &owner, &mut media, &mut clean);
        assert_eq!(draining, Some(first));
        assert!(scope
            .renew(
                &lease,
                &instance,
                1,
                crate::signin_scope::tick() + 1000 * crate::signin_scope::TICKS_PER_MILLISECOND
            )
            .is_err());
    }
    #[test]
    fn local_disable_never_restores_authority_or_extends_pending_cleanup_grace() {
        let now = Instant::now();
        let mut state = LocalDisable::default();
        assert!(!state.requested());
        assert!(!state.retain_ui(now));
        state.observe(false, now).unwrap();
        assert!(state.requested());
        assert!(state.retain_ui(now + Duration::from_secs(3)));
        state.observe(false, now + Duration::from_secs(3)).unwrap();
        assert!(!state.retain_ui(now + Duration::from_secs(4)));
        state.observe(true, now + Duration::from_secs(4)).unwrap();
        assert!(state.retain_ui(now + Duration::from_secs(60)));
        assert!(state.observe(false, now + Duration::from_secs(61)).is_err());
        assert!(state.requested());
        assert!(state.clean);
    }
    #[test]
    fn ordinary_desktop_and_ordinary_identity_cannot_become_a_signin_worker() {
        assert!(!on_signin_desktop(0));
        assert!(!on_signin_desktop(u32::MAX));
        if availability::current_sid().unwrap() != "S-1-5-18" {
            assert!(system().is_err());
        }
        assert!(run(&[]).is_err());
    }
    #[test]
    fn child_is_attached_to_its_kill_job_before_its_first_instruction() {
        use windows_sys::Win32::System::{JobObjects::IsProcessInJob, Threading::CreateProcessW};
        let job = Job::new().unwrap();
        let mut attributes = Attributes::new(&job).unwrap();
        let executable = wide(&format!(
            "{}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            windows_directory().unwrap()
        ));
        let mut command = wide("powershell.exe -NoProfile -NonInteractive -Command exit");
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = std::mem::size_of_val(&startup) as u32;
        startup.lpAttributeList = attributes.ptr();
        let mut info = PROCESS_INFORMATION::default();
        assert_ne!(
            unsafe {
                CreateProcessW(
                    executable.as_ptr(),
                    command.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                    null(),
                    null(),
                    &startup.StartupInfo,
                    &mut info,
                )
            },
            0
        );
        let process = owned(info.hProcess).unwrap();
        let _thread = owned(info.hThread).unwrap();
        let mut member = 0;
        assert_ne!(
            unsafe {
                IsProcessInJob(
                    process.as_raw_handle(),
                    job.handle().as_raw_handle(),
                    &mut member,
                )
            },
            0
        );
        assert_ne!(member, 0);
        drop(job);
        assert_eq!(
            unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) },
            0
        );
        // The fixture is never resumed: no PowerShell script or GUI ran.
    }
}
