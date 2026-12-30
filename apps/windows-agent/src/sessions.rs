use serde_json::Value;
use std::{
    collections::HashMap,
    io::Write,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The helper's stop message (ADR 0059): one JSON line.
const STOP_LINE: &str = "{\"t\":\"stop\"}\n";

/// How many people this computer serves at once (ADR 0076). Each has a helper process that captures and encodes.
pub const VIEWERS: usize = 4;

type HelperEntry = (Option<u64>, Child, Arc<Mutex<ChildStdin>>);

fn helper_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)] // CommandExt is Windows-only.
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        // Suppress only the console. The helper's local consent and sharing
        // windows remain visible in the interactive user's desktop.
        command.creation_flags(CREATE_NO_WINDOW);
        // Windows' own folder and printer pickers open attached to the window that asked.
        command.env(
            beacon_remote_session::OWNER_WINDOW,
            crate::session_hub::window().to_string(),
        );
    }
    command
}

#[cfg(all(test, windows))]
mod console_tests {
    #[test]
    fn sharing_helper_launch_does_not_allocate_a_console() {
        // An actual console-subsystem child catches the GUI-host -> console-
        // helper regression; the Rust test executable itself uses a GUI subsystem.
        let shell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let result = super::helper_command(shell)
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class ConsoleProbe { [DllImport(\"kernel32.dll\")] public static extern IntPtr GetConsoleWindow(); }'; if ([ConsoleProbe]::GetConsoleWindow() -ne [IntPtr]::Zero) { throw 'Unexpected console' }; [Console]::Write('hidden')"])
            .output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, b"hidden");
    }
}

pub struct Helpers {
    #[cfg(windows)]
    job: Option<crate::helper_lifetime::Job>,
    /// ADR 0068 stage 2: the feature relay for this console session, while the owner allows unattended control.
    /// With whether it was started with local files allowed, so a change restarts it.
    relay: Option<(Child, bool, Arc<Mutex<ChildStdin>>)>,
    // None: no fixed expiry. The helper ends itself on Stop, revocation or a lapsed lease.
    children: HashMap<String, HelperEntry>,
    handled: HashMap<String, u64>,
    cancel: Arc<AtomicBool>,
    watcher: Option<thread::JoinHandle<()>>,
    stops: Arc<Mutex<Vec<Weak<Mutex<ChildStdin>>>>>,
}
impl Helpers {
    pub fn new(cancel: Arc<AtomicBool>) -> Self {
        let stops: Arc<Mutex<Vec<Weak<Mutex<ChildStdin>>>>> = Arc::new(Mutex::new(Vec::new()));
        let writers = stops.clone();
        let stopping = cancel.clone();
        let watcher = thread::spawn(move || {
            let fingerprint = || {
                crate::access_path()
                    .ok()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .and_then(|m| m.modified().ok())
            };
            let mut policy = fingerprint();
            let mut poll = 0;
            loop {
                thread::sleep(Duration::from_millis(50));
                poll += 1;
                let changed = if poll >= 5 {
                    poll = 0;
                    let next = fingerprint();
                    let changed = next != policy;
                    policy = next;
                    changed
                } else {
                    false
                };
                let cancelled = stopping.load(Ordering::Acquire);
                if changed || cancelled {
                    // A local setting change terminates old grants even when the policy POST cannot reach the server.
                    if let Ok(writers) = writers.lock() {
                        for writer in writers.iter().filter_map(Weak::upgrade) {
                            if let Ok(mut pipe) = writer.lock() {
                                let _ = pipe.write_all(STOP_LINE.as_bytes());
                            }
                        }
                    }
                }
                if cancelled {
                    break;
                }
            }
        });
        Self {
            #[cfg(windows)]
            job: None,
            relay: None,
            children: HashMap::new(),
            handled: HashMap::new(),
            cancel,
            watcher: Some(watcher),
            stops,
        }
    }
    /// ADR 0068 stage 2: keeps `beacon-remote-session feature-relay` running for this console session while the owner
    /// allows unattended control (and stops it when they no longer do). It serves the one console connection's files,
    /// shared folders, printing, clipboard and screen structure as this user; only the installed sign-in agent can
    /// connect to it. Called on every presence pass; cheap when nothing changes.
    pub fn feature_relay(&mut self) {
        let access = crate::local_access();
        let wanted = access.trusted && access.allow_control;
        if let Some((child, files, _)) = self.relay.as_mut() {
            let running = matches!(child.try_wait(), Ok(None));
            if running && wanted && *files == access.files {
                return;
            }
            let _ = child.kill();
            let _ = child.wait();
            self.relay = None;
        }
        // Only the sign-in service uses it, which is Windows' alone.
        #[cfg(windows)]
        if wanted {
            if self.job.is_none() {
                self.job = crate::helper_lifetime::Job::new().ok();
            }
            let Some(helper) = std::env::current_exe().ok().and_then(|exe| {
                exe.parent()
                    .map(|dir| dir.join("beacon-remote-session.exe"))
            }) else {
                return;
            };
            let mut command = helper_command(helper);
            // Its live permission questions go to this host window, like a desktop session's (ADR 0059).
            command
                .arg("feature-relay")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            if access.files {
                command.arg("--local-files");
            }
            let Ok(mut child) = command.spawn() else {
                return;
            };
            if self
                .job
                .as_ref()
                .is_none_or(|job| job.assign(&child).is_err())
            {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
                let _ = child.kill();
                let _ = child.wait();
                return;
            };
            let pipe = Arc::new(Mutex::new(stdin));
            crate::session_hub::attach_relay(stdout, &pipe);
            self.relay = Some((child, access.files, pipe));
        }
    }
    pub fn handled(&self, id: &str) -> bool {
        self.handled.contains_key(id)
    }

    pub fn update(
        &mut self,
        body: Value,
        server: &str,
        local: crate::LocalAccess,
        machine_key: &ed25519_dalek::SigningKey,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if self.cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let now: u64 = SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_millis()
            .try_into()?;
        self.children.retain(|_, (expiry, child, pipe)| {
            if expiry.is_some_and(|end| end <= now) {
                if let Ok(mut pipe) = pipe.lock() {
                    let _ = pipe.write_all(STOP_LINE.as_bytes());
                }
            }
            match child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) => false,
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    false
                }
            }
        });
        self.handled.retain(|_, expiry| *expiry > now);
        let Some(grants) = body.get("sessions").and_then(Value::as_array) else {
            return Ok(());
        };
        for grant in grants {
            let id = grant["id"].as_str().ok_or("Invalid session ID")?;
            uuid::Uuid::parse_str(id)?;
            let expiry = grant["expiresAtMillis"]
                .as_u64()
                .ok_or("Invalid session expiry")?;
            // A request is answered within two minutes; the session it opens is not capped by that.
            let approval = if expiry == 0 {
                grant["approvalExpiresAtMillis"]
                    .as_u64()
                    .ok_or("Missing approval deadline")?
            } else {
                expiry
            };
            if approval <= now || approval - now > 120_000 || self.handled.contains_key(id) {
                continue;
            }
            if self.handled.len() >= 16 || self.children.len() >= VIEWERS {
                continue;
            }
            if !matches!(grant["source"].as_str(), Some("synthetic" | "desktop")) {
                continue;
            }
            let mut payload = grant.clone();
            let object = payload.as_object_mut().ok_or("Invalid session grant")?;
            object.insert("server".into(), Value::String(server.into()));
            // This computer's own setting: both it and the server must agree before the helper
            // skips the local Allow.
            let controlling = grant["capability"].as_str() == Some("desktop:control");
            // A remembered helper is covered by the helpers setting, not by trusted access.
            let own = grant["viaRelationship"].as_bool() != Some(true);
            let allowed_here = if own {
                local.trusted && (!controlling || local.allow_control)
            } else {
                local.helpers >= if controlling { 2 } else { 1 }
            };
            // And only for a browser somebody here let in before, which then has to prove itself (ADR 0112). Any
            // other one is asked about, and remembered once it was allowed.
            let browser = grant["viewerKey"]
                .as_str()
                .filter(|key| crate::known_browsers::valid(key));
            let trusted_here = allowed_here
                && browser.is_some_and(|key| crate::known_browsers::knows(key, own, controlling));
            object.insert(
                "localRemember".into(),
                Value::Bool(
                    allowed_here
                        && browser.is_some()
                        && grant["approval"].as_str() == Some("policy"),
                ),
            );
            // File transfer without the consent window only for this account's own sessions.
            let files_here =
                grant["viaRelationship"].as_bool() != Some(true) && local.trusted && local.files;
            object.remove("viaRelationship");
            object.insert("localOwn".into(), Value::Bool(own));
            object.insert("localTrusted".into(), Value::Bool(trusted_here));
            object.insert("localHomeOnly".into(), Value::Bool(crate::home_only()));
            object.insert("localFiles".into(), Value::Bool(trusted_here && files_here));
            // The account's own sessions may be recorded by its owner; helpers need the consent box.
            let own_session = grant["viaRelationship"].as_bool() != Some(true) && local.trusted;
            object.insert(
                "localRecording".into(),
                Value::Bool(trusted_here && own_session),
            );
            // Peer authentication (ADR 0061): a key minted for this session and delegated by the machine key, so the
            // capture helper can prove who it is without ever holding the machine key. It lasts no longer than the
            // session, and never more than twelve hours.
            let session_key = ed25519_dalek::SigningKey::generate(&mut rand::rng());
            let lifetime_end = now.saturating_add(12 * 3_600_000);
            let delegation_end = if expiry == 0 {
                lifetime_end
            } else {
                expiry.min(lifetime_end)
            };
            if let Ok((_, signature)) = beacon_remote_core::peer_identity::delegate(
                machine_key,
                &session_key,
                id,
                delegation_end,
            ) {
                object.insert(
                    "peerSessionKey".into(),
                    Value::String(beacon_remote_core::peer_identity::secret_text(&session_key)),
                );
                object.insert("peerDelegationSignature".into(), Value::String(signature));
                object.insert(
                    "peerDelegationExpiresAtMillis".into(),
                    Value::from(delegation_end),
                );
            }
            let bytes = serde_json::to_vec(&payload)?;
            if bytes.len() > 8192 {
                return Err("Session grant too large".into());
            }
            self.handled.insert(id.into(), approval);
            #[cfg(windows)]
            if self.job.is_none() {
                self.job = Some(crate::helper_lifetime::Job::new()?);
            }
            let helper = std::env::current_exe()?
                .parent()
                .ok_or("Agent directory missing")?
                .join(format!(
                    "beacon-remote-session{}",
                    std::env::consts::EXE_SUFFIX
                ));
            let mut child = match helper_command(helper)
                .arg("media-host")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
            {
                Ok(child) => child,
                Err(_) => {
                    println!("Video helper unavailable; install matching development binaries.");
                    continue;
                }
            };
            #[cfg(windows)]
            if self
                .job
                .as_ref()
                .ok_or("Helper job unavailable")?
                .assign(&child)
                .is_err()
            {
                let _ = child.kill();
                let _ = child.wait();
                println!("Video helper could not be bound to the agent lifetime.");
                continue;
            }
            let mut pipe = child.stdin.take().ok_or("Helper input unavailable")?;
            let sent = pipe.write_all(&bytes).and_then(|()| pipe.write_all(b"\n"));
            if sent.is_err() {
                let _ = child.kill();
                let _ = child.wait();
                println!("Video helper could not start.");
                continue;
            }
            let pipe = Arc::new(Mutex::new(pipe));
            // The helper draws nothing: its reports come back here and the host window shows them.
            if let Some(stdout) = child.stdout.take() {
                crate::session_hub::attach(stdout, &pipe, browser.map(|key| (key.to_owned(), own)));
            }
            {
                let mut stops = self
                    .stops
                    .lock()
                    .map_err(|_| "Helper control unavailable")?;
                stops.retain(|stop| stop.strong_count() > 0);
                stops.push(Arc::downgrade(&pipe));
            }
            if self.cancel.load(Ordering::Acquire) {
                if let Ok(mut pipe) = pipe.lock() {
                    let _ = pipe.write_all(STOP_LINE.as_bytes());
                }
            }
            // The host window turns this into one Windows notification; the consent window (or trusted access)
            // still decides what happens.
            crate::incoming::announce(crate::incoming::Incoming {
                controller: grant["controller"].as_str().unwrap_or_default().into(),
                needs_approval: !trusted_here,
                control: controlling,
            });
            self.children
                .insert(id.into(), ((expiry != 0).then_some(expiry), child, pipe));
        }
        Ok(())
    }
}
impl Helpers {
    /// Ends every running session and the relay now, and waits for them.
    pub fn end_all(&mut self) {
        if let Some((mut relay, _, _)) = self.relay.take() {
            let _ = relay.kill();
            let _ = relay.wait();
        }
        for (_, _, pipe) in self.children.values() {
            if let Ok(mut pipe) = pipe.lock() {
                let _ = pipe.write_all(STOP_LINE.as_bytes());
            }
        }
        let until = Instant::now() + Duration::from_secs(10);
        for (_, child, _) in self.children.values_mut() {
            while Instant::now() < until && matches!(child.try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(50));
            }
            if matches!(child.try_wait(), Ok(None) | Err(_)) {
                println!(
                    "Helper did not finish graceful shutdown; held-input cleanup is unverified."
                );
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        self.children.clear();
    }
}
impl Drop for Helpers {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.end_all();
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}
