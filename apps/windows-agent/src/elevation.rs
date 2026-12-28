//! Running one of our own programs with administrator approval, and copying it into the protected folders (ADR 0081).
//! The app is installed in folders its Windows user can write to, so a program there is opened first in a way that lets
//! nobody change, move or replace it, then checked (publisher and signature), and only then run or copied.
use crate::HostError;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    Storage::FileSystem::{GetFinalPathNameByHandleW, FILE_SHARE_DELETE, FILE_SHARE_READ},
    System::{
        LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Threading::{GetExitCodeProcess, WaitForSingleObject},
    },
    UI::{
        Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};

pub(crate) const AGENT: &str = "beacon-remote-agent.exe";

/// One of our programs, checked, and unchangeable for as long as this is held.
pub(crate) struct Program {
    path: PathBuf,
    file: File,
}
impl Program {
    pub(crate) fn open(path: &Path) -> Result<Self, HostError> {
        Self::checked(Self::hold(path, FILE_SHARE_READ)?)
    }

    /// One in a folder that only administrators can change. It needs no lock against being moved, and must not have one:
    /// a removal, run from this very file, moves it out of the way.
    pub(crate) fn open_protected(path: &Path) -> Result<Self, HostError> {
        Self::checked(Self::hold(path, FILE_SHARE_READ | FILE_SHARE_DELETE)?)
    }

    fn checked(program: Self) -> Result<Self, HostError> {
        beacon_remote_trust::check_publisher(&program.path, &program.file)
            .map_err(|error| error.to_string())?;
        Ok(program)
    }

    fn hold(path: &Path, share: u32) -> Result<Self, HostError> {
        // Others may read (Windows has to, to run it); nobody may write it and, unless `share` says so, rename or delete
        // it meanwhile. That also keeps the folders above it in place.
        let file = OpenOptions::new()
            .read(true)
            .share_mode(share)
            .open(path)
            .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
        // Where the opened file really is, so a link in the path cannot be pointed elsewhere afterwards.
        let path = final_path(&file)?;
        Ok(Self { path, file })
    }

    pub(crate) fn bytes(&mut self, limit: usize) -> Result<Vec<u8>, HostError> {
        self.file.rewind()?;
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err("The program is too large".into());
        }
        Ok(bytes)
    }

    /// Asks Windows for administrator approval once, in front when this program is, runs this program and waits. `None` if approval was not given,
    /// otherwise whether it succeeded.
    pub(crate) fn run_as_administrator(&self, parameters: &str) -> Option<bool> {
        let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let file = wide(&self.path.to_string_lossy());
        let parameters = wide(parameters);
        let verb = wide("runas");
        let front = own_front_window();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: front,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: parameters.as_ptr(),
            nShow: 0,
            ..unsafe { std::mem::zeroed() }
        };
        let approved = unsafe { ShellExecuteExW(&mut info) } != 0;
        // Windows hands the front to whatever lay behind its prompt; the person was here.
        if !front.is_null() {
            crate::signin_window::bring_forward(front);
        }
        if !approved {
            return None;
        }
        let waited = unsafe { WaitForSingleObject(info.hProcess, u32::MAX) };
        let mut code = 1;
        let known = unsafe { GetExitCodeProcess(info.hProcess, &mut code) };
        unsafe { CloseHandle(info.hProcess) };
        Some(waited == 0 && known != 0 && code == 0)
    }
}

/// The window in front, when it is ours. Without it Windows may leave its prompt on the taskbar.
fn own_front_window() -> HWND {
    let window = unsafe { GetForegroundWindow() };
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    if process == std::process::id() {
        window
    } else {
        std::ptr::null_mut()
    }
}

/// The agent installed next to this program.
pub(crate) fn installed_agent() -> Result<Program, HostError> {
    Program::open(&std::env::current_exe()?.with_file_name(AGENT))
}

fn final_path(file: &File) -> Result<PathBuf, HostError> {
    let mut buffer = vec![0u16; 32 * 1024];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    } as usize;
    if length == 0 || length >= buffer.len() {
        return Err("Could not find where the program is".into());
    }
    let text = String::from_utf16(&buffer[..length])?;
    let plain = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if plain.as_bytes().get(1) != Some(&b':') {
        return Err("The program has to be on this computer".into());
    }
    Ok(plain.into())
}

/// First thing in every elevated command: libraries come from Windows' own folder, never from beside the program.
/// (The ones Windows loads before any code runs are covered by a linker setting, see build.rs.)
pub(crate) fn only_system_libraries() {
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn an_opened_program_cannot_be_changed_moved_or_replaced() {
        let folder = std::env::temp_dir().join(format!("beacon-elevate-{}", uuid::Uuid::new_v4()));
        let inner = folder.join("app");
        fs::create_dir_all(&inner).unwrap();
        let path = inner.join(AGENT);
        fs::write(&path, b"ours").unwrap();
        fs::write(folder.join("other.exe"), b"theirs").unwrap();
        // A build that carries our certificate accepts nothing else.
        assert_eq!(
            Program::open(&path).is_err(),
            beacon_remote_trust::available()
        );
        let mut program = Program::hold(&path, FILE_SHARE_READ).unwrap();
        assert!(fs::write(&path, b"theirs").is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(&path, inner.join("aside.exe")).is_err());
        assert!(fs::rename(folder.join("other.exe"), &path).is_err());
        assert!(fs::rename(&inner, folder.join("moved")).is_err());
        assert_eq!(program.bytes(4).unwrap(), b"ours");
        assert!(program.bytes(3).is_err());
        assert_eq!(program.path.file_name(), path.file_name());
        drop(program);
        // The protected copy: nobody writes it, and a removal can move it aside while it is held.
        let held = Program::hold(&path, FILE_SHARE_READ | FILE_SHARE_DELETE).unwrap();
        assert!(fs::write(&path, b"theirs").is_err());
        fs::rename(&path, inner.join("aside.exe")).unwrap();
        drop(held);
        fs::remove_dir_all(folder).unwrap();
    }
}
