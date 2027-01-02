// The owned subprocess fixtures use the GUI subsystem like the installed host.
// Keep console-host initialization out of the restricted child-process path.
#![cfg_attr(all(windows, test), windows_subsystem = "windows")]
// Linux uses a part of this program (ADR 0115); what is dead there is found by the Windows build.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
pub mod availability;
/// ADR 0069 stage 4b: the network broker process, and the worker's side of its pipe.
#[cfg(windows)]
mod broker;
#[cfg(windows)]
mod broker_link;
/// ADR 0069 stage 4b: starting the network broker sandboxed, and its pipe.
#[cfg(windows)]
pub mod broker_sandbox;
/// ADR 0069 stage 4a: the frames between the desktop worker and the network broker.
#[cfg(windows)]
pub mod broker_wire;
#[cfg(windows)]
mod camera_setup;
pub mod copies;
mod credentials;
#[cfg(not(windows))]
pub use credentials::private_files;
#[cfg(windows)]
mod elevation;
pub mod failures;
mod health;
#[cfg(windows)]
mod helper_lifetime;
#[cfg(windows)]
mod host_start;
pub mod incoming;
mod known_browsers;
#[cfg(windows)]
pub mod native_ui;
pub mod neighbour_look;
pub mod network;
#[cfg(windows)]
pub mod offline;
pub mod pair_link;
mod power;
#[cfg(windows)]
pub mod question;
#[cfg(all(windows, feature = "signin-media"))]
mod questions;
mod removal;
#[cfg(windows)]
mod sas_policy;
#[cfg(windows)]
mod self_removal;
pub mod session_hub;
#[cfg(windows)]
pub mod session_view;
mod sessions;
#[cfg(windows)]
mod signin_attention;
#[cfg(windows)]
mod signin_banner;
#[cfg(windows)]
pub mod signin_capture;
#[cfg(windows)]
pub mod signin_endpoint;
#[cfg(windows)]
mod signin_fast;
#[cfg(windows)]
mod signin_files;
#[cfg(windows)]
mod signin_gpu;
#[cfg(windows)]
mod signin_indicator;
#[cfg(windows)]
pub mod signin_input;
#[cfg(windows)]
pub mod signin_ipc;
#[cfg(windows)]
mod signin_lane;
#[cfg(windows)]
mod signin_lease;
#[cfg(windows)]
mod signin_media;
#[cfg(windows)]
mod signin_pixels;
#[cfg(windows)]
mod signin_privacy;
#[cfg(windows)]
mod signin_prompt;
#[cfg(windows)]
mod signin_rate;
#[cfg(windows)]
mod signin_relay;
#[cfg(windows)]
mod signin_revoke;
#[cfg(windows)]
pub mod signin_scope;
#[cfg(windows)]
pub mod signin_settings;
#[cfg(windows)]
pub mod signin_signaling;
#[cfg(windows)]
mod signin_viewers;
#[cfg(windows)]
mod signin_window;
#[cfg(windows)]
mod signin_worker;
pub mod support;
#[cfg(windows)]
pub mod support_note;
pub mod support_supervisor;
#[cfg(windows)]
pub mod tunnel_client;
mod update;

use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
        Arc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroize;

#[derive(Deserialize, Serialize)]
struct Identity {
    machine_id: String,
    server: String,
    secret_key: [u8; 32],
}
impl Drop for Identity {
    fn drop(&mut self) {
        self.secret_key.zeroize();
    }
}

/// `~/.local/share/beacon-remote`, or where the person keeps such files instead.
#[cfg(not(windows))]
fn state_path() -> io::Result<PathBuf> {
    let folder = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or_else(|| io::Error::other("HOME required"))?;
    Ok(folder.join("beacon-remote").join("identity.key"))
}

#[cfg(windows)]
fn state_path() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::other("LOCALAPPDATA required"))?;
    Ok(PathBuf::from(local)
        .join("BeaconRemote")
        .join("identity.dpapi"))
}

/// This computer's own access setting (ADR 0021). It is raised only here, by the person at the
/// computer, and a lower setting on the server always wins. Unreadable or missing means attended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct LocalAccess {
    pub trusted: bool,
    pub allow_control: bool,
    /// How far remembered helpers may go without the local Allow (ADR 0027): 0 off, 1 view,
    /// 2 view and control. Raised only here, like trusted access.
    #[serde(default)]
    pub helpers: u8,
    /// Whether this computer's own signed-in account may send files while it connects without
    /// asking (ADR 0031). Purely local: the computer decides, and the server is never asked.
    #[serde(default)]
    pub files: bool,
    /// Lock Windows when a remote session ends, so unattended work never leaves the desktop open. Purely local.
    #[serde(default)]
    pub lock_on_end: bool,
    /// Connections only from this computer's own network (ADR 0109). Purely local; see `home_only`.
    #[serde(default)]
    pub home_only: bool,
    /// Copies straight between the owner's computers (ADR 0119). Purely local, like files.
    #[serde(default)]
    pub copies: bool,
    /// Whether the owner may ask this computer to look for their other computers on its network (ADR 0128). Local.
    #[serde(default)]
    pub looks: bool,
}

fn access_path() -> io::Result<PathBuf> {
    Ok(state_path()?.with_file_name("access.dpapi"))
}

pub fn local_access() -> LocalAccess {
    let read = || -> Result<LocalAccess, HostError> {
        let mut plaintext = credentials::unprotect(&fs::read(access_path()?)?)?;
        let access = serde_json::from_slice::<LocalAccess>(&plaintext);
        plaintext.zeroize();
        let access = access?;
        // Control is never trusted on its own.
        Ok(LocalAccess {
            trusted: access.trusted,
            allow_control: access.trusted && access.allow_control,
            helpers: access.helpers.min(2),
            files: access.trusted && access.files,
            lock_on_end: access.lock_on_end,
            home_only: access.home_only,
            copies: access.copies,
            looks: access.looks,
        })
    };
    read().unwrap_or_default()
}

fn save_local_access(access: LocalAccess) -> Result<(), HostError> {
    let path = access_path()?;
    let protected = credentials::protect(&serde_json::to_vec(&access)?)?;
    fs::create_dir_all(path.parent().ok_or("State directory missing")?)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, protected)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn load_identity() -> Result<Identity, HostError> {
    let mut decrypted = credentials::unprotect(&fs::read(state_path()?)?)?;
    let identity = serde_json::from_slice::<Identity>(&decrypted);
    decrypted.zeroize();
    Ok(identity?)
}

fn post_access(
    client: &reqwest::blocking::Client,
    identity: &Identity,
    access: LocalAccess,
) -> Result<(), HostError> {
    let server = validate_server(&identity.server)?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let mode = if access.trusted {
        "trusted"
    } else {
        "attended"
    };
    let message = format!(
        "beacon-remote:access:v1\n{}\n{}\n{}\n{}\n{}",
        identity.machine_id, timestamp, nonce, mode, access.allow_control
    );
    let response = client
        .post(server.join("/api/agent/access")?)
        .json(&serde_json::json!({
            "version": 1, "machineId": identity.machine_id, "timestamp": timestamp,
            "nonce": nonce, "mode": mode, "allowControl": access.allow_control,
            "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
        }))
        .send()?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("The server did not accept the access change".into())
    }
}

/// The address of the server this computer belongs to, as it was paired.
pub fn paired_address() -> Option<String> {
    Some(load_identity().ok()?.server.clone())
}

/// How the host window names the server this computer is paired with: its host name, or, for a bare address, what
/// kind of server it is with the address after it (a raw "127.0.0.1" reads as a fault).
pub fn paired_server() -> Option<String> {
    let identity = load_identity().ok()?;
    server_label(&identity.server)
}

/// The page with a newer version, when the server has published one signed with Beacon's own key. Asked where the
/// package manager and not this program replaces the files.
pub fn newer_version_page() -> Option<String> {
    let server = validate_server(&load_identity().ok()?.server).ok()?;
    update::check(&client().ok()?, &server).ok()??;
    Some(server.join("/#downloads").ok()?.into())
}

fn server_label(server: &str) -> Option<String> {
    use std::net::IpAddr;
    let url = reqwest::Url::parse(server).ok()?;
    let host = url.host_str()?;
    if host.eq_ignore_ascii_case("localhost") {
        return Some("a server on this computer (localhost)".into());
    }
    let Ok(address) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    else {
        return Some(host.to_owned());
    };
    let local = match address {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(_) => false,
    };
    Some(if address.is_loopback() {
        format!("a server on this computer ({address})")
    } else if local {
        format!("a server on your local network ({address})")
    } else {
        format!("the server at {address}")
    })
}

#[cfg(test)]
mod server_label_tests {
    use super::server_label;

    #[test]
    fn names_the_server_rather_than_showing_a_bare_address() {
        assert_eq!(
            server_label("https://remote.example.com").as_deref(),
            Some("remote.example.com")
        );
        assert_eq!(
            server_label("http://127.0.0.1:3012").as_deref(),
            Some("a server on this computer (127.0.0.1)")
        );
        assert_eq!(
            server_label("http://localhost:3012").as_deref(),
            Some("a server on this computer (localhost)")
        );
        assert_eq!(
            server_label("https://192.168.1.20").as_deref(),
            Some("a server on your local network (192.168.1.20)")
        );
        assert_eq!(
            server_label("https://203.0.113.9").as_deref(),
            Some("the server at 203.0.113.9")
        );
        assert_eq!(server_label("not a url"), None);
    }
}

pub use update::build as installed_build;

/// A newer signed build of this host (ADR 0028). Nothing is downloaded until the person asks.
pub struct UpdateOffer(update::Feed);
impl UpdateOffer {
    pub fn version(&self) -> &str {
        &self.0.version
    }
}

/// Asks this computer's server for the signed update feed. `None` means this host is current.
pub fn check_for_update() -> Result<Option<UpdateOffer>, HostError> {
    let identity = load_identity()?;
    let server = validate_server(&identity.server)?;
    Ok(update::check(&client()?, &server)?.map(UpdateOffer))
}

/// Downloads and checks the update, then starts its installer. The caller then closes this host.
pub fn install_update(offer: &UpdateOffer) -> Result<(), HostError> {
    let identity = load_identity()?;
    let server = validate_server(&identity.server)?;
    let staged = update::stage(&client()?, &server, &offer.0, &update::work_dir()?)?;
    update::begin_apply(&staged, &offer.0)
}

/// Entry points for the staged host's `--apply-update` and `--rollback` modes.
pub fn apply_update(
    install: &std::path::Path,
    old_pid: u32,
    sequence: u64,
) -> Result<(), HostError> {
    update::apply(install, old_pid, sequence)
}
pub fn rollback_update(install: &std::path::Path) -> Result<(), HostError> {
    update::rollback(install)
}

/// A one-time code for attended support (ADR 0023). It is shown only to the person at this
/// computer, expires, works once, and still needs this computer's local Allow when it is used.
pub struct SupportCode {
    pub code: String,
    pub expires_in: Duration,
}

pub fn request_support_code(control: bool) -> Result<SupportCode, HostError> {
    let identity = load_identity()?;
    let server = validate_server(&identity.server)?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let capability = if control {
        "desktop:control"
    } else {
        "desktop:view"
    };
    let message = format!(
        "beacon-remote:support:v1\n{}\n{}\n{}\n{}",
        identity.machine_id, timestamp, nonce, capability
    );
    let response = client()?
        .post(server.join("/api/agent/support")?)
        .json(&serde_json::json!({
            "version": 1, "machineId": identity.machine_id, "timestamp": timestamp,
            "nonce": nonce, "capability": capability,
            "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
        }))
        .send()?;
    if !response.status().is_success() {
        return Err("The server did not issue a support code".into());
    }
    let body: serde_json::Value = response.json()?;
    let code = body["code"]
        .as_str()
        .filter(|code| code.len() == 9 && code.is_ascii())
        .ok_or("Unexpected support code")?
        .to_owned();
    let expires = body["expiresAtMillis"].as_u64().unwrap_or(0);
    Ok(SupportCode {
        code,
        expires_in: Duration::from_millis(expires.saturating_sub(timestamp)),
    })
}

/// Lets this computer's own account send files without asking (needs trusted access). Local only:
/// nothing about it is sent to the server, and turning it off takes effect for the next session.
pub fn set_files(on: bool) -> Result<(), HostError> {
    let current = local_access();
    save_local_access(LocalAccess {
        files: current.trusted && on,
        ..current
    })?;
    Ok(())
}

/// Lets this computer copy files straight to and from the owner's other computers (ADR 0119), or stops all of it.
pub fn set_copies(on: bool) -> Result<(), HostError> {
    save_local_access(LocalAccess {
        copies: on,
        ..local_access()
    })
}

/// Lets the owner ask this computer whether another of theirs still answers on this network (ADR 0128), or stops it.
pub fn set_looks(on: bool) -> Result<(), HostError> {
    save_local_access(LocalAccess {
        looks: on,
        ..local_access()
    })
}

/// Locks Windows whenever a remote session ends (or stops doing so). Local only, like file transfer.
pub fn set_lock_on_end(on: bool) -> Result<(), HostError> {
    save_local_access(LocalAccess {
        lock_on_end: on,
        ..local_access()
    })
}

/// Whether this computer takes connections from its own network only: said by either of its two settings, the user's
/// or the one beside the sign-in service, so that a half-finished change is the strict one.
pub fn home_only() -> bool {
    #[cfg(windows)]
    let beside = || {
        load_identity().is_ok_and(|identity| signin_endpoint::home_only_of(&identity.machine_id))
    };
    #[cfg(not(windows))]
    let beside = || false;
    local_access().home_only || beside()
}

/// Turns that on or off. With the sign-in service installed, Windows asks for an administrator, both ways.
pub fn set_home_only(on: bool) -> Result<(), HostError> {
    #[cfg(windows)]
    signin_endpoint::set_home_only(on)?;
    save_local_access(LocalAccess {
        home_only: on,
        ..local_access()
    })
}

/// Locks this Windows session now. Used when a remote session ends and the owner asked for it.
#[cfg(windows)]
pub fn lock_workstation() {
    unsafe {
        windows_sys::Win32::System::Shutdown::LockWorkStation();
    }
}

/// Files and tools for the owner's own account after an access change: the one setup step that turns on "connect
/// without asking" (trusted with control, from not trusted) turns them on too, so there is nothing else to set up; the
/// owner can still turn them off on their own. Any other change keeps the current choice, and leaving trusted mode
/// clears it.
fn tools_after(current: LocalAccess, trusted: bool, allow_control: bool) -> bool {
    trusted && (current.files || (allow_control && !current.trusted))
}

/// Raises or lowers this computer's access. Lowering takes effect locally at once, whether or not
/// the server can be reached (the next presence report repeats it); raising needs the server.
pub fn set_access(trusted: bool, allow_control: bool) -> Result<(), HostError> {
    let current = local_access();
    let access = LocalAccess {
        trusted,
        allow_control: trusted && allow_control,
        helpers: current.helpers,
        files: tools_after(current, trusted, allow_control),
        lock_on_end: current.lock_on_end,
        home_only: current.home_only,
        copies: current.copies,
        looks: current.looks,
    };
    let raising =
        (access.trusted && !current.trusted) || (access.allow_control && !current.allow_control);
    let identity = load_identity()?;
    let client = client()?;
    if raising {
        post_access(&client, &identity, access)?;
        save_local_access(access)?;
    } else {
        save_local_access(access)?;
        #[cfg(windows)]
        let disabled = if !access.allow_control {
            signin_endpoint::disable()
        } else {
            Ok(())
        };
        let forgotten = if access.trusted {
            Ok(())
        } else {
            copies::stop_all();
            known_browsers::forget(true)
        };
        let _ = post_access(&client, &identity, access);
        forgotten?;
        #[cfg(windows)]
        disabled?;
    }
    Ok(())
}

fn helpers_name(level: u8) -> &'static str {
    match level {
        0 => "off",
        1 => "view",
        _ => "control",
    }
}

/// Lets remembered helpers connect without the local Allow, up to `level` (0 off, 1 view, 2 control).
/// Lowering takes effect locally at once; raising needs the server to record it first.
pub fn set_helpers(level: u8) -> Result<(), HostError> {
    let level = level.min(2);
    let current = local_access();
    let identity = load_identity()?;
    let client = client()?;
    let server = validate_server(&identity.server)?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    let post = || -> Result<(), HostError> {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let nonce = uuid::Uuid::new_v4().to_string();
        let name = helpers_name(level);
        let message = format!(
            "beacon-remote:helpers:v1\n{}\n{}\n{}\n{}",
            identity.machine_id, timestamp, nonce, name
        );
        let response = client
            .post(server.join("/api/agent/helpers")?)
            .json(&serde_json::json!({
                "version": 1, "machineId": identity.machine_id, "timestamp": timestamp,
                "nonce": nonce, "level": name,
                "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
            }))
            .send()?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err("The server did not accept the change".into())
        }
    };
    let next = LocalAccess {
        helpers: level,
        ..current
    };
    if level > current.helpers {
        post()?;
        save_local_access(next)?;
    } else {
        save_local_access(next)?;
        let forgotten = if level == 0 {
            known_browsers::forget(false)
        } else {
            Ok(())
        };
        let _ = post();
        forgotten?;
    }
    Ok(())
}

// The lower of this computer's setting and the server's wins on both sides.
fn reconcile_access(
    client: &reqwest::blocking::Client,
    identity: &Identity,
    server_trusted: bool,
    server_control: bool,
) {
    let local = local_access();
    let target = LocalAccess {
        trusted: local.trusted && server_trusted,
        allow_control: local.allow_control && server_trusted && server_control,
        helpers: local.helpers,
        files: local.files && server_trusted,
        lock_on_end: local.lock_on_end,
        home_only: local.home_only,
        copies: local.copies,
        looks: local.looks,
    };
    if target != local {
        let _ = save_local_access(target);
    }
    // The computer lowered itself (or the file was reset) while the server still allows more.
    if server_trusted && (!target.trusted || (server_control && !target.allow_control)) {
        let _ = post_access(client, identity, target);
    }
}

/// The site of the server this computer is paired with, if it is paired.
#[cfg(windows)]
pub(crate) fn paired_origin() -> Option<String> {
    let server = load_identity().ok()?.server.clone();
    Some(
        validate_server(&server)
            .ok()?
            .origin()
            .ascii_serialization(),
    )
}

fn validate_server(server: &str) -> Result<reqwest::Url, HostError> {
    let url = reqwest::Url::parse(server)?;
    let local = matches!(url.host_str(), Some("127.0.0.1") | Some("localhost"));
    if (url.scheme() != "https" && !(url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Server must be an HTTPS origin (HTTP allowed only on loopback)".into());
    }
    Ok(url)
}

fn prompt(label: &str) -> io::Result<String> {
    print!("{label}: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

pub type HostError = Box<dyn std::error::Error + Send + Sync>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStatus {
    Connecting,
    Online,
    Retrying,
    Stopped,
    Rejected,
    /// The owner asked to uninstall this computer; it confirmed to the server and is removing itself (ADR 0039).
    Removed,
}
/// The displays attached to this computer, in physical pixels, for the viewer to choose from.
/// The session helper re-reads the display it is asked for, so this is only a selector.
#[cfg(windows)]
fn local_displays() -> Vec<serde_json::Value> {
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW,
        ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFOEXW,
    };
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut windows_sys::Win32::Foundation::RECT,
        found: isize,
    ) -> i32 {
        let found = &mut *(found as *mut Vec<serde_json::Value>);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, std::ptr::addr_of_mut!(info).cast()) == 0 {
            return 1;
        }
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0 {
            return 1;
        }
        let length = info.szDevice.iter().position(|&c| c == 0).unwrap_or(0);
        found.push(serde_json::json!({
            "id": String::from_utf16_lossy(&info.szDevice[..length]),
            "width": mode.dmPelsWidth,
            "height": mode.dmPelsHeight,
            // Where Windows places it. Reporting this also says that all displays can be shown in one picture.
            "x": mode.Anonymous1.Anonymous2.dmPosition.x,
            "y": mode.Anonymous1.Anonymous2.dmPosition.y,
            "primary": info.monitorInfo.dwFlags & 1 != 0,
        }));
        1
    }
    let mut found: Vec<serde_json::Value> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            std::ptr::addr_of_mut!(found) as isize,
        );
    }
    found.truncate(8);
    found
}
#[cfg(not(windows))]
fn local_displays() -> Vec<serde_json::Value> {
    beacon_remote_session::capture::reported()
}

pub fn is_paired() -> bool {
    state_path().is_ok_and(|path| path.is_file())
}

/// The short code of this computer's identity key, to compare with the code a browser shows for it (ADR 0061).
pub fn identity_key_code() -> Option<String> {
    let identity = load_identity().ok()?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    Some(beacon_remote_core::peer_identity::key_fingerprint(
        &key.verifying_key().to_bytes(),
    ))
}

/// Why a server typed or linked by a person did not answer, in words for that person.
fn not_reached(error: reqwest::Error) -> HostError {
    let host = error
        .url()
        .and_then(|url| url.host_str())
        .unwrap_or("the server")
        .to_owned();
    let mut cause: Option<&dyn std::error::Error> = Some(&error);
    while let Some(found) = cause {
        if found.to_string().contains("certificate") {
            return format!("The certificate of {host} is not publicly trusted.").into();
        }
        cause = found.source();
    }
    format!("No answer from {host}. Check the address and this computer's connection.").into()
}

/// An address as people type it: without `https://` it means that.
fn typed_server(server: &str) -> Result<reqwest::Url, HostError> {
    let server = server.trim();
    if server.contains("://") {
        validate_server(server)
    } else {
        validate_server(&format!("https://{server}"))
    }
}

pub fn pair(server: &str, name: &str, code: String) -> Result<(), HostError> {
    let mut code = zeroize::Zeroizing::new(code);
    let path = state_path()?;
    let client = client()?;
    if path.exists() {
        return Err(
            "Already paired; revoke and forget the old identity before pairing again".into(),
        );
    }
    let server = typed_server(server)?;
    if name.trim().is_empty() || name.chars().count() > 80 || code.len() > 256 {
        return Err("Enter a computer name and a valid pairing code".into());
    }
    // Before the code is used up: a Windows sign-in that cannot protect a key would leave a computer in the account that
    // never comes online.
    credentials::protect(b"check")?;
    let key = SigningKey::generate(&mut rand::rng());
    let response = client.post(server.join("/api/agent/enroll")?).json(&serde_json::json!({
            "version": 1, "code": &*code, "name": name, "publicKey": STANDARD.encode(key.verifying_key().as_bytes()),
        })).send().map_err(not_reached)?;
    code.zeroize();
    if !response.status().is_success() {
        return Err("Enrollment rejected; obtain a new code and try again".into());
    }
    let body: serde_json::Value = response.json()?;
    let machine_id = body["machineId"]
        .as_str()
        .ok_or("Enrollment response missing identity")?
        .to_owned();
    uuid::Uuid::parse_str(&machine_id)?;
    store_identity(&server, machine_id, &key)
}

/// Asks to join the account of whoever approves this computer in the browser: the server gives a short code, the
/// browser opens on the page that asks about it, and this waits for the answer. `opened` gets the code (to compare with
/// the page) and the page's address (to open again).
pub fn pair_in_browser(
    server: &str,
    name: &str,
    cancel: &AtomicBool,
    opened: impl FnOnce(String, String),
) -> Result<(), HostError> {
    if state_path()?.exists() {
        return Err("This computer is already paired".into());
    }
    let client = client()?;
    let server = typed_server(server)?;
    if name.trim().is_empty() || name.chars().count() > 80 {
        return Err("Give this computer a name of up to 80 characters".into());
    }
    let key = SigningKey::generate(&mut rand::rng());
    let response = client
        .post(server.join("/api/device-pairing/start")?)
        .json(&serde_json::json!({
            "version": 1, "name": name, "publicKey": STANDARD.encode(key.verifying_key().as_bytes()),
        }))
        .send()
        .map_err(not_reached)?;
    if !response.status().is_success() {
        return Err("The server did not accept the request. Try again in a minute".into());
    }
    let body: serde_json::Value = response.json()?;
    let code = body["userCode"].as_str().unwrap_or_default().to_owned();
    let token = zeroize::Zeroizing::new(body["pollToken"].as_str().unwrap_or_default().to_owned());
    let page = approval_page(&server, &code).ok_or("Unexpected answer from the server")?;
    open_in_browser(&page);
    opened(code, page);
    let deadline = std::time::Instant::now()
        + Duration::from_secs(body["expiresInSeconds"].as_u64().unwrap_or(600).min(900));
    while !cancel.load(Ordering::Acquire) {
        if std::time::Instant::now() >= deadline {
            return Err(
                "Nobody approved it in time. Select Continue in browser to try again".into(),
            );
        }
        pause(cancel, Duration::from_secs(2));
        // A dropped connection or a busy server is not an answer: ask again until the request runs out.
        let Ok(response) = client
            .post(server.join("/api/device-pairing/poll")?)
            .json(&serde_json::json!({ "pollToken": &*token }))
            .send()
        else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        let Ok(answer) = response.json::<serde_json::Value>() else {
            continue;
        };
        match answer["status"].as_str() {
            Some("approved") => {
                let machine_id = answer["machineId"]
                    .as_str()
                    .ok_or("Unexpected answer from the server")?
                    .to_owned();
                uuid::Uuid::parse_str(&machine_id)?;
                return store_identity(&server, machine_id, &key);
            }
            Some("pending") => {}
            _ => {
                return Err(
                    "That request has ended. Select Continue in browser to try again".into(),
                )
            }
        }
    }
    // The code ends with it: approved later, it would add a computer that nobody has the key of.
    let _ = client
        .post(server.join("/api/device-pairing/cancel")?)
        .json(&serde_json::json!({ "pollToken": &*token }))
        .send();
    Err("Cancelled".into())
}

/// The page that asks the signed-in person about this code. The code is in the fragment, so it reaches no server log.
fn approval_page(server: &reqwest::Url, code: &str) -> Option<String> {
    let shape = code.len() == 9
        && code.char_indices().all(|(at, c)| {
            if at == 4 {
                c == '-'
            } else {
                c.is_ascii_uppercase() || c.is_ascii_digit()
            }
        });
    shape.then(|| format!("{server}#pair={code}"))
}

/// Opens a page made by `approval_page` in the person's own browser.
pub fn open_in_browser(page: &str) {
    #[cfg(windows)]
    {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                wide("open").as_ptr(),
                wide(page).as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(page).spawn();
}

/// Saves this computer's identity, readable only by this Windows account. It never replaces an existing one.
fn store_identity(
    server: &reqwest::Url,
    machine_id: String,
    key: &SigningKey,
) -> Result<(), HostError> {
    copies::stop_all();
    known_browsers::forget_everyone()?;
    let path = state_path()?;
    let identity = Identity {
        machine_id,
        server: server.to_string(),
        secret_key: key.to_bytes(),
    };
    let mut plaintext = serde_json::to_vec(&identity)?;
    let protected_result = credentials::protect(&plaintext);
    plaintext.zeroize();
    let protected = protected_result?;
    fs::create_dir_all(path.parent().ok_or("State directory missing")?)?;
    // create_new prevents silently replacing another running instance's identity.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(&protected)?;
    file.sync_all()?;
    Ok(())
}
fn ordinary_host_console() -> Option<u32> {
    #[cfg(windows)]
    {
        let mut session = 0;
        if unsafe {
            windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                std::process::id(),
                &mut session,
            )
        } != 0
            && session != 0
            && session != u32::MAX
        {
            return Some(session);
        }
    }
    None
}
fn presence_message(
    machine: &str,
    timestamp: u64,
    nonce: &str,
    instance: &str,
    console: Option<u32>,
) -> String {
    format!(
        "beacon-remote:heartbeat:v3\n{machine}\n{timestamp}\n{nonce}\n{instance}\n{}",
        console.map_or_else(|| "off".into(), |value| value.to_string())
    )
}
/// Confirm a fresh/recovered connection before holding a long poll. The first
/// acknowledgement makes the host Online immediately, then installs the waiter
/// without a 15-second gap in which an incoming request would have no listener.
#[derive(Default)]
struct PresencePolling {
    established: bool,
}
impl PresencePolling {
    fn request(
        &self,
        client: &reqwest::blocking::Client,
        server: &reqwest::Url,
        failures: u32,
        handled: Option<&str>,
    ) -> Result<(bool, reqwest::blocking::RequestBuilder), HostError> {
        // A request that names a handled grant always waits: the server accepts that option only with a
        // long poll, and sending it alone was rejected forever after one dropped request.
        let wait = (self.established && failures == 0) || handled.is_some();
        let mut query = Vec::new();
        if wait {
            query.push(("wait", "1"));
        }
        if let Some(id) = handled {
            query.push(("handled", id));
        }
        Ok((
            wait,
            client
                .post(server.join("/api/agent/heartbeat")?)
                .timeout(Duration::from_secs(25))
                .query(&query),
        ))
    }
    fn acknowledge(&mut self, waited: bool, server_delay: Option<u64>) -> u64 {
        self.established = true;
        if !waited {
            0
        } else {
            server_delay
                .filter(|delay| matches!(delay, 0 | 15000))
                .unwrap_or(15000)
        }
    }
}

pub fn run(cancel: Arc<AtomicBool>, status: SyncSender<HostStatus>) -> Result<(), HostError> {
    let mut connection_started = Some(std::time::Instant::now());
    let _ = status.try_send(HostStatus::Connecting);
    let client = client()?;
    let path = state_path()?;
    #[cfg(windows)]
    let _presence_lock = {
        use std::os::windows::fs::OpenOptionsExt;
        // A Windows sharing lock releases on crash; its empty file holds no
        // credentials. GUI and CLI cannot report presence from the same identity
        // concurrently, and no stale PID/lockfile needs manual deletion.
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(path.with_file_name("presence.lock"))
            .map_err(|_| "This host is already running, or its state directory is unavailable")?
    };
    #[cfg(not(windows))]
    let _presence_lock = {
        let file = fs::File::create(path.with_file_name("presence.lock"))?;
        file.try_lock()
            .map_err(|_| "Beacon Remote is already running")?;
        file
    };
    let identity = load_identity()?;
    let server = validate_server(&identity.server)?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    let mut failures: u32 = 0;
    let mut polling = PresencePolling::default();
    let mut helpers = sessions::Helpers::new(cancel.clone());
    let mut handled_request: Option<String> = None;
    let mut server_key = kept_server_key(&identity.machine_id);
    let instance = uuid::Uuid::new_v4().to_string();
    let health = health::Latest::watch();
    if let Some(folder) = beacon_remote_core::failures::user_folder() {
        crate::failures::keep_sending(server.clone(), folder, cancel.clone());
    }
    #[cfg(feature = "signin-media")]
    questions::watch(
        client.clone(),
        &server,
        identity.machine_id.clone(),
        key.clone(),
        cancel.clone(),
    )?;
    copies::watch(&server, &identity.machine_id, &key, cancel.clone())?;
    println!("Beacon Remote is reporting presence. No desktop capture or remote control is active. Ctrl+C stops this process.");
    while !cancel.load(Ordering::Acquire) {
        helpers.feature_relay();
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        let nonce = uuid::Uuid::new_v4().to_string();
        let console = ordinary_host_console();
        let message = presence_message(&identity.machine_id, timestamp, &nonce, &instance, console);
        let (waited, request) =
            polling.request(&client, &server, failures, handled_request.as_deref())?;
        let mut report = serde_json::json!({
            "version": 1, "machineId": identity.machine_id, "timestamp": timestamp,
            "nonce": nonce, "instanceId": instance, "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
            "consoleSessionId":console,
            "displays": local_displays(),
            "viewers": sessions::VIEWERS,
            "personTools": true,
            "idleEnd": cfg!(feature = "signin-media"),
            "network": network_report(),
            "homeOnly": home_only(),
        });
        if cfg!(target_os = "linux") {
            report["linux"] = true.into();
        }
        if let Some(health) = health.get() {
            report["health"] = serde_json::to_value(health)?;
        }
        // Offered to the owner only while this computer's user allows it.
        if cfg!(windows) && local_access().looks {
            report["looks"] = true.into();
        }
        let response = request.json(&report).send();
        match response {
            Ok(response) if response.status().is_success() => {
                // An answer cut off on the way is a lost connection like any other, not the end of being online.
                let Ok(body) = response.json::<serde_json::Value>() else {
                    connection_started.get_or_insert_with(std::time::Instant::now);
                    let _ = status.try_send(HostStatus::Retrying);
                    pause(&cancel, retry_after(&mut failures));
                    continue;
                };
                let asked = removal::Asked {
                    server: &server,
                    component: removal::Component::Host,
                    machine: &identity.machine_id,
                    key: &key.verifying_key(),
                    nonce: &nonce,
                    server_key: server_key.get(),
                };
                // The owner asked to uninstall, and the server signed that for this request (ADR 0081).
                if asked.ordered_in(&body) {
                    let _ = status.try_send(HostStatus::Removed);
                    drop(helpers);
                    remove_this_computer(&identity.machine_id);
                    return Ok(());
                }
                // Said, but not signed for: nothing is removed, and nothing else in such an answer counts.
                if body["uninstall"] != true {
                    server_key.learn(&client, &server, |key| {
                        keep_server_key(&identity.machine_id, key)
                    });
                } else {
                    helpers.end_all();
                    let _ = status.try_send(HostStatus::Retrying);
                    pause(&cancel, Duration::from_secs(60));
                    continue;
                }
                // A restart the owner, or a person they allow (ADR 0083), asked for (ADR 0043): only where this computer itself trusts the owner with
                // control, and with a countdown on screen that its user can cancel.
                if body["restart"]["id"].is_string() {
                    let local = local_access();
                    if local.trusted && local.allow_control {
                        restart_this_computer(body["restart"]["byHelper"] == true);
                    }
                }
                // Lock, sleep or sign out (ADR 0102), under the same condition.
                if let Some(action) = body["power"]["action"].as_str() {
                    let local = local_access();
                    if local.trusted && local.allow_control {
                        power::act(action);
                    }
                }
                // Asked by the server to wake a neighbour of this account on this network (ADR 0042).
                for request in body["wake"].as_array().into_iter().flatten() {
                    if let Some(mac) = request["mac"].as_str() {
                        let _ = network::send_magic(mac);
                    }
                }
                // Asked whether another of the owner's computers still answers on this network (ADR 0128), and
                // checked here again: the user may have just taken it back.
                if local_access().looks {
                    for request in body["look"].as_array().into_iter().flatten() {
                        let macs: Vec<String> = request["macs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|mac| mac.as_str().map(str::to_owned))
                            .take(4)
                            .collect();
                        if let Some(id) = request["id"].as_str() {
                            neighbour_look::answer_in_background(
                                client.clone(),
                                &server,
                                &identity.machine_id,
                                &key,
                                id,
                                macs,
                            );
                        }
                    }
                }
                let mut poll_after = polling.acknowledge(waited, body["pollAfterMillis"].as_u64());
                let request_id = body["sessions"]
                    .as_array()
                    .and_then(|grants| grants.first())
                    .and_then(|grant| grant["id"].as_str())
                    .map(str::to_owned);
                reconcile_access(
                    &client,
                    &identity,
                    body["access"]["mode"] == "trusted",
                    body["access"]["allowControl"] == true,
                );
                // A lowering done from the web wins here too.
                let server_helpers = match body["access"]["helpers"].as_str() {
                    Some("control") => 2,
                    Some("view") => 1,
                    _ => 0,
                };
                let local_now = local_access();
                if local_now.helpers > server_helpers {
                    let _ = save_local_access(LocalAccess {
                        helpers: server_helpers,
                        ..local_now
                    });
                }
                // One request that cannot be opened must not take the computer offline for the next one.
                if let Err(error) = helpers.update(
                    body,
                    &identity.server,
                    local_access(),
                    &SigningKey::from_bytes(&identity.secret_key),
                ) {
                    println!("A connection request could not be opened: {error}");
                }
                if let Some(id) = request_id {
                    if helpers.handled(&id) {
                        handled_request = Some(id);
                    } else {
                        // A previous helper may still be closing after local Stop.
                        // Keep the new request pending and retry without a busy loop.
                        poll_after = 1000;
                    }
                }
                if failures > 0 {
                    println!("Connection restored.");
                }
                failures = 0;
                if let Some(started) = connection_started.take() {
                    println!("Presence ready in {} ms.", started.elapsed().as_millis());
                }
                let _ = status.try_send(HostStatus::Online);
                pause(&cancel, Duration::from_millis(poll_after));
            }
            Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                let _ = status.try_send(HostStatus::Rejected);
                watch_for_removal(&identity);
                return Err("Identity rejected or clock out of sync. Presence stopped; check revocation and Windows time.".into());
            }
            _ => {
                connection_started.get_or_insert_with(std::time::Instant::now);
                println!("Connection unavailable; retrying.");
                let _ = status.try_send(HostStatus::Retrying);
                pause(&cancel, retry_after(&mut failures));
            }
        }
    }
    drop(helpers);
    let _ = status.try_send(HostStatus::Stopped);
    Ok(())
}

/// Counts one more failure and says how long to wait before the next try: 2 seconds, doubling to about a minute.
fn retry_after(failures: &mut u32) -> Duration {
    *failures = failures.saturating_add(1);
    let jitter = u64::from(rand::random::<u16>()) % 1000;
    Duration::from_millis(2_u64.pow((*failures).min(6)) * 1000 + jitter)
}

/// After access was revoked nothing runs any more, but the owner may still ask for the removal (ADR 0081). While this
/// program stays open, asks once a minute, for the pairing that was rejected and no other.
fn watch_for_removal(rejected: &Identity) {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if support::is_temporary() || WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let machine = rejected.machine_id.clone();
    std::thread::spawn(move || {
        while let Ok(id) = load_identity() {
            if id.machine_id != machine {
                break;
            }
            if ask_for_removal(&id).is_ok() {
                remove_this_computer(&machine);
                break;
            }
            std::thread::sleep(Duration::from_secs(60));
        }
        WATCHING.store(false, Ordering::Release);
    });
}

/// The kept key of a self-hosted server, with the pairing it was learned for: pairing again learns it again.
fn kept_server_key(machine: &str) -> removal::ServerKey {
    let kept = state_path()
        .and_then(|path| fs::read(path.with_file_name(removal::SERVER_KEY)))
        .ok()
        .and_then(|bytes| bytes.strip_prefix(machine.as_bytes()).map(<[u8]>::to_vec));
    removal::ServerKey::kept(kept)
}
fn keep_server_key(machine: &str, key: &[u8]) -> bool {
    state_path().is_ok_and(|path| {
        fs::write(
            path.with_file_name(removal::SERVER_KEY),
            [machine.as_bytes(), key].concat(),
        )
        .is_ok()
    })
}

fn ask_for_removal(identity: &Identity) -> Result<u64, HostError> {
    let server = validate_server(&identity.server)?;
    let key = SigningKey::from_bytes(&identity.secret_key);
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let instance = uuid::Uuid::new_v4().to_string();
    let message = presence_message(&identity.machine_id, timestamp, &nonce, &instance, None);
    let answer = client()?
        .post(server.join("/api/agent/heartbeat")?)
        .json(&serde_json::json!({
            "version": 1, "machineId": identity.machine_id, "timestamp": timestamp, "nonce": nonce,
            "instanceId": instance, "consoleSessionId": null,
            "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
        }))
        .send()?;
    let kept = kept_server_key(&identity.machine_id);
    let asked = removal::Asked {
        server: &server,
        component: removal::Component::Host,
        machine: &identity.machine_id,
        key: &key.verifying_key(),
        nonce: &nonce,
        server_key: kept.get(),
    };
    let bytes = removal::read_answer(answer).ok_or("Missing removal order")?;
    if !asked.ordered(&bytes) {
        return Err("Invalid removal order".into());
    }
    serde_json::from_slice::<serde_json::Value>(&bytes)?["removal"]["requestedAt"]
        .as_u64()
        .ok_or_else(|| "Missing order time".into())
}

/// Tells the server that this computer is removed, signed with its own key. `Ok(false)`: the server does not wait for it.
fn confirm_removal(identity: &Identity) -> Result<bool, HostError> {
    let key = SigningKey::from_bytes(&identity.secret_key);
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let nonce = uuid::Uuid::new_v4().to_string();
    let message = format!(
        "beacon-remote:uninstall:v1\n{}\n{timestamp}\n{nonce}",
        identity.machine_id
    );
    let response = client()?
        .post(validate_server(&identity.server)?.join("/api/agent/uninstall-done")?)
        .json(&serde_json::json!({
            "version": 1, "machineId": identity.machine_id, "timestamp": timestamp,
            "nonce": nonce, "signature": STANDARD.encode(key.sign(message.as_bytes()).to_bytes()),
        }))
        .send()?;
    match response.status() {
        status if status.is_success() => Ok(true),
        // Told already, or the owner's account is gone.
        reqwest::StatusCode::UNAUTHORIZED => Ok(false),
        status => Err(format!("The server answered {status}").into()),
    }
}

/// Next to the saved sign-in, once a removal order for it was checked. Names the computer it was for, so it can never
/// remove one that was paired afterwards.
const REMOVAL_ORDERED: &str = "removal.ordered";

/// Carries on with a removal that was interrupted. True if there is one.
pub fn resume_removal() -> bool {
    let ordered = state_path()
        .and_then(|path| fs::read_to_string(path.with_file_name(REMOVAL_ORDERED)))
        .ok();
    let machine = load_identity()
        .ok()
        .map(|identity| identity.machine_id.clone());
    match (ordered, machine) {
        (Some(ordered), Some(machine)) if ordered == machine => {
            remove_this_computer(&machine);
            true
        }
        _ => false,
    }
}

#[cfg(windows)]
fn supports_receipts() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\BeaconRemote");
    let name = wide("BeaconReceiptVersion");
    let mut value = [0u16; 8];
    let mut size = std::mem::size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    status == 0 && value[..2] == [u16::from(b'2'), 0]
}

/// Here the package manager owns the program, so a removal by the owner takes what makes this computer theirs: its key
/// and its settings. The same three receipts as on Windows, and the last one leaves after the files have gone.
#[cfg(not(windows))]
fn remove_this_computer(machine: &str) {
    if let Err(error) = forget_this_computer(machine) {
        println!("Removal could not be finished and is tried again: {error}");
    }
}

/// Takes the key and settings of a computer that the server no longer knows, so that it can be added again.
#[cfg(not(windows))]
pub fn forget_identity() -> Result<(), HostError> {
    let path = state_path()?;
    // The key last: whatever stops this before then can be tried again.
    for file in [
        "access.dpapi",
        "browsers.dpapi",
        "copies.dpapi",
        removal::SERVER_KEY,
        "identity.key",
    ] {
        match fs::remove_file(path.with_file_name(file)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn forget_this_computer(machine: &str) -> Result<(), HostError> {
    let identity = load_identity()?;
    if identity.machine_id != machine {
        return Err("Pairing changed".into());
    }
    let requested = ask_for_removal(&identity)?;
    let endpoint = validate_server(&identity.server)?.join("/api/agent/removal-receipt")?;
    let client = client()?;
    let tell = |stage: &str, nonce: uuid::Uuid| -> Result<serde_json::Value, HostError> {
        let response = client
            .post(endpoint.clone())
            .json(&removal_receipt(&identity, requested, stage, nonce)?)
            .send()?;
        if !response.status().is_success() {
            return Err("Server did not accept removal progress".into());
        }
        Ok(response.json()?)
    };
    tell("incomplete", uuid::Uuid::new_v4())?;
    let reply = tell("finalizing", uuid::Uuid::new_v4())?;
    let challenge = uuid::Uuid::parse_str(
        reply["challenge"]
            .as_str()
            .ok_or("Missing completion challenge")?,
    )?;
    forget_identity()?;
    tell("verified", challenge).map(|_| ())
}

#[cfg(windows)]
fn remove_this_computer(machine: &str) {
    if !supports_receipts() {
        return;
    }
    if !load_identity().is_ok_and(|id| id.machine_id == machine) {
        return;
    }
    let Ok(path) = state_path() else {
        return;
    };
    if fs::write(path.with_file_name(REMOVAL_ORDERED), machine).is_err() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let path = exe.with_file_name("Uninstall Beacon Remote.exe");
    if path.is_file() {
        let _ = std::process::Command::new(path)
            .args(["--uninstall", "--removed-by-owner"])
            .spawn();
    }
}

fn removal_receipt(
    identity: &Identity,
    requested: u64,
    stage: &str,
    nonce: uuid::Uuid,
) -> Result<serde_json::Value, HostError> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let message = format!(
        "beacon-remote:uninstall:v2\n{}\n{requested}\n{stage}\n{timestamp}\n{nonce}",
        identity.machine_id
    );
    let key = SigningKey::from_bytes(&identity.secret_key);
    Ok(
        serde_json::json!({"version":2,"machineId":identity.machine_id,"requestedAt":requested,
        "stage":stage,"timestamp":timestamp,"nonce":nonce.to_string(),"signature":STANDARD.encode(key.sign(message.as_bytes()).to_bytes())}),
    )
}

// A receipt is only prepared for installed setup, after the ordinary host payload is gone.
// This guards against premature CLI use. A local process controlling this pairing is still trusted.
#[cfg(windows)]
fn check_finalizer_context() -> Result<(), HostError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE};
    if unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE {
        return Err("Setup receipt pipe required".into());
    }
    let local = std::env::var_os("LOCALAPPDATA").ok_or("Missing profile")?;
    let folder = PathBuf::from(local).join("Programs").join("Beacon Remote");
    if !supports_receipts()
        || std::env::current_exe()? != folder.join("beacon-remote-agent.exe")
        || !folder.join("Uninstall Beacon Remote.exe").is_file()
    {
        return Err("Installed setup required".into());
    }
    for file in [
        "beacon-remote-host.exe",
        "beacon-remote-session.exe",
        "manifest.json",
        "previous",
        "installed.json",
        "update.log",
    ] {
        if folder.join(file).try_exists()? {
            return Err("Host cleanup incomplete".into());
        }
    }
    if access_path()?.try_exists()? {
        return Err("Access settings remain".into());
    }
    Ok(())
}

// A marker by itself is never authority. Recheck the server order against the current DPAPI pairing.
fn removal_step(finalizing: bool) -> Result<(), HostError> {
    let identity = load_identity()?;
    let marker = fs::read_to_string(state_path()?.with_file_name(REMOVAL_ORDERED))?;
    if marker != identity.machine_id {
        return Err("Pairing changed".into());
    }
    let requested = ask_for_removal(&identity)?;
    let endpoint = validate_server(&identity.server)?.join("/api/agent/removal-receipt")?;
    if finalizing {
        #[cfg(windows)]
        {
            check_finalizer_context()?;
            let started = std::time::Instant::now();
            while !signin_endpoint::removal_complete(&marker)?
                || !availability::removal_complete(&marker)?
            {
                if started.elapsed() > Duration::from_secs(90) {
                    return Err("Service cleanup incomplete".into());
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    if load_identity()?.machine_id != marker {
        return Err("Pairing changed".into());
    }
    let stage = if finalizing {
        "finalizing"
    } else {
        "incomplete"
    };
    let response = client()?
        .post(endpoint.clone())
        .json(&removal_receipt(
            &identity,
            requested,
            stage,
            uuid::Uuid::new_v4(),
        )?)
        .send()?;
    let status = response.status();
    let reply = response.json::<serde_json::Value>()?;
    if !status.is_success() || reply["ok"] != true {
        return Err("Server did not accept removal progress".into());
    }
    if finalizing {
        let challenge = uuid::Uuid::parse_str(
            reply["challenge"]
                .as_str()
                .ok_or("Missing completion challenge")?,
        )?;
        // The private key never leaves this process. Only the one-use envelope travels over the setup pipe.
        println!(
            "{}",
            serde_json::json!({"endpoint":endpoint.as_str(),"receipt":removal_receipt(&identity,requested,"verified",challenge)?})
        );
    }
    Ok(())
}

/// Restarts Windows after 30 seconds. Windows shows the countdown, and `shutdown /a` cancels it.
fn restart_this_computer(by_helper: bool) {
    #[cfg(not(windows))]
    let _ = by_helper;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let _ = std::process::Command::new(PathBuf::from(system).join("System32").join("shutdown.exe"))
            .args([
                "/r",
                "/t",
                "30",
                "/c",
                if by_helper {
                    "Beacon Remote: a person this computer is shared with asked it to restart. To cancel, run: shutdown /a"
                } else {
                    "Beacon Remote: your account owner asked this computer to restart. To cancel, run: shutdown /a"
                },
            ])
            .creation_flags(0x0800_0000)
            .spawn();
    }
}

/// The hardware addresses and local network name this computer reports, or null when it cannot tell.
fn network_report() -> serde_json::Value {
    match network::info() {
        Some((macs, lan)) => serde_json::json!({ "macs": macs, "lan": lan }),
        None => serde_json::Value::Null,
    }
}

fn client() -> Result<reqwest::blocking::Client, HostError> {
    Ok(reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}
fn pause(cancel: &AtomicBool, duration: Duration) {
    let end = std::time::Instant::now() + duration;
    while !cancel.load(Ordering::Acquire) && std::time::Instant::now() < end {
        thread::sleep(
            Duration::from_millis(50).min(end.saturating_duration_since(std::time::Instant::now())),
        );
    }
}

pub fn cli() -> Result<(), HostError> {
    let command = std::env::args().nth(1).unwrap_or_else(|| "help".into());
    match command.as_str() {
        "build-info" => {
            // Safe before enrollment: no identity, policy, service or network IO.
            println!(
                "{}",
                serde_json::json!({
                    "version":env!("CARGO_PKG_VERSION"),
                    "signInMedia":cfg!(all(windows, feature = "signin-media"))
                })
            );
            Ok(())
        }
        "pair" => {
            pair(
                &prompt("Beacon Remote server origin")?,
                &prompt("Computer name")?,
                prompt("Pairing code")?,
            )?;
            println!("Paired. Open Beacon Remote Host or run the agent.");
            Ok(())
        }
        // Started by the uninstaller after the owner removed this computer; does nothing to an ordinary installation.
        "removal-check" => removal_step(false),
        "removal-prepare" => removal_step(true),
        "removal-finish" => Err("Update setup to verify final cleanup".into()),
        // Started by the uninstaller when its person removes Beacon Remote here: the computer leaves the owner's list.
        // An error means that the server could not be told.
        "leave" => match load_identity() {
            Ok(identity) => confirm_removal(&identity).map(|_| ()),
            Err(_) => Ok(()),
        },
        "run" => {
            let (status, _receiver) = std::sync::mpsc::sync_channel(8);
            run(Arc::new(AtomicBool::new(false)), status)
        }
        "access" => {
            let mode = std::env::args().nth(2).unwrap_or_else(|| "status".into());
            let control = std::env::args().any(|argument| argument == "--control");
            match mode.as_str() {
                "trusted" => {
                    set_access(true, control)?;
                    println!(
                        "Trusted personal access is on{}. Sessions from your signed-in account connect without a prompt; Stop, sign-out and revocation still end them.",
                        if control { ", including remote control" } else { " for viewing" }
                    );
                }
                "attended" => {
                    set_access(false, false)?;
                    println!("Attended access: every connection needs your Allow.");
                }
                "files" => {
                    let on = std::env::args().nth(3).as_deref() != Some("off");
                    set_files(on)?;
                    println!(
                        "{}",
                        if on {
                            "Your own account may send files while it connects without asking."
                        } else {
                            "Sending files needs your approval each time."
                        }
                    );
                }
                "copies" => {
                    let on = std::env::args().nth(3).as_deref() != Some("off");
                    set_copies(on)?;
                    println!(
                        "Copies between my devices: {}.",
                        if on { "on" } else { "off" }
                    );
                }
                "lock-on-end" => {
                    let on = std::env::args().nth(3).as_deref() != Some("off");
                    set_lock_on_end(on)?;
                    println!(
                        "{}",
                        if on {
                            "Windows locks when a remote session ends."
                        } else {
                            "Windows no longer locks when a remote session ends."
                        }
                    );
                }
                _ => {
                    let access = local_access();
                    println!(
                        "{}{}",
                        match (access.trusted, access.allow_control) {
                            (false, _) => "attended",
                            (true, false) => "trusted, viewing only",
                            (true, true) => "trusted, viewing and control",
                        },
                        if access.files {
                            ", files and tools allowed"
                        } else {
                            ""
                        }
                    );
                }
            }
            Ok(())
        }
        "support" => {
            let control = std::env::args().nth(2).as_deref() == Some("control");
            let support = request_support_code(control)?;
            println!(
                "Support code: {}\nGive it to the person helping you. It works once, expires in {} minutes, and you still approve the connection on this computer.",
                support.code,
                support.expires_in.as_secs() / 60
            );
            Ok(())
        }
        "helpers" => {
            let level = match std::env::args().nth(2).as_deref() {
                Some("view") => Some(1),
                Some("control") => Some(2),
                Some("off") => Some(0),
                _ => None,
            };
            match level {
                Some(level) => {
                    set_helpers(level)?;
                    println!(
                        "Remembered helpers: {}.",
                        match level {
                            0 => "every connection needs your Allow",
                            1 => "they may view without asking",
                            _ => "they may view and control without asking",
                        }
                    );
                }
                None => println!("{}", helpers_name(local_access().helpers)),
            }
            Ok(())
        }
        "update" => {
            match std::env::args().nth(2).as_deref() {
                Some("install") => match check_for_update()? {
                    Some(offer) => {
                        println!("Installing {}. This program closes while it updates.", offer.version());
                        install_update(&offer)?;
                    }
                    None => println!("Already up to date."),
                },
                _ => match check_for_update()? {
                    Some(offer) => println!(
                        "Update available: {}. Run `update install`, or use Check for updates in the host window.",
                        offer.version()
                    ),
                    None => println!("Already up to date."),
                },
            }
            Ok(())
        }
        "network" => {
            match network::info() {
                Some((macs, lan)) => println!(
                    "Hardware addresses: {}
Network: {lan}",
                    macs.join(", ")
                ),
                None => println!("No connected network card with a gateway was found."),
            }
            Ok(())
        }
        "forget" => {
            // Clear standing permission even if administrator cleanup is cancelled or offline.
            // Otherwise a later pairing in this Windows profile inherits the previous owner's access.
            save_local_access(LocalAccess::default())?;
            #[cfg(windows)]
            signin_endpoint::remove()?;
            #[cfg(windows)]
            availability::remove()?;
            fs::remove_file(state_path()?)?;
            println!("Local identity removed. Revoke the computer in Beacon Remote to disable its server identity.");
            Ok(())
        }
        "help" => {
            println!("Beacon Remote development agent\n  pair: enroll using an interactive one-use code\n  run: signed presence\n  access [trusted [--control]|attended|status]: this computer's own access setting\n  forget: clear local permissions and boot availability, then remove this user's identity after server-side revocation\nUse beacon-remote-host for the native host window and optional unattended setup. Removing installed boot availability requires Windows administrator approval.");
            Ok(())
        }
        _ => Err("Unknown command; use help".into()),
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::mpsc,
        time::Instant,
    };

    #[test]
    fn online_acknowledgement_precedes_idle_wait_and_next_request_is_already_listening() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (held_tx, held_rx) = mpsc::channel();
        let (wake_tx, wake_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "heartbeat did not arrive");
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("heartbeat accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let waiting = line.contains("wait=1");
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    assert!(
                        reader.read_line(&mut header).unwrap() > 0,
                        "heartbeat closed before its headers"
                    );
                    if header == "\r\n" {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                if waiting {
                    held_tx.send(line).unwrap();
                    // A pending connection is held until actual work arrives.
                    // The initial Online acknowledgement must precede this.
                    wake_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                let body = "{\"pollAfterMillis\":15000}";
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        });
        let (online_tx, online_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()
                .unwrap();
            let origin = reqwest::Url::parse(&format!("http://{address}")).unwrap();
            let mut polling = PresencePolling::default();
            for (index, handled) in [None, Some("11111111-1111-4111-8111-111111111111")]
                .into_iter()
                .enumerate()
            {
                let (waiting, request) = polling.request(&client, &origin, 0, handled).unwrap();
                let body: serde_json::Value = request
                    .json(&serde_json::json!({}))
                    .send()
                    .unwrap()
                    .json()
                    .unwrap();
                let delay = polling.acknowledge(waiting, body["pollAfterMillis"].as_u64());
                if index == 0 {
                    assert_eq!(
                        delay, 0,
                        "startup must not sleep before installing its waiter"
                    );
                    online_tx.send(()).unwrap();
                }
            }
        });
        online_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("Online was held behind the first idle long poll");
        let pending = held_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(pending.contains("handled=11111111-1111-4111-8111-111111111111"));
        wake_tx.send(()).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn recovery_reconfirms_without_wait_but_nonwaiting_servers_keep_their_idle_backoff() {
        let client = reqwest::blocking::Client::new();
        let origin = reqwest::Url::parse("http://127.0.0.1:1").unwrap();
        let mut polling = PresencePolling::default();
        polling.acknowledge(false, Some(15000));
        let (waiting, request) = polling.request(&client, &origin, 1, None).unwrap();
        assert!(!waiting);
        assert_eq!(request.build().unwrap().url().query_pairs().count(), 0);
        assert_eq!(polling.acknowledge(waiting, Some(15000)), 0);
        let (waiting, _) = polling.request(&client, &origin, 0, None).unwrap();
        assert!(waiting);
        assert_eq!(polling.acknowledge(waiting, Some(15000)), 15000);
        assert_eq!(polling.acknowledge(waiting, Some(123)), 15000);
    }

    #[test]
    fn a_handled_grant_is_never_sent_without_waiting_even_after_failures() {
        let client = reqwest::blocking::Client::new();
        let origin = reqwest::Url::parse("http://127.0.0.1:1").unwrap();
        let mut polling = PresencePolling::default();
        polling.acknowledge(true, Some(15000));
        for failures in [0, 1, 7] {
            let (waiting, request) = polling
                .request(
                    &client,
                    &origin,
                    failures,
                    Some("3499597e-d5ce-412d-8a94-d5f281d59e9a"),
                )
                .unwrap();
            assert!(waiting);
            let url = request.build().unwrap().url().clone();
            let query: Vec<_> = url.query_pairs().map(|(key, _)| key.into_owned()).collect();
            assert_eq!(query, ["wait", "handled"]);
        }
    }

    #[test]
    fn ordinary_presence_binds_console_and_explicit_unavailable_in_v3_domain() {
        assert_eq!(
            presence_message("machine", 123, "nonce", "instance", Some(7)),
            "beacon-remote:heartbeat:v3\nmachine\n123\nnonce\ninstance\n7"
        );
        assert_eq!(
            presence_message("machine", 123, "nonce", "instance", None),
            "beacon-remote:heartbeat:v3\nmachine\n123\nnonce\ninstance\noff"
        );
    }
}

#[cfg(test)]
mod local_access_tests {
    use super::LocalAccess;

    #[test]
    fn settings_saved_by_an_older_build_load_with_locking_off() {
        let old: LocalAccess = serde_json::from_str(
            r#"{"trusted":true,"allow_control":true,"helpers":1,"files":true}"#,
        )
        .unwrap();
        assert!(!old.lock_on_end);
        assert!(old.trusted && old.allow_control && old.files);
        let new: LocalAccess =
            serde_json::from_str(r#"{"trusted":false,"allow_control":false,"lock_on_end":true}"#)
                .unwrap();
        assert!(new.lock_on_end);
    }

    #[test]
    fn turning_on_connect_without_asking_also_turns_on_tools_once() {
        use super::tools_after;
        let attended = LocalAccess::default();
        // The one setup step: attended to trusted with control.
        assert!(tools_after(attended, true, true));
        // Trusted for viewing only does not.
        assert!(!tools_after(attended, true, false));
        // Already trusted with tools turned off by the owner: a later change keeps them off.
        let chosen_off = LocalAccess {
            trusted: true,
            allow_control: true,
            ..LocalAccess::default()
        };
        assert!(!tools_after(chosen_off, true, true));
        // Leaving trusted mode clears them.
        let on = LocalAccess {
            files: true,
            ..chosen_off
        };
        assert!(!tools_after(on, false, false));
        assert!(tools_after(on, true, false));
    }
}

#[cfg(test)]
mod browser_pairing_tests {
    #[test]
    fn a_typed_address_means_https_and_nothing_weaker() {
        let typed = |text| super::typed_server(text).map(String::from).ok();
        assert_eq!(
            typed(" remote.example.com "),
            Some("https://remote.example.com/".into())
        );
        assert_eq!(typed("http://remote.example.com"), None);
        assert_eq!(typed("remote.example.com/path"), None);
        assert_eq!(typed(""), None);
    }

    #[test]
    fn the_approval_page_is_on_the_chosen_server_and_takes_only_a_code() {
        let server = super::validate_server("https://remote.example.com").unwrap();
        assert_eq!(
            super::approval_page(&server, "AB3K-9PQ2").as_deref(),
            Some("https://remote.example.com/#pair=AB3K-9PQ2")
        );
        for code in ["", "AB3K9PQ2", "ab3k-9pq2", "AB3K-9PQ2&x", "AB3K-9P\"2"] {
            assert_eq!(super::approval_page(&server, code), None, "{code:?}");
        }
    }
}
