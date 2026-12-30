//! "Go offline" holds for the whole computer (ADR 0126): the app leaves a note in its Windows user's registry, and the
//! services, which that user cannot stop, read it. Windows drops the note when the user signs out. It only ever takes
//! access away; without it everything else still has to allow a connection.
use crate::HostError;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_USERS, KEY_QUERY_VALUE, REG_OPTION_VOLATILE,
};

const NOTE: &str = "Software\\BeaconRemoteOffline";
const NOT_FOUND: u32 = 2;
/// The user is just signing out.
const KEY_DELETED: u32 = 1018;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
fn there(hive: HKEY, path: &str) -> bool {
    let mut key = null_mut();
    // SAFETY: the path ends with a zero, and a key that was opened is closed once.
    let status = unsafe { RegOpenKeyExW(hive, wide(path).as_ptr(), 0, KEY_QUERY_VALUE, &mut key) };
    if status == 0 {
        unsafe { RegCloseKey(key) };
    }
    // Anything but a clear "no" is a yes.
    !matches!(status, NOT_FOUND | KEY_DELETED)
}
fn write(path: &str, on: bool) -> Result<(), HostError> {
    let path = wide(path);
    // SAFETY: as above.
    let status = unsafe {
        if on {
            let mut key = null_mut();
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                null(),
                REG_OPTION_VOLATILE,
                KEY_QUERY_VALUE,
                null(),
                &mut key,
                null_mut(),
            );
            if status == 0 {
                RegCloseKey(key);
            }
            status
        } else {
            match RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) {
                NOT_FOUND => 0,
                status => status,
            }
        }
    };
    if status == 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(status as i32).into())
    }
}

/// The app's side: "Go offline" and "Go online".
pub fn set(on: bool) -> Result<(), HostError> {
    write(NOTE, on)
}
pub fn chosen() -> bool {
    there(HKEY_CURRENT_USER, NOTE)
}
/// The services' side, for the computer's owner.
pub(crate) fn chosen_by(owner: &str) -> bool {
    there(HKEY_USERS, &format!("{owner}\\{NOTE}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_note_is_seen_by_its_user_and_by_a_service_until_it_is_taken_back() {
        let note = format!("Software\\BeaconRemoteOfflineTest-{}", uuid::Uuid::new_v4());
        let owner = crate::availability::current_sid().unwrap();
        let of_owner = format!("{owner}\\{note}");
        assert!(!there(HKEY_CURRENT_USER, &note) && !there(HKEY_USERS, &of_owner));
        write(&note, true).unwrap();
        write(&note, true).unwrap();
        assert!(there(HKEY_CURRENT_USER, &note) && there(HKEY_USERS, &of_owner));
        write(&note, false).unwrap();
        write(&note, false).unwrap();
        assert!(!there(HKEY_CURRENT_USER, &note) && !there(HKEY_USERS, &of_owner));
        // Nobody of that name is signed in: nothing was chosen.
        assert!(!chosen_by("S-1-5-21-1-2-3-4"));
    }
}
