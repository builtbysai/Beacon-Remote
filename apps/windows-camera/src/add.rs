//! The owner's session program's side of the camera (ADR 0073): adds it to Windows for this user alone and for as long
//! as this program keeps it, and hands it pictures. Windows 10 has no virtual cameras, and its system library lacks the
//! functions, so they are looked up when needed: linking to them would keep the whole program from starting there.
use crate::ring::{self, Writer};
use crate::source::{CLASS, OWNER};
use std::ffi::c_void;
use windows::core::{s, w, Error, Interface, Result, BOOL, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_NOT_SUPPORTED, ERROR_SUCCESS, HANDLE, HLOCAL,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

type Supported = unsafe extern "system" fn(MFVirtualCameraType, *mut BOOL) -> HRESULT;
type Create = unsafe extern "system" fn(
    MFVirtualCameraType,
    MFVirtualCameraLifetime,
    MFVirtualCameraAccess,
    PCWSTR,
    PCWSTR,
    *const GUID,
    u32,
    *mut *mut c_void,
) -> HRESULT;

/// Windows' two functions, where it has them.
fn functions() -> Option<(Supported, Create)> {
    unsafe {
        // Only from System32, and kept for the life of the program.
        let library =
            LoadLibraryExW(w!("mfsensorgroup.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let supported = GetProcAddress(library, s!("MFIsVirtualCameraTypeSupported"))?;
        let create = GetProcAddress(library, s!("MFCreateVirtualCamera"))?;
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Supported>(supported),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(create),
        ))
    }
}

/// Whether this computer can show the camera: Windows has virtual cameras and the installer registered ours.
pub fn available() -> bool {
    let Some((supported, _)) = functions() else {
        return false;
    };
    let mut yes = BOOL(0);
    unsafe { supported(MFVirtualCameraType_SoftwareCameraSource, &mut yes) }.is_ok()
        && yes.as_bool()
        && registered()
}

fn registered() -> bool {
    let key = HSTRING::from(format!(
        "SOFTWARE\\Classes\\CLSID\\{{{CLASS:?}}}\\InprocServer32"
    ));
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            None,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

/// The user this program runs as.
fn owner() -> Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // TOKEN_USER and its identifier; u64 keeps it aligned.
        let (mut user, mut length) = ([0u64; 16], 0);
        let read = GetTokenInformation(
            token,
            TokenUser,
            Some(user.as_mut_ptr().cast()),
            std::mem::size_of_val(&user) as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        read?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let sid = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid.unwrap_or_default())
    }
}

/// Media Foundation, on the thread that keeps the camera.
struct Media;
impl Media {
    fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(error);
            }
        }
        Ok(Self)
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

/// The camera, there for the owner's programs until this is dropped.
pub struct Camera {
    camera: IMFVirtualCamera,
    pictures: Writer,
    // Dropped after the camera above.
    _media: Media,
}
impl Camera {
    pub fn add() -> Result<Self> {
        let (_, create) = functions().ok_or_else(|| Error::from(ERROR_NOT_SUPPORTED))?;
        let media = Media::start()?;
        let owner = owner()?;
        let class = HSTRING::from(format!("{{{CLASS:?}}}"));
        let camera = unsafe {
            let mut made = std::ptr::null_mut();
            create(
                MFVirtualCameraType_SoftwareCameraSource,
                // Gone with this program, however it ends, and only for this user.
                MFVirtualCameraLifetime_Session,
                MFVirtualCameraAccess_CurrentUser,
                w!("Beacon Remote camera"),
                PCWSTR(class.as_ptr()),
                std::ptr::null(),
                0,
                &mut made,
            )
            .ok()?;
            IMFVirtualCamera::from_raw(made)
        };
        // From here the drop below takes the camera away again if anything fails.
        let added = Self {
            camera,
            pictures: Writer::new(ring::name(&owner)),
            _media: media,
        };
        unsafe {
            added.camera.SetString(&OWNER, &HSTRING::from(owner))?;
            added.camera.Start(None)?;
        }
        Ok(added)
    }

    /// The next picture. Costs nothing while no program uses the camera.
    pub fn show(&mut self, width: usize, height: usize, nv12: &[u8]) {
        self.pictures.show(width, height, nv12);
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            let _ = self.camera.Remove();
            let _ = self.camera.Shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_is_a_plain_identifier_and_an_unregistered_camera_is_not_offered() {
        assert!(ring::valid_sid(&owner().unwrap()));
        assert_eq!(
            format!("{{{CLASS:?}}}"),
            "{7E1A3C52-64D9-4B0F-9A57-2F8C0D6BE413}"
        );
        if !registered() {
            assert!(!available());
        }
    }
}
