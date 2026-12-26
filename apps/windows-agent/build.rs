// Embeds the Beacon icon in the executables (title bars, taskbar, Explorer), and the viewer camera's DLL (ADR 0073).
//
// BEACON_CAMERA_DLL points at the built and signed beacon_camera_source.dll. Without it an empty one is embedded and
// setup registers no camera, which keeps an ordinary `cargo build` working.
fn main() {
    #[cfg(windows)]
    embed_resource::compile("beacon.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
    // Libraries that Windows loads before any of our code runs come only from its own folder: this program is started as
    // administrator from a folder its user can write to (ADR 0081).
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed=beacon.rc");
    println!("cargo:rerun-if-changed=beacon.ico");
    println!("cargo:rerun-if-env-changed=BEACON_CAMERA_DLL");
    let camera = match std::env::var_os("BEACON_CAMERA_DLL") {
        Some(from) => {
            println!(
                "cargo:rerun-if-changed={}",
                std::path::Path::new(&from).display()
            );
            std::fs::read(from).expect("BEACON_CAMERA_DLL")
        }
        None => Vec::new(),
    };
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("beacon_camera_source.dll"), camera).unwrap();
}
