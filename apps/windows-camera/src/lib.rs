//! The viewer's camera as a camera on this computer (roadmap M6, ADR 0073). `source` is what Windows' camera service
//! loads from this DLL: it copies pictures out of shared memory and does nothing else. `ring` is that memory, which the
//! owner's session program writes to. This crate opens no network, no file and no key, and decodes nothing.
#![cfg(windows)]
// The linker would like COM's two exports marked private, which Rust cannot say; it changes nothing at run time.
#![allow(linker_messages)]
pub mod add;
pub mod ring;
pub mod source;
