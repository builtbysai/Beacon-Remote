//! Starts the owner's desktop host as soon as Windows signs them in on the console.
//!
//! The host normally starts from the owner's own `Run` entry, which Windows processes late and throttles after
//! sign-in: on the lab laptop the desktop host appeared 80 seconds after the password was accepted, and a person
//! connected remotely waited that long for their desktop. The sign-in service sees the console become signed in at
//! once, so it starts that same entry in the owner's session, as the owner, right away. The `Run` entry still fires
//! later; a background start that finds the host running exits quietly.
//!
//! Boundaries: only the console session, only when its user is the computer's owner, only the command the installer
//! writes (`"…\beacon-remote-host.exe" --background`), started with the owner's own token on their own desktop.
//! Nothing runs with more rights than the owner already has. If the owner turned autostart off (no `Run` entry),
//! nothing is started.
//!
//! A host that crashed is started again the same way (`Watch`); one that somebody closed stays closed.
use crate::HostError;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "BeaconRemoteHost";
const HOST_EXE: &str = "beacon-remote-host.exe";

/// Whether a program that ended with this code crashed: a Windows error (0xC…) or a Rust panic. Quit ends with 0, Task
/// Manager with 1, and Ctrl+C has a code of its own.
fn crashed(code: u32) -> bool {
    const CONTROL_C: u32 = 0xC000_013A;
    code == 101 || (code >> 28 == 0xC && code != CONTROL_C)
}
/// How long after a crash the host starts again. One that keeps crashing gets longer waits, not an end.
fn wait_after(crashes: u32) -> Duration {
    Duration::from_secs(match crashes {
        0 | 1 => 5,
        2 => 60,
        _ => 300,
    })
}

/// The host executable from the installer's `Run` command, or None for anything else.
pub(crate) fn host_command(run: &str) -> Option<PathBuf> {
    let rest = run.trim().strip_prefix('"')?;
    let (path, arguments) = rest.split_once('"')?;
    if arguments.trim() != "--background" {
        return None;
    }
    let path = Path::new(path);
    let named = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(HOST_EXE));
    (path.is_absolute() && named && !path.to_string_lossy().contains(['\0', '"']))
        .then(|| path.to_path_buf())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::{null, null_mut};
    use std::time::Instant;
    use windows_sys::Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Security::TOKEN_QUERY,
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Registry::{RegGetValueW, HKEY_USERS, RRF_RT_REG_SZ},
            RemoteDesktop::WTSQueryUserToken,
            Threading::{
                CreateProcessAsUserW, GetExitCodeProcess, OpenProcess, OpenProcessToken,
                WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, STARTUPINFOW,
            },
        },
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// The owner's `Run` command for the host, read from their loaded profile.
    fn run_command(owner: &str) -> Option<String> {
        if !owner.starts_with("S-1-5-21-") || owner.contains('\\') {
            return None;
        }
        let key = wide(&format!("{owner}\\{RUN_KEY}"));
        let value = wide(RUN_VALUE);
        let mut buffer = vec![0u16; 1024];
        let mut bytes = (buffer.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_USERS,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != 0 {
            return None;
        }
        let units = (bytes as usize / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..units]);
        Some(text.trim_end_matches('\0').to_owned())
    }

    /// Starts the host in `session` when it belongs to `owner`. Ok(false) when there is nothing to start.
    pub(crate) fn start(session: u32, owner: &str) -> Result<bool, HostError> {
        let Some(executable) = run_command(owner).as_deref().and_then(host_command) else {
            return Ok(false);
        };
        if !executable.is_file() {
            return Ok(false);
        }
        let mut raw: HANDLE = null_mut();
        if unsafe { WTSQueryUserToken(session, &mut raw) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let token = unsafe { OwnedHandle::from_raw_handle(raw as _) };
        if unsafe { crate::availability::sid_of_token(token.as_raw_handle() as HANDLE) }? != owner {
            return Ok(false);
        }
        let mut environment = null_mut();
        if unsafe { CreateEnvironmentBlock(&mut environment, token.as_raw_handle() as HANDLE, 0) }
            == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        struct Environment(*mut core::ffi::c_void);
        impl Drop for Environment {
            fn drop(&mut self) {
                unsafe {
                    DestroyEnvironmentBlock(self.0);
                }
            }
        }
        let environment = Environment(environment);
        let application = wide(&executable.to_string_lossy());
        let mut command = wide(&format!("\"{}\" --background", executable.display()));
        let directory = wide(
            &executable
                .parent()
                .ok_or("Missing host folder")?
                .to_string_lossy(),
        );
        let mut desktop = wide("winsta0\\Default");
        let mut startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut_ptr(),
            ..Default::default()
        };
        startup.cb = std::mem::size_of_val(&startup) as u32;
        let mut info = PROCESS_INFORMATION::default();
        if unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle() as HANDLE,
                application.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_UNICODE_ENVIRONMENT,
                environment.0,
                directory.as_ptr(),
                &startup,
                &mut info,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        unsafe {
            drop(OwnedHandle::from_raw_handle(info.hProcess as _));
            drop(OwnedHandle::from_raw_handle(info.hThread as _));
        }
        Ok(true)
    }

    /// Sees the owner's host crash, and says when it is time to start it again.
    #[derive(Default)]
    pub(crate) struct Watch {
        running: Option<(OwnedHandle, Instant)>,
        next_look: Option<Instant>,
        crashes: u32,
        again: Option<Instant>,
    }
    impl Watch {
        /// Called often while the owner is signed in on `session`. True once, when the host is to be started again.
        pub(crate) fn due(&mut self, session: u32, owner: &str) -> bool {
            let now = Instant::now();
            if let Some((process, since)) = &self.running {
                let handle = process.as_raw_handle() as HANDLE;
                let mut code = 0;
                // SAFETY: the handle is owned here and was opened for both questions.
                let ended = unsafe {
                    WaitForSingleObject(handle, 0) == WAIT_OBJECT_0
                        && GetExitCodeProcess(handle, &mut code) != 0
                };
                if !ended {
                    return false;
                }
                if since.elapsed() > Duration::from_secs(600) {
                    self.crashes = 0;
                }
                self.running = None;
                self.next_look = None;
                self.again = crashed(code).then(|| {
                    self.crashes += 1;
                    now + wait_after(self.crashes)
                });
            }
            if self.next_look.is_none_or(|at| now >= at) {
                self.next_look = Some(now + Duration::from_secs(5));
                self.running = host_process(session, owner).map(|process| (process, now));
                if self.running.is_some() {
                    self.again = None;
                }
            }
            self.again.take_if(|at| now >= *at).is_some()
        }
    }

    fn host_process(session: u32, owner: &str) -> Option<OwnedHandle> {
        crate::signin_prompt::processes(session, HOST_EXE, |_| true)
            .into_iter()
            .find_map(|id| {
                // SAFETY: both handles are owned as soon as Windows gave them.
                unsafe {
                    let raw = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                        0,
                        id,
                    );
                    if raw.is_null() {
                        return None;
                    }
                    let process = OwnedHandle::from_raw_handle(raw as _);
                    let mut token: HANDLE = null_mut();
                    if OpenProcessToken(raw, TOKEN_QUERY, &mut token) == 0 {
                        return None;
                    }
                    let token = OwnedHandle::from_raw_handle(token as _);
                    crate::availability::sid_of_token(token.as_raw_handle() as HANDLE)
                        .is_ok_and(|sid| sid == owner)
                        .then_some(process)
                }
            })
    }
}

#[cfg(windows)]
pub(crate) use platform::{start, Watch};

#[cfg(test)]
mod tests {
    use super::{crashed, host_command, wait_after};
    use std::path::PathBuf;

    #[test]
    fn only_a_crash_starts_the_host_again_and_never_in_a_tight_loop() {
        for code in [0xC000_0005, 0xC000_0409, 101] {
            assert!(crashed(code), "{code:#x}");
        }
        // Quit, Task Manager, a script that ended it, Ctrl+C, signing out.
        for code in [0, 1, u32::MAX, 0xC000_013A, 0x4001_0004] {
            assert!(!crashed(code), "{code:#x}");
        }
        let waits: Vec<_> = (1..6).map(|crash| wait_after(crash).as_secs()).collect();
        assert_eq!(waits, [5, 60, 300, 300, 300]);
    }

    #[test]
    fn only_the_installers_own_command_is_started() {
        assert_eq!(
            host_command(
                r#""C:\Users\Ann\AppData\Local\Programs\Beacon Remote\beacon-remote-host.exe" --background"#
            ),
            Some(PathBuf::from(
                r"C:\Users\Ann\AppData\Local\Programs\Beacon Remote\beacon-remote-host.exe"
            ))
        );
        for refused in [
            r#""C:\Programs\Beacon Remote\beacon-remote-host.exe""#,
            r#""C:\Programs\Beacon Remote\beacon-remote-host.exe" --background --other"#,
            r#""C:\Programs\Beacon Remote\other.exe" --background"#,
            r#""beacon-remote-host.exe" --background"#,
            r#"C:\Programs\beacon-remote-host.exe --background"#,
            r#""C:\Programs\beacon-remote-host.exe" --background & calc"#,
            "",
        ] {
            assert_eq!(host_command(refused), None, "{refused}");
        }
    }
}
