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
use crate::HostError;
use std::path::{Path, PathBuf};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "BeaconRemoteHost";
const HOST_EXE: &str = "beacon-remote-host.exe";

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
    use windows_sys::Win32::{
        Foundation::HANDLE,
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Registry::{RegGetValueW, HKEY_USERS, RRF_RT_REG_SZ},
            RemoteDesktop::WTSQueryUserToken,
            Threading::{
                CreateProcessAsUserW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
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
}

#[cfg(windows)]
pub(crate) use platform::start;

#[cfg(test)]
mod tests {
    use super::host_command;
    use std::path::PathBuf;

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
