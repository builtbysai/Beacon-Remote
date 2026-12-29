mod adapt;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod camera_transport;
#[cfg(windows)]
mod capture;
mod channel;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod clipboard_image;
#[cfg(windows)]
mod clipboard_transport;
#[cfg(windows)]
mod cloud_folder;
#[cfg(windows)]
mod folder_sync;
#[cfg(windows)]
mod folder_transport;
#[cfg(windows)]
use beacon_remote_session::{
    drive_exec, drive_map, drive_wire, encoder, pixels, print_session, print_submit,
};
#[cfg(windows)]
mod drive_transport;
#[cfg(any(windows, test))]
mod driver;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod files_transport;
#[cfg(windows)]
mod folder_picker;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod input_transport;
#[cfg(any(windows, test))]
mod local_block;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod pause;
#[cfg(windows)]
mod pointer;
#[cfg(windows)]
mod port_transport;
#[cfg(windows)]
mod print_transport;
#[cfg(any(windows, test))]
mod relay_host;
mod renewal;
#[cfg(windows)]
mod sound_transport;
#[cfg(windows)]
mod terminal_transport;
#[cfg(windows)]
mod ui_bridge;
mod ui_tree_transport;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(folder) = beacon_remote_core::failures::user_folder() {
        beacon_remote_core::failures::watch("sharing", folder);
    }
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
        if command == "feature-relay" {
            return relay_host::run();
        }
        println!("Beacon Remote interactive session helper\n  displays: physical display dimensions and DPI\n  capture-benchmark: locally consent to ten seconds of primary-display capture\n  encoder-benchmark: synthetic in-memory H.264 encoding, no screen capture\n  media-test: authenticated WebRTC using a stdin grant; desktop requires local consent and visible Stop\nNo recording or audio. Control requires a separate server scope and either local Allow control or this computer's own trusted-access setting (ADR 0021). Short authorization renewals remain mandatory.");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("The interactive session helper requires Windows".into())
    }
}
