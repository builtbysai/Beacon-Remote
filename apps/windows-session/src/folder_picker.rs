//! The owner's folder choice for drive mapping (P1-4). Run as `beacon-remote-session --choose-drive-folder`, it
//! shows the standard Windows folder picker on this computer and stores the chosen folder for later sessions.
//! Nothing here runs during a remote session, and nothing leaves the computer.

use std::path::{Path, PathBuf};

/// Where the chosen folder is stored: one line with the folder, and optionally a second line `write`.
pub fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("BeaconRemote")
            .join("drive-folder.txt"),
    )
}

/// The folder and rights the owner chose, if any. An environment variable overrides the stored choice.
pub fn stored_choice() -> Option<(PathBuf, bool)> {
    if let Some(folder) = std::env::var_os("BEACON_DRIVE_FOLDER") {
        let write = std::env::var("BEACON_DRIVE_RIGHTS").as_deref() == Ok("write");
        return Some((PathBuf::from(folder), write));
    }
    let text = std::fs::read_to_string(config_path()?).ok()?;
    let mut lines = text.lines();
    let folder = PathBuf::from(lines.next()?.trim());
    let write = lines.next().map(str::trim) == Some("write");
    Some((folder, write))
}

/// Saves the owner's choice. Only an existing folder can be stored.
pub fn store(folder: &Path, write: bool) -> std::io::Result<()> {
    let path = config_path().ok_or_else(|| std::io::Error::other("LOCALAPPDATA is not set"))?;
    if !folder.is_dir() {
        return Err(std::io::Error::other("the chosen folder does not exist"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = format!(
        "{}\n{}\n",
        folder.display(),
        if write { "write" } else { "read" }
    );
    std::fs::write(path, body)
}

/// What the pickers open on: an invisible window of this program, attached to the host window and over its middle. The
/// picker then stays in front of the host window, but only the invisible one is disabled while it is open, so Stop on
/// the host window keeps working.
#[cfg(windows)]
struct Anchor(windows_sys::Win32::Foundation::HWND);
#[cfg(windows)]
impl Anchor {
    fn new() -> Self {
        use windows_sys::Win32::{
            Foundation::RECT, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
        };
        let owner = std::env::var(beacon_remote_session::OWNER_WINDOW)
            .ok()
            .and_then(|value| value.parse::<isize>().ok())
            .unwrap_or(0) as windows_sys::Win32::Foundation::HWND;
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        unsafe {
            if owner.is_null() || IsWindow(owner) == 0 {
                return Self(std::ptr::null_mut());
            }
            let mut over = RECT::default();
            GetWindowRect(owner, &mut over);
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | (GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST),
                wide("STATIC").as_ptr(),
                wide("Beacon Remote").as_ptr(),
                WS_POPUP,
                (over.left + over.right) / 2,
                (over.top + over.bottom) / 2,
                0,
                0,
                owner,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            SetForegroundWindow(window);
            Self(window)
        }
    }
}
#[cfg(windows)]
impl Drop for Anchor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0);
            }
        }
    }
}

/// Shows the Windows folder picker. `Ok(None)` means the owner cancelled.
#[cfg(windows)]
pub fn pick() -> windows::core::Result<Option<PathBuf>> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| -> windows::core::Result<Option<PathBuf>> {
            // The person here chooses. Without the guard the person connected could.
            beacon_remote_session::own_windows::local_only()?;
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let options = dialog.GetOptions()?;
            dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(windows::core::w!("Choose a folder to share"))?;
            dialog.SetOkButtonLabel(windows::core::w!("Share"))?;
            let anchor = Anchor::new();
            let owner = (!anchor.0.is_null()).then_some(windows::Win32::Foundation::HWND(anchor.0));
            if dialog.Show(owner).is_err() {
                return Ok(None);
            }
            let item: IShellItem = dialog.GetResult()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = name.to_string()?;
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(Some(PathBuf::from(text)))
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

/// A picker running in a short-lived copy of this program. Dropping it closes the picker, so none is left on the
/// screen when the connection it was for ends.
#[cfg(windows)]
struct PickerChild(std::process::Child);
#[cfg(windows)]
impl Drop for PickerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `program argument` (a picker) and returns the line it printed. `None` means the person cancelled, the dialog
/// could not open, or the connection it was for ended first: `connection` is anything that lives as long as that
/// connection, and the picker closes with it.
#[cfg(windows)]
async fn ask_child<T: ?Sized>(
    program: &Path,
    argument: &str,
    connection: std::sync::Weak<T>,
) -> Option<String> {
    use std::{io::Read, process::Stdio, time::Duration};
    let mut child = PickerChild(
        std::process::Command::new(program)
            .arg(argument)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?,
    );
    let status = loop {
        if let Some(status) = child.0.try_wait().ok()? {
            break status;
        }
        if connection.strong_count() == 0 {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    if !status.success() || connection.strong_count() == 0 {
        return None;
    }
    // One short line, already complete now that the picker has exited.
    let mut text = String::new();
    child.0.stdout.take()?.read_to_string(&mut text).ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// Asks the person for a folder through a short-lived copy of this program (`--pick-folder`), so the dialog runs in
/// its own process and closes when `connection` ends.
#[cfg(windows)]
pub async fn pick_in_child<T: ?Sized>(connection: std::sync::Weak<T>) -> Option<PathBuf> {
    ask_child(&std::env::current_exe().ok()?, "--pick-folder", connection)
        .await
        .map(PathBuf::from)
}

/// Shows the standard Windows print dialog and returns the printer the person picked, if any.
#[cfg(windows)]
pub fn pick_printer() -> Option<String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::UI::Controls::Dialogs::{
        PrintDlgW, DEVNAMES, PD_HIDEPRINTTOFILE, PD_NOCURRENTPAGE, PD_NOPAGENUMS, PD_NOSELECTION,
        PRINTDLGW,
    };
    beacon_remote_session::own_windows::local_only().ok()?;
    unsafe {
        let mut dialog: PRINTDLGW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
        let anchor = Anchor::new();
        dialog.hwndOwner = anchor.0;
        dialog.Flags = PD_NOSELECTION | PD_NOPAGENUMS | PD_NOCURRENTPAGE | PD_HIDEPRINTTOFILE;
        if PrintDlgW(&mut dialog) == 0 {
            return None;
        }
        let mut name = None;
        if !dialog.hDevNames.is_null() {
            let names = GlobalLock(dialog.hDevNames) as *const DEVNAMES;
            if !names.is_null() {
                let base = names as *const u16;
                let start = base.add((*names).wDeviceOffset as usize);
                let mut length = 0;
                while *start.add(length) != 0 && length < 256 {
                    length += 1;
                }
                name = String::from_utf16(std::slice::from_raw_parts(start, length)).ok();
                GlobalUnlock(dialog.hDevNames);
            }
            GlobalFree(dialog.hDevNames);
        }
        if !dialog.hDevMode.is_null() {
            GlobalFree(dialog.hDevMode);
        }
        name.filter(|name| !name.trim().is_empty())
    }
}

/// Asks which printer to use through a short-lived copy of this program (`--pick-printer`), like the folder pick.
#[cfg(windows)]
pub async fn pick_printer_in_child<T: ?Sized>(connection: std::sync::Weak<T>) -> Option<String> {
    ask_child(&std::env::current_exe().ok()?, "--pick-printer", connection).await
}

/// The command-line entry: `beacon-remote-session --choose-drive-folder [--write]`.
#[cfg(windows)]
pub fn run_chooser(write: bool) -> Result<(), Box<dyn std::error::Error>> {
    match pick()? {
        Some(folder) => {
            store(&folder, write)?;
            println!(
                "Shared folder set to {} ({}).",
                folder.display(),
                if write { "read and write" } else { "read only" }
            );
        }
        None => println!("No folder chosen; nothing changed."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_folder_is_never_stored() {
        let missing = std::env::temp_dir().join("beacon-picker-definitely-missing");
        assert!(store(&missing, false).is_err());
    }

    // Stand-ins from Windows itself: one that prints a line and exits, one that keeps running for seconds.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_picker_answers_its_connection_and_closes_with_it() {
        let connection = std::sync::Arc::new(());
        let chosen = ask_child(
            Path::new("where.exe"),
            "cmd.exe",
            std::sync::Arc::downgrade(&connection),
        )
        .await;
        assert!(chosen.is_some_and(|line| line.to_lowercase().ends_with("cmd.exe")));

        let started = std::time::Instant::now();
        let weak = std::sync::Arc::downgrade(&connection);
        let ends = async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            drop(connection);
        };
        let (left, ()) = tokio::join!(ask_child(Path::new("ping.exe"), "127.0.0.1", weak), ends);
        assert_eq!(left, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}

/// Where the owner's printer selection is stored: one installed printer name per line.
pub fn printer_selection_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("BeaconRemote")
            .join("print-printers.txt"),
    )
}

/// Stores the printers the owner chose. Every name must be installed on this computer; anything else is refused.
pub fn store_printers(chosen: &[String], installed: &[String]) -> std::io::Result<()> {
    if chosen.is_empty() {
        return Err(std::io::Error::other("choose at least one printer"));
    }
    if let Some(unknown) = chosen.iter().find(|name| !installed.contains(name)) {
        return Err(std::io::Error::other(format!(
            "{unknown} is not installed here"
        )));
    }
    let path =
        printer_selection_path().ok_or_else(|| std::io::Error::other("LOCALAPPDATA is not set"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, chosen.join("\n") + "\n")
}

/// `--choose-printers`: with no names it lists the installed printers; with names it stores them.
#[cfg(windows)]
pub fn run_printer_chooser(names: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let installed = beacon_remote_session::printers::installed()?;
    if names.is_empty() {
        println!("Installed printers:");
        for name in &installed {
            println!("  {name}");
        }
        println!("Run again with the exact names to allow remote printing on them.");
        return Ok(());
    }
    store_printers(names, &installed)?;
    println!("Remote printing allowed on: {}", names.join(", "));
    Ok(())
}

#[cfg(test)]
mod printer_tests {
    use super::*;

    #[test]
    fn only_installed_printers_can_be_stored() {
        let installed = vec!["Office Laser".to_string()];
        assert!(store_printers(&[], &installed).is_err());
        assert!(store_printers(&["Unknown".to_string()], &installed).is_err());
    }
}
