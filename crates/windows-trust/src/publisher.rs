//! Whether a program is one of ours: unchanged since it was signed, and signed with the certificate this program carries.
use crate::{available, Error, CERTIFICATE};
use std::{ffi::c_void, fs::File, iter::once, os::windows::io::AsRawHandle, path::Path};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CERT_E_UNTRUSTEDROOT, HANDLE, HWND},
        Security::WinTrust::{
            WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
            WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
            WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL,
            WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
            WTD_UI_NONE,
        },
    },
};

/// Checks the bytes behind `file` (opened from `path` without letting anyone else write or replace it). A build made
/// without a certificate has no publisher to compare with and accepts any file; published builds always carry one.
pub fn check_publisher(path: &Path, file: &File) -> Result<(), Error> {
    if !available() {
        return Ok(());
    }
    signed_with(path, file, CERTIFICATE)
}

fn signed_with(path: &Path, file: &File, certificate: &[u8]) -> Result<(), Error> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(once(0)).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let nobody = HWND(-1isize as *mut c_void);
    let status =
        unsafe { WinVerifyTrust(nobody, &mut action, std::ptr::from_mut(&mut data).cast()) };
    let ours = unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        let signer = if provider.is_null() {
            std::ptr::null_mut()
        } else {
            WTHelperGetProvSignerFromChain(provider, 0, false, 0)
        };
        let leaf = if signer.is_null() {
            std::ptr::null_mut()
        } else {
            WTHelperGetProvCertFromChain(signer, 0)
        };
        !leaf.is_null() && !(*leaf).pCert.is_null() && {
            let context = &*(*leaf).pCert;
            std::slice::from_raw_parts(context.pbCertEncoded, context.cbCertEncoded as usize)
                == certificate
        }
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(nobody, &mut action, std::ptr::from_mut(&mut data).cast());
    }
    // The certificate is self-signed, so Windows calls its root untrusted until setup has trusted it. It says so only
    // after it has checked the file against its signature, and the certificate is compared with ours byte for byte. Any
    // other answer (changed, unsigned, blocked on this computer) is a refusal.
    if ours && (status == 0 || status == CERT_E_UNTRUSTEDROOT.0) {
        Ok(())
    } else {
        Err(format!(
            "{} is not an unchanged Beacon Remote program ({status:#010x})",
            path.display()
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    // hello.exe signed with test-signer.cer, a throwaway certificate whose key was deleted right after.
    const SIGNER: &[u8] = include_bytes!("../tests/fixtures/test-signer.cer");
    const OTHER: &[u8] = include_bytes!("../tests/fixtures/test-one.cer");
    const SIGNED: &[u8] = include_bytes!("../tests/fixtures/signed.exe");

    fn check(bytes: &[u8], certificate: &[u8]) -> Result<(), String> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "beacon-publisher-{}-{}.exe",
            std::process::id(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::write(&path, bytes).unwrap();
        let file = File::open(&path).unwrap();
        let result = signed_with(&path, &file, certificate).map_err(|error| error.to_string());
        drop(file);
        fs::remove_file(path).unwrap();
        result
    }

    #[test]
    fn only_an_unchanged_program_signed_with_that_certificate_passes() {
        check(SIGNED, SIGNER).unwrap();
        // Properly signed, by someone else.
        assert!(check(SIGNED, OTHER).is_err());
        // One changed byte in the program itself, the signature left as it was.
        let mut changed = SIGNED.to_vec();
        let at = changed
            .windows(6)
            .position(|bytes| bytes == b"This p")
            .unwrap();
        changed[at] ^= 1;
        assert!(check(&changed, SIGNER).is_err());
        // Not signed at all, and not a program.
        assert!(check(&fs::read(std::env::current_exe().unwrap()).unwrap(), SIGNER).is_err());
        assert!(check(b"MZ", SIGNER).is_err());
    }
}
