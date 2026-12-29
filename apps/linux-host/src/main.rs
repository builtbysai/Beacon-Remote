//! Beacon Remote on a Linux desktop (ADR 0115): adds this computer, asks before anything is shared, shows that it is,
//! and stops it. What an answer means is decided in `beacon-remote-session`, as on Windows.
#[cfg(target_os = "linux")]
mod window;

#[cfg(target_os = "linux")]
fn main() -> gtk4::glib::ExitCode {
    // Before anything else, and before there is a second thread: the key is written by this program.
    beacon_remote_agent::private_files();
    if let Some(folder) = beacon_remote_core::failures::user_folder() {
        beacon_remote_core::failures::watch("app", folder);
    }
    window::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {}
