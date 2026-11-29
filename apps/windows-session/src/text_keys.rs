//! Typing text as key presses where the keyboard layout has the character.
//!
//! Text used to be injected only as Unicode keys (`KEYEVENTF_UNICODE`, which Windows delivers as `VK_PACKET`). Some
//! apps, the new Notepad among them, read a queued Unicode key's character through shared state, so a burst arrives
//! as copies of a later character ("café naïve" typed as "café aaïve" on the lab laptop, a few milliseconds apart).
//! A character the active layout has is now pressed as its own key, with Shift if the layout needs it, exactly as a
//! person types it; only the rest (other scripts, emoji, AltGr characters, whose Ctrl+Alt could trigger shortcuts)
//! still goes as Unicode, more slowly.
use std::time::Duration;

/// A layout key for one character: its scan code, whether it is an extended key, and whether Shift is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutKey {
    pub scan: u16,
    pub extended: bool,
    pub shift: bool,
}

/// Left Shift's scan code.
pub const SHIFT_SCAN: u16 = 0x2a;

/// The pause after a Unicode key, so the next one cannot overwrite the character an app has not read yet.
pub const UNICODE_GAP: Duration = Duration::from_millis(20);

/// Decides from `VkKeyScan`'s answer (low byte virtual key, high byte shift state; -1 when absent) and the key's scan
/// code (`MapVirtualKey` with `MAPVK_VK_TO_VSC_EX`: 0xE0 prefix for extended keys) whether to press a key. Only plain
/// and Shift characters qualify; Ctrl, Alt, Hankaku or anything unknown stays Unicode.
pub fn layout_key(vk_scan: i16, scan_ex: u32) -> Option<LayoutKey> {
    if vk_scan == -1 {
        return None;
    }
    let state = (vk_scan as u16 >> 8) & 0xff;
    if state & !1 != 0 {
        return None;
    }
    let scan = (scan_ex & 0xff) as u16;
    if scan == 0 {
        return None;
    }
    Some(LayoutKey {
        scan,
        extended: scan_ex & 0xff00 == 0xe000,
        shift: state & 1 == 1,
    })
}

/// The key for one UTF-16 unit on the keyboard layout of the window that has the keyboard, if it has one. Surrogate
/// halves and control characters never do.
#[cfg(windows)]
pub fn for_unit(unit: u16) -> Option<LayoutKey> {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{
            GetKeyboardLayout, MapVirtualKeyExW, VkKeyScanExW, MAPVK_VK_TO_VSC_EX,
        },
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    if unit < 0x20 || (0xd800..0xe000).contains(&unit) {
        return None;
    }
    unsafe {
        let window = GetForegroundWindow();
        let thread = if window.is_null() {
            0
        } else {
            GetWindowThreadProcessId(window, std::ptr::null_mut())
        };
        let layout = GetKeyboardLayout(thread);
        let vk_scan = VkKeyScanExW(unit, layout);
        if vk_scan == -1 {
            return None;
        }
        let scan = MapVirtualKeyExW((vk_scan as u16 & 0xff) as u32, MAPVK_VK_TO_VSC_EX, layout);
        layout_key(vk_scan, scan)
    }
}

#[cfg(not(windows))]
pub fn for_unit(_unit: u16) -> Option<LayoutKey> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_and_shift_characters_become_keys_and_the_rest_stays_unicode() {
        // 'a' on US: VK 0x41, no shift, scan 0x1e.
        assert_eq!(
            layout_key(0x0041, 0x1e),
            Some(LayoutKey {
                scan: 0x1e,
                extended: false,
                shift: false
            })
        );
        // 'A': shift bit set.
        assert_eq!(
            layout_key(0x0141, 0x1e),
            Some(LayoutKey {
                scan: 0x1e,
                extended: false,
                shift: true
            })
        );
        // An extended key keeps its flag ('/' on the number pad is E0 35).
        assert_eq!(
            layout_key(0x006f, 0xe035),
            Some(LayoutKey {
                scan: 0x35,
                extended: true,
                shift: false
            })
        );
        // Not on the layout, or needing Ctrl/Alt (AltGr), or no scan code: Unicode.
        assert_eq!(layout_key(-1, 0x1e), None);
        assert_eq!(layout_key(0x0645, 0x12), None);
        assert_eq!(layout_key(0x0245, 0x12), None);
        assert_eq!(layout_key(0x0041, 0), None);
    }
}
