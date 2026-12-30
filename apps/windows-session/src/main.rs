// Linux uses a part of this program (ADR 0115); what is dead there is found by the Windows build.
#![cfg_attr(not(windows), allow(dead_code))]
mod adapt;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod camera_transport;
#[cfg(windows)]
mod capture;
mod channel;
#[cfg(windows)]
mod check;
#[cfg(windows)]
mod check_fix;
#[cfg(windows)]
mod check_transport;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod clipboard_image;
#[cfg(windows)]
mod clipboard_transport;
#[cfg(windows)]
mod cloud_folder;
#[cfg(windows)]
mod components;
#[cfg(windows)]
mod folder_sync;
#[cfg(windows)]
mod folder_transport;
#[cfg(windows)]
use beacon_remote_session::{
    drive_exec, drive_map, drive_wire, encoder, pixels, print_session, print_submit,
};
#[cfg(target_os = "linux")]
#[path = "linux/absent.rs"]
mod absent;
#[cfg(target_os = "linux")]
#[path = "linux/clipboard.rs"]
mod clipboard;
#[cfg(any(windows, target_os = "linux"))]
mod copy_folder;
#[cfg(any(windows, target_os = "linux"))]
mod device_copy;
#[cfg(any(windows, target_os = "linux"))]
mod drive_transport;
#[cfg(any(windows, target_os = "linux", test))]
mod driver;
#[cfg(any(windows, target_os = "linux"))]
mod files;
#[cfg(any(windows, target_os = "linux"))]
mod files_transport;
#[cfg(windows)]
mod folder_picker;
#[cfg(windows)]
mod input;
#[cfg(target_os = "linux")]
#[path = "linux/input.rs"]
mod input;
#[cfg(any(windows, target_os = "linux"))]
mod input_transport;
#[cfg(windows)]
mod local_block;
#[cfg(any(windows, target_os = "linux"))]
mod media;
#[cfg(any(windows, target_os = "linux"))]
mod pause;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod port_transport;
#[cfg(windows)]
mod print_transport;
#[cfg(windows)]
mod relay_host;
mod renewal;
#[cfg(any(windows, target_os = "linux"))]
mod share;
#[cfg(target_os = "linux")]
use absent::{audio, clipboard_transport, folder_picker, print_transport, ui_tree_transport};
#[cfg(target_os = "linux")]
use beacon_remote_session::{capture, drive_exec, drive_map, drive_wire, encoder};
#[cfg(windows)]
mod sound_transport;
#[cfg(windows)]
mod terminal_transport;
#[cfg(any(windows, target_os = "linux"))]
mod ui_bridge;
#[cfg(windows)]
mod ui_tree_transport;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(folder) = beacon_remote_core::failures::user_folder() {
        beacon_remote_core::failures::watch("sharing", folder);
    }
    #[cfg(windows)]
    beacon_remote_session::go_ahead();
    #[cfg(windows)]
    components::hold()?;
    // The owner's one-time folder choice for drive mapping runs on its own and exits.
    #[cfg(windows)]
    if std::env::args().any(|arg| arg == "--choose-printers") {
        let names: Vec<String> = std::env::args()
            .skip(1)
            .filter(|arg| !arg.starts_with("--"))
            .collect();
        return folder_picker::run_printer_chooser(&names).map_err(
            |error| -> Box<dyn std::error::Error + Send + Sync> { error.to_string().into() },
        );
    }
    // One folder pick for a connection in progress: prints the chosen folder and exits, storing nothing. It runs
    // in its own process so a problem in the dialog cannot take the sharing session down with it.
    #[cfg(windows)]
    if std::env::args().any(|arg| arg == "--pick-folder") {
        return match folder_picker::pick() {
            Ok(Some(folder)) => {
                println!("{}", folder.display());
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(error) => Err(error.to_string().into()),
        };
    }
    #[cfg(windows)]
    if std::env::args().any(|arg| arg == "--pick-printer") {
        if let Some(name) = folder_picker::pick_printer() {
            println!("{name}");
        }
        return Ok(());
    }
    #[cfg(windows)]
    if std::env::args().any(|arg| arg == "--choose-drive-folder") {
        let write = std::env::args().any(|arg| arg == "--write");
        return folder_picker::run_chooser(write).map_err(
            |error| -> Box<dyn std::error::Error + Send + Sync> { error.to_string().into() },
        );
    }
    #[cfg(windows)]
    {
        // Whatever ends this helper, an interrupted file kept for resuming is deleted with it.
        struct DiscardKept;
        impl Drop for DiscardKept {
            fn drop(&mut self) {
                files::discard_parked();
            }
        }
        let _discard_kept = DiscardKept;
        let command = std::env::args().nth(1).unwrap_or_else(|| "help".into());
        if command == "capture-benchmark" {
            return capture::benchmark();
        }
        if command == "displays" {
            return capture::list_displays();
        }
        if command == "encoder-benchmark" {
            return encoder::benchmark();
        }
        if command == "media-test" {
            return media::run();
        }
        if command == "media-host" {
            return media::run_host();
        }
        if command == "copy" {
            return device_copy::run();
        }
        if command == "feature-relay" {
            return relay_host::run();
        }
        println!("Beacon Remote interactive session helper\n  displays: physical display dimensions and DPI\n  capture-benchmark: locally consent to ten seconds of primary-display capture\n  encoder-benchmark: synthetic in-memory H.264 encoding, no screen capture\n  media-test: authenticated WebRTC using a stdin grant; desktop requires local consent and visible Stop\nNo recording or audio. Control requires a separate server scope and either local Allow control or this computer's own trusted-access setting (ADR 0021). Short authorization renewals remain mandatory.");
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        struct DiscardKept;
        impl Drop for DiscardKept {
            fn drop(&mut self) {
                files::discard_parked();
            }
        }
        let _discard_kept = DiscardKept;
        match std::env::args().nth(1).as_deref() {
            Some("displays") => capture::list_displays(),
            Some("copy") => {
                rustix::process::set_parent_process_death_signal(Some(
                    rustix::process::Signal::KILL,
                ))?;
                device_copy::run()
            }
            Some("media-host") => {
                // Ends with the window that shows it, however that ends (on Windows a job object does this).
                rustix::process::set_parent_process_death_signal(Some(
                    rustix::process::Signal::KILL,
                ))?;
                media::run_host()
            }
            _ => Err("Started by Beacon Remote".into()),
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err("The interactive session helper requires Windows or Linux".into())
    }
}
