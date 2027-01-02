//! Shared in-memory video conversion/encoding. Desktop authority belongs to
//! each caller; this library never captures a screen or injects input.
#[cfg(windows)]
pub mod attach_policy;
#[cfg(any(windows, target_os = "linux"))]
pub mod awake;
#[cfg(windows)]
pub mod camera_decode;
pub mod camera_wire;
pub mod display_layout;
pub mod drive_exec;
pub mod drive_map;
#[cfg(any(windows, target_os = "linux"))]
pub mod drive_wire;
#[cfg(windows)]
pub mod encoder;
#[cfg(target_os = "linux")]
#[path = "linux/encoder.rs"]
pub mod encoder;
#[cfg(any(windows, target_os = "linux"))]
pub mod feedback;
#[cfg(windows)]
pub mod folder_wire;
#[cfg(any(windows, target_os = "linux"))]
pub mod home;
pub mod local_name;
#[cfg(windows)]
pub mod own_windows;
pub mod peripheral_forward;
pub mod peripheral_policy;
pub mod pixels;
#[cfg(any(windows, target_os = "linux"))]
pub mod port_wire;
pub mod print_jobs;
pub mod print_session;
#[cfg(windows)]
pub mod print_submit;
#[cfg(windows)]
pub mod printers;
#[cfg(any(windows, target_os = "linux"))]
pub mod rdp_path;
#[cfg(any(windows, target_os = "linux"))]
pub mod relay_wire;
#[cfg(any(windows, target_os = "linux"))]
pub mod road;
pub mod sessions;
pub mod terminal_linger;
pub mod text_keys;
pub mod ui_protocol;

/// Names the host window to this program, so what Windows shows for it opens attached to that window.
pub const OWNER_WINDOW: &str = "BEACON_OWNER_WINDOW";
/// The displays of this session, for the program that reports them.
#[cfg(target_os = "linux")]
#[path = "linux/capture.rs"]
pub mod capture;
pub mod ui_tree;

/// Puts this program ahead of ordinary ones, as the sign-in worker is: a computer that another program keeps fully busy is
/// the one somebody wants to reach. What this program starts runs as usual again. It also undoes a low rank that came from
/// whatever started it, such as a scheduled task.
#[cfg(windows)]
pub fn go_ahead() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
    };
    unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) };
}
