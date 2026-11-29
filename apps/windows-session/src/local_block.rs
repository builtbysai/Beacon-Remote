//! Blocking the computer's own keyboard and mouse during privacy mode (ADR 0068), in the owner's relay process: it runs
//! as the owner on their desktop, where low-level input hooks are allowed (the SYSTEM sign-in worker is denied them by
//! design). The hooks drop only physical input; the viewer's input is injected and passes. Windows never lets a hook
//! hold back Ctrl+Alt+Del, and the hooks end when privacy ends, the relay ends, or this process exits.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

struct Blocker {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Blocker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

static BLOCKER: Mutex<Option<Blocker>> = Mutex::new(None);

/// Blocks (true) or releases (false) the local keyboard and mouse. Returns whether input is now blocked as asked.
pub fn set(block: bool) -> bool {
    let Ok(mut blocker) = BLOCKER.lock() else {
        return false;
    };
    if !block {
        *blocker = None;
        return true;
    }
    if blocker.is_some() {
        return true;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready, installed) = std::sync::mpsc::channel();
    let owned = stop.clone();
    let thread = std::thread::Builder::new()
        .name("local-input-block".into())
        .spawn(move || run(&owned, ready))
        .ok();
    let ok = installed
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(false);
    *blocker = Some(Blocker { stop, thread });
    ok
}

#[cfg(windows)]
fn run(stop: &AtomicBool, ready: std::sync::mpsc::Sender<bool>) {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, KillTimer, SetTimer, SetWindowsHookExW,
            TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
            WH_KEYBOARD_LL, WH_MOUSE_LL,
        },
    };
    unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        const LLKHF_INJECTED: u32 = 0x10;
        if code == 0 && unsafe { (*(l as *const KBDLLHOOKSTRUCT)).flags } & LLKHF_INJECTED == 0 {
            return 1;
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }
    unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        const LLMHF_INJECTED: u32 = 0x1;
        if code == 0 && unsafe { (*(l as *const MSLLHOOKSTRUCT)).flags } & LLMHF_INJECTED == 0 {
            return 1;
        }
        unsafe { CallNextHookEx(null_mut(), code, w, l) }
    }
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let keyboard_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
        let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
        let _ = ready.send(!keyboard_hook.is_null() && !mouse_hook.is_null());
        // A thread timer wakes the loop to notice the stop signal; otherwise it only answers the hooks, at once.
        let timer = SetTimer(null_mut(), 0, 100, None);
        let mut message: MSG = std::mem::zeroed();
        while !stop.load(Ordering::Acquire) && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        KillTimer(null_mut(), timer);
        if !keyboard_hook.is_null() {
            UnhookWindowsHookEx(keyboard_hook);
        }
        if !mouse_hook.is_null() {
            UnhookWindowsHookEx(mouse_hook);
        }
    }
}

#[cfg(not(windows))]
fn run(_stop: &AtomicBool, ready: std::sync::mpsc::Sender<bool>) {
    let _ = ready.send(false);
}

#[cfg(test)]
mod tests {
    #[test]
    fn releasing_when_nothing_is_blocked_is_harmless() {
        assert!(super::set(false));
    }
}
