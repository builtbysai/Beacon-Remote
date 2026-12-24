//! Shared in-memory video conversion/encoding. Desktop authority belongs to
//! each caller; this library never captures a screen or injects input.
#[cfg(windows)]
pub mod attach_policy;
#[cfg(windows)]
pub mod camera_decode;
pub mod camera_wire;
pub mod display_layout;
pub mod drive_exec;
pub mod drive_map;
#[cfg(windows)]
pub mod drive_wire;
#[cfg(windows)]
pub mod encoder;
#[cfg(windows)]
pub mod folder_wire;
pub mod peripheral_forward;
pub mod peripheral_policy;
pub mod pixels;
pub mod print_jobs;
pub mod print_session;
#[cfg(windows)]
pub mod print_submit;
#[cfg(windows)]
pub mod printers;
#[cfg(windows)]
pub mod relay_wire;
pub mod sessions;
pub mod text_keys;
pub mod ui_protocol;
pub mod ui_tree;
