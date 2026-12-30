//! What this computer does not offer on Linux yet. `media::SUPPORTED` keeps viewers from asking for any of it, so
//! these only let the shared code be the same; each one refuses.
use crate::{channel::Channel, input_transport::Authority};
use std::sync::{
    atomic::{AtomicBool, AtomicU8},
    Arc, Mutex,
};
use tokio::task::JoinHandle;

fn refuse(channel: Arc<dyn Channel>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let _ = channel.close().await;
    })
}

pub mod audio {
    pub fn set_muted(_: bool) {}
    pub fn muted() -> bool {
        true
    }
    pub fn may_send(_: bool, _: bool, _: bool, _: bool, _: bool) -> bool {
        false
    }
    pub fn keep_running(
        _: impl Fn() -> bool,
        _: impl Fn() -> bool,
        _: &tokio::sync::mpsc::Sender<Vec<u8>>,
    ) {
    }
}

pub mod clipboard_transport {
    use super::*;
    pub fn start(
        channel: Arc<dyn Channel>,
        _: Authority,
        _: Arc<AtomicU8>,
        _: Arc<AtomicBool>,
    ) -> JoinHandle<()> {
        refuse(channel)
    }
}

pub mod print_transport {
    use super::*;
    pub type PrinterSlot = Arc<Mutex<Vec<String>>>;
    pub fn selected_printers() -> Vec<String> {
        Vec::new()
    }
    pub fn start(
        channel: Arc<dyn Channel>,
        _: Authority,
        _: Arc<AtomicU8>,
        _: PrinterSlot,
    ) -> JoinHandle<()> {
        refuse(channel)
    }
}

/// The app's window asks for the folder before its Allow (ADR 0115), so there is no dialog of this program's own.
pub mod folder_picker {
    use std::{
        path::PathBuf,
        sync::{Mutex, Weak},
    };
    static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

    /// What came with the person's Allow. Used once.
    pub fn chosen(folder: Option<PathBuf>) {
        if let Ok(mut slot) = CHOSEN.lock() {
            *slot = folder;
        }
    }
    pub async fn pick_in_child<T: ?Sized>(_: Weak<T>) -> Option<PathBuf> {
        CHOSEN.lock().ok()?.take()
    }
    pub async fn pick_printer_in_child<T: ?Sized>(_: Weak<T>) -> Option<String> {
        None
    }
    /// A folder is chosen anew for each connection.
    pub fn stored_choice() -> Option<(PathBuf, bool)> {
        None
    }
}

pub mod ui_tree_transport {
    use super::*;
    pub fn start(channel: Arc<dyn Channel>, _: Authority, _: Arc<AtomicU8>) -> JoinHandle<()> {
        refuse(channel)
    }
}
