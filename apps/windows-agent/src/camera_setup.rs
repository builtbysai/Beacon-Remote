//! Registers the viewer's camera with Windows (ADR 0073). Windows' camera service loads the camera from a DLL, which has
//! to be in a folder only administrators can change and registered for the whole computer. The DLL travels inside this
//! signed program, so nothing in the user's own folders decides what the service loads. The owner's one-time elevated
//! setup (and Repair) puts it in place; removing the last sign-in installation takes it away. Registering shows nobody
//! anything: the camera appears only while a viewer's camera is on.
use crate::{availability, signin_files, HostError};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT},
    System::{
        Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
            KEY_SET_VALUE, KEY_WOW64_64KEY, REG_OPTION_NON_VOLATILE, REG_SZ,
        },
        SystemInformation::OSVERSIONINFOW,
    },
    UI::Shell::FOLDERID_ProgramFiles,
};

/// The camera's DLL; empty in builds made without it (`BEACON_CAMERA_DLL`), which then register nothing.
const CAMERA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/beacon_camera_source.dll"));
const FILE: &str = "beacon_camera_source.dll";
/// The first Windows 11.
const VIRTUAL_CAMERAS: u32 = 22000;

/// Where Windows looks the camera's class up.
fn class_key() -> String {
    format!(
        "SOFTWARE\\Classes\\CLSID\\{{{:?}}}",
        beacon_camera_source::source::CLASS
    )
}
fn root() -> Result<PathBuf, HostError> {
    Ok(availability::known_folder(&FOLDERID_ProgramFiles)?.join("Beacon Remote Camera"))
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn check(status: u32) -> Result<(), HostError> {
    match status {
        0 => Ok(()),
        status => Err(io::Error::from_raw_os_error(status as i32).into()),
    }
}
fn build() -> u32 {
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> i32;
    }
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    unsafe { RtlGetVersion(&mut version) };
    version.dwBuildNumber
}

/// Writes text values under `hive`\`path`; an empty name is the key's default value.
fn write(hive: HKEY, path: &str, values: &[(&str, &str)]) -> Result<(), HostError> {
    let mut key: HKEY = null_mut();
    check(unsafe {
        RegCreateKeyExW(
            hive,
            wide(path).as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            null(),
            &mut key,
            null_mut(),
        )
    })?;
    let written = values.iter().try_for_each(|(name, text)| {
        let text = wide(text);
        check(unsafe {
            RegSetValueExW(
                key,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                text.as_ptr().cast(),
                (text.len() * 2) as u32,
            )
        })
    });
    unsafe { RegCloseKey(key) };
    written
}
fn register(hive: HKEY, class: &str, library: &Path) -> Result<(), HostError> {
    let library = library.to_str().ok_or("Invalid camera folder")?;
    write(hive, class, &[("", "Beacon Remote camera")])?;
    write(
        hive,
        &format!("{class}\\InprocServer32"),
        &[("", library), ("ThreadingModel", "Both")],
    )
}
fn unregister(hive: HKEY, class: &str) -> Result<(), HostError> {
    match unsafe { RegDeleteTreeW(hive, wide(class).as_ptr()) } {
        2 => Ok(()),
        status => check(status),
    }
}

/// Deletes the versions under `root` except `keep`: only folders named by a hash, and only our one file in them. One
/// the camera service still has open goes at the next restart instead.
fn clear(root: &Path, keep: Option<&Path>) {
    let named = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let later = |path: &Path| unsafe {
        MoveFileExW(
            wide_path(path).as_ptr(),
            null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        );
    };
    for version in fs::read_dir(root).into_iter().flatten().flatten().take(128) {
        let version = version.path();
        if keep == Some(&version) || !named(&version) {
            continue;
        }
        if availability::reject_reparse(&version).is_err() {
            continue;
        }
        let file = version.join(FILE);
        if file.exists() && fs::remove_file(&file).is_err() {
            later(&file);
        }
        if fs::remove_dir(&version).is_err() {
            later(&version);
        }
    }
}

/// Elevated setup and Repair: this program's camera, in place and registered. Nothing to do before Windows 11 or in a
/// build without the camera.
pub(crate) fn install() -> Result<(), HostError> {
    if CAMERA.is_empty() || build() < VIRTUAL_CAMERAS {
        return Ok(());
    }
    let root = root()?;
    availability::secure_directory(&root, availability::PUBLIC_ACL)?;
    // A folder for each version: the service may still have the previous one open.
    let hash: String = Sha256::digest(CAMERA)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let version = root.join(hash);
    availability::secure_directory(&version, availability::PUBLIC_ACL)?;
    let library = version.join(FILE);
    signin_files::create(&library, CAMERA, signin_files::PUBLIC_FILE)?;
    register(HKEY_LOCAL_MACHINE, &class_key(), &library)?;
    clear(&root, Some(&version));
    Ok(())
}

/// A reboot-deferred DLL is still present. Never infer absence from denied access.
pub(crate) fn removed() -> Result<bool, HostError> {
    use windows_sys::Win32::System::Registry::{RegOpenKeyExW, KEY_QUERY_VALUE};
    let mut key = null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(&class_key()).as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_WOW64_64KEY,
            &mut key,
        )
    };
    if status == 0 {
        unsafe { RegCloseKey(key) };
        return Ok(false);
    }
    if status != 2 {
        return Err(io::Error::from_raw_os_error(status as i32).into());
    }
    let root = root()?;
    if !root.try_exists()? {
        return Ok(true);
    }
    availability::reject_reparse(&root)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            availability::reject_reparse(&entry.path())?;
            if entry.path().join(FILE).try_exists()? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// After the last sign-in installation is gone.
pub(crate) fn remove() -> Result<(), HostError> {
    unregister(HKEY_LOCAL_MACHINE, &class_key())?;
    let root = root()?;
    if root.exists() {
        availability::reject_reparse(&root)?;
        clear(&root, None);
        if fs::remove_dir(&root).is_err() {
            unsafe {
                MoveFileExW(
                    wide_path(&root).as_ptr(),
                    null(),
                    MOVEFILE_DELAY_UNTIL_REBOOT,
                )
            };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    fn value(class: &str, name: &str) -> Option<String> {
        let mut text = [0u16; 512];
        let mut size = 1024;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(&format!("{class}\\InprocServer32")).as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (status == 0).then(|| String::from_utf16_lossy(&text[..size as usize / 2 - 1]))
    }

    /// In a key and folder of the test's own; the real ones need an administrator.
    #[test]
    fn the_class_points_at_the_newest_library_and_removal_leaves_nothing() {
        let class = format!("SOFTWARE\\BeaconRemoteTest-{}", std::process::id());
        let library = Path::new(r"C:\Program Files\Beacon Remote Camera\a\camera.dll");
        register(HKEY_CURRENT_USER, &class, Path::new(r"C:\old.dll")).unwrap();
        register(HKEY_CURRENT_USER, &class, library).unwrap();
        assert_eq!(value(&class, "").as_deref(), library.to_str());
        assert_eq!(value(&class, "ThreadingModel").as_deref(), Some("Both"));
        unregister(HKEY_CURRENT_USER, &class).unwrap();
        assert_eq!(value(&class, ""), None);
        unregister(HKEY_CURRENT_USER, &class).unwrap();
        assert_eq!(
            class_key(),
            r"SOFTWARE\Classes\CLSID\{7E1A3C52-64D9-4B0F-9A57-2F8C0D6BE413}"
        );
    }

    #[test]
    fn only_old_versions_are_cleared() {
        let root = std::env::temp_dir().join(format!("beacon-camera-{}", uuid::Uuid::new_v4()));
        let (old, new) = (root.join("a".repeat(64)), root.join("b".repeat(64)));
        let other = root.join("notes");
        for folder in [&old, &new, &other] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join(FILE), "x").unwrap();
        }
        clear(&root, Some(&new));
        assert!(!old.exists() && new.join(FILE).exists() && other.join(FILE).exists());
        clear(&root, None);
        assert!(!new.exists() && other.join(FILE).exists());
        fs::remove_dir_all(root).unwrap();
    }
}
