// BEACON_TRUST_DIR points at the output of `scripts/Beacon-Signing.ps1 -Action Package`: the public signing
// certificate (beacon-remote-signing.cer) and any revoked certificates (revoked\*.cer). Without it nothing is bundled:
// no trust step, and no publisher to check programs against (ADR 0035, ADR 0081).
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=BEACON_TRUST_DIR");
    bundle_trust(&PathBuf::from(env::var("OUT_DIR").unwrap()));
}

/// Writes `signing.cer` (the public certificate, or empty), `revoked.bin` (each revoked certificate as a
/// little-endian u32 length and its bytes) and the certificate's SHA-256 as `BEACON_CERT_SHA256`.
fn bundle_trust(out: &std::path::Path) {
    let dir = env::var_os("BEACON_TRUST_DIR").map(PathBuf::from);
    let mut certificate = Vec::new();
    let mut revoked = Vec::new();
    if let Some(dir) = &dir {
        let cer = dir.join("beacon-remote-signing.cer");
        println!("cargo:rerun-if-changed={}", cer.display());
        certificate = fs::read(&cer)
            .unwrap_or_else(|error| panic!("trust certificate {}: {error}", cer.display()));
        if let Ok(entries) = fs::read_dir(dir.join("revoked")) {
            let mut files: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
            files.sort();
            for file in files
                .into_iter()
                .filter(|file| file.extension().is_some_and(|e| e == "cer"))
            {
                let bytes = fs::read(&file).unwrap();
                revoked.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                revoked.extend_from_slice(&bytes);
            }
        }
    }
    let fingerprint: String = Sha256::digest(&certificate)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect();
    fs::write(out.join("signing.cer"), &certificate).unwrap();
    fs::write(out.join("revoked.bin"), &revoked).unwrap();
    println!(
        "cargo:rustc-env=BEACON_CERT_SHA256={}",
        if certificate.is_empty() {
            ""
        } else {
            &fingerprint
        }
    );
}
