//! Deleting an installation, including the program that is doing it (ADR 0081). Every step can be repeated, so a removal
//! that was interrupted is simply done again. Only files Beacon Remote made are named; a folder goes when it is empty, and
//! nothing is ever deleted recursively.
use crate::{availability, HostError};
use std::{
    fs, io,
    path::{Path, PathBuf},
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT},
    System::SystemInformation::GetSystemDirectoryW,
    UI::Shell::FOLDERID_ProgramFiles,
};

/// Written into a service's private folder once a removal order was checked. It has done its work when the folder is
/// gone; until then the service carries on with the removal whenever it starts, without asking the server again.
pub(crate) const ORDERED: &str = "removal.ordered";

/// Deletes one file. One that is already gone is fine, and one another program holds for a moment is tried again.
pub(crate) fn delete(path: &Path) -> Result<(), HostError> {
    availability::reject_reparse(path)?;
    let started = Instant::now();
    loop {
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            // Access denied, in use, or partly locked: a virus scanner, or a process that is just ending.
            Err(error)
                if matches!(error.raw_os_error(), Some(5 | 32 | 33))
                    && started.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        }
    }
}

/// Deletes a folder if nothing is left in it. Something that is not ours keeps it.
pub(crate) fn delete_if_empty(folder: &Path) -> Result<(), HostError> {
    availability::reject_reparse(folder)?;
    let started = Instant::now();
    loop {
        match fs::remove_dir(folder) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                if fs::read_dir(folder)?.next().is_some() {
                    return Ok(());
                }
                // Empty but still open somewhere.
                if started.elapsed() > Duration::from_secs(5) {
                    return Err(format!("{}: {error}", folder.display()).into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Windows does not let a running program be deleted, but does let it be moved. If this program is inside `folder`, moves
/// it to a protected folder of its own, from where it goes as soon as this process has ended (or, if that is prevented, at
/// the next restart).
pub(crate) fn step_aside(folder: &Path) -> Result<(), HostError> {
    let exe = std::env::current_exe()?;
    if !exe.starts_with(folder) || !exe.exists() {
        return Ok(());
    }
    let aside = availability::known_folder(&FOLDERID_ProgramFiles)?.join("Beacon Remote Cleanup");
    availability::secure_directory(&aside, availability::PUBLIC_ACL)?;
    let moved = aside.join(format!("{}.exe", uuid::Uuid::new_v4()));
    fs::rename(&exe, &moved)?;
    for path in [&moved, &aside] {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { MoveFileExW(wide.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
    delete_after_exit(std::process::id(), &moved, &aside)
}

fn delete_after_exit(pid: u32, exe: &Path, folder: &Path) -> Result<(), HostError> {
    use std::os::windows::process::CommandExt;
    // Asked from Windows, not from the environment, which the person's own settings can change.
    let mut buffer = [0u16; 300];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::last_os_error().into());
    }
    let system = PathBuf::from(String::from_utf16(&buffer[..length])?);
    std::process::Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script(pid, exe, folder),
        ])
        .current_dir(system)
        // CREATE_NO_WINDOW, and not DETACHED_PROCESS with it: without any console PowerShell ends at once, having done
        // nothing and reporting success.
        .creation_flags(0x0800_0000)
        .spawn()?;
    Ok(())
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// Waits for `pid` (at most two minutes), deletes `exe`, then removes the folder only when it is empty.
fn script(pid: u32, exe: &Path, folder: &Path) -> String {
    format!(
        "Wait-Process -Id {pid} -Timeout 120 -ErrorAction SilentlyContinue; \
         for ($i = 0; $i -lt 20 -and (Test-Path -LiteralPath {exe}); $i++) {{ \
         Remove-Item -LiteralPath {exe} -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 }}; \
         if (-not (Get-ChildItem -LiteralPath {folder} -Force -ErrorAction SilentlyContinue)) {{ \
         Remove-Item -LiteralPath {folder} -Force -ErrorAction SilentlyContinue }}",
        exe = quote(exe),
        folder = quote(folder)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_goes_after_exit_and_its_folder_only_when_empty() {
        let text = script(
            77,
            Path::new(r"C:\Program Files\Beacon Remote Cleanup\a.exe"),
            Path::new(r"C:\Program Files\Beacon Remote Cleanup"),
        );
        assert!(text.starts_with("Wait-Process -Id 77 "));
        assert!(!text.to_lowercase().contains("-recurse"));
        assert_eq!(text.matches("if (-not (Get-ChildItem").count(), 1);
        assert!(text.contains(r"'C:\Program Files\Beacon Remote Cleanup\a.exe'"));
    }

    #[test]
    fn the_deletion_really_happens_once_the_process_has_ended() {
        let folder = std::env::temp_dir().join(format!("beacon-aside-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        let exe = folder.join("a.exe");
        fs::write(&exe, "x").unwrap();
        let mut running = std::process::Command::new("ping.exe")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        delete_after_exit(running.id(), &exe, &folder).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let kept_while_running = exe.exists();
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(kept_while_running);
        let started = Instant::now();
        while folder.exists() && started.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!folder.exists());
    }

    #[test]
    fn deleting_can_be_repeated_waits_for_a_held_file_and_leaves_what_is_not_ours() {
        let folder = std::env::temp_dir().join(format!("beacon-delete-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        let ours = folder.join("ours");
        fs::write(&ours, "x").unwrap();
        fs::write(folder.join("theirs"), "x").unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&ours)
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        delete(&ours).unwrap();
        release.join().unwrap();
        assert!(!ours.exists());
        delete(&ours).unwrap();
        delete_if_empty(&folder).unwrap();
        assert!(folder.join("theirs").exists());
        fs::remove_file(folder.join("theirs")).unwrap();
        delete_if_empty(&folder).unwrap();
        assert!(!folder.exists());
        delete_if_empty(&folder).unwrap();
    }
}
